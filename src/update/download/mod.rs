//! Unified shared download manager for Game, Content, HD Art, and Expansions.
//! Multiple UI entry points (e.g., Check Updates & Display HD Settings) attach
//! to the exact same `TaskId` and observe live route, speed, ETA, and progress.
pub mod http;
pub mod p2p;
pub mod persist;
pub mod router;

use crate::check_disk_space;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub use http::HttpConfig;
pub use p2p::P2pConfig;
pub use router::{CompletedDownload, FileTarget, RoutePlan};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    P2pMagnet,
    GhProxy,
    GitHubDirect,
}

impl Route {
    pub fn label(self) -> &'static str {
        match self {
            Self::P2pMagnet => "P2P 磁力",
            Self::GhProxy => "GH-Proxy 加速",
            Self::GitHubDirect => "GitHub 直连",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutePolicy {
    #[default]
    Auto,
    Manual(Route),
}

impl RoutePolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动选线（P2P → GH-Proxy → GitHub）",
            Self::Manual(r) => r.label(),
        }
    }

    pub fn cycle(self, has_p2p: bool) -> Self {
        match self {
            Self::Auto => {
                if has_p2p {
                    Self::Manual(Route::P2pMagnet)
                } else {
                    Self::Manual(Route::GhProxy)
                }
            }
            Self::Manual(Route::P2pMagnet) => Self::Manual(Route::GhProxy),
            Self::Manual(Route::GhProxy) => Self::Manual(Route::GitHubDirect),
            Self::Manual(Route::GitHubDirect) => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskStatus {
    Running,
    Installing,
    Paused,
    Completed,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct TaskSnapshot {
    pub task_id: String,
    pub label: String,
    pub status: TaskStatus,
    pub route: Option<Route>,
    pub route_policy: RoutePolicy,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub eta_seconds: Option<u64>,
    pub current_file: Option<String>,
    pub completed_files: u64,
    pub total_files: u64,
    pub message: String,
    pub completion: Option<CompletedDownload>,
}

impl TaskSnapshot {
    pub fn percent(&self) -> u8 {
        if self.bytes_total == 0 {
            return if matches!(self.status, TaskStatus::Completed) {
                100
            } else {
                0
            };
        }
        ((self.bytes_done.min(self.bytes_total) * 100) / self.bytes_total) as u8
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status, TaskStatus::Running | TaskStatus::Installing)
    }
}

pub struct TaskSpec {
    pub task_id: String,
    pub label: String,
    pub plan: RoutePlan,
    pub disk_required_bytes: u64,
    pub route_policy: RoutePolicy,
}

struct ManagedTask {
    label: String,
    plan: RoutePlan,
    disk_required_bytes: u64,
    policy: Arc<Mutex<RoutePolicy>>,
    counters: Arc<router::LiveCounters>,
    status: Arc<Mutex<TaskStatus>>,
    completion: Arc<Mutex<Option<CompletedDownload>>>,
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    route_abort: Arc<AtomicBool>,
    download_bps: Arc<Mutex<u64>>,
    upload_bps: Arc<Mutex<u64>>,
    speed_stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    speed_worker: Option<thread::JoinHandle<()>>,
}

impl ManagedTask {
    fn snapshot(&self, task_id: &str) -> TaskSnapshot {
        let status = self.status.lock().unwrap().clone();
        let bytes_done = self.counters.bytes_done.load(Ordering::Relaxed);
        let bytes_total = self.counters.bytes_total.load(Ordering::Relaxed);
        let dl_bps = if matches!(status, TaskStatus::Running) {
            *self.download_bps.lock().unwrap()
        } else {
            0
        };
        let ul_bps = if matches!(status, TaskStatus::Running) {
            *self.upload_bps.lock().unwrap()
        } else {
            0
        };
        let eta_seconds =
            if matches!(status, TaskStatus::Running) && dl_bps > 0 && bytes_total > bytes_done {
                Some((bytes_total - bytes_done) / dl_bps)
            } else {
                None
            };
        TaskSnapshot {
            task_id: task_id.to_owned(),
            label: self.label.clone(),
            status,
            route: *self.counters.active_route.lock().unwrap(),
            route_policy: *self.policy.lock().unwrap(),
            bytes_done,
            bytes_total,
            download_bps: dl_bps,
            upload_bps: ul_bps,
            eta_seconds,
            current_file: self.counters.current_file.lock().unwrap().clone(),
            completed_files: self.counters.completed_files.load(Ordering::Relaxed),
            total_files: self.counters.total_files.load(Ordering::Relaxed),
            message: self.counters.message.lock().unwrap().clone(),
            completion: self.completion.lock().unwrap().clone(),
        }
    }

    fn stop_and_join(&mut self, as_cancel: bool) {
        if as_cancel {
            self.cancel.store(true, Ordering::Relaxed);
        } else {
            self.pause.store(true, Ordering::Relaxed);
        }
        self.speed_stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        if let Some(h) = self.speed_worker.take() {
            let _ = h.join();
        }
    }
}

pub struct DownloadManager {
    root: PathBuf,
    http_cfg: HttpConfig,
    p2p_cfg: P2pConfig,
    tasks: Mutex<HashMap<String, ManagedTask>>,
}

impl DownloadManager {
    pub fn new(downloads_root: PathBuf) -> Self {
        Self::with_config(downloads_root, HttpConfig::default(), P2pConfig::default())
    }

    pub fn with_config(downloads_root: PathBuf, http_cfg: HttpConfig, p2p_cfg: P2pConfig) -> Self {
        Self {
            root: downloads_root,
            http_cfg,
            p2p_cfg,
            tasks: Mutex::new(HashMap::new()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Starts a new download task, or attaches to an existing active task with the same `task_id`.
    pub fn start_or_attach<F>(&self, spec: TaskSpec, on_file_ready: F) -> Result<TaskSnapshot>
    where
        F: FnMut(&crate::manifest::ArtifactFile, &Path) -> Result<()> + Send + 'static,
    {
        self.start_with_install(spec, on_file_ready, |_| Ok(()))
    }

    /// Keep transfer and installation under the same task ownership. Attaching
    /// another view must never start a second installer for the same payload.
    pub fn start_with_install<F, G>(
        &self,
        spec: TaskSpec,
        on_file_ready: F,
        finish: G,
    ) -> Result<TaskSnapshot>
    where
        F: FnMut(&crate::manifest::ArtifactFile, &Path) -> Result<()> + Send + 'static,
        G: FnOnce(&CompletedDownload) -> Result<()> + Send + 'static,
    {
        let mut guard = self.tasks.lock().unwrap();
        if let Some(existing) = guard.get(&spec.task_id) {
            let snap = existing.snapshot(&spec.task_id);
            if snap.is_active() {
                anyhow::ensure!(existing.plan == spec.plan, "另一版本的下载或安装仍在进行");
                return Ok(snap);
            }
        }
        let mut names = std::collections::HashSet::new();
        for file in &spec.plan.http_files {
            crate::validate_filename(&file.artifact.name)?;
            anyhow::ensure!(
                names.insert(&file.artifact.name),
                "同一下载任务包含重名文件：{}",
                file.artifact.name
            );
        }

        if let Some(inner) = &spec.plan.inner {
            crate::validate_filename(&inner.name)?;
        }
        let dir = persist::task_dir(&self.root, &spec.task_id);
        std::fs::create_dir_all(&dir)?;
        if spec.disk_required_bytes > 0 {
            check_disk_space(&dir, spec.disk_required_bytes)?;
        }

        let mut persisted = persist::PersistedTask::load(&dir)?.unwrap_or_else(|| {
            persist::PersistedTask::new(spec.task_id.clone(), spec.label.clone(), spec.route_policy)
        });
        if persisted.completed {
            // A new request can be a repair after the user removed installed files.
            persisted.committed_files.clear();
        }
        persisted.label = spec.label.clone();
        persisted.route_policy = spec.route_policy;
        persisted.paused = false;
        persisted.completed = false;
        persisted.last_error = None;
        persisted.save(&dir)?;

        let total_bytes: u64 = spec.plan.http_files.iter().map(|f| f.artifact.bytes).sum();
        let total_files = spec.plan.http_files.len() as u64;
        let counters = Arc::new(router::LiveCounters::new(total_bytes, total_files));
        let policy = Arc::new(Mutex::new(spec.route_policy));
        let status = Arc::new(Mutex::new(TaskStatus::Running));
        let completion = Arc::new(Mutex::new(None));
        let pause = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let route_abort = Arc::new(AtomicBool::new(false));
        let download_bps = Arc::new(Mutex::new(0u64));
        let upload_bps = Arc::new(Mutex::new(0u64));
        let speed_stop = Arc::new(AtomicBool::new(false));

        // Background rolling speed sampler (1-second sliding window).
        let sp_stop = speed_stop.clone();
        let sp_counters = counters.clone();
        let sp_dl = download_bps.clone();
        let sp_ul = upload_bps.clone();
        let speed_worker = thread::Builder::new()
            .name("dl-speed".into())
            .spawn(move || {
                let mut prev_dl = 0u64;
                let mut prev_ul = 0u64;
                let mut prev_at = Instant::now();
                while !sp_stop.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(400));
                    let elapsed = prev_at.elapsed().as_secs_f64().max(0.1);
                    let dl = sp_counters.live_dl_bytes.load(Ordering::Relaxed);
                    let ul = sp_counters.live_ul_bytes.load(Ordering::Relaxed);
                    *sp_dl.lock().unwrap() = ((dl.saturating_sub(prev_dl)) as f64 / elapsed) as u64;
                    *sp_ul.lock().unwrap() = ((ul.saturating_sub(prev_ul)) as f64 / elapsed) as u64;
                    prev_dl = dl;
                    prev_ul = ul;
                    prev_at = Instant::now();
                }
            })?;

        let w_plan = spec.plan.clone();
        let w_policy = policy.clone();
        let w_counters = counters.clone();
        let w_status = status.clone();
        let w_completion = completion.clone();
        let w_pause = pause.clone();
        let w_cancel = cancel.clone();
        let w_abort = route_abort.clone();
        let w_speed_stop = speed_stop.clone();
        let http_cfg = self.http_cfg.clone();
        let p2p_cfg = P2pConfig {
            no_peer_timeout: self.p2p_cfg.no_peer_timeout,
            stall_timeout: self.p2p_cfg.stall_timeout,
            allow_upload: self.p2p_cfg.allow_upload,
        };
        let worker = thread::Builder::new()
            .name(format!(
                "dl-{}",
                persist::sanitize_task_dir_name(&spec.task_id)
            ))
            .spawn(move || {
                let res = router::execute_plan(
                    &dir,
                    &w_plan,
                    &mut persisted,
                    w_policy,
                    w_counters.clone(),
                    w_pause,
                    w_cancel.clone(),
                    w_abort,
                    &http_cfg,
                    &p2p_cfg,
                    on_file_ready,
                );
                w_speed_stop.store(true, Ordering::Relaxed);
                let res = res.and_then(|result| {
                    if let router::ExecutionResult::Completed(done) = &result {
                        let mut status = w_status.lock().unwrap();
                        if w_cancel.load(Ordering::Relaxed) {
                            return Ok(router::ExecutionResult::Cancelled);
                        }
                        *status = TaskStatus::Installing;
                        drop(status);
                        *w_counters.message.lock().unwrap() = "正在校验并安装…".into();
                        finish(done)?;
                        persisted.completed = true;
                        persisted.last_error = None;
                        let _ = persisted.save(&dir);
                    }
                    Ok(result)
                });
                match res {
                    Ok(router::ExecutionResult::Completed(done)) => {
                        *w_completion.lock().unwrap() = Some(done);
                        *w_status.lock().unwrap() = TaskStatus::Completed;
                    }
                    Ok(router::ExecutionResult::Paused) => {
                        *w_status.lock().unwrap() = TaskStatus::Paused;
                    }
                    Ok(router::ExecutionResult::Cancelled) => {
                        *w_status.lock().unwrap() = TaskStatus::Cancelled;
                    }
                    Err(err) => {
                        let message = format!("{err:#}");
                        persisted.last_error = Some(message.clone());
                        let _ = persisted.save(&dir);
                        w_counters.message.lock().unwrap().clear();
                        *w_status.lock().unwrap() = TaskStatus::Failed(message);
                    }
                }
            })?;

        let managed = ManagedTask {
            label: spec.label,
            plan: spec.plan,
            disk_required_bytes: spec.disk_required_bytes,
            policy,
            counters,
            status,
            completion,
            pause,
            cancel,
            route_abort,
            download_bps,
            upload_bps,
            speed_stop,
            worker: Some(worker),
            speed_worker: Some(speed_worker),
        };
        let snap = managed.snapshot(&spec.task_id);
        if let Some(mut old) = guard.insert(spec.task_id, managed) {
            old.stop_and_join(true);
        }
        Ok(snap)
    }

    pub fn snapshot(&self, task_id: &str) -> Option<TaskSnapshot> {
        let guard = self.tasks.lock().unwrap();
        if let Some(task) = guard.get(task_id) {
            return Some(task.snapshot(task_id));
        }
        drop(guard);
        // Check persisted paused/interrupted task from a previous session!
        let dir = persist::task_dir(&self.root, task_id);
        let saved = persist::PersistedTask::load(&dir).ok().flatten()?;
        if saved.completed {
            return None;
        }
        Some(TaskSnapshot {
            task_id: task_id.to_owned(),
            label: saved.label,
            status: if let Some(err) = saved.last_error {
                TaskStatus::Failed(err)
            } else {
                TaskStatus::Paused
            },
            route: saved.last_route,
            route_policy: saved.route_policy,
            bytes_done: 0,
            bytes_total: 0,
            download_bps: 0,
            upload_bps: 0,
            eta_seconds: None,
            current_file: None,
            completed_files: saved.committed_files.len() as u64,
            total_files: 0,
            message: "上次下载未完成，可继续续传".into(),
            completion: None,
        })
    }

    pub fn all_snapshots(&self) -> Vec<TaskSnapshot> {
        let guard = self.tasks.lock().unwrap();
        guard.iter().map(|(id, t)| t.snapshot(id)).collect()
    }

    pub fn pause(&self, task_id: &str) {
        if let Some(task) = self.tasks.lock().unwrap().get(task_id) {
            task.pause.store(true, Ordering::Relaxed);
        }
    }

    pub fn cancel(&self, task_id: &str, clean_cache: bool) {
        let mut guard = self.tasks.lock().unwrap();
        if let Some(task) = guard.get(task_id) {
            let status = task.status.lock().unwrap();
            if *status == TaskStatus::Installing {
                return;
            }
            task.cancel.store(true, Ordering::Relaxed);
        }
        let removed = guard.remove(task_id);
        if let Some(mut task) = removed {
            task.stop_and_join(true);
        }
        if clean_cache {
            let _ = std::fs::remove_dir_all(persist::task_dir(&self.root, task_id));
        }
    }

    pub fn set_route_policy(&self, task_id: &str, new_policy: RoutePolicy) {
        if let Some(task) = self.tasks.lock().unwrap().get(task_id) {
            *task.policy.lock().unwrap() = new_policy;
            // Immediately interrupt current route (stops P2P seeding immediately if leaving P2P!)
            task.route_abort.store(true, Ordering::Relaxed);
        }
    }

    /// Resumes or retries an in-memory paused/failed task with the same plan.
    pub fn resume_or_retry<F>(&self, task_id: &str, on_file_ready: F) -> Result<TaskSnapshot>
    where
        F: FnMut(&crate::manifest::ArtifactFile, &Path) -> Result<()> + Send + 'static,
    {
        let spec = {
            let guard = self.tasks.lock().unwrap();
            let existing = guard.get(task_id).context("找不到可恢复的下载任务")?;
            TaskSpec {
                task_id: task_id.to_owned(),
                label: existing.label.clone(),
                plan: existing.plan.clone(),
                disk_required_bytes: existing.disk_required_bytes,
                route_policy: *existing.policy.lock().unwrap(),
            }
        };
        self.start_or_attach(spec, on_file_ready)
    }

    /// Stops every active transfer immediately (and terminates all P2P sockets/seeding) on game exit.
    pub fn shutdown_all(&self) {
        let mut guard = self.tasks.lock().unwrap();
        for task in guard.values_mut() {
            task.stop_and_join(false);
        }
    }
}

impl Drop for DownloadManager {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        manifest::{ArtifactFile, P2pLayout, P2pSource},
        sha256_bytes,
    };
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    /// Tiny mock HTTP server supporting Range requests and optional failure injection.
    fn spawn_http_server(
        body: Vec<u8>,
        fail_after_bytes: Option<usize>,
        force_status: Option<u16>,
    ) -> (String, Arc<AtomicBool>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_c = stop.clone();
        let handle = thread::spawn(move || {
            let mut failed_once = false;
            while !stop_c.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Windows accepts in the listener's non-blocking mode.
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut req = [0u8; 4096];
                        let n = stream.read(&mut req).unwrap_or(0);
                        let req_str = String::from_utf8_lossy(&req[..n]);
                        if let Some(code) = force_status {
                            let resp = format!(
                                "HTTP/1.1 {code} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            continue;
                        }
                        let mut start = 0usize;
                        for line in req_str.lines() {
                            if let Some(r) = line.strip_prefix("Range: bytes=")
                                && let Some(s) = r.split('-').next()
                                && let Ok(v) = s.parse::<usize>()
                            {
                                start = v;
                            }
                        }
                        let slice = &body[start.min(body.len())..];
                        let header = if start > 0 {
                            format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len() - 1,
                                body.len(),
                                slice.len()
                            )
                        } else {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                slice.len()
                            )
                        };
                        let _ = stream.write_all(header.as_bytes());
                        if let Some(cut) = fail_after_bytes
                            && !failed_once
                        {
                            failed_once = true;
                            let _ = stream.write_all(&slice[..cut.min(slice.len())]);
                            let _ = stream.flush();
                            continue;
                        }
                        let _ = stream.write_all(slice);
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(15));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("http://{addr}"), stop, handle)
    }

    fn wait_until_done(mgr: &DownloadManager, id: &str) -> TaskSnapshot {
        let start = Instant::now();
        loop {
            let snap = mgr.snapshot(id).unwrap();
            if !snap.is_active() {
                return snap;
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "download timed out"
            );
            thread::sleep(Duration::from_millis(30));
        }
    }

    #[test]
    fn same_name_replacement_reimports_and_installer_errors_are_durable() {
        let root = std::env::temp_dir().join(format!("clannad-hd-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let id = "hd:main:4x";
        for data in [b"first", b"other", b"other", b"error"] {
            let mgr = DownloadManager::new(root.clone());
            let f = ArtifactFile {
                name: "01.zip".into(),
                bytes: 5,
                sha256: sha256_bytes(data),
                url_override: None,
            };
            let dir =
                persist::artifact_set_dir(&persist::task_dir(&root, id), std::slice::from_ref(&f));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(&f.name), data).unwrap();
            let out = root.join("installed");
            let dest = out.clone();
            let spec = TaskSpec {
                task_id: id.into(),
                label: id.into(),
                disk_required_bytes: 0,
                route_policy: RoutePolicy::Manual(Route::GitHubDirect),
                plan: RoutePlan {
                    http_files: vec![FileTarget {
                        artifact: f,
                        release_tag: "test".into(),
                    }],
                    p2p: None,
                    inner: None,
                    file_magnets: Default::default(),
                    stream_each_file: true,
                },
            };
            mgr.start_with_install(
                spec,
                move |_, path| {
                    std::fs::copy(path, &dest)?;
                    Ok(())
                },
                move |_| {
                    anyhow::ensure!(data != b"error", "install failed");
                    Ok(())
                },
            )
            .unwrap();
            let result = wait_until_done(&mgr, id);
            assert_eq!(std::fs::read(&out).unwrap(), data);
            std::fs::remove_file(out).unwrap();
            if data == b"error" {
                let fresh = DownloadManager::new(root.clone());
                assert!(matches!(
                    fresh.snapshot(id).unwrap().status,
                    TaskStatus::Failed(_)
                ));
                assert!(matches!(result.status, TaskStatus::Failed(_)));
            } else {
                assert_eq!(result.status, TaskStatus::Completed);
            }
            mgr.shutdown_all();
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn expansion_chain_uses_independent_torrents_and_falls_back_only_for_one_zip() {
        use super::p2p::{magnet, tests::spawn_test_seeder};
        for mixed in [true, false] {
            let root = std::env::temp_dir()
                .join(format!("expansion-routes-{}-{mixed}", std::process::id()));
            let payloads = [vec![1; 64_000], vec![2; 20_000], vec![3; 33_000]];
            // The proxy only has r2. Both the full ZIP and r3 must come from their own torrents.
            let (proxy, stop, web) = spawn_http_server(payloads[1].clone(), None, None);
            let mut seeds = vec![];
            let mut plan = RoutePlan {
                http_files: vec![],
                p2p: None,
                inner: None,
                file_magnets: Default::default(),
                stream_each_file: false,
            };
            for (i, data) in payloads.iter().enumerate() {
                let name = format!("r{}.zip", i + 1);
                let artifact = ArtifactFile {
                    name: name.clone(),
                    bytes: data.len() as u64,
                    sha256: sha256_bytes(data),
                    url_override: Some(format!("http://127.0.0.1:1/{name}")),
                };
                plan.http_files.push(FileTarget {
                    artifact,
                    release_tag: format!("r{}", i + 1),
                });
                if mixed && i == 1 {
                    continue;
                }
                let (addr, hash, quit, handle) = spawn_test_seeder(&name, data.clone(), 16384);
                seeds.push((quit, handle));
                let hex = magnet::hex_encode(&hash);
                plan.file_magnets.insert(
                    name,
                    P2pSource {
                        magnet: format!("magnet:?xt=urn:btih:{hex}&x.pe=localhost:{}", addr.port()),
                        infohash_v1: hex,
                        infohash_v2: None,
                        layout: P2pLayout::Files,
                        trackers: vec![],
                        peer_hints_url: None,
                    },
                );
            }
            assert_eq!(plan.has_complete_p2p(), !mixed);
            let mgr = DownloadManager::with_config(
                root.clone(),
                HttpConfig {
                    gh_proxy_prefix: format!("{proxy}/"),
                    allow_http_loopback: true,
                    ..Default::default()
                },
                P2pConfig::default(),
            );
            let id = "expansion-tomoyo-after";
            let spec = TaskSpec {
                task_id: id.into(),
                label: id.into(),
                plan,
                disk_required_bytes: 0,
                route_policy: if mixed {
                    RoutePolicy::Auto
                } else {
                    RoutePolicy::Manual(Route::P2pMagnet)
                },
            };
            mgr.start_with_install(
                spec,
                |_, _| unreachable!(),
                move |done| {
                    for (i, data) in payloads.iter().enumerate() {
                        anyhow::ensure!(
                            &std::fs::read(done.output_dir.join(format!("r{}.zip", i + 1)))?
                                == data
                        );
                    }
                    Ok(())
                },
            )
            .unwrap();
            let snap = wait_until_done(&mgr, id);
            mgr.shutdown_all();
            stop.store(true, Ordering::Relaxed);
            web.join().unwrap();
            for (quit, handle) in seeds {
                quit.store(true, Ordering::Relaxed);
                handle.join().unwrap();
            }
            assert_eq!(snap.status, TaskStatus::Completed);
            assert_eq!(snap.route, Some(Route::P2pMagnet));
            assert_eq!((snap.bytes_done, snap.bytes_total), (117_000, 117_000));
            assert_eq!((snap.completed_files, snap.total_files), (3, 3));
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn auto_failover_p2p_no_peers_to_broken_proxy_to_direct_and_restart_resume() {
        let data = b"CLANNAD unified downloader payload ".repeat(4000);
        // Broken proxy returns 502; direct server cuts connection once after 32 KiB to test Range resume!
        let (proxy_base, stop_p, h_p) = spawn_http_server(vec![], None, Some(502));
        let (direct_base, stop_d, h_d) = spawn_http_server(data.clone(), Some(32 * 1024), None);

        let root = std::env::temp_dir().join(format!("clannad-dl-mgr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let artifact = ArtifactFile {
            name: "clannad-remake-v2.3.0.tar.gz".into(),
            bytes: data.len() as u64,
            sha256: sha256_bytes(&data),
            url_override: Some(format!("{direct_base}/file.tar.gz")),
        };
        let plan = RoutePlan {
            http_files: vec![FileTarget {
                artifact: artifact.clone(),
                release_tag: "v2.3.0".into(),
            }],
            // Unreachable P2P magnet -> must fail over automatically!
            p2p: Some(P2pSource {
                magnet: format!("magnet:?xt=urn:btih:{}", "3".repeat(40)),
                infohash_v1: "3".repeat(40),
                infohash_v2: None,
                layout: P2pLayout::Files,
                trackers: vec![],
                peer_hints_url: None,
            }),
            inner: None,
            file_magnets: Default::default(),
            stream_each_file: false,
        };
        let http_cfg = HttpConfig {
            gh_proxy_prefix: format!("{proxy_base}/"),
            allow_http_loopback: true,
            per_read_timeout: Duration::from_secs(3),
            connect_timeout: Duration::from_secs(3),
        };
        let p2p_cfg = P2pConfig {
            no_peer_timeout: Duration::from_millis(150),
            stall_timeout: Duration::from_millis(150),
            allow_upload: true,
        };

        // First run: P2P has no peers -> GH-Proxy returns 502 -> Direct cuts after 32 KiB -> Fails cleanly keeping 32 KiB `.part`!
        let mgr1 = DownloadManager::with_config(root.clone(), http_cfg.clone(), p2p_cfg);
        mgr1.start_or_attach(
            TaskSpec {
                task_id: "game:v2.3.0".into(),
                label: "游戏程序 v2.3.0".into(),
                plan: plan.clone(),
                disk_required_bytes: 0,
                route_policy: RoutePolicy::Auto,
            },
            |_, _| Ok(()),
        )
        .unwrap();
        let snap1 = wait_until_done(&mgr1, "game:v2.3.0");
        assert!(matches!(snap1.status, TaskStatus::Failed(_)));
        drop(mgr1); // Simulate game restart!

        // Second run after restart: resumes from the 32 KiB `.part` via HTTP 206 Range and succeeds!
        let mgr2 = DownloadManager::with_config(
            root.clone(),
            http_cfg,
            P2pConfig {
                no_peer_timeout: Duration::from_millis(150),
                stall_timeout: Duration::from_millis(150),
                allow_upload: true,
            },
        );
        // Verify previous interrupted task is visible immediately after restart.
        assert!(mgr2.snapshot("game:v2.3.0").is_some());
        mgr2.start_or_attach(
            TaskSpec {
                task_id: "game:v2.3.0".into(),
                label: "游戏程序 v2.3.0".into(),
                plan,
                disk_required_bytes: 0,
                route_policy: RoutePolicy::Auto,
            },
            |_, _| Ok(()),
        )
        .unwrap();
        let snap2 = wait_until_done(&mgr2, "game:v2.3.0");
        assert_eq!(snap2.status, TaskStatus::Completed);
        assert_eq!(snap2.route, Some(Route::GitHubDirect));
        let done = snap2.completion.unwrap();
        assert_eq!(
            std::fs::read(done.output_dir.join(&artifact.name)).unwrap(),
            data
        );

        stop_p.store(true, Ordering::Relaxed);
        stop_d.store(true, Ordering::Relaxed);
        let _ = h_p.join();
        let _ = h_d.join();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn route_switch_never_mixes_full_archive_and_volume_layouts() {
        let full = vec![ArtifactFile {
            name: "clannad-remake-v2.3.0-linux-x86_64.tar.gz".into(),
            bytes: 1000,
            sha256: sha256_bytes(b"full"),
            url_override: None,
        }];
        let vols = vec![
            ArtifactFile {
                name: "clannad-remake-v2.3.0-linux-x86_64.7z.001".into(),
                bytes: 600,
                sha256: sha256_bytes(b"vol1"),
                url_override: None,
            },
            ArtifactFile {
                name: "clannad-remake-v2.3.0-linux-x86_64.7z.002".into(),
                bytes: 500,
                sha256: sha256_bytes(b"vol2"),
                url_override: None,
            },
        ];
        assert_ne!(
            persist::artifact_set_id(&full),
            persist::artifact_set_id(&vols)
        );
    }

    #[test]
    fn hd_streaming_pipeline_keeps_first_two_parts_and_cleans_cache_when_third_fails() {
        let p1 = b"HD-ZIP-PART-1".repeat(128);
        let p2 = b"HD-ZIP-PART-2".repeat(128);
        let p3 = b"HD-ZIP-PART-3".repeat(128);
        let (u1, s1, h1) = spawn_http_server(p1.clone(), None, None);
        let (u2, s2, h2) = spawn_http_server(p2.clone(), None, None);
        let (u3_bad, s3b, h3b) = spawn_http_server(vec![], None, Some(503));
        let (u3_good, s3g, h3g) = spawn_http_server(p3.clone(), None, None);
        let (proxy_bad, sp, hp) = spawn_http_server(vec![], None, Some(502));

        let root = std::env::temp_dir().join(format!("clannad-hd-pipe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let http_cfg = HttpConfig {
            gh_proxy_prefix: format!("{proxy_bad}/"),
            allow_http_loopback: true,
            per_read_timeout: Duration::from_secs(3),
            connect_timeout: Duration::from_secs(3),
        };
        let p2p_cfg = P2pConfig {
            no_peer_timeout: Duration::from_millis(100),
            stall_timeout: Duration::from_millis(100),
            allow_upload: true,
        };

        let make_plan = |url3: String| RoutePlan {
            http_files: vec![
                FileTarget {
                    artifact: ArtifactFile {
                        name: "part-01-of-03.zip".into(),
                        bytes: p1.len() as u64,
                        sha256: sha256_bytes(&p1),
                        url_override: Some(format!("{u1}/p1.zip")),
                    },
                    release_tag: "art-4x-20261214".into(),
                },
                FileTarget {
                    artifact: ArtifactFile {
                        name: "part-02-of-03.zip".into(),
                        bytes: p2.len() as u64,
                        sha256: sha256_bytes(&p2),
                        url_override: Some(format!("{u2}/p2.zip")),
                    },
                    release_tag: "art-4x-20261214".into(),
                },
                FileTarget {
                    artifact: ArtifactFile {
                        name: "part-03-of-03.zip".into(),
                        bytes: p3.len() as u64,
                        sha256: sha256_bytes(&p3),
                        url_override: Some(url3),
                    },
                    release_tag: "art-4x-20261214".into(),
                },
            ],
            p2p: None,
            inner: None,
            file_magnets: Default::default(),
            stream_each_file: true,
        };

        let imported = Arc::new(Mutex::new(Vec::<String>::new()));
        let mgr1 = DownloadManager::with_config(root.clone(), http_cfg.clone(), p2p_cfg);
        let imp1 = imported.clone();
        mgr1.start_or_attach(
            TaskSpec {
                task_id: "hd:main:4x".into(),
                label: "4× 高清素材".into(),
                plan: make_plan(format!("{u3_bad}/p3.zip")),
                disk_required_bytes: 0,
                route_policy: RoutePolicy::Auto,
            },
            move |f, path| {
                assert!(path.is_file());
                imp1.lock().unwrap().push(f.name.clone());
                Ok(())
            },
        )
        .unwrap();
        let snap1 = wait_until_done(&mgr1, "hd:main:4x");
        assert!(matches!(snap1.status, TaskStatus::Failed(_)));
        assert_eq!(
            *imported.lock().unwrap(),
            vec!["part-01-of-03.zip", "part-02-of-03.zip"]
        );
        // Parts 1 & 2 ZIP caches must already be cleaned up after import!
        let set_dir = persist::artifact_set_dir(
            &persist::task_dir(&root, "hd:main:4x"),
            &make_plan(format!("{u3_good}/p3.zip")).http_artifacts(),
        );
        assert!(!set_dir.join("part-01-of-03.zip").exists());
        assert!(!set_dir.join("part-02-of-03.zip").exists());
        drop(mgr1);

        // Retry after fixing part 3: parts 1 & 2 MUST NOT be re-downloaded or re-imported!
        let mgr2 = DownloadManager::with_config(
            root.clone(),
            http_cfg,
            P2pConfig {
                no_peer_timeout: Duration::from_millis(100),
                stall_timeout: Duration::from_millis(100),
                allow_upload: true,
            },
        );
        let imp2 = imported.clone();
        mgr2.start_or_attach(
            TaskSpec {
                task_id: "hd:main:4x".into(),
                label: "4× 高清素材".into(),
                plan: make_plan(format!("{u3_good}/p3.zip")),
                disk_required_bytes: 0,
                route_policy: RoutePolicy::Auto,
            },
            move |f, _| {
                imp2.lock().unwrap().push(f.name.clone());
                Ok(())
            },
        )
        .unwrap();
        let snap2 = wait_until_done(&mgr2, "hd:main:4x");
        assert_eq!(snap2.status, TaskStatus::Completed);
        assert_eq!(
            *imported.lock().unwrap(),
            vec![
                "part-01-of-03.zip",
                "part-02-of-03.zip",
                "part-03-of-03.zip"
            ]
        );

        for s in [s1, s2, s3b, s3g, sp] {
            s.store(true, Ordering::Relaxed);
        }
        for h in [h1, h2, h3b, h3g, hp] {
            let _ = h.join();
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
