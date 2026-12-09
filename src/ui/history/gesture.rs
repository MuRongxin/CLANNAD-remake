//! Touch gestures (Switch). The patched winit reports the touch screen as the mouse, so a finger
//! is a left press, cursor moves and a left release. In Play a quick downward swipe opens the
//! backlog and a quick leftward swipe opens the pause menu; neither advances the text. In the
//! backlog a drag scrolls the list with the finger and keeps gliding after release; a drag is
//! never also a tap. Desktop mice keep the old behaviour (`Touch::enabled` is off there).
use super::*;
use std::time::Instant;

/// How far a swipe must travel, in canvas pixels.
const SWIPE_DISTANCE: f32 = 80.;
/// A swipe is a flick: slower strokes are ignored (but still do not advance the text).
const SWIPE_MS: u128 = 650;
/// The main axis must be this many times longer than the other one.
const AXIS_RATIO: f32 = 1.8;
/// Movement after which a backlog press becomes a drag (and stops being a tap).
const DRAG_SLOP: f32 = 14.;
/// Glide: velocity halves roughly every 225 ms, and a glide faster than this is "caught" by the
/// next touch instead of that touch pressing whatever is under it.
const GLIDE_DECAY_MS: f32 = 325.;
const GLIDE_MAX: f32 = 6.;
const GLIDE_STOP: f32 = 0.02;
const GLIDE_CATCH: f32 = 0.25;
/// A finger that rested this long before lifting does not fling.
const FLING_IDLE_MS: u128 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Swipe {
    Down,
    Left,
}

/// The swipe a finger stroke of `(dx, dy)` canvas pixels over `ms` milliseconds makes, if any.
pub(in crate::ui) fn classify(dx: f32, dy: f32, ms: u128) -> Option<Swipe> {
    if ms > SWIPE_MS {
        None
    } else if dy >= SWIPE_DISTANCE && dy >= AXIS_RATIO * dx.abs() {
        Some(Swipe::Down)
    } else if -dx >= SWIPE_DISTANCE && -dx >= AXIS_RATIO * dy.abs() {
        Some(Swipe::Left)
    } else {
        None
    }
}

struct Press {
    start: (f32, f32),
    at: Instant,
    /// The backlog's scroll position when this press started a possible drag.
    scroll: Option<f32>,
    /// The finger's y when the drag began following it.
    anchor: f32,
    dragged: bool,
    /// This press stopped a glide; its release presses nothing.
    caught: bool,
    last: (f32, Instant),
    /// Scroll velocity in canvas pixels per millisecond (positive towards later lines).
    velocity: f32,
}

pub(in crate::ui) struct Touch {
    pub(in crate::ui) enabled: bool,
    press: Option<Press>,
    velocity: f32,
}

impl Default for Touch {
    fn default() -> Self {
        Self {
            enabled: cfg!(target_os = "horizon"),
            press: None,
            velocity: 0.,
        }
    }
}

impl Touch {
    /// A new backlog keeps the setting but no press or glide from an earlier one.
    pub(super) fn fresh(&self) -> Self {
        Self {
            enabled: self.enabled,
            ..Self::default()
        }
    }
}

impl History {
    /// Continue a fling. Called every frame from `tick_navigation`.
    pub(super) fn tick_glide(&mut self, delta: u64) {
        if self.touch.press.is_some() || self.touch.velocity == 0. {
            return;
        }
        if self.languages_open {
            self.touch.velocity = 0.;
            return;
        }
        let dt = delta.min(50) as f32;
        let max = self.max_scroll();
        self.scroll_y += self.touch.velocity * dt;
        if self.scroll_y <= 0. || self.scroll_y >= max {
            self.scroll_y = self.scroll_y.clamp(0., max);
            self.touch.velocity = 0.;
            return;
        }
        self.touch.velocity *= (-dt / GLIDE_DECAY_MS).exp();
        if self.touch.velocity.abs() < GLIDE_STOP {
            self.touch.velocity = 0.;
        }
    }
    #[cfg(test)]
    pub(in crate::ui) fn gliding(&self) -> bool {
        self.touch.velocity != 0.
    }
}

impl Ui {
    /// Left press (a finger landing on the Switch).
    pub(in crate::ui) fn gesture_pressed(&mut self) {
        if !self.history.touch.enabled {
            return;
        }
        let backlog = self.view == View::History
            && self.menu.pointer_ready()
            && !self.history.languages_open
            && !self.history.rewinding();
        let touch = &mut self.history.touch;
        let caught = backlog && touch.velocity.abs() > GLIDE_CATCH;
        touch.velocity = 0.;
        let now = Instant::now();
        touch.press = Some(Press {
            start: self.cursor,
            at: now,
            scroll: backlog.then_some(self.history.scroll_y),
            anchor: self.cursor.1,
            dragged: false,
            caught,
            last: (self.cursor.1, now),
            velocity: 0.,
        });
    }

