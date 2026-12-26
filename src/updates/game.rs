//! Only official, version-matched Windows assets can reach the installer.
mod install;
pub use install::{install, launch};

use super::{REPO, https_config, version};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    time::Duration,
};

const GIB: u64 = 1 << 30;
const MAX_DOWNLOAD: u64 = 12 * GIB;
const BLOCK: usize = 128 * 1024;

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug)]
pub enum Package {
    Installed,
    Download(Vec<Asset>),
}

impl Package {
    pub fn bytes(&self) -> u64 {
        match self {
            Self::Installed => 0,
            Self::Download(parts) => parts.iter().map(|a| a.size).sum(),
        }
    }
}

fn root(tag: &str) -> Result<PathBuf> {
    ensure!(
        tag.strip_prefix('v').and_then(version).is_some(),
        "无效版本号"
    );
    let exe = std::env::current_exe()?;
    // An already updated copy should install its successor beside it.
    if let Some(dir) = exe.parent()
        && let Some(versions) = dir.parent()
        && versions.ends_with("versions")
        && install::installed(dir, concat!("v", env!("CARGO_PKG_VERSION")))
    {
        return Ok(versions.to_owned());
    }
    Ok(exe.with_file_name("versions"))
}

pub(super) fn package(tag: &str) -> Result<Package> {
    if install::installed(&root(tag)?.join(tag), tag) {
        return Ok(Package::Installed);
    }
    let agent = ureq::Agent::new_with_config(
        https_config()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(8)))
            .build(),
    );
    let mut response = agent
        .get(format!(
            "https://api.github.com/repos/{REPO}/releases/tags/{tag}"
        ))
        .header(
            "User-Agent",
            concat!("clannad-remake/", env!("CARGO_PKG_VERSION")),
        )
        .call()?;
    ensure!(response.status() == 200, "无法获取发布信息");
    let data = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_vec()?;
    select(tag, serde_json::from_slice(&data)?)
}

fn select(tag: &str, release: GithubRelease) -> Result<Package> {
    ensure!(
        !release.draft && !release.prerelease && release.tag_name == tag,
        "非正式版本"
    );
    let base = format!("clannad-remake-{tag}-windows-x64");
    let zip = format!("{base}.zip");
    let seven = format!("{base}.7z");
    let mut parts = release.assets;
    if let Some(i) = parts.iter().position(|a| a.name == zip || a.name == seven) {
        parts = vec![parts.swap_remove(i)];
    } else {
        let prefix = format!("{seven}.");
        parts.retain(|a| {
            a.name
                .strip_prefix(&prefix)
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
        });
        parts.sort_by(|a, b| a.name.cmp(&b.name));
        ensure!(
            (1..=32).contains(&parts.len())
                && parts
                    .iter()
                    .enumerate()
                    .all(|(i, a)| a.name == format!("{prefix}{:03}", i + 1)),
            "Windows 分卷不完整"
        );
    }
    for part in &parts {
        let hash = part
            .digest
            .as_deref()
            .and_then(|s| s.strip_prefix("sha256:"));
        ensure!(
            (1..=MAX_DOWNLOAD).contains(&part.size)
                && hash.is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())),
            "发布包缺少有效的 SHA-256"
        );
    }
    let package = Package::Download(parts);
    ensure!(package.bytes() <= MAX_DOWNLOAD, "更新包过大");
    Ok(package)
}

#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub received: AtomicU64,
    pub verifying: AtomicBool,
    pub unpacking: AtomicBool,
}

impl Progress {
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Relaxed), "已暂停下载，可稍后继续。");
        Ok(())
    }
}

