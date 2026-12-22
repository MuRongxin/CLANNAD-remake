//! A title notification and a single entry on the System footer. Neither suspends
//! the game while the catalogue is in flight.
mod draw;
use super::{Ui, View, contains};
use crate::render::hd_art::{self, patch};
use crate::updates::{self, Catalogue, Dismissal, Kind, Release};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};
use winit::keyboard::{Key, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Check,
    Auto,
    Details(Kind),
    Ignore,
    Later,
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
    patch_job: Option<PatchJob>,
    patch_message: Option<String>,
    failed_download: Option<u32>,
    catalogue: Catalogue,
    request: Option<Receiver<anyhow::Result<Catalogue>>>,
    browser: Option<Receiver<bool>>,
    attempted: bool,
    failed: bool,
    pane: Option<Pane>,
    focus: Option<Control>,
    pub(super) hint_focus: bool,
    hint_since: Option<(Kind, Instant)>,
    opened: Option<Instant>,
    offset: f32,
    max_offset: f32,
    dragging: bool,
}

impl State {
    pub(super) fn installing_art(&self) -> bool {
        self.patch_job.is_some()
    }

    fn patch_fallback(&self) -> bool {
        if self.patch_job.is_some() {
            return false;
        }
        match self.catalogue.get(&Kind::Patch) {
            Some(r) => newer(Kind::Patch, r) && self.failed_download == r.revision(),
            None => self.failed && self.request.is_none(),
        }
    }

