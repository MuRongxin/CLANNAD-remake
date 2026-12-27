//! Auto-failover & manual route selection with strict cross-route data reuse safety.
use super::{
    Route, RoutePolicy,
    http::{self, HttpConfig, HttpOutcome},
    p2p::{self, P2pConfig, P2pOutcome, P2pProgress},
    persist::{self, PersistedTask},
};
use crate::{
    archive::verify_artifact_file,
    manifest::{ArtifactFile, P2pLayout, P2pSource},
};
use anyhow::{Result, bail};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

fn commit_key(f: &ArtifactFile) -> String {
    format!("{}:{}:{}", f.name, f.bytes, f.sha256.to_ascii_lowercase())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTarget {
    pub artifact: ArtifactFile,
    pub release_tag: String,
}

impl FileTarget {
    pub fn direct_url(&self) -> String {
        self.artifact.github_release_url(&self.release_tag)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutePlan {
    pub http_files: Vec<FileTarget>,
    pub p2p: Option<P2pSource>,
    /// Distinct single-file torrents for an atomic chain of expansion ZIPs.
    pub file_magnets: std::collections::BTreeMap<String, P2pSource>,
    /// When `p2p.layout == P2pLayout::Inner`, holds the single complete inner archive file.
    pub inner: Option<ArtifactFile>,
    /// If true, invokes `on_file_ready` after each file completes (for HD ZIP pipelining)
    /// and removes the downloaded file cache after the callback succeeds.
    pub stream_each_file: bool,
}

impl RoutePlan {
    pub fn has_complete_p2p(&self) -> bool {
        self.p2p.is_some()
            || (!self.http_files.is_empty()
                && self
                    .http_files
                    .iter()
                    .all(|t| self.file_magnets.contains_key(&t.artifact.name)))
    }

    pub fn p2p_files(&self) -> Option<Vec<ArtifactFile>> {
        let p2p = self.p2p.as_ref()?;
        match p2p.layout {
            P2pLayout::Files => Some(self.http_files.iter().map(|t| t.artifact.clone()).collect()),
            P2pLayout::Inner => Some(vec![self.inner.clone()?]),
        }
    }

    pub fn http_artifacts(&self) -> Vec<ArtifactFile> {
        self.http_files.iter().map(|t| t.artifact.clone()).collect()
    }
}

#[derive(Debug, Clone)]
pub struct CompletedDownload {
    pub route: Route,
    pub used_inner_layout: bool,
    pub output_dir: PathBuf,
    pub files: Vec<ArtifactFile>,
}

pub enum ExecutionResult {
    Completed(CompletedDownload),
    Paused,
    Cancelled,
}

pub struct LiveCounters {
    pub active_route: Mutex<Option<Route>>,
    pub current_file: Mutex<Option<String>>,
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
    pub completed_files: AtomicU64,
    pub total_files: AtomicU64,
    pub live_dl_bytes: Arc<AtomicU64>,
    pub live_ul_bytes: Arc<AtomicU64>,
    pub message: Mutex<String>,
}

impl LiveCounters {
    pub fn new(total_bytes: u64, total_files: u64) -> Self {
        Self {
            active_route: Mutex::new(None),
            current_file: Mutex::new(None),
            bytes_done: AtomicU64::new(0),
            bytes_total: AtomicU64::new(total_bytes),
            completed_files: AtomicU64::new(0),
            total_files: AtomicU64::new(total_files),
            live_dl_bytes: Arc::new(AtomicU64::new(0)),
            live_ul_bytes: Arc::new(AtomicU64::new(0)),
            message: Mutex::new(String::new()),
        }
    }
}

pub fn route_sequence(policy: RoutePolicy, has_p2p: bool) -> Vec<Route> {
    match policy {
        RoutePolicy::Auto => {
            let mut v = Vec::new();
            if has_p2p {
                v.push(Route::P2pMagnet);
            }
            v.push(Route::GhProxy);
            v.push(Route::GitHubDirect);
            v
        }
        RoutePolicy::Manual(route) => vec![route],
    }
}

/// Runs the route failover state machine for a single task.
pub fn execute_plan(
    task_dir: &Path,
    plan: &RoutePlan,
    persisted: &mut PersistedTask,
    policy_slot: Arc<Mutex<RoutePolicy>>,
    counters: Arc<LiveCounters>,
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    route_abort: Arc<AtomicBool>,
    http_cfg: &HttpConfig,
    p2p_cfg: &P2pConfig,
    mut on_file_ready: impl FnMut(&ArtifactFile, &Path) -> Result<()>,
) -> Result<ExecutionResult> {
    let mut run = |part: &RoutePlan, offset| {
        execute_set(
            task_dir,
            part,
            persisted,
            policy_slot.clone(),
            counters.clone(),
            pause.clone(),
            cancel.clone(),
            route_abort.clone(),
            http_cfg,
            p2p_cfg,
            offset,
            &mut on_file_ready,
        )
    };
    if plan.file_magnets.is_empty() {
        return run(plan, None);
    }

    // Never share the torrent metadata or piece bitmap of two releases. A
    // fallback applies to this ZIP only. Publish the complete chain once.
    anyhow::ensure!(
        plan.p2p.is_none() && plan.inner.is_none() && !plan.stream_each_file,
        "独立种子不能与整包或流式安装混用"
    );
    let files = plan.http_artifacts();
    let output_dir = persist::artifact_set_dir(task_dir, &files);
    std::fs::create_dir_all(&output_dir)?;
    let mut route = None;
    let mut bytes = 0;
    for (i, target) in plan.http_files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(ExecutionResult::Cancelled);
        }
        if pause.load(Ordering::Relaxed) {
            return Ok(ExecutionResult::Paused);
        }
        let file = &target.artifact;
        let dest = output_dir.join(&file.name);
        *counters.current_file.lock().unwrap() = Some(file.name.clone());
        if verify_artifact_file(&dest, file).is_err() {
            let part = RoutePlan {
                http_files: vec![target.clone()],
                p2p: plan.file_magnets.get(&file.name).cloned(),
                file_magnets: Default::default(),
                inner: None,
                stream_each_file: false,
            };
            let done = match run(&part, Some((bytes, i as u64)))? {
                ExecutionResult::Completed(done) => done,
                interrupted => return Ok(interrupted),
            };
            route = Some(done.route);
            let source = done.output_dir.join(&file.name);
            if source != dest {
                if dest.exists() {
                    std::fs::remove_file(&dest)?;
                }
                std::fs::rename(source, dest)?;
            }
        }
        bytes += file.bytes;
        counters.bytes_done.store(bytes, Ordering::Relaxed);
        counters
            .completed_files
            .store(i as u64 + 1, Ordering::Relaxed);
    }
    Ok(ExecutionResult::Completed(CompletedDownload {
        route: route
            .or(persisted.last_route)
            .unwrap_or(Route::GitHubDirect),
        used_inner_layout: false,
        output_dir,
        files,
    }))
}

fn execute_set(
    task_dir: &Path,
    plan: &RoutePlan,
    persisted: &mut PersistedTask,
    policy_slot: Arc<Mutex<RoutePolicy>>,
    counters: Arc<LiveCounters>,
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    route_abort: Arc<AtomicBool>,
    http_cfg: &HttpConfig,
    p2p_cfg: &P2pConfig,
    offset: Option<(u64, u64)>,
    on_file_ready: &mut impl FnMut(&ArtifactFile, &Path) -> Result<()>,
) -> Result<ExecutionResult> {
    let (bytes_before, files_before) = offset.unwrap_or_default();
    let mut last_errors: Vec<String> = Vec::new();

    'outer: loop {
        route_abort.store(false, Ordering::Relaxed);
        let policy = *policy_slot.lock().unwrap();
        persisted.route_policy = policy;
        let _ = persisted.save(task_dir);

        let routes = route_sequence(policy, plan.p2p.is_some());
        if routes.is_empty() {
            bail!("没有可用的下载线路");
        }

        for route in routes {
            if cancel.load(Ordering::Relaxed) {
                return Ok(ExecutionResult::Cancelled);
            }
            if pause.load(Ordering::Relaxed) {
                persisted.paused = true;
                let _ = persisted.save(task_dir);
                return Ok(ExecutionResult::Paused);
            }

            *counters.active_route.lock().unwrap() = Some(route);
            persisted.last_route = Some(route);
            let _ = persisted.save(task_dir);

            match route {
                Route::P2pMagnet => {
                    let Some(p2p) = &plan.p2p else {
                        last_errors.push("该资源未提供 P2P 磁力种子".into());
                        continue;
                    };
                    let Some(p2p_files) = plan.p2p_files() else {
                        last_errors.push("P2P 文件布局信息不完整".into());
                        continue;
                    };
                    // Artifact-set directory guarantees full-archive P2P data NEVER collides with HTTP volumes!
                    let set_dir = persist::artifact_set_dir(task_dir, &p2p_files);
                    let total_p2p: u64 = p2p_files.iter().map(|f| f.bytes).sum();
                    if offset.is_none() {
                        counters.bytes_total.store(total_p2p, Ordering::Relaxed);
                        counters
                            .total_files
                            .store(p2p_files.len() as u64, Ordering::Relaxed);
                    }
                    *counters.message.lock().unwrap() = "正在连接 P2P 磁力节点…".into();

                    let p2p_prog = Arc::new(P2pProgress::default());
                    let stop_mirror = Arc::new(AtomicBool::new(false));
                    let mirror_stop = stop_mirror.clone();
                    let mirror_prog = p2p_prog.clone();
                    let mirror_counters = counters.clone();
                    let mirror_thread = std::thread::Builder::new()
                        .name("p2p-metrics".into())
                        .spawn(move || {
                            let mut prev_dl = 0u64;
                            let mut prev_ul = 0u64;
                            while !mirror_stop.load(Ordering::Relaxed) {
                                mirror_counters.bytes_done.store(
                                    bytes_before + mirror_prog.bytes_done.load(Ordering::Relaxed),
                                    Ordering::Relaxed,
                                );
                                let dl = mirror_prog.downloaded_bytes_live.load(Ordering::Relaxed);
                                let ul = mirror_prog.uploaded_bytes_live.load(Ordering::Relaxed);
                                if dl > prev_dl {
                                    if prev_dl == 0 {
                                        *mirror_counters.message.lock().unwrap() =
                                            "正在通过 P2P 下载…".into();
                                    }
                                    mirror_counters
                                        .live_dl_bytes
                                        .fetch_add(dl - prev_dl, Ordering::Relaxed);
                                    prev_dl = dl;
                                }
                                if ul > prev_ul {
                                    mirror_counters
                                        .live_ul_bytes
                                        .fetch_add(ul - prev_ul, Ordering::Relaxed);
                                    prev_ul = ul;
                                }
                                if mirror_prog.bytes_done.load(Ordering::Relaxed) == total_p2p {
                                    *mirror_counters.message.lock().unwrap() =
                                        "正在校验下载文件…".into();
                                }
                                std::thread::sleep(std::time::Duration::from_millis(120));
                            }
                        })?;

                    let outcome = p2p::run_p2p_download(
                        p2p,
                        &p2p_files,
                        &set_dir,
                        p2p_prog.clone(),
                        pause.clone(),
                        cancel.clone(),
                        route_abort.clone(),
                        P2pConfig {
                            no_peer_timeout: p2p_cfg.no_peer_timeout,
                            stall_timeout: p2p_cfg.stall_timeout,
                            allow_upload: p2p_cfg.allow_upload,
                        },
                    );
                    stop_mirror.store(true, Ordering::Relaxed);
                    let _ = mirror_thread.join();

                    match outcome {
                        Ok(P2pOutcome::Completed) => {
                            if plan.stream_each_file && p2p.layout == P2pLayout::Files {
                                for f in &p2p_files {
                                    if cancel.load(Ordering::Relaxed) {
                                        return Ok(ExecutionResult::Cancelled);
                                    }
                                    if pause.load(Ordering::Relaxed) {
                                        persisted.paused = true;
                                        persisted.save(task_dir)?;
                                        return Ok(ExecutionResult::Paused);
                                    }
                                    if persisted.committed_files.contains(&commit_key(f)) {
                                        let _ = std::fs::remove_file(set_dir.join(&f.name));
                                        continue;
                                    }
                                    let path = set_dir.join(&f.name);
                                    on_file_ready(f, &path)?;
                                    persisted.committed_files.insert(commit_key(f));
                                    let _ = std::fs::remove_file(&path);
                                    let _ = persisted.save(task_dir);
                                }
                            }
                            counters
                                .bytes_done
                                .store(bytes_before + total_p2p, Ordering::Relaxed);
                            counters
                                .completed_files
                                .store(files_before + p2p_files.len() as u64, Ordering::Relaxed);
                            persisted.completed = false; // Installation has not committed yet.
                            persisted.paused = false;
                            persisted.last_error = None;
                            let _ = persisted.save(task_dir);
                            return Ok(ExecutionResult::Completed(CompletedDownload {
                                route: Route::P2pMagnet,
                                used_inner_layout: p2p.layout == P2pLayout::Inner,
                                output_dir: set_dir,
                                files: p2p_files,
                            }));
                        }
                        Ok(P2pOutcome::Paused) => {
                            persisted.paused = true;
                            let _ = persisted.save(task_dir);
                            return Ok(ExecutionResult::Paused);
                        }
                        Ok(P2pOutcome::Cancelled) => {
                            return Ok(ExecutionResult::Cancelled);
                        }
                        Ok(P2pOutcome::NoPeersOrStalled(reason)) => {
                            if route_abort.load(Ordering::Relaxed) {
                                continue 'outer;
                            }
                            *counters.message.lock().unwrap() =
                                format!("{reason}，正在自动切换线路…");
                            last_errors.push(reason);
                            continue;
                        }
                        Err(err) => {
                            let msg = format!("P2P 失败：{err}");
                            *counters.message.lock().unwrap() = format!("{msg}，正在切换线路…");
                            last_errors.push(msg);
                            continue;
                        }
                    }
                }
                Route::GhProxy | Route::GitHubDirect => {
                    let use_proxy = matches!(route, Route::GhProxy);
                    let artifacts = plan.http_artifacts();
                    let set_dir = persist::artifact_set_dir(task_dir, &artifacts);
                    let total_http: u64 = artifacts.iter().map(|f| f.bytes).sum();
                    if offset.is_none() {
                        counters.bytes_total.store(total_http, Ordering::Relaxed);
                        counters
                            .total_files
                            .store(artifacts.len() as u64, Ordering::Relaxed);
                    }
                    *counters.message.lock().unwrap() = if use_proxy {
                        "正在通过 GH-Proxy 下载…".into()
                    } else {
                        "正在通过 GitHub Release 直连下载…".into()
                    };

                    let mut completed_bytes_base = bytes_before;
                    let mut completed_count = files_before;
                    let mut route_failed: Option<String> = None;

                    // Pre-account for files already committed (HD pipeline) or verified in this exact set_dir.
                    let mut done_flags = vec![false; plan.http_files.len()];
                    for (i, target) in plan.http_files.iter().enumerate() {
                        if persisted
                            .committed_files
                            .contains(&commit_key(&target.artifact))
                            || verify_artifact_file(
                                &set_dir.join(&target.artifact.name),
                                &target.artifact,
                            )
                            .is_ok()
                        {
                            done_flags[i] = true;
                            completed_bytes_base += target.artifact.bytes;
                            completed_count += 1;
                        }
                    }
                    counters
                        .bytes_done
                        .store(completed_bytes_base, Ordering::Relaxed);
                    counters
                        .completed_files
                        .store(completed_count, Ordering::Relaxed);

                    for (i, target) in plan.http_files.iter().enumerate() {
                        if cancel.load(Ordering::Relaxed) {
                            return Ok(ExecutionResult::Cancelled);
                        }
                        if pause.load(Ordering::Relaxed) {
                            persisted.paused = true;
                            persisted.save(task_dir)?;
                            return Ok(ExecutionResult::Paused);
                        }
                        if done_flags[i] {
                            // If verified on disk but not yet streamed to HD importer, process it now!
                            if plan.stream_each_file
                                && !persisted
                                    .committed_files
                                    .contains(&commit_key(&target.artifact))
                            {
                                let path = set_dir.join(&target.artifact.name);
                                on_file_ready(&target.artifact, &path)?;
                                persisted
                                    .committed_files
                                    .insert(commit_key(&target.artifact));
                                let _ = std::fs::remove_file(&path);
                                let _ = persisted.save(task_dir);
                            }
                            continue;
                        }

                        *counters.current_file.lock().unwrap() = Some(target.artifact.name.clone());
                        let file_done = Arc::new(AtomicU64::new(0));
                        let stop_sync = Arc::new(AtomicBool::new(false));
                        let s_stop = stop_sync.clone();
                        let s_file = file_done.clone();
                        let s_counters = counters.clone();
                        let base_now = completed_bytes_base;
                        let sync_thread = std::thread::Builder::new()
                            .name("http-progress".into())
                            .spawn(move || {
                                while !s_stop.load(Ordering::Relaxed) {
                                    let cur = s_file.load(Ordering::Relaxed);
                                    s_counters
                                        .bytes_done
                                        .store(base_now + cur, Ordering::Relaxed);
                                    std::thread::sleep(std::time::Duration::from_millis(80));
                                }
                            })?;

                        let res = http::download_file(
                            &target.direct_url(),
                            &target.artifact,
                            &set_dir,
                            use_proxy,
                            http_cfg,
                            file_done,
                            counters.live_dl_bytes.clone(),
                            &pause,
                            &cancel,
                            &route_abort,
                        );
                        stop_sync.store(true, Ordering::Relaxed);
                        let _ = sync_thread.join();

                        match res {
                            Ok(HttpOutcome::Completed) => {
                                if plan.stream_each_file {
                                    let path = set_dir.join(&target.artifact.name);
                                    on_file_ready(&target.artifact, &path)?;
                                    persisted
                                        .committed_files
                                        .insert(commit_key(&target.artifact));
                                    // Immediately clean up imported HD ZIP to minimize peak disk usage.
                                    let _ = std::fs::remove_file(&path);
                                    let _ = persisted.save(task_dir);
                                }
                                completed_bytes_base += target.artifact.bytes;
                                completed_count += 1;
                                counters
                                    .bytes_done
                                    .store(completed_bytes_base, Ordering::Relaxed);
                                counters
                                    .completed_files
                                    .store(completed_count, Ordering::Relaxed);
                            }
                            Ok(HttpOutcome::Paused) => {
                                persisted.paused = true;
                                let _ = persisted.save(task_dir);
                                return Ok(ExecutionResult::Paused);
                            }
                            Ok(HttpOutcome::Cancelled) => {
                                return Ok(ExecutionResult::Cancelled);
                            }
                            Ok(HttpOutcome::RouteSwitched) => {
                                continue 'outer;
                            }
                            Ok(HttpOutcome::Failed(reason)) => {
                                route_failed = Some(reason);
                                break;
                            }
                            Err(disk_err) => {
                                // Disk full / I/O error: do NOT retry another route!
                                persisted.last_error = Some(disk_err.to_string());
                                let _ = persisted.save(task_dir);
                                return Err(disk_err);
                            }
                        }
                    }

                    if let Some(reason) = route_failed {
                        let label = route.label();
                        *counters.message.lock().unwrap() =
                            format!("{label} 不可用（{reason}），正在切换线路…");
                        last_errors.push(format!("{label}: {reason}"));
                        continue;
                    }

                    persisted.completed = false; // Installation has not committed yet.
                    persisted.paused = false;
                    persisted.last_error = None;
                    let _ = persisted.save(task_dir);
                    return Ok(ExecutionResult::Completed(CompletedDownload {
                        route,
                        used_inner_layout: false,
                        output_dir: set_dir,
                        files: artifacts,
                    }));
                }
            }
        }

        let summary = if last_errors.is_empty() {
            "所有下载线路均失败".to_owned()
        } else {
            last_errors.join("；")
        };
        persisted.last_error = Some(summary.clone());
        let _ = persisted.save(task_dir);
        bail!("{summary}");
    }
}
