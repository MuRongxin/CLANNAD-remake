//! A title notification and a single entry on the System footer. Neither suspends
//! the game while the catalogue is in flight.
mod draw;
use super::{Ui, View, contains};
use crate::render::hd_art;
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
    Close,
}

#[derive(Clone, Copy)]
enum Pane {
    Menu,
    Detail(Kind),
}

#[derive(Default)]
pub(super) struct State {
    catalogue: Catalogue,
    request: Option<Receiver<anyhow::Result<Catalogue>>>,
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
        Kind::Game => unreachable!(),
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
        _ => {
            matches!(installed(kind),Installed::Dated(day) if release.pack_date().is_some_and(|latest|latest>day))
        }
    }
}

impl Ui {
    fn request_updates(&mut self) {
        if self.updates.request.is_some() {
            return;
        }
        self.updates.attempted = true;
        self.updates.failed = false;
        #[cfg(target_os = "horizon")]
        let path = std::path::Path::new(clannad_remake::switch::SD_ROOT).join("updates.json");
        #[cfg(not(target_os = "horizon"))]
        let path = self.settings_path.with_file_name("updates.json");
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("version-check".into())
            .spawn(move || {
                let _ = tx.send(updates::check(&path));
            })
            .is_ok()
        {
            self.updates.request = Some(rx);
        } else {
            self.updates.failed = true;
        }
    }

    pub(super) fn poll_updates(&mut self) {
        if !cfg!(test)
            && !self.updates.attempted
            && self.settings.updates.auto
            && self.title_menu_ready()
        {
            self.request_updates();
        }
        // Keep the release on screen stable while a manual refresh is in flight.
        if !matches!(self.updates.pane, Some(Pane::Detail(_)))
            && let Some(rx) = &self.updates.request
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
                self.request_updates();
            }
            (Some(Pane::Menu), Auto) => {
                self.settings.updates.auto = !self.settings.updates.auto;
                self.save_settings();
            }
            (None | Some(Pane::Menu), Details(kind))
                if self.updates.catalogue.contains_key(&kind)
                    && (self.updates.open() || self.title_menu_ready()) =>
            {
                self.updates.pane = Some(Pane::Detail(kind));
                self.updates.offset = 0.;
                self.updates.max_offset = 0.;
                self.updates.opened = Some(Instant::now());
                self.updates.focus = Some(Later);
            }
            (Some(Pane::Detail(kind)), Ignore | Later) => {
                let item = &self.updates.catalogue[&kind];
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
                actions.extend(self.updates.catalogue.keys().copied().map(Details));
                if self.updates.failed {
                    actions.push(Check)
                }
            }
            Pane::Detail(kind) => {
                if newer(kind, &self.updates.catalogue[&kind]) {
                    actions.push(Ignore)
                }
                actions.push(Later);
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
