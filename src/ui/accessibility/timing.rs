//! Neither platform acknowledges the end of a live announcement. Keep the
//! original auto delay as a floor. This estimate never blocks manual input.
#[derive(Default)]
pub(super) struct Pace {
    heard_voice: bool,
    started: bool,
    until: u64,
    live: bool,
}

pub(in crate::ui) fn speech_ms(chars: usize) -> u64 {
    (chars as u64)
        .saturating_mul(220)
        .saturating_add(550)
        .clamp(1200, 45000)
}

impl Pace {
    pub(super) fn reserve(&mut self, now: u64, chars: usize) {
        if chars != 0 {
            self.until = self.until.max(now).saturating_add(speech_ms(chars));
        }
    }
    pub(super) fn update(
        &mut self,
        now: u64,
        speaking: bool,
        translated: bool,
        chars: usize,
    ) -> bool {
        if self.started {
            return self.live;
        }
        if speaking {
            self.heard_voice = true;
            return false;
        }
        self.started = true;
        // A translated subtitle is still needed after the Japanese voice.
        // Replaying a clip must not trigger a second live announcement.
        self.live = !self.heard_voice || translated;
        let wait = if self.live { speech_ms(chars) } else { 350 };
        self.until = now.saturating_add(wait);
        self.live
    }

    pub(super) fn waiting(&self, now: u64) -> bool {
        !self.started || now < self.until
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_voice_is_not_repeated() {
        let mut p = Pace::default();
        assert!(!p.update(10, true, false, 20));
        assert!(p.waiting(6000));
        assert!(!p.update(6100, false, false, 20));
        assert!(!p.waiting(6500));
    }
    #[test]
    fn translation_waits_for_voice_and_replay_does_not_restart_it() {
        let mut p = Pace::default();
        assert!(!p.update(10, true, true, 20));
        assert!(p.update(1810, false, true, 20));
        assert!(p.waiting(3000));
        assert!(p.update(6900, true, true, 20));
        assert!(p.update(8000, false, true, 20));
        assert!(!p.waiting(8000));
    }
    #[test]
    fn stage_cues_get_time_even_after_an_original_voice() {
        let mut p = Pace::default();
        p.update(0, true, false, 40);
        p.update(1000, false, false, 40);
        p.reserve(1000, 20);
        assert!(p.waiting(5000));
        assert!(!p.waiting(7000));
        assert!(speech_ms(40) > 4000);
    }

    #[test]
    fn unvoiced_text_has_a_bounded_window() {
        let mut p = Pace::default();
        assert!(p.update(0, false, false, 300));
        assert!(p.waiting(20000));
        assert!(!p.waiting(45000));
    }
}
