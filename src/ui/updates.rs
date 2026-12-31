//! Manual version checks and unified in-game update manager from System settings.
mod draw;
use super::{Signal, Ui, View, contains};
use crate::render::hd_art::{self, Installed, patch};
use crate::updates::{self, Catalogue, Kind, Release};
use clannad_update::{
    WorkId,
    download::{TaskSnapshot, TaskStatus},
    expansion::ExpansionStatus,
};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Instant,
};
use winit::keyboard::{Key, NamedKey};

/// Validate with the same schemas and texture map as the consumer before
/// committing a group. A syntactically valid but empty catalog is unusable.
pub(crate) fn validate_update_asset(
    kind: clannad_update::content_pack::AssetKind,
    path: &str,
    bytes: &[u8],
) -> anyhow::Result<()> {
    use clannad_update::content_pack::AssetKind::*;
    match kind {
        AchievementCatalog => super::achievements::validate_catalog(bytes)?,
        CgGalleryCatalog => super::cg_gallery::validate_catalog(bytes)?,
        CgGalleryPeople => {
            let people: Vec<(&str, Vec<&str>)> = serde_json::from_slice(bytes)?;
            anyhow::ensure!(!people.is_empty(), "人物列表为空");
        }
        MusicRoomCatalog => super::music_room::validate_catalog(bytes)?,
        Checkpoints => super::continuation::validate_checkpoints(bytes)?,
        TimelineLayout => super::timeline::validate_layout(bytes)?,
        UiAsset | ArtThumbnail => {
            anyhow::ensure!(patch::accepts_overlay_ui(path), "未接入的界面图片：{path}")
        }
        StandardArt | ArtQ98 => {
            // New expansion files can be installed before BOOK is loaded on restart.
            if clannad_remake::content::active_work() == WorkId::Main
                || clannad_remake::content::active().is_some()
            {
                anyhow::ensure!(
                    patch::accepts_overlay_art(path) || patch::accepts_overlay_ui(path),
                    "未接入的美术路径：{path}"
                );
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Check,
    Details(Kind),
    Back,
    Download,
    InstallNow,
    InstallLater,
    PauseResume,
    CancelTask,
    CycleRoute,
    SelectHdScale(u32),
    SelectExpansion(usize),
    UninstallExpansion,
    ConfirmRemoval,
    PatchRelease,
    ImportLocal,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane {
    Menu,
    Detail(Kind),
    RemoveExpansion(usize),
}

// Keep keyboard navigation and the visible footer on the same set of actions.
struct ExpansionPanel {
    status: ExpansionStatus,
    revision: u32,
    available: bool,
    installing: bool,
    in_use: bool,
    actions: Vec<(Control, &'static str)>,
}

impl ExpansionPanel {
    fn for_state(
        work: &WorkId,
        status: ExpansionStatus,
        revision: u32,
        available: bool,
        installing: bool,
        in_use: bool,
    ) -> Self {
        use Control::*;
        let managed = matches!(status, ExpansionStatus::InstalledManaged(_));
        let installed = !matches!(status, ExpansionStatus::NotInstalled);
        let local = *work == WorkId::TomoyoAfter;
        let mut actions = Vec::new();
        if !installing && !in_use {
            if managed {
                actions.push((UninstallExpansion, "移除扩展包"));
            } else if !available && local {
                actions.push((Back, "返回"));
            }
            if local {
                actions.push((
                    ImportLocal,
                    if managed {
                        "导入更新包"
                    } else {
                        "本地导入"
                    },
                ));
            }
            if available {
                actions.push((CycleRoute, "切换线路"));
                actions.push((
                    Download,
                    if installed {
                        "在线更新"
                    } else {
                        "下载安装"
                    },
                ));
            } else if managed {
                actions.push((Close, "完成"));
            }
        }
        if actions.is_empty() {
            actions.push((Close, if installing { "后台安装" } else { "完成" }));
        }
        Self {
            status,
            revision,
            available,
            installing,
            in_use,
            actions,
        }
    }
}

struct PatchJob {
    online: bool,
    progress: std::sync::Arc<patch::Progress>,
    result: Receiver<anyhow::Result<usize>>,
}

struct ApkVerification {
    tag: String,
    progress: Arc<AtomicU8>,
    worker: std::thread::JoinHandle<anyhow::Result<std::path::PathBuf>>,
    launch_on_ready: bool,
}

pub(super) struct State {
    patch_job: Option<PatchJob>,
    patch_message: Option<String>,
    failed_download: Option<u32>,
    pub(super) catalogue: Catalogue,
    request: Option<Receiver<anyhow::Result<Catalogue>>>,
    browser: Option<Receiver<bool>>,
    verifying: Option<ApkVerification>,
    apk_note: Option<(String, String)>,
    failed: bool,
    pane: Option<Pane>,
    focus: Option<Control>,
    opened: Option<Instant>,
    offset: f32,
    max_offset: f32,
    track: super::Rect,
    dragging: bool,
    pub(super) selected_hd_scale: u32,
    pub(super) selected_expansion: usize,
    pub(super) status_note: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            patch_job: None,
            patch_message: None,
            failed_download: None,
            catalogue: Catalogue::default(),
            request: None,
            browser: None,
            verifying: None,
            apk_note: None,
            failed: false,
            pane: None,
            focus: None,
            opened: None,
            offset: 0.,
            max_offset: 0.,
            track: [0.; 4],
            dragging: false,
            selected_hd_scale: 4,
            selected_expansion: 0,
            status_note: None,
        }
    }
}

impl State {
    fn failed_patch<'a>(&self, summary: &'a Release) -> Option<&'a Release> {
        let n = self.failed_download?;
        summary
            .pending
            .iter()
            .chain(std::iter::once(summary))
            .find(|p| p.revision() == Some(n))
    }

    fn patch_fallback(&self) -> bool {
        if self.patch_job.is_some() {
            return false;
        }
        match self.catalogue.legacy_patch.as_ref() {
            Some(r) => newer_legacy_patch(r) && self.failed_patch(r).is_some(),
            None => self.failed && self.request.is_none(),
        }
    }

    pub(super) fn installing_art(&self) -> bool {
        self.patch_job.is_some()
    }
    pub(super) fn open(&self) -> bool {
        self.pane.is_some()
    }
    pub(super) fn leave_view(&mut self) {
        self.pane = None;
        self.defer_install();
        self.dragging = false;
        self.focus = None;
    }
    fn defer_install(&mut self) {
        if let Some(job) = &mut self.verifying {
            job.launch_on_ready = false;
        }
    }
    fn apk_progress(&self) -> Option<u8> {
        self.verifying
            .as_ref()
            .map(|job| job.progress.load(Ordering::Relaxed))
    }
    pub(super) fn scrollable(&self) -> bool {
        matches!(self.pane, Some(Pane::Detail(_))) && self.max_offset > 0. && !self.dragging
    }
    pub(super) fn scroll(&mut self, delta: f32) {
        if matches!(self.pane, Some(Pane::Detail(_))) {
            self.offset = (self.offset + delta).clamp(0., self.max_offset);
        }
    }
    pub(super) fn end_drag(&mut self) -> bool {
        std::mem::take(&mut self.dragging)
    }

    pub(super) fn active_expansion_work(&self) -> WorkId {
        WorkId::EXPANSIONS
            .get(self.selected_expansion)
            .cloned()
            .unwrap_or(WorkId::TomoyoAfter)
    }
}

pub(super) fn installed_hd(scale: u32) -> Installed {
    match scale {
        2 => hd_art::installed().releases()[0],
        4 => hd_art::installed().releases()[1],
        _ => Installed::Missing,
    }
}

pub(super) fn newer_legacy_patch(release: &Release) -> bool {
    !release.pending.is_empty() || release.revision().is_some_and(|n| n > patch::revision())
}

pub(super) fn newer_hd_release(scale: u32, release: &Release) -> bool {
    matches!(
        installed_hd(scale),
        Installed::Dated(day) if release.pack_date().is_some_and(|latest| latest > day)
    )
}

impl Ui {
    fn expansion_panel(&self, work: &WorkId) -> ExpansionPanel {
        let status = updates::expansion_status(work);
        let revision = match &status {
            ExpansionStatus::InstalledManaged(meta) if *work == WorkId::TomoyoAfter => {
                meta.revision
            }
            ExpansionStatus::InstalledManaged(_) => updates::expansion_store()
                .map(|s| s.installed_revision(work))
                .unwrap_or_default(),
            _ => 0,
        };
        let available = self
            .updates
            .catalogue
            .expansions
            .get(work)
            .is_some_and(|e| updates::expansion_available(e, revision));
        ExpansionPanel::for_state(
            work,
            status,
            revision,
            available,
            *work == WorkId::TomoyoAfter && updates::local_installing(),
            clannad_remake::content::active_work() == *work,
        )
    }

    pub(super) fn open_tomoyo_updates(&mut self) {
        self.updates.status_note = None;
        self.perform(super::Action::Open(View::Settings));
        self.settings_tab = 4;
        self.updates.selected_expansion = 0;
        self.updates.pane = Some(Pane::Detail(Kind::Expansions));
        self.updates.offset = 0.;
        self.updates.max_offset = 0.;
        self.updates.opened = Some(Instant::now());
        self.updates.focus = Some(Control::Close);
        self.panel.focus = None;
        self.buttons.clear();
        self.request_updates();
    }

    pub(super) fn open_hd_updates_from_settings(&mut self) {
        if let Some(snap) = [2, 4]
            .into_iter()
            .filter_map(|scale| {
                updates::downloader().snapshot(&updates::hd_task_id(
                    &clannad_remake::content::active_work(),
                    scale,
                ))
            })
            .find(|s| s.is_active())
        {
            let work = clannad_remake::content::active_work();
            self.updates.selected_hd_scale = if snap.task_id == updates::hd_task_id(&work, 2) {
                2
            } else {
                4
            };
        }
        self.panel.hd_prompt = None;
        self.updates.pane = Some(Pane::Detail(Kind::HdArt));
        self.updates.offset = 0.;
        self.updates.max_offset = 0.;
        self.updates.opened = Some(Instant::now());
        self.updates.status_note = None;
        self.updates.focus = Some(Control::Close);
        self.panel.focus = None;
        self.buttons.clear();
        if self.updates.catalogue.hd_v2.is_empty()
            && self.updates.catalogue.hd_2x.is_none()
            && self.updates.catalogue.hd_4x.is_none()
            && self.updates.request.is_none()
        {
            self.request_updates();
        }
    }

    pub(super) fn active_task_id(&self, kind: Kind) -> Option<String> {
        let work = clannad_remake::content::active_work();
        match kind {
            Kind::Game => self
                .updates
                .catalogue
                .game
                .as_ref()
                .map(|g| updates::game_task_id(&g.tag)),
            Kind::Content if work.is_expansion() => Some(updates::expansion_task_id(&work)),
            Kind::Content => Some(updates::content_task_id(&work)),
            Kind::HdArt => Some(updates::hd_task_id(&work, self.updates.selected_hd_scale)),
            Kind::Expansions => Some(updates::expansion_task_id(
                &self.updates.active_expansion_work(),
            )),
        }
    }

    pub(super) fn task_snapshot(&self, kind: Kind) -> Option<TaskSnapshot> {
        let id = self.active_task_id(kind)?;
        updates::downloader().snapshot(&id)
    }

    fn start_legacy_patch(&mut self, online: bool) {
        if self.updates.patch_job.is_some() {
            return;
        }
        let source = if online {
            let Some(release) = self.updates.catalogue.legacy_patch.as_ref().filter(|r| {
                clannad_remake::content::active_work() == WorkId::Main && newer_legacy_patch(r)
            }) else {
                return;
            };
            patch::Source::Online(release.pending.clone())
        } else {
            #[cfg(target_os = "android")]
            {
                patch::Source::Picker
            }
            // 桌面端没有系统文件选择器：本地导入只在 Android 上提供。
            #[cfg(not(target_os = "android"))]
            {
                self.updates.patch_message = Some("桌面端暂不支持在此导入本地更新包".into());
                return;
            }
        };
        let progress = std::sync::Arc::<patch::Progress>::default();
        let worker = progress.clone();
        let (tx, result) = mpsc::channel();
        if std::thread::Builder::new()
            .name("art-patch".into())
            .spawn(hd_art::for_current_work(move || {
                let _ = tx.send(patch::install(source, &worker));
            }))
            .is_err()
        {
            self.updates.patch_message = Some("无法开始更新，请稍后重试。".into());
            return;
        }
        self.updates.offset = 0.;
        self.updates.patch_message = None;
        if online {
            self.updates.failed_download = None;
        }
        self.updates.patch_job = Some(PatchJob {
            online,
            progress,
            result,
        });
        self.updates.focus = Some(Control::Close);
    }

    fn poll_patch(&mut self) {
        let Some(job) = &self.updates.patch_job else {
            return;
        };
        let message = match job.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(_) => "更新中断，请重试。".to_owned(),
            Ok(Err(e)) => {
                eprintln!("内容更新失败：{e:#}");
                if let Some(err) = e.downcast_ref::<patch::DownloadFailed>() {
                    self.updates.failed_download = Some(err.0);
                }
                let text = e.to_string();
                if text.chars().any(char::is_control) || text.len() > 180 {
                    "更新包无法使用，请重新下载。".to_owned()
                } else {
                    text
                }
            }
            Ok(Ok(count)) => {
                if job.online {
                    self.updates.catalogue.legacy_patch = None;
                } else {
                    patch::refresh(&mut self.updates.catalogue);
                }
                format!("内容更新已生效，共 {count} 张图片。")
            }
        };
        self.updates.patch_job = None;
        if matches!(self.updates.pane, Some(Pane::Detail(Kind::Content))) {
            self.updates.patch_message = Some(message);
            self.updates.offset = 0.;
            self.updates.focus = Some(Control::Close);
            self.buttons.clear();
        } else {
            self.notify(&message);
        }
    }

    fn request_updates(&mut self) {
        if self.updates.request.is_some() {
            return;
        }
        self.updates.catalogue = Catalogue {
            expansions: Catalogue::default_expansions(),
            ..Default::default()
        };
        self.updates.failed = false;
        self.updates.status_note = None;
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("version-check".into())
            .spawn(move || {
                let _ = tx.send(updates::check().map(patch::filter_updates));
            })
            .is_ok()
        {
            self.updates.request = Some(rx);
        } else {
            self.updates.failed = true;
        }
    }

    pub(crate) fn defer_apk_install(&mut self) {
        self.updates.defer_install();
    }

    fn start_apk_verification(&mut self) -> anyhow::Result<()> {
        use anyhow::Context;
        if self.updates.verifying.is_some() {
            return Ok(());
        }
        let version = self
            .staged_game_version()
            .context("安装包不可用，请重新下载")?;
        let hash = self
            .updates
            .catalogue
            .game_v2
            .as_ref()
            .and_then(|(_, a)| updates::apk_digest(a))
            .context("更新清单缺少安装包摘要")?
            .to_owned();
        self.updates.apk_note = None;
        self.updates.offset = 0.;
        #[cfg(target_os = "android")]
        if !crate::android_updates::request_install_permission()? {
            self.updates.status_note =
                Some("请允许 remake 安装未知应用，返回后再点「立即安装」。".into());
            return Ok(());
        }
        let tag = format!("v{version}");
        let progress = Arc::new(AtomicU8::new(0));
        let counter = progress.clone();
        let worker = std::thread::Builder::new()
            .name("verify-apk".into())
            .spawn(move || {
                updates::prepare_apk_install(&version, &hash, |n, total| {
                    // Reserve completion for a matching signature and digest.
                    let percent = n.saturating_mul(100) / total.max(1);
                    counter.store(percent.min(99) as u8, Ordering::Relaxed);
                })
            })
            .context("无法启动安装包校验")?;
        self.updates.verifying = Some(ApkVerification {
            tag,
            progress,
            worker,
            launch_on_ready: true,
        });
        self.updates.status_note = None;
        self.updates.focus = Some(Control::Close);
        Ok(())
    }

    fn poll_apk_verification(&mut self) {
        if !self
            .updates
            .verifying
            .as_ref()
            .is_some_and(|job| job.worker.is_finished())
        {
            return;
        }
        let job = self.updates.verifying.take().unwrap();
        let in_detail = self.view == View::Settings
            && matches!(self.updates.pane, Some(Pane::Detail(Kind::Game)))
            && self
                .updates
                .catalogue
                .game
                .as_ref()
                .is_some_and(|g| g.tag == job.tag);
        let result = job
            .worker
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("校验安装包时出现异常")))
            .and_then(|path| {
                if !in_detail || !job.launch_on_ready {
                    return Ok("安装包已校验并保留。请在「游戏程序」中点「立即安装」。");
                }
                self.save_before_update()?;
                #[cfg(target_os = "android")]
                {
                    crate::android_updates::install(&path)?;
                    Ok("已打开系统安装器。如已取消，可再次选择「立即安装」。")
                }
                // 桌面端没有系统安装器：只保留校验结果。
                #[cfg(not(target_os = "android"))]
                {
                    let _ = path;
                    Ok("安装包已校验并保留。桌面端不支持安装 APK。")
                }
            });
        let message = match result {
            Ok(note) => note.to_owned(),
            Err(e) => format!("{e:#}"),
        };
        if in_detail {
            self.updates.offset = 0.;
            self.updates.dragging = false;
            self.buttons.clear();
        } else {
            self.notify(&message);
        }
        self.updates.apk_note = Some((job.tag, message));
    }

    pub(super) fn report_title_activation(&mut self, message: String) {
        if matches!(self.updates.pane, Some(Pane::Detail(Kind::Content))) {
            self.updates.status_note = Some(message.clone());
            self.updates.offset = 0.;
        }
        self.notify(message);
    }

    pub(super) fn poll_updates(&mut self) {
        self.poll_patch();
        self.poll_apk_verification();
        if let Some((task_id, outcome)) = updates::take_install_event() {
            if task_id == updates::content_task_id(&WorkId::Main)
                && clannad_remake::content::active_work() == WorkId::Main
            {
                patch::refresh(&mut self.updates.catalogue);
            }
            let success = outcome.is_ok();
            let msg = outcome.unwrap_or_else(|msg| msg);
            if let Some(Pane::Detail(kind)) = self.updates.pane
                && self.active_task_id(kind).as_ref() == Some(&task_id)
            {
                // Installed revisions are read live, so only errors need another line.
                self.updates.status_note = if kind == Kind::Expansions && success {
                    None
                } else {
                    Some(msg.clone())
                };
                self.updates.offset = 0.;
                self.updates.dragging = false;
                self.updates.focus = Some(Control::Close);
                self.buttons.clear();
            }
            self.notify(msg);
        }
        // The activation outcome supersedes "downloaded, waiting for title".
        if self.view == View::Title || (self.view == View::Settings && self.previous == View::Title)
        {
            self.activate_pending_updates();
        }
        if let Some(rx) = &self.updates.request {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                Ok(Ok(data)) => {
                    self.updates.catalogue = data;
                    self.updates.failed = false;
                    self.updates.request = None;
                }
                Ok(Err(error)) => {
                    eprintln!("检查更新失败：{error:#}");
                    self.updates.failed = true;
                    self.updates.request = None;
                }
                Err(TryRecvError::Disconnected) => {
                    eprintln!("检查更新线程意外退出");
                    self.updates.failed = true;
                    self.updates.request = None;
                }
            }
            if self.updates.request.is_none() && matches!(self.updates.pane, Some(Pane::Menu)) {
                self.updates.focus = if self.updates.failed {
                    Some(Control::Check)
                } else {
                    Kind::ALL
                        .into_iter()
                        .find(|&k| self.updates.catalogue.has_entry(k))
                        .map(Control::Details)
                };
            }
        }
        if let Some(rx) = &self.updates.browser {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                result => {
                    self.updates.browser = None;
                    if !matches!(result, Ok(true)) {
                        self.notify("无法打开浏览器，请在 GitHub 发布页查看下载。");
                    }
                }
            }
        }
    }

    pub(super) fn can_download_game(&self) -> bool {
        self.updates
            .catalogue
            .game
            .as_ref()
            .is_some_and(|g| g.newer_game(updates::VERSION))
    }

    pub(super) fn staged_game_version(&self) -> Option<String> {
        let g = self.updates.catalogue.game.as_ref()?;
        if !g.newer_game(updates::VERSION) {
            return None;
        }
        let ver = g.tag.trim_start_matches('v');
        let digest = updates::apk_digest(&self.updates.catalogue.game_v2.as_ref()?.1)?;
        updates::find_staged_game(ver, digest).map(|_| ver.to_owned())
    }

    fn open_release(&mut self, kind: Kind) {
        if self.updates.browser.is_some() {
            return;
        }
        let url = match kind {
            Kind::Game => match self.updates.catalogue.game.as_ref() {
                Some(r) => r.link(),
                None => return,
            },
            Kind::Content => match self.updates.catalogue.legacy_patch.as_ref() {
                Some(release) => self.updates.failed_patch(release).unwrap_or(release).link(),
                None => format!("https://github.com/{}/releases", updates::REPO),
            },
            Kind::HdArt => {
                let scale = self.updates.selected_hd_scale;
                if clannad_remake::content::active_work() != WorkId::Main {
                    return;
                }
                let rel = if scale == 2 {
                    self.updates.catalogue.hd_2x.as_ref()
                } else {
                    self.updates.catalogue.hd_4x.as_ref()
                };
                match rel {
                    Some(r) => r.link(),
                    None => format!("https://github.com/{}/releases", updates::REPO),
                }
            }
            Kind::Expansions => format!("https://github.com/{}/releases", updates::REPO),
        };
        let (tx, rx) = mpsc::channel();
        self.updates.browser = Some(rx);
        let _ = std::thread::Builder::new()
            .name("open-release".into())
            .spawn(move || {
                #[cfg(target_os = "android")]
                let ok = crate::android_updates::open_release(&url).unwrap_or(false);
                // 桌面端与上游一致：交给系统默认浏览器。
                #[cfg(not(target_os = "android"))]
                let ok = std::process::Command::new("xdg-open")
                    .arg(&url)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success());
                let _ = tx.send(ok);
            });
    }

    fn close_update(&mut self) {
        self.updates.leave_view();
        if self.view == View::Settings && self.menu.keyboard {
            self.panel.focus = Some(draw::ENTRY)
        }
        self.buttons.clear();
    }

    fn start_unified_download(&mut self, kind: Kind) {
        let route_policy = self.settings.update_route;
        let work = clannad_remake::content::active_work();
        match kind {
            Kind::Game => {
                if self.updates.verifying.is_some() {
                    return;
                }
                self.updates.apk_note = None;
                if let (Some((rel, art)), Some(env)) = (
                    self.updates.catalogue.game_v2.as_ref(),
                    self.updates.catalogue.signed_v2.as_ref(),
                ) {
                    match updates::start_game_download(rel, art, env.clone(), route_policy) {
                        Ok(_) => self.updates.status_note = None,
                        Err(e) => self.updates.status_note = Some(format!("{e:#}")),
                    }
                } else {
                    // Legacy v1 catalogue lacks per-file verified artifact table -> open release page safely.
                    self.open_release(Kind::Game);
                }
            }
            Kind::Content => {
                let pending_v2 = self.updates.catalogue.pending_content_for(&work);
                if !pending_v2.is_empty() {
                    match updates::start_content_download(
                        work,
                        pending_v2,
                        self.save_dir.clone(),
                        route_policy,
                    ) {
                        Ok(_) => self.updates.status_note = None,
                        Err(e) => self.updates.status_note = Some(format!("{e:#}")),
                    }
                } else {
                    self.start_legacy_patch(true);
                }
            }
            Kind::HdArt => {
                let scale = self.updates.selected_hd_scale;
                if let Some(pack) = self
                    .updates
                    .catalogue
                    .hd_v2
                    .get(&work)
                    .and_then(|m| m.get(&scale))
                {
                    match updates::start_hd_download(pack, route_policy) {
                        Ok(_) => self.updates.status_note = None,
                        Err(e) => self.updates.status_note = Some(format!("{e:#}")),
                    }
                } else {
                    self.open_release(Kind::HdArt);
                }
            }
            Kind::Expansions => {
                let exp_work = self.updates.active_expansion_work();
                if let Some(entry) = self.updates.catalogue.expansions.get(&exp_work) {
                    if entry.full_package.is_some() {
                        match updates::start_expansion_download(entry, route_policy) {
                            Ok(_) => self.updates.status_note = None,
                            Err(e) => self.updates.status_note = Some(format!("{e:#}")),
                        }
                    } else {
                        self.updates.status_note =
                            Some(format!("《{}》独立资源包尚未发布。", entry.title));
                    }
                }
            }
        }
    }

    pub(super) fn update_control(&mut self, control: Control) -> Signal {
        use Control::*;
        match (self.updates.pane, control) {
            (None | Some(Pane::Menu), Check)
                if self.view == View::Settings
                    && self.settings_tab == 4
                    && self.panel.reset.is_none()
                    && self.inputs.edit.is_none()
                    && self.panel.dragging.is_none() =>
            {
                self.updates.pane = Some(Pane::Menu);
                self.panel.focus = None;
                self.updates.focus = None;
                self.updates.opened = Some(Instant::now());
                self.request_updates();
            }
            (None, Details(Kind::HdArt))
                if self.view == View::Settings && !self.settings.original_art =>
            {
                self.open_hd_updates_from_settings();
            }
            (Some(Pane::Menu), Details(kind)) if self.updates.catalogue.has_entry(kind) => {
                self.updates.pane = Some(Pane::Detail(kind));
                self.updates.offset = 0.;
                self.updates.max_offset = 0.;
                self.updates.opened = Some(Instant::now());
                self.updates.patch_message = None;
                self.updates.status_note = None;
                self.updates.focus = Some(Close);
            }
            (Some(Pane::Detail(Kind::Expansions)), ImportLocal)
                if self.updates.active_expansion_work() == WorkId::TomoyoAfter
                    && !updates::tomoyo_busy() =>
            {
                self.updates.offset = 0.;
                self.updates.focus = Some(Close);
                self.updates.status_note = updates::import_tomoyo_zip(None)
                    .err()
                    .map(|e| format!("{e:#}"));
            }
            (Some(Pane::Detail(Kind::Content)), ImportLocal) => self.start_legacy_patch(false),
            // 高清素材的本地导入走 Android 的系统选择器。
            #[cfg(target_os = "android")]
            (Some(Pane::Detail(Kind::HdArt)), ImportLocal) => {
                self.close_update();
                self.open_hd_prompt(super::hd_row::Prompt::current());
                return Signal::None;
            }
            (Some(Pane::Detail(Kind::Content)), PatchRelease) if self.updates.patch_fallback() => {
                self.open_release(Kind::Content);
            }
            (Some(Pane::Detail(Kind::HdArt)), SelectHdScale(scale)) => {
                if matches!(scale, 2 | 4) {
                    self.updates.selected_hd_scale = scale;
                    self.updates.offset = 0.;
                    self.updates.status_note = None;
                }
            }
            (Some(Pane::Detail(Kind::Expansions)), SelectExpansion(idx)) => {
                if idx < WorkId::EXPANSIONS.len() {
                    self.updates.selected_expansion = idx;
                    self.updates.offset = 0.;
                    self.updates.status_note = None;
                }
            }
            (Some(Pane::Detail(Kind::Expansions)), UninstallExpansion) => {
                let work = self.updates.active_expansion_work();
                if self
                    .expansion_panel(&work)
                    .actions
                    .iter()
                    .any(|(a, _)| *a == UninstallExpansion)
                {
                    self.updates.pane =
                        Some(Pane::RemoveExpansion(self.updates.selected_expansion));
                    self.updates.focus = Some(Back);
                    self.updates.dragging = false;
                    self.updates.offset = 0.;
                }
            }
            (Some(Pane::RemoveExpansion(index)), Back | Close | ConfirmRemoval) => {
                self.updates.pane = Some(Pane::Detail(Kind::Expansions));
                self.updates.focus = Some(Close);
                self.updates.offset = 0.;
                if control == ConfirmRemoval && index == self.updates.selected_expansion {
                    let work = self.updates.active_expansion_work();
                    match updates::uninstall_expansion(&work) {
                        Ok(()) => {
                            self.updates.status_note = None;
                            self.notify(format!(
                                "已移除《{}》扩展包，游玩进度已保留。",
                                work.title()
                            ));
                        }
                        Err(e) => self.updates.status_note = Some(format!("移除失败：{e:#}")),
                    }
                }
            }
            (Some(Pane::Detail(Kind::Game)), InstallNow) => {
                if let Err(e) = self.start_apk_verification() {
                    self.updates.status_note = Some(format!("{e:#}"));
                }
            }
            (Some(Pane::Detail(Kind::Game)), InstallLater) => {
                self.updates.status_note =
                    Some("已保留安装包，下次点「立即安装」前会重新校验，无需重复下载。".into());
                self.close_update();
                return Signal::None;
            }
            (Some(Pane::Detail(kind)), Download) => self.start_unified_download(kind),
            (Some(Pane::Detail(kind)), PauseResume) => {
                if let Some(id) = self.active_task_id(kind) {
                    if let Some(snap) = updates::downloader().snapshot(&id) {
                        if snap.is_active() {
                            updates::downloader().pause(&id);
                        } else if matches!(snap.status, TaskStatus::Paused | TaskStatus::Failed(_))
                        {
                            self.start_unified_download(kind);
                        }
                    }
                }
            }
            (Some(Pane::Detail(kind)), CancelTask) => {
                if kind == Kind::Content
                    && let Some(job) = &self.updates.patch_job
                {
                    job.progress
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                } else if let Some(id) = self.active_task_id(kind) {
                    updates::downloader().cancel(&id, true);
                }
            }
            (Some(Pane::Detail(kind)), CycleRoute) => {
                let has_p2p = match kind {
                    Kind::Game => self
                        .updates
                        .catalogue
                        .game_v2
                        .as_ref()
                        .is_some_and(|(_, a)| a.p2p.is_some()),
                    Kind::HdArt => {
                        let work = clannad_remake::content::active_work();
                        self.updates
                            .catalogue
                            .hd_v2
                            .get(&work)
                            .and_then(|m| m.get(&self.updates.selected_hd_scale))
                            .is_some_and(|p| p.p2p.is_some())
                    }
                    Kind::Expansions => {
                        let work = self.updates.active_expansion_work();
                        let rev = self.expansion_panel(&work).revision;
                        self.updates
                            .catalogue
                            .expansions
                            .get(&work)
                            .is_some_and(|entry| {
                                let pending = updates::expansion_pending(entry, rev);
                                let full = rev < entry.latest_revision;
                                (full || !pending.is_empty())
                                    && (!full
                                        || entry
                                            .full_package
                                            .as_ref()
                                            .is_some_and(|p| p.p2p.is_some()))
                                    && pending.iter().all(|p| p.p2p.is_some())
                            })
                    }
                    Kind::Content => {
                        let work = clannad_remake::content::active_work();
                        let pending = self.updates.catalogue.pending_content_for(&work);
                        !pending.is_empty() && pending.iter().all(|p| p.p2p.is_some())
                    }
                };
                self.settings.update_route = self.settings.update_route.cycle(has_p2p);
                self.save_settings();
                if let Some(id) = self.active_task_id(kind) {
                    updates::downloader().set_route_policy(&id, self.settings.update_route);
                }
            }
            (Some(Pane::Detail(kind)), Back) => {
                self.updates.defer_install();
                self.updates.pane = Some(Pane::Menu);
                self.updates.focus = Some(Details(kind));
                self.updates.dragging = false;
            }
            (Some(_), Close) => self.close_update(),
            _ => return Signal::None,
        }
        self.buttons.clear();
        Signal::None
    }

    // Keep focus inside the floating menu/dialog even on the first frame,
    // before button rectangles have been repainted.
    pub(super) fn update_key(&mut self, key: &Key) -> Option<Signal> {
        use Control::*;
        use NamedKey::{
            ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Enter, Escape, PageDown, PageUp, Space, Tab,
        };
        let pane = self.updates.pane?;
        self.menu.keyboard = true;
        let mut actions = Vec::new();
        match pane {
            Pane::RemoveExpansion(_) => actions.extend([Back, ConfirmRemoval]),
            Pane::Menu => {
                actions.extend(
                    Kind::ALL
                        .into_iter()
                        .filter(|k| self.updates.catalogue.has_entry(*k))
                        .map(Details),
                );
                if self.updates.failed {
                    actions.push(Check)
                }
            }
            Pane::Detail(kind) => {
                let active_snap = self.task_snapshot(kind);
                let running = active_snap.as_ref().is_some_and(|s| {
                    matches!(
                        s.status,
                        TaskStatus::Running | TaskStatus::Paused | TaskStatus::Failed(_)
                    )
                });
                if kind == Kind::Content && self.updates.patch_job.is_some() {
                    actions.extend([CancelTask, Close]);
                } else if active_snap.is_some_and(|s| s.status == TaskStatus::Installing) {
                    actions.push(Close);
                } else if running {
                    actions.extend([PauseResume, CycleRoute, CancelTask, Close]);
                } else {
                    match kind {
                        Kind::Game => {
                            if self.updates.verifying.is_some() {
                                actions.extend([InstallLater, Close]);
                            } else if self.staged_game_version().is_some() {
                                actions.extend([InstallLater, InstallNow, Close]);
                            } else if self.can_download_game() {
                                actions.extend([Back, CycleRoute, Download, Close]);
                            } else {
                                actions.push(Close);
                            }
                        }
                        Kind::Content => {
                            if self.updates.patch_fallback() {
                                if self.updates.catalogue.legacy_patch.is_some() {
                                    actions.push(Download);
                                }
                                actions.extend([ImportLocal, PatchRelease, Close]);
                            } else if self.has_content_updates() {
                                actions.extend([ImportLocal, CycleRoute, Download, Close]);
                            } else {
                                actions.extend([ImportLocal, Close]);
                            }
                        }
                        Kind::HdArt => {
                            actions.extend([
                                SelectHdScale(2),
                                SelectHdScale(4),
                                ImportLocal,
                                CycleRoute,
                                Download,
                                Close,
                            ]);
                        }
                        Kind::Expansions => {
                            let work = self.updates.active_expansion_work();
                            actions.extend([SelectExpansion(0), SelectExpansion(1)]);
                            actions.extend(
                                self.expansion_panel(&work)
                                    .actions
                                    .into_iter()
                                    .map(|(action, _)| action),
                            );
                            if !actions.contains(&Close) {
                                actions.push(Close);
                            }
                        }
                    }
                }
            }
        }
        if actions.is_empty() {
            actions.push(Close);
        }
        let i = actions
            .iter()
            .position(|a| Some(*a) == self.updates.focus)
            .unwrap_or(0);
        match key {
            Key::Named(Escape) => return Some(self.update_control(Close)),
            Key::Named(Enter | Space) => return Some(self.update_control(actions[i])),
            Key::Named(PageDown) => self.updates.scroll(135.),
            Key::Named(PageUp) => self.updates.scroll(-135.),
            Key::Named(ArrowUp | ArrowDown) if matches!(pane, Pane::Detail(_)) => {
                self.updates.scroll(if matches!(key, Key::Named(ArrowUp)) {
                    -48.
                } else {
                    48.
                })
            }
            Key::Named(Tab | ArrowLeft | ArrowRight | ArrowUp | ArrowDown) => {
                let back = matches!(key, Key::Named(ArrowLeft | ArrowUp))
                    || (matches!(key, Key::Named(Tab)) && self.panel.shift);
                let next = if back { i + actions.len() - 1 } else { i + 1 };
                self.updates.focus = Some(actions[next % actions.len()]);
            }
            _ => {}
        }
        Some(Signal::None)
    }

    pub(super) fn has_content_updates(&self) -> bool {
        let work = clannad_remake::content::active_work();
        !self.updates.catalogue.pending_content_for(&work).is_empty()
            || work == WorkId::Main
                && self
                    .updates
                    .catalogue
                    .legacy_patch
                    .as_ref()
                    .is_some_and(newer_legacy_patch)
    }

    fn update_pointer(&self, point: (f32, f32)) -> (f32, f32) {
        if self.view == View::Settings {
            self.menu.local_point(false, point)
        } else {
            point
        }
    }
    pub(super) fn press_update_scroll(&mut self) -> bool {
        if matches!(self.updates.pane, Some(Pane::Detail(_)))
            && self.updates.max_offset > 0.
            && contains(self.updates.track, self.update_pointer(self.cursor))
        {
            self.updates.dragging = true;
            self.move_update_scroll(self.cursor);
            true
        } else {
            false
        }
    }
    pub(super) fn move_update_scroll(&mut self, p: (f32, f32)) {
        if self.updates.dragging && p != (-1., -1.) {
            let t = ((self.update_pointer(p).1 - self.updates.track[1]) / self.updates.track[3])
                .clamp(0., 1.);
            let max = self.updates.max_offset;
            self.updates.offset =
                (t * (max + self.updates.track[3]) - self.updates.track[3] / 2.).clamp(0., max);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Action, tests::temporary_ui};

    fn example() -> Catalogue {
        Catalogue {
            game: Some(Release {
                tag: "v99.5.0".into(),
                published_at: "2026.12.18".into(),
                notes: vec!["示例内容".repeat(12); 8],
                parts: 1,
                sha256: String::new(),
                paths: vec![],
                pending: vec![],
                delta: false,
                bytes: 0,
            }),
            expansions: Catalogue::default_expansions(),
            ..Default::default()
        }
    }

    #[test]
    fn updates_validate_catalogs_before_swapping_groups() {
        use clannad_update::content_pack::AssetKind::*;
        for (kind, data) in [
            (
                AchievementCatalog,
                include_bytes!("../../assets/ui/achievements/catalog.json").as_slice(),
            ),
            (
                CgGalleryCatalog,
                include_bytes!("../../assets/cg-gallery/catalog.json").as_slice(),
            ),
            (
                CgGalleryPeople,
                include_bytes!("../../assets/cg-gallery/people.json").as_slice(),
            ),
            (
                MusicRoomCatalog,
                include_bytes!("../../assets/audio/music-room.json").as_slice(),
            ),
            (
                Checkpoints,
                include_bytes!("../../assets/story/checkpoints.json").as_slice(),
            ),
            (
                TimelineLayout,
                include_bytes!(concat!(env!("OUT_DIR"), "/timeline-layout.json")).as_slice(),
            ),
        ] {
            validate_update_asset(kind, "", data).unwrap();
            assert!(validate_update_asset(kind, "", b"[]").is_err());
        }
        assert!(validate_update_asset(UiAsset, "assets/ui/icons/controls.png", &[]).is_ok());
        assert!(validate_update_asset(UiAsset, "assets/ui/unknown.png", &[]).is_err());
    }

    #[test]
    fn apk_verification_survives_dismissal_without_rearming_install() {
        let (mut ui, path) = temporary_ui("apk-defer");
        ui.view = View::Settings;
        ui.updates.catalogue = example();
        for action in [Control::Back, Control::InstallLater, Control::Close] {
            ui.updates.pane = Some(Pane::Detail(Kind::Game));
            ui.updates.verifying = Some(ApkVerification {
                tag: "v99.5.0".into(),
                progress: Arc::new(AtomicU8::new(37)),
                launch_on_ready: true,
                worker: std::thread::spawn(|| Ok("test.apk".into())),
            });
            ui.update_control(Control::InstallNow);
            assert_eq!(ui.updates.apk_progress(), Some(37));
            ui.update_control(action);
            let job = ui.updates.verifying.as_ref().unwrap();
            assert!(!job.launch_on_ready);
            while !job.worker.is_finished() {
                std::thread::yield_now();
            }
            ui.updates.pane = Some(Pane::Detail(Kind::Game));
            ui.poll_apk_verification();
            assert!(ui.updates.verifying.is_none());
            assert!(
                ui.updates
                    .apk_note
                    .as_ref()
                    .unwrap()
                    .1
                    .contains("已校验并保留")
            );
        }
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_install_requires_durable_settings() {
        let (mut ui, path) = temporary_ui("updates-save");
        std::fs::create_dir_all(&path).unwrap();
        let blocked = path.join("not-a-directory");
        std::fs::write(&blocked, b"keep").unwrap();
        ui.settings_path = blocked.join("settings.json");
        assert!(ui.save_before_update().is_err());
        assert_eq!(std::fs::read(&blocked).unwrap(), b"keep");
        ui.settings_path = path.join("settings.json");
        ui.save_before_update().unwrap();
        assert!(ui.settings_path.is_file());
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_patch_offline_import_and_online_action() {
        let (mut ui, path) = temporary_ui("updates-art");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(4));
        ui.updates.failed = true;
        ui.updates.pane = Some(Pane::Menu);
        let has = |ui: &Ui, control| {
            ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::Update(c) if c == control))
        };
        ui.frame();
        assert!(has(&ui, Control::Details(Kind::Content)));
        ui.perform(Action::Update(Control::Details(Kind::Content)));
        ui.frame();
        assert!(has(&ui, Control::ImportLocal));
        assert!(!has(&ui, Control::Download));
        assert!(has(&ui, Control::PatchRelease));
        ui.updates.failed = false;
        let mut item = example().game.unwrap();
        item.tag = format!("patch-v{}-4294967295", updates::VERSION);
        ui.updates.catalogue.legacy_patch = Some(item);
        ui.frame();
        assert!(has(&ui, Control::ImportLocal));
        assert!(has(&ui, Control::Download));
        assert!(!has(&ui, Control::PatchRelease));
        let (tx, result) = mpsc::channel();
        ui.updates.patch_job = Some(PatchJob {
            online: true,
            progress: Default::default(),
            result,
        });
        tx.send(Err(
            anyhow::anyhow!("offline").context(patch::DownloadFailed(u32::MAX))
        ))
        .unwrap();
        ui.poll_updates();
        ui.frame();
        assert!(has(&ui, Control::PatchRelease));
        assert!(has(&ui, Control::Download));
        assert!(has(&ui, Control::ImportLocal));
        assert!(ui.updates.browser.is_none());
        ui.perform(Action::Update(Control::Close));
        ui.updates.pane = Some(Pane::Menu);
        ui.perform(Action::Update(Control::Details(Kind::Content)));
        ui.frame();
        assert!(has(&ui, Control::PatchRelease));
        ui.updates.catalogue.legacy_patch.as_mut().unwrap().tag =
            format!("patch-v{}-3", updates::VERSION);
        ui.frame();
        assert!(!has(&ui, Control::PatchRelease));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_legacy_auto_setting_never_starts_a_check() {
        let (mut ui, path) = temporary_ui("updates-title");
        ui.settings = serde_json::from_value(serde_json::json!({
            "updates": {"auto": true, "dismissals": {}},
            "no_window_animation": true
        }))
        .unwrap();
        assert!(ui.settings.no_window_animation);
        assert!(
            serde_json::to_value(&ui.settings)
                .unwrap()
                .get("updates")
                .is_none()
        );
        ui.title.finish();
        ui.poll_updates();
        assert!(ui.updates.request.is_none() && !ui.updates.failed);
        ui.updates.catalogue = example();
        assert!(!ui.frame().text.iter().any(|t| t.id == "update_hint"));
        ui.perform(Action::Update(Control::Check));
        assert!(!ui.updates.open());
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(0));
        assert!(!ui.frame().text.iter().any(|t| t.id == "check_updates"));
        ui.perform(Action::SettingsTab(4));
        ui.poll_updates();
        assert!(ui.frame().text.iter().any(|t| t.id == "check_updates"));
        assert!(ui.updates.request.is_none() && !ui.updates.failed);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_manual_retry_and_current_version_read_only() {
        let (mut ui, path) = temporary_ui("updates-system");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(4));
        let (tx, rx) = mpsc::channel();
        ui.updates.request = Some(rx);
        ui.perform(Action::Update(Control::Check));
        tx.send(Err(anyhow::anyhow!("offline"))).unwrap();
        ui.poll_updates();
        assert!(ui.frame().text.iter().any(|t| t.id == "update_retry"));
        assert_eq!(ui.updates.focus, Some(Control::Check));
        ui.poll_updates();
        assert!(ui.updates.request.is_none());
        ui.perform(Action::SettingsTab(2));
        assert_eq!(ui.settings_tab, 4);
        let (tx, rx) = mpsc::channel();
        ui.updates.request = Some(rx);
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        let mut data = example();
        data.game.as_mut().unwrap().tag = format!("v{}", updates::VERSION);
        tx.send(Ok(data)).unwrap();
        ui.poll_updates();
        assert!(!ui.updates.failed);
        assert_eq!(ui.updates.focus, Some(Control::Details(Kind::Game)));
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(ui.frame().text.iter().any(|t| t.id == "update_subject"));
        assert!(ui.buttons.iter().all(|b| match b.action {
            Action::Update(control) => control == Control::Close,
            _ => true,
        }));
        ui.wheel(-1.);
        assert!(ui.updates.offset > 0.);
        ui.key_pressed(&Key::Named(NamedKey::PageUp));
        assert_eq!(ui.updates.offset, 0.);
        ui.gamepad(clannad_remake::gamepad::Event::Scroll(0., -1.));
        assert!(ui.updates.offset > 0.);
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(!ui.updates.open());
        assert!(ui.updates.browser.is_none());
        ui.updates.catalogue = example();
        ui.updates.pane = Some(Pane::Menu);
        ui.perform(Action::Update(Control::Details(Kind::Game)));
        ui.frame();
        assert!(
            ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::Update(Control::Download)))
        );
        ui.perform(Action::Update(Control::Back));
        assert!(matches!(ui.updates.pane, Some(Pane::Menu)));
        assert_eq!(ui.updates.focus, Some(Control::Details(Kind::Game)));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_tomoyo_install_prompt_links_to_offline_import() {
        let (mut ui, path) = temporary_ui("tomoyo-updates");
        ui.settings.no_window_animation = true;
        ui.updates.catalogue = example();
        // Simulate a check in progress without contacting a release server.
        let (_sender, rx) = mpsc::channel();
        ui.updates.request = Some(rx);
        ui.prompt_after_install();
        ui.bridge_key(&Key::Named(NamedKey::Enter));
        assert!(ui.bridge.is_none() && ui.view == View::Settings);
        assert_eq!(ui.settings_tab, 4);
        assert!(matches!(
            ui.updates.pane,
            Some(Pane::Detail(Kind::Expansions))
        ));
        ui.frame();
        assert!(
            ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::Update(Control::ImportLocal)))
        );
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_expansion_uses_distinct_labels_and_defaults_to_cancel() {
        use clannad_update::expansion::InstalledExpansion;
        let (mut ui, path) = temporary_ui("expansion-actions");
        ui.settings.no_window_animation = true;
        ui.updates.catalogue = example();
        let work = WorkId::TomoyoAfter;
        let status = ExpansionStatus::InstalledManaged(InstalledExpansion {
            work: work.clone(),
            revision: 1,
            installed_at: String::new(),
            source_tag: String::new(),
        });
        for available in [false, true] {
            let mut f = crate::render::Frame::default();
            let panel =
                ExpansionPanel::for_state(&work, status.clone(), 1, available, false, false);
            ui.draw_expansion_panel(&mut f, &work, panel);
            let labels: Vec<_> = f
                .text
                .iter()
                .filter(|t| t.id.starts_with("update_action_"))
                .collect();
            assert_eq!(
                labels.iter().map(|t| t.value.as_str()).collect::<Vec<_>>(),
                if available {
                    vec!["移除扩展包", "导入更新包", "线路 · 自动", "在线更新"]
                } else {
                    vec!["移除扩展包", "导入更新包", "完成"]
                }
            );
            assert_eq!(
                labels
                    .iter()
                    .map(|t| &t.id)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                if available { 4 } else { 3 }
            );
            assert!(
                !f.text
                    .iter()
                    .any(|t| t.value.contains("本地导入") || t.value.contains("SEEN.TXT"))
            );
            assert_eq!(ui.updates.max_offset, 0.);
        }
        for busy in [true, false] {
            let panel = ExpansionPanel::for_state(&work, status.clone(), 1, true, busy, !busy);
            assert_eq!(panel.actions.len(), 1);
            assert_eq!(panel.actions[0].0, Control::Close);
        }
        ui.perform(Action::Open(View::Settings));
        ui.updates.pane = Some(Pane::RemoveExpansion(0));
        ui.updates.focus = Some(Control::Back);
        let f = ui.frame();
        assert!(f.text.iter().any(|t| t.value == "确认移除"));
        ui.update_key(&Key::Named(NamedKey::Enter));
        assert_eq!(ui.updates.pane, Some(Pane::Detail(Kind::Expansions)));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    #[ignore = "requires a fresh isolated XDG_DATA_HOME and TOMOYO_TEST_ZIP"]
    fn updates_expansion_local_install_and_confirmed_removal() {
        let root = updates::data_local_dir().unwrap();
        assert!(root.starts_with(std::env::temp_dir()) && !root.exists());
        let zip = std::path::PathBuf::from(std::env::var_os("TOMOYO_TEST_ZIP").unwrap());
        let (mut ui, path) = temporary_ui("expansion-removal");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.updates.catalogue = example();
        ui.updates.pane = Some(Pane::Detail(Kind::Expansions));
        assert!(ui.frame().text.iter().any(|t| t.value == "本地导入"));
        updates::import_tomoyo_zip(Some(zip)).unwrap();
        let until = Instant::now() + std::time::Duration::from_secs(90);
        while ui.toast.is_none() || updates::local_installing() {
            assert!(Instant::now() < until);
            ui.poll_updates();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        ui.poll_updates();
        let f = ui.frame();
        assert!(
            f.text.iter().any(|t| t.value == "移除扩展包"),
            "{:?}",
            ui.toast
        );
        assert!(!f.text.iter().any(|t| t.value == "本地导入"));
        let kept = [
            "saves/test/slot",
            "assets/tomoyo-after/art-upscaled/imported/sample",
            "expansions/hikari/active/sample",
        ];
        for name in kept {
            let file = root.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"keep").unwrap();
        }
        ui.perform(Action::Update(Control::UninstallExpansion));
        assert_eq!(ui.updates.pane, Some(Pane::RemoveExpansion(0)));
        assert_eq!(ui.updates.focus, Some(Control::Back));
        ui.update_key(&Key::Named(NamedKey::Escape));
        assert!(ui.frame().text.iter().any(|t| t.value == "移除扩展包"));
        ui.perform(Action::Update(Control::UninstallExpansion));
        ui.perform(Action::Update(Control::ConfirmRemoval));
        let f = ui.frame();
        assert!(f.text.iter().any(|t| t.value == "本地导入"));
        assert!(!f.text.iter().any(|t| t.value == "移除扩展包"));
        assert!(!root.join("expansions/tomoyo-after").exists());
        for name in kept {
            assert_eq!(std::fs::read(root.join(name)).unwrap(), b"keep");
        }
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_four_categories_including_expansions_and_shared_hd_entry() {
        let (mut ui, path) = temporary_ui("updates-v2-cats");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(4));
        ui.updates.catalogue = example();
        ui.updates.catalogue.hd_4x = Some(Release {
            tag: "art-4x-20261214".into(),
            published_at: "2026.12.14".into(),
            notes: vec![],
            parts: 10,
            bytes: 16_000_000_000,
            sha256: String::new(),
            paths: vec![],
            delta: false,
            pending: vec![],
        });
        ui.updates.pane = Some(Pane::Menu);
        let f = ui.frame();
        for label in ["游戏程序", "内容更新", "高清素材", "追加篇章"] {
            assert!(f.text.iter().any(|t| t.value == label), "missing {label}");
        }
        // Switch to Expansions and inspect both Tomoyo After & Hikari.
        ui.perform(Action::Update(Control::Details(Kind::Expansions)));
        let f_exp = ui.frame();
        assert!(f_exp.text.iter().any(|t| t.value.contains("智代 After")));
        assert!(
            ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::Update(Control::ImportLocal)))
        );
        ui.perform(Action::Update(Control::SelectExpansion(1)));
        let f_hikari = ui.frame();
        assert!(!f_hikari.text.iter().any(|t| t.value == "本地导入"));
        assert!(
            f_hikari
                .text
                .iter()
                .any(|t| t.value.contains("被光守望着的坡道"))
        );
        let _ = std::fs::remove_dir_all(path);
    }
}