fn request(
    agent: &ureq::Agent,
    tag: &str,
    part: &Asset,
    offset: u64,
) -> Result<(ureq::BodyReader<'static>, u64)> {
    let url = format!(
        "https://github.com/{REPO}/releases/download/{tag}/{}",
        part.name
    );
    let mut req = agent.get(url).header("Accept-Encoding", "identity");
    if offset > 0 {
        req = req.header("Range", format!("bytes={offset}-"));
    }
    let response = req.call()?;
    // Some servers ignore Range. A complete response always starts at zero.
    if response.status() == 200 {
        return Ok((response.into_body().into_reader(), 0));
    }
    let expected = format!("bytes {offset}-{}/{}", part.size - 1, part.size);
    ensure!(
        response.status() == 206
            && response
                .headers()
                .get("Content-Range")
                .is_some_and(|v| v == expected.as_str()),
        "分卷范围不匹配"
    );
    Ok((response.into_body().into_reader(), offset))
}

// The concatenated file is already a valid 7z archive. Each volume has its own
// digest and byte range, so an interruption never invalidates earlier volumes.
fn download<R: Read>(
    file: &mut File,
    parts: &[Asset],
    progress: &Progress,
    mut get: impl FnMut(&Asset, u64) -> Result<(R, u64)>,
) -> Result<()> {
    let mut base = 0;
    let mut buf = vec![0; BLOCK];
    for part in parts {
        progress.check()?;
        let mut offset = file.metadata()?.len().saturating_sub(base).min(part.size);
        progress.received.store(base + offset, Relaxed);
        for attempt in 0..4 {
            if offset == part.size {
                break;
            }
            progress.check()?;
            if let Ok((mut reader, start)) = get(part, offset) {
                if start != offset {
                    offset = start;
                    file.set_len(base + offset)?;
                }
                file.seek(SeekFrom::Start(base + offset))?;
                while offset < part.size {
                    progress.check()?;
                    let limit = (part.size - offset).min(BLOCK as u64) as usize;
                    let Ok(n @ 1..) = reader.read(&mut buf[..limit]) else {
                        break;
                    };
                    file.write_all(&buf[..n])
                        .context("无法保存更新，请检查剩余磁盘空间。")?;
                    offset += n as u64;
                    progress.received.store(base + offset, Relaxed);
                }
            }
            if offset < part.size {
                if attempt == 3 {
                    bail!("下载中断，已保留进度。请检查网络后重试。");
                }
                std::thread::sleep(Duration::from_millis(400 * (attempt + 1)));
            }
        }
        progress.verifying.store(true, Relaxed);
        file.seek(SeekFrom::Start(base))?;
        let mut hasher = Sha256::new();
        let mut remaining = part.size;
        while remaining > 0 {
            progress.check()?;
            let n = remaining.min(BLOCK as u64) as usize;
            file.read_exact(&mut buf[..n])?;
            hasher.update(&buf[..n]);
            remaining -= n as u64;
        }
        let digest = format!("sha256:{:x}", hasher.finalize());
        if !part
            .digest
            .as_ref()
            .is_some_and(|h| h.eq_ignore_ascii_case(&digest))
        {
            file.set_len(base)?;
            bail!("分卷校验失败，已丢弃损坏的数据。请重试。");
        }
        progress.verifying.store(false, Relaxed);
        base += part.size;
    }
    file.set_len(base)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_require_a_complete_stable_windows_package() {
        let tag = "v2.11.0";
        let release = |indices: &[u8]| GithubRelease {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: indices
                .iter()
                .map(|i| Asset {
                    name: format!("clannad-remake-{tag}-windows-x64.7z.{i:03}"),
                    size: 3,
                    digest: Some(format!("sha256:{}", "a".repeat(64))),
                })
                .collect(),
        };
        assert_eq!(select(tag, release(&[2, 1])).unwrap().bytes(), 6);
        assert!(select(tag, release(&[1, 3])).is_err());
        assert!(select(tag, release(&[2])).is_err());
        assert!(select("v2.10.0", release(&[1])).is_err());
        let mut invalid = release(&[1]);
        invalid.assets[0].digest = None;
        assert!(select(tag, invalid).is_err());
        let mut preview = release(&[1]);
        preview.prerelease = true;
        assert!(select(tag, preview).is_err());
    }
}
