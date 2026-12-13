//! NativeActivity delivers face/shoulder buttons as Android physical key codes.
use super::{Button, Config, Device, Direction, Event, Family};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use winit::keyboard::{Key, NamedKey};

static DISCONNECTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_gamepadRemoved(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    DISCONNECTED.store(true, Ordering::Release);
}

pub fn android_button(code: u32) -> Option<Button> {
    Some(match code {
        96 => Button::South,
        97 => Button::East,
        99 => Button::West,
        100 => Button::North,
        102 => Button::LeftShoulder,
        103 => Button::RightShoulder,
        104 => Button::LeftTrigger,
        105 => Button::RightTrigger,
        106 => Button::LeftStick,
        107 => Button::RightStick,
        108 => Button::Menu,
        109 => Button::View,
        _ => return None,
    })
}

pub fn android_direction(key: &Key) -> Option<Direction> {
    Some(match key {
        Key::Named(NamedKey::ArrowUp) => Direction::Up,
        Key::Named(NamedKey::ArrowDown) => Direction::Down,
        Key::Named(NamedKey::ArrowLeft) => Direction::Left,
        Key::Named(NamedKey::ArrowRight) => Direction::Right,
        _ => return None,
    })
}

// NativeActivity receives no release event if the controller is unplugged mid-press.
#[derive(Default)]
pub struct Mobile {
    active: Option<winit::event::DeviceId>,
    pressed: BTreeSet<Button>,
}

fn device() -> Device {
    Device {
        id: 1,
        name: "Android 手柄".into(),
        family: Family::Generic,
    }
}

impl Mobile {
    pub fn suspend(&mut self) {
        self.pressed.clear();
    }
    pub fn in_use(&self, id: winit::event::DeviceId) -> bool {
        self.active == Some(id)
    }
    pub fn reader_axis(&self, touch: &winit::event::Touch, finger_down: bool) -> bool {
        !finger_down
            && touch.phase == winit::event::TouchPhase::Moved
            && self.in_use(touch.device_id)
            && touch.location.x.abs() <= 1.0
            && touch.location.y.abs() <= 1.0
    }

    // Winit exposes both D-pad and keyboard arrows as NamedKey. Only reclaim
    // the controller UI after an actual gamepad button identified this device.
    pub fn navigation(&self, id: winit::event::DeviceId, key: &Key) -> Option<[Event; 2]> {
        if !self.in_use(id) {
            return None;
        }
        Some([
            Event::Active(device()),
            Event::Navigate(android_direction(key)?),
        ])
    }
    pub fn disconnected(&mut self) -> Option<Event> {
        if DISCONNECTED.swap(false, Ordering::AcqRel) && self.active.take().is_some() {
            self.suspend();
            return Some(Event::Disconnected(device()));
        }
        None
    }

    pub fn button(
        &mut self,
        id: winit::event::DeviceId,
        button: Button,
        pressed: bool,
        config: &Config,
    ) -> Vec<Event> {
        let mut output = Vec::new();
        if !config.enabled {
            return output;
        }
        if pressed {
            if self.active != Some(id) {
                if self.active.is_some() {
                    self.suspend();
                    output.push(Event::Reset);
                } else {
                    output.push(Event::Connected(device()));
                }
                self.active = Some(id);
            }
            if !self.pressed.insert(button) {
                return output;
            }
            output.push(Event::Active(device()));
        } else if !self.in_use(id) || !self.pressed.remove(&button) {
            return output;
        }
        output.push(Event::Button {
            id: 1,
            button,
            pressed,
        });
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reader_ignores_touch_drags_even_with_a_controller() {
        use winit::event::{DeviceId, Touch, TouchPhase};
        let mut pad = Mobile::default();
        let mut event = Touch {
            device_id: DeviceId::dummy(), phase: TouchPhase::Moved,
            location: (0.0, 0.9).into(), force: None, id: 0,
        };
        assert!(!pad.reader_axis(&event, false));
        pad.button(event.device_id, Button::South, true, &Config::default());
        assert!(pad.reader_axis(&event, false));
        assert!(!pad.reader_axis(&event, true));
        event.location = (200., 120.).into();
        assert!(!pad.reader_axis(&event, false));
        event.location = (0., 1.).into();
        event.phase = TouchPhase::Started;
        assert!(!pad.reader_axis(&event, false));
    }

    #[test]
    fn android_gamepad_buttons_are_distinct_and_release_once() {
        let keys: BTreeSet<_> = (96..=109).filter_map(android_button).collect();
        assert_eq!(keys, Button::ALL.into_iter().collect());
        assert_eq!(android_button(4), None);
        assert_eq!(
            android_direction(&Key::Named(NamedKey::ArrowUp)),
            Some(Direction::Up)
        );
        let mut pad = Mobile::default();
        let id = winit::event::DeviceId::dummy();
        let config = Config::default();
        let up = Key::Named(NamedKey::ArrowUp);
        assert!(pad.navigation(id, &up).is_none());
        let skip = Button::RightTrigger;
        assert!(matches!(
            pad.button(id, skip, true, &config).last(),
            Some(Event::Button { pressed: true, .. })
        ));
        assert!(matches!(
            pad.navigation(id, &up),
            Some([Event::Active(_), Event::Navigate(Direction::Up)])
        ));
        assert!(pad.navigation(id, &Key::Named(NamedKey::Enter)).is_none());
        assert!(pad.button(id, skip, true, &config).is_empty());
        assert!(matches!(
            pad.button(id, skip, false, &config).last(),
            Some(Event::Button { pressed: false, .. })
        ));
        assert!(pad.button(id, skip, false, &config).is_empty());
        pad.button(id, skip, true, &config);
        DISCONNECTED.store(true, Ordering::Release);
        assert!(matches!(pad.disconnected(), Some(Event::Disconnected(_))));
        assert!(pad.disconnected().is_none());
        assert!(!pad.in_use(id));
        assert!(pad.navigation(id, &up).is_none());
    }
}
