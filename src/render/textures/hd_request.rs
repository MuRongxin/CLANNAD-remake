//! One in-flight request, including while the worker acknowledges cancellation.
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct HdKey {
    pub entry: usize,
    pub edge: u32,
}

pub(super) struct Pending {
    key: HdKey,
    cancelled: Arc<AtomicBool>,
}

impl Pending {
    pub fn new(key: HdKey) -> Self {
        Self {
            key,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn token(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }

    pub fn update(&self, active: &HashSet<HdKey>, fast_forward: bool) {
        if fast_forward || !active.contains(&self.key) {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub fn accepts(&self, key: HdKey) -> bool {
        self.key == key && !self.cancelled.load(Ordering::Relaxed)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        // Replacing a pack or an art patch drops the entire texture cache.
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_relevant_requests_survive_frame_changes() {
        let key = HdKey {
            entry: 2,
            edge: 2880,
        };
        let other = HdKey { entry: 3, ..key };
        let resized = HdKey { edge: 2160, ..key };
        let transition = HashSet::from([key, other]);
        for (visible, skipping) in [
            (HashSet::from([other]), false),
            (HashSet::from([resized]), false),
            (HashSet::new(), false),
            (transition.clone(), true),
        ] {
            let job = Pending::new(key);
            let token = job.token();
            job.update(&transition, false);
            assert!(job.accepts(key));
            assert!(!token.load(Ordering::Relaxed));
            job.update(&visible, skipping);
            assert!(token.load(Ordering::Relaxed));
            // Returning to A after A -> B must never revive a late failure.
            job.update(&transition, false);
            assert!(!job.accepts(key));
            assert!(Pending::new(key).accepts(key));
        }
        let job = Pending::new(key);
        let token = job.token();
        drop(job);
        assert!(token.load(Ordering::Relaxed));
    }
}
