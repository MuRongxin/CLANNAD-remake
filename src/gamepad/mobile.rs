//! GameController supplies physical input. Use the same repeat and focus rules as desktop.
use super::{Button, Config, Device, Direction, Event, Family, Mapper, Sample};
use std::time::Instant;

pub struct Mobile {
    mapper: Mapper,
    device: Option<Device>,
    started: Instant,
    config: Config,
}
impl Default for Mobile {
    fn default() -> Self {
        Self {
            mapper: Mapper::default(),
            device: None,
            started: Instant::now(),
            config: Config::default(),
        }
    }
}

impl Mobile {
    pub fn suspend(&mut self) {
        self.mapper.quarantine();
    }

    #[cfg(target_os = "ios")]
    pub fn poll(&mut self, config: &Config) -> Vec<Event> {
        unsafe extern "C" {
            fn clannad_ios_gamepad(buttons: *mut u32, axes: *mut f32) -> u32;
        }
        let mut buttons = 0;
        let mut axes = [0.; 4];
        // Called on the UIKit event loop. The native host only writes these outputs.
        let id = unsafe { clannad_ios_gamepad(&mut buttons, axes.as_mut_ptr()) };
        self.update(config, id, buttons, axes)
    }

    fn update(
        &mut self,
        config: &Config,
        id: u32,
        mask: u32,
        [x, y, rx, ry]: [f32; 4],
    ) -> Vec<Event> {
        let mut output = Vec::new();
        if self.config != *config {
            self.config = config.clone();
            self.suspend();
            output.push(Event::Reset);
        }
        if self.device.as_ref().is_some_and(|pad| pad.id != id) {
            let pad = self.device.take().unwrap();
            self.mapper.remove(pad.id);
            output.push(Event::Disconnected(pad));
        }
        if id == 0 {
            return output;
        }
        let device = self.device.get_or_insert_with(|| {
            let pad = Device {
                id,
                name: "iOS 手柄".into(),
                family: Family::Generic,
            };
            output.push(Event::Connected(pad.clone()));
            pad
        });
        if !config.enabled {
            return output;
        }

        // The first twelve bits follow Button::ALL, then Up, Down, Left and Right.
        let buttons = Button::ALL
            .into_iter()
            .enumerate()
            .filter_map(|(i, button)| (mask & (1 << i) != 0).then_some(button))
            .collect();
        let direction = [
            Direction::Up,
            Direction::Down,
            Direction::Left,
            Direction::Right,
        ]
        .into_iter()
        .enumerate()
        .find_map(|(i, direction)| (mask & (1 << (12 + i)) != 0).then_some(direction))
        .or_else(|| {
            if x.hypot(y) <= config.deadzone {
                None
            } else if x.abs() > y.abs() {
                Some(if x < 0. {
                    Direction::Left
                } else {
                    Direction::Right
                })
            } else {
                Some(if y > 0. {
                    Direction::Up
                } else {
                    Direction::Down
                })
            }
        });
        let scroll = |v: f32| {
            (v.abs() - config.deadzone).max(0.) / (1. - config.deadzone)
                * v.signum()
                * config.scroll_speed
        };
        let sample = Sample {
            buttons,
            direction,
            scroll: (scroll(rx), scroll(ry)),
        };
        output.extend(self.mapper.frame(
            vec![(device.clone(), sample)],
            self.started.elapsed().as_millis() as u64,
        ));
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ios_pad_maps_axes_and_requires_release_after_resume() {
        let config = Config::default();
        let mut pad = Mobile::default();
        let events = pad.update(&config, 1, 1, [0., 0.8, 0., 0.]);
        assert!(events.iter().any(|e| matches!(
            e,
            Event::Button {
                button: Button::South,
                pressed: true,
                ..
            }
        )));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Navigate(Direction::Up)))
        );
        pad.suspend();
        assert!(pad.update(&config, 1, 1, [0.; 4]).is_empty());
        assert!(pad.update(&config, 1, 0, [0.; 4]).is_empty());
        assert!(
            pad.update(&config, 1, 1 << 14, [0.; 4])
                .iter()
                .any(|e| matches!(e, Event::Navigate(Direction::Left)))
        );
        assert!(matches!(
            pad.update(&config, 0, 0, [0.; 4]).as_slice(),
            [Event::Disconnected(_)]
        ));
    }
}
