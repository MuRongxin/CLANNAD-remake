//! Manual version checks from the System settings footer.
mod draw;
use super::{Ui, View, contains};
use crate::render::hd_art;
use crate::updates::{self, Catalogue, Kind, Release};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};
use winit::keyboard::{Key, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Check,
    Details(Kind),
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
        self.updates.catalogue.clear();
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
        if let Some(rx) = &self.updates.request {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                Ok(Ok(data)) => {
                    self.updates.catalogue = data;
                    self.updates.failed = false;
                    self.updates.request = None;
                }
                _ => {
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
                    && !self.panel.overlay_open()
                    && self.inputs.edit.is_none()
                    && self.panel.dragging.is_none() =>
            {
                self.updates.pane = Some(Pane::Menu);
                self.panel.focus = None;
                self.updates.focus = None;
                self.updates.opened = Some(Instant::now());
                self.request_updates();
            }
            (Some(Pane::Menu), Details(kind)) if self.updates.catalogue.contains_key(&kind) => {
                self.updates.pane = Some(Pane::Detail(kind));
                self.updates.offset = 0.;
                self.updates.max_offset = 0.;
                self.updates.opened = Some(Instant::now());
                self.updates.focus = Some(Close);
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
                actions.extend(self.updates.catalogue.keys().copied().map(Details));
                if self.updates.failed {
                    actions.push(Check)
                }
            }
            Pane::Detail(_) => actions.push(Close),
        }
        if actions.is_empty() {
            actions.push(Close);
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
mod tests {
    use super::*;
    use crate::ui::{Action, tests::temporary_ui};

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
        // Supply the worker results locally so this test never needs a network.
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
        data.get_mut(&Kind::Game).unwrap().tag = format!("v{}", updates::VERSION);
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
        #[cfg(target_os = "horizon")]
        ui.gamepad(clannad_remake::gamepad::Event::Scroll(-1.));
        #[cfg(not(target_os = "horizon"))]
        ui.key_pressed(&Key::Named(NamedKey::PageDown));
        assert!(ui.updates.offset > 0.);
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(!ui.updates.open());
        let _ = std::fs::remove_dir_all(path);
    }
}
