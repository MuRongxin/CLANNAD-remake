//! Streaming HTTP downloader for GH-Proxy and GitHub Release Direct with Range resume.
use crate::{archive::verify_artifact_file, manifest::ArtifactFile, sha256_file};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

pub const DEFAULT_GH_PROXY: &str = "https://gh-proxy.org/";

#[derive(Debug)]
pub enum HttpOutcome {
    Completed,
    Paused,
    Cancelled,
    RouteSwitched,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct HttpConfig {
    pub gh_proxy_prefix: String,
    pub allow_http_loopback: bool,
    pub per_read_timeout: Duration,
    pub connect_timeout: Duration,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            gh_proxy_prefix: DEFAULT_GH_PROXY.to_owned(),
            allow_http_loopback: false,
            per_read_timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(10),
        }
    }
}

fn build_agent(is_proxy: bool, cfg: &HttpConfig) -> ureq::Agent {
    let https_only = !cfg.allow_http_loopback;
    let config = ureq::Agent::config_builder()
        .tls_config(crate::tls_config())
        .https_only(https_only)
        // GH-Proxy must never redirect clients to arbitrary third-party hosts.
        .max_redirects(if is_proxy { 0 } else { 5 })
        .timeout_resolve(Some(Duration::from_secs(8)))
        .timeout_connect(Some(cfg.connect_timeout))
        .timeout_recv_response(Some(Duration::from_secs(15)))
        .timeout_per_read(Some(cfg.per_read_timeout))
        .build();
    ureq::Agent::new_with_config(config)
}

pub fn route_url(direct_url: &str, use_proxy: bool, cfg: &HttpConfig) -> String {
    if use_proxy {
        format!("{}{}", cfg.gh_proxy_prefix, direct_url)
    } else {
        direct_url.to_owned()
    }
}

/// Downloads a single manifest-verified file with `.part` Range resume.
/// Never trusts proxy or server for expected size or SHA-256.
pub fn download_file(
    direct_url: &str,
    expected: &ArtifactFile,
    dest_dir: &Path,
    use_proxy: bool,
    cfg: &HttpConfig,
    file_done_bytes: Arc<AtomicU64>,
    live_dl_bytes: Arc<AtomicU64>,
    pause: &AtomicBool,
    cancel: &AtomicBool,
    route_abort: &AtomicBool,
) -> Result<HttpOutcome> {
    fs::create_dir_all(dest_dir)?;
    let final_path = dest_dir.join(&expected.name);
    if verify_artifact_file(&final_path, expected).is_ok() {
        file_done_bytes.store(expected.bytes, Ordering::Relaxed);
        return Ok(HttpOutcome::Completed);
    }

    let part_path = dest_dir.join(format!("{}.part", expected.name));
    let mut existing_len = match fs::metadata(&part_path) {
        Ok(m) if m.is_file() && m.len() < expected.bytes => m.len(),
        Ok(m) if m.is_file() && m.len() == expected.bytes => {
            if let Ok((_, h)) = sha256_file(&part_path)
                && h.eq_ignore_ascii_case(&expected.sha256)
            {
                fs::rename(&part_path, &final_path)?;
                file_done_bytes.store(expected.bytes, Ordering::Relaxed);
                return Ok(HttpOutcome::Completed);
            }
            let _ = fs::remove_file(&part_path);
            0
        }
        _ => {
            let _ = fs::remove_file(&part_path);
            0
        }
    };

    let url = route_url(direct_url, use_proxy, cfg);
    let agent = build_agent(use_proxy, cfg);

    let mut req = agent
        .get(&url)
        .header("Accept-Encoding", "identity")
        .header("User-Agent", "clannad-remake-updater/2");
    if existing_len > 0 {
        req = req.header("Range", format!("bytes={existing_len}-"));
    }

    let response = match req.call() {
        Ok(r) => r,
        Err(e) => return Ok(HttpOutcome::Failed(format!("网络请求失败：{e}"))),
    };

    let status = response.status().as_u16();
    let mut out = if existing_len > 0 && status == 206 {
        let expected_range = format!(
            "bytes {existing_len}-{}/{}",
            expected.bytes - 1,
            expected.bytes
        );
        let actual_range = response
            .headers()
            .get("Content-Range")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if actual_range != expected_range {
            // Server returned mismatched range; never mix offsets. Discard partial & fail route cleanly.
            let _ = fs::remove_file(&part_path);
            return Ok(HttpOutcome::Failed(format!(
                "断点续传响应范围不匹配（预期 {expected_range}，实际 {actual_range}）"
            )));
        }
        let mut f = OpenOptions::new().write(true).open(&part_path)?;
        f.seek(SeekFrom::Start(existing_len))?;
        f
    } else if status == 200 {
        // Server ignored Range or starting fresh: truncate and write from offset 0.
        existing_len = 0;
        File::create(&part_path)?
    } else {
        return Ok(HttpOutcome::Failed(format!("下载服务返回异常状态码 HTTP {status}")));
    };

    file_done_bytes.store(existing_len, Ordering::Relaxed);
    let mut reader = response.into_body().into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = existing_len;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = out.sync_all();
            return Ok(HttpOutcome::Cancelled);
        }
        if pause.load(Ordering::Relaxed) {
            let _ = out.sync_all();
            return Ok(HttpOutcome::Paused);
        }
        if route_abort.load(Ordering::Relaxed) {
            let _ = out.sync_all();
            return Ok(HttpOutcome::RouteSwitched);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                let _ = out.sync_all();
                return Ok(HttpOutcome::Failed(format!("读取中断：{e}")));
            }
        };
        written = written.saturating_add(n as u64);
        if written > expected.bytes {
            drop(out);
            let _ = fs::remove_file(&part_path);
            return Ok(HttpOutcome::Failed("下载数据超出清单声明大小".into()));
        }
        out.write_all(&buf[..n])
            .context("写入下载文件失败，请检查磁盘空间")?;
        file_done_bytes.store(written, Ordering::Relaxed);
        live_dl_bytes.fetch_add(n as u64, Ordering::Relaxed);
    }

    out.sync_all().context("落盘失败，请检查磁盘空间")?;
    drop(out);

    if written != expected.bytes {
        return Ok(HttpOutcome::Failed(format!(
            "下载未完整（已收 {} / 预期 {} 字节）",
            written, expected.bytes
        )));
    }

    let (_, actual_hash) = sha256_file(&part_path)?;
    if !actual_hash.eq_ignore_ascii_case(&expected.sha256) {
        let _ = fs::remove_file(&part_path);
        return Ok(HttpOutcome::Failed("文件 SHA-256 校验失败，已丢弃损坏数据".into()));
    }

    ensure!(
        fs::metadata(&part_path)?.len() == expected.bytes,
        "最终文件长度校验失败"
    );
    fs::rename(&part_path, &final_path)?;
    Ok(HttpOutcome::Completed)
}
