//! PC controller actions and input presentation, independent of keyboard bindings.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
mod desktop;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub use desktop::Desktop;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    South,
    East,
    West,
    North,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    Menu,
    View,
    LeftStick,
    RightStick,
}
impl Button {
    pub const ALL: [Self; 12] = [
        Self::South,
        Self::East,
        Self::West,
        Self::North,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftTrigger,
        Self::RightTrigger,
        Self::Menu,
        Self::View,
        Self::LeftStick,
        Self::RightStick,
    ];
    pub fn label(self, family: Family) -> &'static str {
        use Button::*;
        match (self, family) {
            (South, Family::PlayStation) => "×",
            (East, Family::PlayStation) => "○",
            (West, Family::PlayStation) => "□",
            (North, Family::PlayStation) => "△",
            (LeftShoulder, Family::PlayStation) => "L1",
            (RightShoulder, Family::PlayStation) => "R1",
            (LeftTrigger, Family::PlayStation) => "L2",
            (RightTrigger, Family::PlayStation) => "R2",
            (Menu, Family::PlayStation) => "Options",
            (View, Family::PlayStation) => "Share",
            (South, Family::Nintendo) => "B",
            (East, Family::Nintendo) => "A",
            (West, Family::Nintendo) => "Y",
            (North, Family::Nintendo) => "X",
            (LeftShoulder, Family::Nintendo) => "L",
            (RightShoulder, Family::Nintendo) => "R",
            (LeftTrigger, Family::Nintendo) => "ZL",
            (RightTrigger, Family::Nintendo) => "ZR",
            (Menu, Family::Nintendo) => "+",
            (View, Family::Nintendo) => "−",
            (South, _) => "A",
            (East, _) => "B",
            (West, _) => "X",
            (North, _) => "Y",
            (LeftShoulder, _) => "LB",
            (RightShoulder, _) => "RB",
            (LeftTrigger, _) => "LT",
            (RightTrigger, _) => "RT",
            (Menu, _) => "Menu",
            (View, _) => "View",
            (LeftStick, _) => "L3",
            (RightStick, _) => "R3",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
    Generic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Confirm,
    Cancel,
    Hide,
    Auto,
    Backlog,
    Replay,
    Rollback,
    Skip,
    Pause,
    QuickSave,
}
impl Action {
    pub const ALL: [Self; 10] = [
        Self::Confirm,
        Self::Cancel,
        Self::Hide,
        Self::Auto,
        Self::Backlog,
        Self::Replay,
        Self::Rollback,
        Self::Skip,
        Self::Pause,
        Self::QuickSave,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::Confirm => "推进 / 确认",
            Self::Cancel => "返回 / 取消",
            Self::Hide => "隐藏对话框",
            Self::Auto => "自动阅读",
            Self::Backlog => "历史记录",
            Self::Replay => "重听语音",
            Self::Rollback => "回看上一句",
            Self::Skip => "按住快进",
            Self::Pause => "暂停菜单",
            Self::QuickSave => "快速存档",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub bindings: BTreeMap<Action, Button>,
    pub deadzone: f32,
    pub scroll_speed: f32,
    pub enabled: bool,
    pub icon_family: Option<Family>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            bindings: Action::ALL.into_iter().zip(Button::ALL).collect(),
            deadzone: 0.24,
            scroll_speed: 10.,
            enabled: true,
            icon_family: None,
        }
    }
}
impl Config {
    pub fn normalize(&mut self) {
        self.deadzone = if self.deadzone.is_finite() {
            self.deadzone.clamp(0.1, 0.6)
        } else {
            0.24
        };
        self.scroll_speed = if self.scroll_speed.is_finite() {
            self.scroll_speed.clamp(2., 30.)
        } else {
            10.
        };
        let defaults = Self::default();
        let mut used = BTreeSet::new();
        for action in Action::ALL {
            let mut button = self
                .bindings
                .get(&action)
                .copied()
                .unwrap_or(defaults.bindings[&action]);
            if used.contains(&button) {
                button = *Button::ALL.iter().find(|b| !used.contains(*b)).unwrap();
            }
            self.bindings.insert(action, button);
            used.insert(button);
        }
    }
    pub fn owner(&self, button: Button) -> Option<Action> {
        self.bindings
            .iter()
            .find_map(|(&action, &key)| (key == button).then_some(action))
    }
    /// Swap instead of unbinding an essential action.
    pub fn assign(&mut self, action: Action, button: Button) {
        let old = self.bindings[&action];
        if let Some(other) = self.owner(button) {
            self.bindings.insert(other, old);
        }
        self.bindings.insert(action, button);
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub family: Family,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}
#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub buttons: BTreeSet<Button>,
    pub direction: Option<Direction>,
    pub scroll: (f32, f32),
}
#[derive(Clone, Debug)]
pub enum Event {
    Connected(Device),
    Disconnected(Device),
    Active(Device),
    Reset,
    Button {
        id: u32,
        button: Button,
        pressed: bool,
    },
    Navigate(Direction),
    Scroll(f32, f32),
}
#[derive(Default)]
struct Previous {
    buttons: BTreeSet<Button>,
    direction: Option<Direction>,
    next_repeat: u64,
    scroll_active: bool,
    quarantined: bool,
}
pub struct Mapper {
    previous: BTreeMap<u32, Previous>,
    focused: bool,
    last_tick: u64,
}
impl Default for Mapper {
    fn default() -> Self {
        Self {
            previous: BTreeMap::new(),
            focused: true,
            last_tick: 0,
        }
    }
}
impl Mapper {
    pub fn remove(&mut self, id: u32) {
        self.previous.remove(&id);
    }
    pub fn focus(&mut self, focused: bool) {
        self.focused = focused;
        for state in self.previous.values_mut() {
            state.quarantined = true;
            state.direction = None;
        }
    }
    pub fn quarantine(&mut self) {
        for state in self.previous.values_mut() {
            state.quarantined = true;
        }
    }
    pub fn frame(&mut self, devices: Vec<(Device, Sample)>, now: u64) -> Vec<Event> {
        let dt = (now.saturating_sub(self.last_tick) as f32 / 1000.).min(0.1);
        self.last_tick = now;
        let mut events = Vec::new();
        for (device, sample) in devices {
            let state = self.previous.entry(device.id).or_default();
            let scroll_active = sample.scroll.0 != 0. || sample.scroll.1 != 0.;
            if !self.focused || state.quarantined {
                state.quarantined = !self.focused
                    || !sample.buttons.is_empty()
                    || sample.direction.is_some()
                    || scroll_active;
                state.buttons = sample.buttons;
                state.direction = None;
                state.scroll_active = false;
                continue;
            }
            let pressed: Vec<_> = sample.buttons.difference(&state.buttons).copied().collect();
            let released: Vec<_> = state.buttons.difference(&sample.buttons).copied().collect();
            let navigate = sample.direction.is_some()
                && (sample.direction != state.direction || now >= state.next_repeat);
            if !pressed.is_empty() || navigate || (scroll_active && !state.scroll_active) {
                events.push(Event::Active(device.clone()));
            }
            for button in released {
                events.push(Event::Button {
                    id: device.id,
                    button,
                    pressed: false,
                });
            }
            for button in pressed {
                events.push(Event::Button {
                    id: device.id,
                    button,
                    pressed: true,
                });
            }
            if navigate {
                events.push(Event::Navigate(sample.direction.unwrap()));
                state.next_repeat = now
                    + if sample.direction != state.direction {
                        350
                    } else {
                        100
                    };
            }
            if scroll_active {
                events.push(Event::Scroll(sample.scroll.0 * dt, sample.scroll.1 * dt));
            }
            state.buttons = sample.buttons;
            state.direction = sample.direction;
            state.scroll_active = scroll_active;
        }
        events
    }
}
/// UI hints follow genuine input; the configuration being edited has its own lock.
#[derive(Clone, Debug, Default)]
pub struct Presentation {
    pub gamepad: bool,
    mouse_anchor: Option<(f32, f32)>,
    last_pointer: Option<(f32, f32)>,
}
impl Presentation {
    pub fn pad(&mut self) {
        self.gamepad = true;
    }
    pub fn keyboard_mouse(&mut self) {
        self.gamepad = false;
    }
    pub fn last_pointer(&self) -> Option<(f32, f32)> {
        self.last_pointer
    }
    pub fn pointer(&mut self, point: (f32, f32)) -> bool {
        // Full-bleed menus extend beyond the 1280x720 stage. Negative
        // logical coordinates are valid except for the CursorLeft sentinel.
        if point == (-1., -1.) {
            return !self.gamepad;
        }
        self.last_pointer = Some(point);
        if !self.gamepad {
            self.mouse_anchor = Some(point);
            return true;
        }
        let Some(anchor) = self.mouse_anchor else {
            self.mouse_anchor = Some(point);
            return false;
        };
        if (point.0 - anchor.0).hypot(point.1 - anchor.1) < 6. {
            return false;
        }
        self.mouse_anchor = Some(point);
        self.gamepad = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn device() -> Device {
        Device {
            id: 7,
            name: "Test pad".into(),
            family: Family::Xbox,
        }
    }
    fn sample(buttons: &[Button]) -> Sample {
        Sample {
            buttons: buttons.iter().copied().collect(),
            ..Default::default()
        }
    }
    #[test]
    fn remapping_swaps_and_damaged_config_preserves_all_actions() {
        let mut cfg = Config::default();
        cfg.assign(Action::Confirm, Button::North);
        assert_eq!(cfg.owner(Button::South), Some(Action::Auto));
        for value in cfg.bindings.values_mut() {
            *value = Button::South;
        }
        cfg.deadzone = f32::NAN;
        cfg.normalize();
        assert_eq!(
            cfg.bindings.values().collect::<BTreeSet<_>>().len(),
            Action::ALL.len()
        );
        assert_eq!(cfg.deadzone, 0.24);
    }
    #[test]
    fn confirm_is_edge_triggered_navigation_repeats_and_focus_requires_release() {
        let mut mapper = Mapper::default();
        let held = sample(&[Button::South]);
        assert!(
            mapper
                .frame(vec![(device(), held.clone())], 1)
                .iter()
                .any(|e| matches!(e, Event::Button { pressed: true, .. }))
        );
        assert!(mapper.frame(vec![(device(), held.clone())], 500).is_empty());
        mapper.focus(false);
        mapper.frame(vec![(device(), held.clone())], 510);
        mapper.focus(true);
        assert!(mapper.frame(vec![(device(), held.clone())], 600).is_empty());
        mapper.frame(vec![(device(), Sample::default())], 700);
        assert!(
            mapper
                .frame(vec![(device(), held)], 710)
                .iter()
                .any(|e| matches!(e, Event::Button { pressed: true, .. }))
        );
        let nav = Sample {
            direction: Some(Direction::Down),
            ..Default::default()
        };
        mapper.frame(vec![(device(), nav.clone())], 1000);
        assert!(mapper.frame(vec![(device(), nav.clone())], 1200).is_empty());
        assert!(
            mapper
                .frame(vec![(device(), nav)], 1350)
                .iter()
                .any(|e| matches!(e, Event::Navigate(Direction::Down)))
        );
    }
    #[test]
    fn full_bleed_controls_keep_the_pointer_outside_the_logical_stage() {
        let mut p = Presentation::default();
        p.pointer((640., 360.));
        for point in [(640., -70.), (-90., 320.)] {
            assert!(p.pointer(point));
            p.pointer((-1., -1.));
            assert_eq!(p.last_pointer(), Some(point));
        }
    }

    #[test]
    fn mouse_jitter_does_not_steal_controller_hints() {
        let mut p = Presentation::default();
        p.pointer((100., 100.));
        p.pad();
        assert!(!p.pointer((102., 103.)));
        assert!(p.gamepad);
        assert!(p.pointer((107., 100.)));
        assert!(!p.gamepad);
    }
}
