//! Touch gesture recognition shared by the mobile platforms.
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const TAP_SLOP: f32 = 16.;
const TWO_FINGER_TAP_TIME: Duration = Duration::from_millis(350);

pub enum Phase {
    Start,
    Move,
    End,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Other,
    Dialogue,
    Timeline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    Single,
    TwoFingers,
}

#[derive(Clone, Copy, Debug)]
pub struct Pinch {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub factor: f32,
}

#[derive(Default)]
pub struct Update {
    pub began: bool,
    pub suppress: bool,
    pub pinch: Option<Pinch>,
    pub tap: Option<Tap>,
}

struct Contact {
    origin: (f32, f32),
    position: (f32, f32),
    started: Instant,
    area: Area,
    can_tap: bool,
}

impl Contact {
    fn move_to(&mut self, p: (f32, f32), area: Area) {
        self.position = p;
        self.area = area;
        self.can_tap &=
            area == Area::Dialogue && (p.0 - self.origin.0).hypot(p.1 - self.origin.1) <= TAP_SLOP;
    }
}

#[derive(Default)]
pub struct Gestures {
    contacts: BTreeMap<u64, Contact>,
    pair: Option<([u64; 2], (f32, f32), f32)>,
    tap_started: Option<Instant>,
    captured: bool,
}

