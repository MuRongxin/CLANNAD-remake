//! Sliders are real range controls. Convert the game's fractional gains to
//! percentages, and keep raw units for point sizes, seconds and RGB channels.
use super::{Action, Node, Page, Rect, Request, Role, Signal, Target, Ui, settings};
use crate::ui::settings_input::SliderTarget;
use accesskit::{ActionData, ActionRequest};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Range {
    Setting(SliderTarget),
    Seek,
    Volume,
}

impl Range {
    fn factor(self) -> f32 {
        match self {
            Self::Setting(
                SliderTarget::Opacity
                | SliderTarget::Audio(_)
                | SliderTarget::Duck
                | SliderTarget::Character(_),
            ) => 100.,
            _ => 1.,
        }
    }

    fn values(self, ui: &Ui) -> (f32, f32, f32, f32) {
        match self {
            Self::Setting(target) => {
                let (min, max, step) = Ui::slider_range(target);
                let scale = self.factor();
                (
                    ui.slider_value(target) * scale,
                    min * scale,
                    max * scale,
                    step * scale,
                )
            }
            Self::Seek | Self::Volume => {
                let (current, max, _) = ui.music_room.reader_player(self == Self::Seek);
                (current, 0., max, 5.)
            }
        }
    }

    pub(super) fn show(self, page: &mut Page, ui: &Ui, rect: Rect, focused: bool) {
        let (current, min, max, step) = self.values(ui);
        if max <= min {
            return;
        }
        let mut node = Node::new(Role::Slider);
        let label = match self {
            Self::Setting(t) => settings::slider_name(t),
            Self::Seek => "播放进度，秒".into(),
            Self::Volume => "播放器音量".into(),
        };
        let value = if self == Self::Seek {
            format!("{} 分 {} 秒", current as u64 / 60, current as u64 % 60)
        } else if self.factor() == 100. || self == Self::Volume {
            format!("{current:.0}%")
        } else {
            format!("{current:.0}")
        };
        node.set_label(label);
        node.set_value(value);
        node.set_numeric_value(current.round().clamp(min, max) as f64);
        node.set_min_numeric_value(min as f64);
        node.set_max_numeric_value(max as f64);
        node.set_numeric_value_step(step as f64);
        node.set_bounds(page.bounds(rect));
        for action in [
            Request::Focus,
            Request::SetValue,
            Request::Increment,
            Request::Decrement,
        ] {
            node.add_action(action);
        }
        page.items.push(super::Item {
            key: format!("slider:{self:?}"),
            node,
            target: Some(Target::Range(self)),
            focused,
        });
    }

    pub(super) fn adjust(self, ui: &mut Ui, request: &ActionRequest) -> Signal {
        let (current, min, max, step) = self.values(ui);
        let next = match (&request.action, &request.data) {
            (Request::Increment, _) => current + step,
            (Request::Decrement, _) => current - step,
            (Request::SetValue, Some(ActionData::NumericValue(value))) if value.is_finite() => {
                *value as f32
            }
            _ => return Signal::None,
        }
        .clamp(min, max);
        match self {
            Self::Setting(target) => ui.perform(Action::Setting(Ui::slider_change(
                target,
                (next - current) / self.factor(),
            ))),
            Self::Seek | Self::Volume => {
                ui.adjust_player(self == Self::Seek, next);
                Signal::None
            }
        }
    }
}
