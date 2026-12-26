//! One shared update overlay for title-screen notifications and System settings.
mod draw;
mod game;
use super::{Ui, View, contains};
use crate::render::hd_art::{self, Installed, patch};
use crate::updates::{self, Catalogue, Kind, Release};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};
use winit::keyboard::{Key, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Check,
    AutoCheck,
    PauseGame,
    GameRelease,
    Details(Kind),
    Back,
    Download,
    PatchRelease,
    ImportPatch,
    CancelPatch,
    Close,
}

#[derive(Clone, Copy)]
enum Pane {
    Menu,
    Detail(Kind),
}

struct PatchJob {
    online: bool,
    progress: std::sync::Arc<patch::Progress>,
    result: Receiver<anyhow::Result<usize>>,
}

#[derive(Default)]
pub(super) struct State {
    game: game::State,
    patch_job: Option<PatchJob>,
    patch_message: Option<String>,
    failed_download: Option<u32>,
    catalogue: Catalogue,
    request: Option<Receiver<anyhow::Result<Catalogue>>>,
    browser: Option<Receiver<bool>>,
    failed: bool,
    pane: Option<Pane>,
    focus: Option<Control>,
    opened: Option<Instant>,
    offset: f32,
    max_offset: f32,
    track: super::Rect,
    dragging: bool,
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
        match self.catalogue.get(&Kind::Patch) {
            Some(r) => newer(Kind::Patch, r) && self.failed_patch(r).is_some(),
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
        self.dragging = false;
        self.focus = None;
    }
    pub(super) fn scroll(&mut self, delta: f32) {
        if matches!(self.pane, Some(Pane::Detail(_))) {
            self.offset = (self.offset + delta).clamp(0., self.max_offset);
        }
    }
    pub(super) fn end_drag(&mut self) -> bool {
        std::mem::take(&mut self.dragging)
    }
}

fn installed(kind: Kind) -> Installed {
    match kind {
        Kind::Double => hd_art::installed().releases()[0],
        Kind::Quad => hd_art::installed().releases()[1],
        Kind::Game | Kind::Patch => unreachable!(),
    }
}

fn newer(kind: Kind, release: &Release) -> bool {
    match kind {
        Kind::Game => release.newer_game(updates::VERSION),
        Kind::Patch => {
            !release.pending.is_empty() || release.revision().is_some_and(|n| n > patch::revision())
        }
        _ => {
            matches!(installed(kind),Installed::Dated(day) if release.pack_date().is_some_and(|latest|latest>day))
        }
    }
}

#[cfg(windows)]
fn open_in_browser(url: &str) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = url.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    // The URL is constructed from a validated release tag. Never invoke cmd.exe.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::w!("open"),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