    /// Cursor move (the finger sliding). Scrolls the backlog once the press became a drag.
    pub(in crate::ui) fn gesture_moved(&mut self, pointer: (f32, f32)) {
        if pointer == (-1., -1.) {
            return;
        }
        let backlog = self.view == View::History && !self.history.languages_open;
        let max = self.history.max_scroll();
        let Some(p) = self.history.touch.press.as_mut() else {
            return;
        };
        let (dx, dy) = (pointer.0 - p.start.0, pointer.1 - p.start.1);
        if !p.dragged && dx * dx + dy * dy > DRAG_SLOP * DRAG_SLOP {
            p.dragged = true;
            p.anchor = pointer.1;
            p.last = (pointer.1, Instant::now());
            return;
        }
        let Some(from) = p.scroll.filter(|_| p.dragged && backlog) else {
            return;
        };
        let now = Instant::now();
        let ms = now.duration_since(p.last.1).as_secs_f32() * 1000.;
        if ms > 0.5 {
            let sample = -(pointer.1 - p.last.0) / ms;
            // Old samples matter less; a long pause resets the estimate.
            let keep = if ms > 100. { 0. } else { (-ms / 40.).exp() };
            p.velocity = sample * (1. - keep) + p.velocity * keep;
            p.last = (pointer.1, now);
        }
        self.history.scroll_y = (from - (pointer.1 - p.anchor)).clamp(0., max);
    }

    /// Left release. `Some(None)` swallows the release (a drag, a caught glide or a slow stroke
    /// in Play); `Some(Some(action))` replaces it with the swipe's action; `None` lets the usual
    /// tap/click handling run.
    pub(in crate::ui) fn gesture_released(&mut self) -> Option<Option<Action>> {
        let p = self.history.touch.press.take()?;
        if p.scroll.is_some() && self.view == View::History {
            if p.dragged {
                let fresh = p.last.1.elapsed().as_millis() <= FLING_IDLE_MS;
                self.history.touch.velocity = if fresh && !self.history.languages_open {
                    p.velocity.clamp(-GLIDE_MAX, GLIDE_MAX)
                } else {
                    0.
                };
                if self.history.touch.velocity.abs() < GLIDE_STOP {
                    self.history.touch.velocity = 0.;
                }
                return Some(None);
            }
            return p.caught.then_some(None);
        }
        if self.view != View::Play || !self.menu.pointer_ready() || self.inputs.edit.is_some() {
            return None;
        }
        let (dx, dy) = (self.cursor.0 - p.start.0, self.cursor.1 - p.start.1);
        match classify(dx, dy, p.at.elapsed().as_millis()) {
            Some(Swipe::Down) => Some(Some(Action::Open(View::History))),
            Some(Swipe::Left) => Some(Some(Action::Open(View::Pause))),
            // A stroke that travelled is not a tap, so it must not advance the text either.
            None if dx * dx + dy * dy > SWIPE_SLOP * SWIPE_SLOP => Some(None),
            None => None,
        }
    }
}

/// In Play, a stroke longer than this that is not a swipe is swallowed instead of advancing.
const SWIPE_SLOP: f32 = 32.;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipes_need_distance_one_axis_and_speed() {
        assert_eq!(classify(0., 120., 200), Some(Swipe::Down));
        assert_eq!(classify(-150., 20., 200), Some(Swipe::Left));
        assert_eq!(classify(0., 60., 200), None);
        assert_eq!(classify(-60., 0., 200), None);
        assert_eq!(classify(90., 100., 200), None);
        assert_eq!(classify(150., 0., 200), None);
        assert_eq!(classify(0., -150., 200), None);
        assert_eq!(classify(0., 150., 2000), None);
    }

    #[test]
    fn swipes_open_backlog_and_pause_without_advancing() {
        use winit::event::MouseButton;
        let (mut ui, dir) = crate::ui::tests::temporary_ui("touch-swipes");
        ui.perform(Action::Jump("hill.00640".into()));
        ui.history.touch.enabled = true;
        let node = ui.engine.node().id.clone();
        let cursor = ui.director.cursor();
        let stroke = |ui: &mut Ui, from: (f32, f32), to: (f32, f32)| {
            ui.pointer_moved(from);
            ui.mouse_pressed(MouseButton::Left);
            ui.pointer_moved(((from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5));
            ui.pointer_moved(to);
            ui.mouse_released(MouseButton::Left, &[]);
        };
        // A sideways drag that is not a swipe is swallowed.
        stroke(&mut ui, (600., 300.), (650., 360.));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.director.cursor(), cursor);
        stroke(&mut ui, (600., 200.), (610., 360.));
        assert_eq!(ui.view, View::History);
        assert_eq!(ui.engine.node().id, node);
        ui.history.touch.enabled = true;
        ui.perform(Action::CloseHistory);
        ui.menu.tick(2000, true);
        stroke(&mut ui, (1250., 400.), (1050., 410.));
        assert_eq!(ui.view, View::Pause);
        assert_eq!(ui.engine.node().id, node);
        assert_eq!(ui.director.cursor(), cursor);
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn glide_slows_down_and_stops_at_the_ends() {
        let mut h = History {
            height: 5000.,
            scroll_y: 1000.,
            ..Default::default()
        };
        h.touch.velocity = 2.;
        h.tick_glide(16);
        assert!(h.scroll_y > 1000.);
        let v = h.touch.velocity;
        assert!(v > 0. && v < 2.);
        for _ in 0..400 {
            h.tick_glide(16);
        }
        assert!(!h.gliding());
        let resting = h.scroll_y;
        assert!(resting < h.max_scroll());
        h.touch.velocity = -GLIDE_MAX;
        for _ in 0..400 {
            h.tick_glide(16);
        }
        assert!(h.scroll_y >= 0. && h.scroll_y < resting);
    }
}