    #[cfg(target_os = "android")]
    pub(super) fn scrollable(&self) -> bool {
        matches!(self.pane, Some(Pane::Detail(_))) && self.max_offset > 0. && !self.dragging
    }
    pub(super) fn open(&self) -> bool {
        self.pane.is_some()
    }
    pub(super) fn leave_view(&mut self) {
        self.pane = None;
        self.hint_focus = false;
        self.hint_since = None;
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

enum Installed {
    Missing,
    Undated,
    Dated(u32),
}

fn installed(kind: Kind) -> Installed {
    let scale = match kind {
        Kind::Double => 2,
        Kind::Quad => 4,
        Kind::Game | Kind::Patch => unreachable!(),
    };
    match hd_art::installed_version(scale) {
        None => Installed::Missing,
        Some(version) => {
            updates::date_number(&version).map_or(Installed::Undated, Installed::Dated)
        }
    }
}

fn newer(kind: Kind, release: &Release) -> bool {
    match kind {
        Kind::Game => release.newer_game(updates::VERSION),
        Kind::Patch => release.revision().is_some_and(|n| n > patch::revision()),
        _ => {
            matches!(installed(kind),Installed::Dated(day) if release.pack_date().is_some_and(|latest|latest>day))
        }
    }
}

#[cfg(target_os = "android")]
fn open_in_browser(url: &str) -> bool {
    crate::android_bridge::with_env(|env, activity| {
        let url = env.new_string(url)?;
        Ok(env
            .call_method(
                activity,
                "openRelease",
                "(Ljava/lang/String;)Z",
                &[jni::objects::JValue::Object(&url)],
            )?
            .z()?)
    })
    .unwrap_or(false)
}

#[cfg(not(target_os = "android"))]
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
            patch::Source::Online {
                revision: release.revision().unwrap(),
                bytes: release.bytes,
                sha256: release.sha256.clone(),
            }
        } else {
            #[cfg(target_os = "android")]
            {
                patch::Source::Picker
            }
            #[cfg(not(target_os = "android"))]
            {
                return;
            }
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
            Ok(Ok(count)) => format!("美术更新已生效，共 {count} 张图片。"),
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

    fn request_updates(&mut self, manual: bool) {
        if self.updates.request.is_some() {
            return;
        }
        self.updates.attempted = true;
        self.updates.failed = false;
        let path = self.settings_path.with_file_name("update-cache.json");
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("version-check".into())
            .spawn(move || {
                let _ = tx.send(updates::check(&path, manual));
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
        if !cfg!(test)
            && !self.updates.attempted
            && self.settings.updates.auto
            && self.title_menu_ready()
        {
            self.request_updates(false);
        }
        // Keep the release on screen stable while a manual refresh is in flight.
        if !matches!(
            self.updates.pane,
            Some(Pane::Detail(Kind::Game | Kind::Double | Kind::Quad))
        ) && let Some(rx) = &self.updates.request
        {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                Ok(Ok(data)) => {
                    self.updates.catalogue = data;
                    self.updates.request = None;
                    self.updates.failed = false;
                }
                _ => {
                    self.updates.failed = true;
                    self.updates.request = None;
                }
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

    fn pending_update(&self) -> Option<Kind> {
        let prefs = &self.settings.updates;
        if !prefs.auto || self.updates.catalogue.is_empty() {
            return None;
        }
        let now = chrono::Utc::now().timestamp();
        self.updates.catalogue.iter().find_map(|(&kind, item)| {
            (newer(kind, item) && !prefs.dismissed(kind, &item.tag, now)).then_some(kind)
        })
    }

    fn open_release(&mut self, kind: Kind) {
        if self.updates.browser.is_some() {
            return;
        }
        let url = match self.updates.catalogue.get(&kind) {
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
                self.updates.focus = Some(Auto);
                self.updates.opened = Some(Instant::now());
                self.request_updates(true);
            }
            (Some(Pane::Menu), Auto) => {
                self.settings.updates.auto = !self.settings.updates.auto;
                self.save_settings();
            }
            (None | Some(Pane::Menu), Details(kind))
                if (kind == Kind::Patch || self.updates.catalogue.contains_key(&kind))
                    && (self.updates.open() || self.title_menu_ready()) =>
            {
                self.updates.pane = Some(Pane::Detail(kind));
                self.updates.offset = 0.;
                self.updates.max_offset = 0.;
                self.updates.opened = Some(Instant::now());
                self.updates.patch_message = None;
                self.updates.focus = Some(if kind == Kind::Patch { Close } else { Later });
            }
            (Some(Pane::Detail(Kind::Patch)), ImportPatch) => self.start_patch(false),
            (Some(Pane::Detail(Kind::Patch)), Download) => self.start_patch(true),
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
            (Some(Pane::Detail(kind)), Ignore | Later) => {
                let Some(item) = self.updates.catalogue.get(&kind) else {
                    return;
                };
                if newer(kind, item) {
                    let prefs = &mut self.settings.updates;
                    let ignored = prefs.ignored(kind, &item.tag);
                    if control == Ignore && ignored {
                        prefs.dismissals.remove(&kind);
                    } else if !ignored {
                        let until =
                            (control == Later).then(|| chrono::Utc::now().timestamp() + 86400);
                        prefs.dismissals.insert(
                            kind,
                            Dismissal {
                                tag: item.tag.clone(),
                                until,
                            },
                        );
                    }
                    self.save_settings();
                }
                self.close_update();
            }
            (Some(Pane::Detail(kind)), Download) => self.open_release(kind),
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
            if self.title_menu_ready()
                && self.extras.progress == 0.
                && let Some(kind) = self.pending_update()
            {
                match key {
                    Key::Named(Tab | ArrowRight | ArrowLeft) => {
                        self.updates.hint_focus = !self.updates.hint_focus;
                        return true;
                    }
                    Key::Named(Enter | Space) if self.updates.hint_focus => {
                        self.menu.keyboard = true;
                        self.update_control(Details(kind));
                        return true;
                    }
                    _ => {}
                }
            }
            self.updates.hint_focus = false;
            return false;
        };
        self.menu.keyboard = true;
        let mut actions = Vec::new();
        match pane {
            Pane::Menu => {
                actions.push(Auto);
                actions.extend(
                    Kind::ALL
                        .into_iter()
                        .filter(|k| *k == Kind::Patch || self.updates.catalogue.contains_key(k))
                        .map(Details),
                );
                if self.updates.failed {
                    actions.push(Check)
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
                    actions.extend([Ignore, Later, ImportPatch, Download, Close]);
                } else {
                    actions.extend([ImportPatch, Close]);
                }
            }
            Pane::Detail(kind) => {
                if newer(kind, &self.updates.catalogue[&kind]) {
                    actions.push(Ignore)
                }
                actions.extend([Later, Download]);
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
            && contains(draw::TRACK, self.update_pointer(self.cursor))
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
            let t = ((self.update_pointer(p).1 - draw::TRACK[1]) / draw::TRACK[3]).clamp(0., 1.);
            let max = self.updates.max_offset;
            self.updates.offset = (t * (max + draw::TRACK[3]) - draw::TRACK[3] / 2.).clamp(0., max);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        settings::Settings,
        ui::{Action, tests::temporary_ui},
    };

    fn example() -> Catalogue {
        Catalogue::from([(
            Kind::Game,
            Release {
                tag: "v99.5.0".into(),
                published_at: "2026.12.18".into(),
                notes: vec!["示例内容".repeat(12); 8],
                parts: 0,
                sha256: String::new(),
                bytes: 0,
            },
        )])
    }

    #[test]
    fn updates_title_reminders_are_scoped_to_version_and_persist() {
        let (mut ui, path) = temporary_ui("updates-title");
        ui.title.finish();
        ui.settings.no_window_animation = true;
        ui.updates.catalogue = example();
        assert!(ui.frame().text.iter().any(|t| t.id == "update_hint"));
        ui.key_pressed(&Key::Named(NamedKey::Tab));
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(ui.frame().text.iter().any(|t| t.id == "update_subject"));
        ui.wheel(-1.);
        assert!(ui.updates.offset > 0.);
        ui.key_pressed(&Key::Named(NamedKey::PageUp));
        assert_eq!(ui.updates.offset, 0.);
        ui.gamepad(clannad_remake::gamepad::Event::Scroll(0., -1.));
        assert!(ui.updates.offset > 0.);
        ui.perform(Action::Open(View::Load));
        assert_eq!(ui.view, View::Title);
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(!ui.updates.open());
        assert_eq!(ui.pending_update(), None);
        let saved = Settings::load(&ui.settings_path).unwrap().updates;
        let until = saved.dismissals[&Kind::Game].until.unwrap();
        assert!(saved.dismissed(Kind::Game, "v99.5.0", until - 1));
        assert!(!saved.dismissed(Kind::Game, "v99.5.0", until));
        assert!(!saved.dismissed(Kind::Game, "v99.5.1", until - 1));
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
                .any(|b| matches!(b.action,Action::Update(c) if c == control))
        };
        ui.frame();
        assert!(has(&ui, Control::Details(Kind::Patch)));
        ui.perform(Action::Update(Control::Details(Kind::Patch)));
        ui.frame();
        assert!(has(&ui, Control::ImportPatch));
        assert!(!has(&ui, Control::Download));
        assert!(has(&ui, Control::PatchRelease));
        ui.updates.failed = false;
        let mut item = example().remove(&Kind::Game).unwrap();
        item.tag = format!("patch-v{}-4294967295", updates::VERSION);
        ui.updates.catalogue.insert(Kind::Patch, item);
        ui.frame();
        assert!(has(&ui, Control::ImportPatch));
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
        assert!(has(&ui, Control::ImportPatch));
        assert!(ui.updates.browser.is_none());
        ui.perform(Action::Update(Control::Close));
        ui.updates.pane = Some(Pane::Menu);
        ui.perform(Action::Update(Control::Details(Kind::Patch)));
        ui.frame();
        assert!(has(&ui, Control::PatchRelease));
        ui.updates.catalogue.get_mut(&Kind::Patch).unwrap().tag =
            format!("patch-v{}-3", updates::VERSION);
        ui.frame();
        assert!(!has(&ui, Control::PatchRelease));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn android_back_dismisses_release_before_quit_confirmation() {
        let (mut ui, path) = temporary_ui("updates-android-back");
        ui.title.finish();
        ui.settings.no_window_animation = true;
        ui.updates.catalogue = example();
        ui.perform(Action::Update(Control::Details(Kind::Game)));
        assert!(ui.updates.open());
        ui.android_back();
        assert!(!ui.updates.open());
        assert_eq!(ui.view, View::Title);
        ui.android_back();
        assert_eq!(ui.view, View::QuitConfirm);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn updates_system_menu_offline_retry_ignore_and_restore() {
        let (mut ui, path) = temporary_ui("updates-system");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(0));
        assert!(!ui.frame().text.iter().any(|t| t.id == "check_updates"));
        ui.perform(Action::SettingsTab(4));
        assert!(ui.frame().text.iter().any(|t| t.id == "check_updates"));
        let (tx, rx) = mpsc::channel();
        ui.updates.request = Some(rx);
        ui.perform(Action::Update(Control::Check));
        tx.send(Err(anyhow::anyhow!("offline"))).unwrap();
        ui.poll_updates();
        assert!(ui.frame().text.iter().any(|t| t.id == "update_retry"));
        ui.perform(Action::SettingsTab(2));
        assert_eq!(ui.settings_tab, 4);
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(!Settings::load(&ui.settings_path).unwrap().updates.auto);
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        let (tx, rx) = mpsc::channel();
        ui.updates.request = Some(rx);
        ui.perform(Action::Update(Control::Check));
        tx.send(Ok(example())).unwrap();
        ui.poll_updates();
        assert!(!ui.updates.failed);
        assert_eq!(ui.pending_update(), Some(Kind::Game));
        for expected in [true, false] {
            ui.updates.pane = Some(Pane::Menu);
            ui.perform(Action::Update(Control::Details(Kind::Game)));
            ui.perform(Action::Update(Control::Ignore));
            let prefs = Settings::load(&ui.settings_path).unwrap().updates;
            assert_eq!(prefs.ignored(Kind::Game, "v99.5.0"), expected);
            assert_eq!(ui.pending_update().is_none(), expected);
        }
        assert_eq!(ui.view, View::Settings);
        assert!(!ui.updates.open());
        let _ = std::fs::remove_dir_all(path);
    }
}