#[cfg(not(target_os = "windows"))]
fn open_in_browser(url: &str) -> bool {
    use std::process::{Command, Stdio};
    Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

impl Ui {
    fn start_patch(&mut self, online: bool) {
        if self.updates.patch_job.is_some() {
            return;
        }
        let source = if online {
            let Some(release) = self
                .updates
                .catalogue
                .get(&Kind::Patch)
                .filter(|r| newer(Kind::Patch, r))
            else {
                return;
            };
            patch::Source::Online(release.pending.clone())
        } else {
            let Some(paths) = rfd::FileDialog::new()
                .set_title("选择美术更新包或图片，可多选")
                .add_filter("美术图片与更新包", &["png", "webp", "zip"])
                .add_filter("美术图片", &["png", "webp"])
                .add_filter("美术更新包", &["zip"])
                .pick_files()
            else {
                return;
            };
            patch::Source::selected(paths)
        };
        let progress = std::sync::Arc::<patch::Progress>::default();
        let worker = progress.clone();
        let (tx, result) = mpsc::channel();
        if std::thread::Builder::new()
            .name("art-patch".into())
            .spawn(move || {
                let _ = tx.send(patch::install(source, &worker));
            })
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
                eprintln!("美术更新失败：{e:#}");
                if let Some(err) = e.downcast_ref::<patch::DownloadFailed>() {
                    self.updates.failed_download = Some(err.0);
                }
                let text = e.to_string();
                if text.chars().any(char::is_control) || text.len() > 180 {
                    "美术包无法使用，请重新下载。".to_owned()
                } else {
                    text
                }
            }
            Ok(Ok(count)) => {
                if job.online {
                    self.updates.catalogue.remove(&Kind::Patch);
                } else {
                    patch::refresh(&mut self.updates.catalogue);
                }
                format!("美术更新已生效，共 {count} 张图片。")
            }
        };
        self.updates.patch_job = None;
        if matches!(self.updates.pane, Some(Pane::Detail(Kind::Patch))) {
            self.updates.patch_message = Some(message);
            self.updates.offset = 0.;
            self.updates.focus = Some(Control::Close);
            self.buttons.clear();
        } else {
            self.notify(&message);
        }
    }

    fn request_updates(&mut self, automatic: bool) {
        if self.updates.request.is_some() || self.updates.game.job.is_some() {
            return;
        }
        self.updates.catalogue.clear();
        self.updates.game.message = None;
        self.updates.failed = false;
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("version-check".into())
            .spawn(move || {
                let index = updates::check();
                let _ = tx.send(if automatic {
                    index
                } else {
                    index.map(patch::filter_updates)
                });
            })
            .is_ok()
        {
            self.updates.request = Some(rx);
        } else {
            self.updates.failed = true;
        }
    }

    pub(super) fn poll_updates(&mut self) {
        self.poll_patch();
        self.poll_game_update();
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
                    self.updates
                        .catalogue
                        .keys()
                        .next()
                        .copied()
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

    fn can_download(&self, kind: Kind) -> bool {
        self.updates.catalogue.get(&kind).is_some_and(|item| {
            newer(kind, item)
                || (matches!(kind, Kind::Double | Kind::Quad)
                    && matches!(installed(kind), Installed::Missing | Installed::Undated))
        })
    }

    fn open_release(&mut self, kind: Kind) {
        if self.updates.browser.is_some() {
            return;
        }
        let url = match self.updates.catalogue.get(&kind) {
            Some(release) if kind == Kind::Patch => {
                self.updates.failed_patch(release).unwrap_or(release).link()
            }
            Some(release) => release.link(),
            None if kind == Kind::Patch => format!("https://github.com/{}/releases", updates::REPO),
            None => return,
        };
        let (tx, rx) = mpsc::channel();
        self.updates.browser = Some(rx);
        let _ = std::thread::Builder::new()
            .name("open-release".into())
            .spawn(move || {
                let ok = open_in_browser(&url);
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

    pub(super) fn update_control(&mut self, control: Control) {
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
                // A manual request also checks which art patches are needed.
                if matches!(self.updates.game.startup, game::Startup::Checking) {
                    self.updates.request = None;
                }
                self.updates.game.startup = game::Startup::Done;
                self.request_updates(false);
            }
            (Some(Pane::Menu), AutoCheck) if cfg!(windows) => {
                self.settings.check_updates_on_start = !self.settings.check_updates_on_start;
                self.save_settings();
            }
            (Some(Pane::Menu), Details(kind))
                if kind == Kind::Patch || self.updates.catalogue.contains_key(&kind) =>
            {
                self.updates.pane = Some(Pane::Detail(kind));
                if kind == Kind::Game {
                    self.updates.game.startup = game::Startup::Done;
                }
                self.updates.offset = 0.;
                self.updates.max_offset = 0.;
                self.updates.opened = Some(Instant::now());
                self.updates.patch_message = None;
                self.updates.focus = Some(Close);
            }
            (Some(Pane::Detail(Kind::Patch)), ImportPatch) => self.start_patch(false),
            (Some(Pane::Detail(Kind::Patch)), Download) => self.start_patch(true),
            (Some(Pane::Detail(Kind::Game)), Download)
                if cfg!(windows) && self.can_download(Kind::Game) =>
            {
                self.install_or_launch_game();
            }
            (Some(Pane::Detail(Kind::Game)), PauseGame) => {
                if let Some(job) = &self.updates.game.job {
                    job.progress
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            (Some(Pane::Detail(Kind::Game)), GameRelease) => self.open_release(Kind::Game),
            (Some(Pane::Detail(Kind::Patch)), PatchRelease) if self.updates.patch_fallback() => {
                self.open_release(Kind::Patch);
            }
            (Some(Pane::Detail(Kind::Patch)), CancelPatch) => {
                if let Some(job) = &self.updates.patch_job {
                    job.progress
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            (Some(Pane::Detail(_)), Back) if self.view == View::Title => self.close_update(),
            (Some(Pane::Detail(kind)), Back) => {
                self.updates.pane = Some(Pane::Menu);
                self.updates.focus = Some(Details(kind));
                self.updates.dragging = false;
            }
            (Some(Pane::Detail(kind)), Download) if self.can_download(kind) => {
                self.open_release(kind)
            }
            (Some(_), Close) => self.close_update(),
            _ => return,
        }
        self.buttons.clear();
    }

    // Keep focus inside the floating menu/dialog even on the first frame,
    // before button rectangles have been repainted.
    pub(super) fn update_key(&mut self, key: &Key) -> bool {
        use Control::*;
        use NamedKey::{
            ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Enter, Escape, PageDown, PageUp, Space, Tab,
        };
        let Some(pane) = self.updates.pane else {
            return false;
        };
        self.menu.keyboard = true;
        let mut actions = Vec::new();
        match pane {
            Pane::Menu => {
                actions.extend(
                    Kind::ALL
                        .into_iter()
                        .filter(|k| *k == Kind::Patch || self.updates.catalogue.contains_key(k))
                        .map(Details),
                );
                if self.updates.failed {
                    actions.push(Check)
                }
                if cfg!(windows) {
                    actions.push(AutoCheck);
                }
            }
            Pane::Detail(Kind::Game) if cfg!(windows) && self.can_download(Kind::Game) => {
                actions.extend(self.game_actions().map(|(action, _)| action));
                if !actions.contains(&Close) {
                    actions.push(Close);
                }
            }
            Pane::Detail(Kind::Patch) => {
                if self.updates.patch_job.is_some() {
                    actions.extend([CancelPatch, Close]);
                } else if self.updates.patch_fallback() {
                    if self.updates.catalogue.contains_key(&Kind::Patch) {
                        actions.push(Download);
                    }
                    actions.extend([ImportPatch, PatchRelease, Close]);
                } else if self
                    .updates
                    .catalogue
                    .get(&Kind::Patch)
                    .is_some_and(|r| newer(Kind::Patch, r))
                {
                    actions.extend([ImportPatch, Download, Close]);
                } else {
                    actions.extend([ImportPatch, Close]);
                }
            }
            Pane::Detail(kind) => {
                if self.can_download(kind) {
                    actions.extend([Back, Download]);
                }
                actions.push(Close);
            }
        }
        let i = actions
            .iter()
            .position(|a| Some(*a) == self.updates.focus)
            .unwrap_or(0);
        match key {
            Key::Named(Escape) => self.close_update(),
            Key::Named(Enter | Space) => self.update_control(actions[i]),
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
        true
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
mod tests;
