//! Two-contact gesture ownership, independent of Android's event delivery order.
use std::collections::BTreeMap;

pub enum Phase {
    Start,
    Move,
    End,
    Cancel,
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
}

#[derive(Default)]
pub struct Gestures {
    contacts: BTreeMap<u64, ((f32, f32), bool)>,
    pair: Option<([u64; 2], (f32, f32), f32)>,
    captured: bool,
}

impl Gestures {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, id: u64, phase: Phase, p: (f32, f32), eligible: bool) -> Update {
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
                self.contacts.insert(id, (p, eligible));
            }
            Phase::Move => {
                if let Some(contact) = self.contacts.get_mut(&id) {
                    *contact = (p, eligible);
                }
            }
            Phase::End => {
                self.contacts.remove(&id);
                if self.pair.is_some_and(|(ids, _, _)| ids.contains(&id)) {
                    self.pair = None;
                }
                if self.contacts.is_empty() {
                    self.clear();
                }
                return out;
            }
        }
        if let Some((ids, previous, distance)) = self.pair {
            if ids.contains(&id) {
                let (center, next) = sample(self.contacts[&ids[0]].0, self.contacts[&ids[1]].0);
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
            let (&a, &(pa, ea)) = contacts.next().unwrap();
            let (&b, &(pb, eb)) = contacts.next().unwrap();
            let (center, distance) = sample(pa, pb);
            if ea && eb && distance >= 8. {
                self.pair = Some(([a, b], center, distance));
                self.captured = true;
                out.began = true;
                out.suppress = true;
            }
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
    #[test]
    fn tracks_scale_and_centroid_across_separate_pointer_events() {
        let mut g = Gestures::default();
        assert!(!g.update(7, Phase::Start, (100., 200.), true).suppress);
        assert!(g.update(3, Phase::Start, (200., 200.), true).began);
        let a = g.update(7, Phase::Move, (50., 220.), true).pinch.unwrap();
        let b = g.update(3, Phase::Move, (250., 220.), true).pinch.unwrap();
        assert!((a.factor * b.factor - 2.).abs() < 0.001);
        assert_eq!(a.from, (150., 200.));
        assert_eq!(b.to, (150., 220.));
    }
    #[test]
    fn suppresses_clicks_until_every_finger_is_lifted() {
        let mut g = Gestures::default();
        g.update(1, Phase::Start, (0., 0.), true);
        g.update(2, Phase::Start, (100., 0.), true);
        assert!(g.update(1, Phase::End, (0., 0.), true).suppress);
        let move_one = g.update(2, Phase::Move, (120., 0.), true);
        assert!(move_one.suppress && move_one.pinch.is_none());
        assert!(g.update(2, Phase::End, (120., 0.), true).suppress);
        assert!(!g.update(3, Phase::Start, (0., 0.), true).suppress);
    }
    #[test]
    fn extra_fingers_do_not_replace_captured_pair() {
        let mut g = Gestures::default();
        g.update(8, Phase::Start, (0., 0.), true);
        g.update(9, Phase::Start, (100., 0.), true);
        assert!(g.update(1, Phase::Start, (500., 0.), true).pinch.is_none());
        assert!(g.update(1, Phase::Move, (800., 0.), true).pinch.is_none());
        assert_eq!(
            g.update(9, Phase::Move, (200., 0.), true)
                .pinch
                .unwrap()
                .factor,
            2.
        );
        g.update(9, Phase::End, (200., 0.), true);
        assert!(g.update(8, Phase::Move, (10., 0.), true).pinch.is_none());
    }
    #[test]
    fn excludes_controls_and_cancel_resets_ownership() {
        let mut g = Gestures::default();
        g.update(1, Phase::Start, (0., 0.), true);
        assert!(!g.update(2, Phase::Start, (100., 0.), false).suppress);
        assert!(g.update(2, Phase::Move, (100., 100.), true).began);
        assert!(g.update(1, Phase::Cancel, (0., 0.), true).suppress);
        assert!(!g.update(3, Phase::Start, (100., 0.), true).suppress);
        assert!(!g.update(4, Phase::Start, (101., 0.), true).suppress);
        assert!(g.update(4, Phase::Move, (150., 0.), true).began);
    }
}