impl Gestures {
    pub fn has_contacts(&self) -> bool {
        !self.contacts.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn update(
        &mut self,
        id: u64,
        phase: Phase,
        p: (f32, f32),
        area: Area,
        now: Instant,
    ) -> Update {
        let mut out = Update {
            suppress: self.captured,
            ..Update::default()
        };
        match phase {
            Phase::Cancel => {
                self.clear();
                return out;
            }
            Phase::Start => {
                // A third contact, including a replacement after one lifts, is not a tap.
                self.tap_started = None;
                self.contacts.insert(
                    id,
                    Contact {
                        origin: p,
                        position: p,
                        started: now,
                        area,
                        can_tap: area == Area::Dialogue,
                    },
                );
            }
            Phase::Move | Phase::End => {
                let Some(contact) = self.contacts.get_mut(&id) else {
                    return out;
                };
                contact.move_to(p, area);
                let can_tap = contact.can_tap;
                if !can_tap {
                    self.tap_started = None;
                }
                if matches!(phase, Phase::End) {
                    self.contacts.remove(&id);
                    if self.pair.is_some_and(|(ids, _, _)| ids.contains(&id)) {
                        self.pair = None;
                    }
                    if self.contacts.is_empty() {
                        if self
                            .tap_started
                            .is_some_and(|start| now - start <= TWO_FINGER_TAP_TIME)
                        {
                            out.tap = Some(Tap::TwoFingers);
                        } else if can_tap && !self.captured {
                            out.tap = Some(Tap::Single);
                        }
                        self.clear();
                    }
                    return out;
                }
            }
        }
        if let Some((ids, previous, distance)) = self.pair {
            if ids.contains(&id) {
                let (center, next) = sample(
                    self.contacts[&ids[0]].position,
                    self.contacts[&ids[1]].position,
                );
                // Near-coincident contacts have no meaningful zoom ratio.
                if next >= 8. {
                    out.pinch = Some(Pinch {
                        from: previous,
                        to: center,
                        factor: next / distance,
                    });
                    self.pair = Some((ids, center, next));
                }
            }
        } else if !self.captured && self.contacts.len() == 2 {
            let mut contacts = self.contacts.iter();
            let (&a, first) = contacts.next().unwrap();
            let (&b, second) = contacts.next().unwrap();
            let (center, distance) = sample(first.position, second.position);
            match (first.area, second.area) {
                (Area::Timeline, Area::Timeline) if distance >= 8. => {
                    self.pair = Some(([a, b], center, distance));
                }
                (Area::Dialogue, Area::Dialogue) => {
                    self.tap_started = (first.can_tap && second.can_tap)
                        .then(|| first.started.min(second.started));
                }
                _ => return out,
            }
            self.captured = true;
            out.began = true;
            out.suppress = true;
        }
        out
    }
}

fn sample(a: (f32, f32), b: (f32, f32)) -> ((f32, f32), f32) {
    (
        ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5),
        (a.0 - b.0).hypot(a.1 - b.1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinch(g: &mut Gestures, id: u64, phase: Phase, p: (f32, f32), eligible: bool) -> Update {
        let area = if eligible {
            Area::Timeline
        } else {
            Area::Other
        };
        g.update(id, phase, p, area, Instant::now())
    }

    #[test]
    fn tracks_scale_and_centroid_across_separate_pointer_events() {
        let mut g = Gestures::default();
        assert!(!pinch(&mut g, 7, Phase::Start, (100., 200.), true).suppress);
        assert!(pinch(&mut g, 3, Phase::Start, (200., 200.), true).began);
        let a = pinch(&mut g, 7, Phase::Move, (50., 220.), true)
            .pinch
            .unwrap();
        let b = pinch(&mut g, 3, Phase::Move, (250., 220.), true)
            .pinch
            .unwrap();
        assert!((a.factor * b.factor - 2.).abs() < 0.001);
        assert_eq!(a.from, (150., 200.));
        assert_eq!(b.to, (150., 220.));
    }
    #[test]
    fn suppresses_clicks_until_every_finger_is_lifted() {
        let mut g = Gestures::default();
        pinch(&mut g, 1, Phase::Start, (0., 0.), true);
        pinch(&mut g, 2, Phase::Start, (100., 0.), true);
        assert!(pinch(&mut g, 1, Phase::End, (0., 0.), true).suppress);
        let move_one = pinch(&mut g, 2, Phase::Move, (120., 0.), true);
        assert!(move_one.suppress && move_one.pinch.is_none());
        assert!(pinch(&mut g, 2, Phase::End, (120., 0.), true).suppress);
        assert!(!pinch(&mut g, 3, Phase::Start, (0., 0.), true).suppress);
    }
    #[test]
    fn extra_fingers_do_not_replace_captured_pair() {
        let mut g = Gestures::default();
        pinch(&mut g, 8, Phase::Start, (0., 0.), true);
        pinch(&mut g, 9, Phase::Start, (100., 0.), true);
        assert!(
            pinch(&mut g, 1, Phase::Start, (500., 0.), true)
                .pinch
                .is_none()
        );
        assert!(
            pinch(&mut g, 1, Phase::Move, (800., 0.), true)
                .pinch
                .is_none()
        );
        assert_eq!(
            pinch(&mut g, 9, Phase::Move, (200., 0.), true)
                .pinch
                .unwrap()
                .factor,
            2.
        );
        pinch(&mut g, 9, Phase::End, (200., 0.), true);
        assert!(
            pinch(&mut g, 8, Phase::Move, (10., 0.), true)
                .pinch
                .is_none()
        );
    }
    #[test]
    fn excludes_controls_and_cancel_resets_ownership() {
        let mut g = Gestures::default();
        pinch(&mut g, 1, Phase::Start, (0., 0.), true);
        assert!(!pinch(&mut g, 2, Phase::Start, (100., 0.), false).suppress);
        assert!(pinch(&mut g, 2, Phase::Move, (100., 100.), true).began);
        assert!(pinch(&mut g, 1, Phase::Cancel, (0., 0.), true).suppress);
        assert!(!pinch(&mut g, 3, Phase::Start, (100., 0.), true).suppress);
        assert!(!pinch(&mut g, 4, Phase::Start, (101., 0.), true).suppress);
        assert!(pinch(&mut g, 4, Phase::Move, (150., 0.), true).began);
    }

    #[test]
    fn play_tap_emits_once_after_both_fingers_lift() {
        let mut g = Gestures::default();
        let start = Instant::now();
        let a = (30., 40.);
        let b = (150., 130.);
        assert!(!g.update(1, Phase::Start, a, Area::Dialogue, start).suppress);
        let second = g.update(2, Phase::Start, b, Area::Dialogue, start);
        assert!(second.began && second.suppress && second.pinch.is_none());
        let first_up = g.update(2, Phase::End, b, Area::Dialogue, start);
        assert!(first_up.suppress && first_up.tap.is_none());
        let last_up = g.update(1, Phase::End, a, Area::Dialogue, start);
        assert!(last_up.suppress);
        assert_eq!(last_up.tap, Some(Tap::TwoFingers));
        g.update(3, Phase::Start, b, Area::Dialogue, start);
        assert_eq!(
            g.update(3, Phase::End, b, Area::Dialogue, start).tap,
            Some(Tap::Single)
        );
    }

    #[test]
    fn play_tap_rejects_drag_hold_extra_contact_and_cancel() {
        let start = Instant::now();
        let a = (30., 40.);
        let b = (150., 130.);
        for (phase, id, point, elapsed) in [
            (Phase::Move, 2, (180., 130.), 40),
            (Phase::Move, 2, b, 400),
            (Phase::Start, 3, (180., 130.), 40),
            (Phase::Cancel, 2, b, 40),
        ] {
            let mut g = Gestures::default();
            g.update(1, Phase::Start, a, Area::Dialogue, start);
            g.update(2, Phase::Start, b, Area::Dialogue, start);
            let now = start + Duration::from_millis(elapsed);
            assert!(g.update(id, phase, point, Area::Dialogue, now).suppress);
            assert!(
                g.update(2, Phase::End, b, Area::Dialogue, now)
                    .tap
                    .is_none()
            );
            assert!(
                g.update(1, Phase::End, a, Area::Dialogue, now)
                    .tap
                    .is_none()
            );
            assert!(
                g.update(3, Phase::End, point, Area::Dialogue, now)
                    .tap
                    .is_none()
            );
        }
        let mut g = Gestures::default();
        g.update(1, Phase::Start, a, Area::Dialogue, start);
        assert!(
            g.update(1, Phase::End, b, Area::Dialogue, start)
                .tap
                .is_none()
        );
    }
}
