use super::{Page, Ui, timing::Pace, visual};
use crate::fonts::FontTarget;
use std::time::Instant;

#[derive(Default)]
pub(super) struct Reading {
    line: Option<Instant>,
    language: Option<FontTarget>,
    text: String,
    translated: bool,
    chars: usize,
    pace: Pace,
    background: String,
    cast: Vec<&'static str>,
    description: String,
    changes: String,
    choice: String,
    prefix: String,
    announcement: String,
    announced: bool,
    extra: String,
    stage_live: bool,
    choice_line: Option<Instant>,
}

impl Reading {
    pub(super) fn hold(&self, ui: &Ui) -> bool {
        if ui.hidden {
            return true;
        }
        if ui.is_fast_forwarding()
            || !ui.director.is_message()
            || ui.director.state.effects.message_clear
        {
            return false;
        }
        if self.line != Some(ui.line_started) {
            // A script can deliberately keep the text window hidden.
            return ui
                .director
                .now_ms
                .saturating_sub(ui.director.state.message_started_ms)
                < 1500;
        }
        self.pace.waiting(ui.director.now_ms)
    }

    pub(super) fn selected(&mut self, label: &str, ui: &Ui) {
        self.choice = format!("已选择{label}。");
        self.choice_line = Some(ui.line_started);
    }

    fn scene(&mut self, ui: &Ui) {
        self.changes.clear();
        let state = &ui.director.state;
        if state
            .transition
            .as_ref()
            .is_some_and(|t| t.progress(ui.director.now_ms) < 1.)
        {
            return;
        }
        let people = state.portraits.iter().filter_map(|p| visual::portrait(p));
        let changed = self.background != state.resource;
        if !changed && self.cast.iter().copied().eq(people.clone()) {
            return;
        }
        let current: Vec<_> = people.collect();
        self.description.clear();
        if let Some(bg) = visual::background(&state.resource) {
            self.description.push_str(visual::light(&state.resource));
            self.description.push_str(bg);
            if !bg.ends_with('。') {
                self.description.push('。');
            }
        }
        if !current.is_empty() {
            self.description.push_str(&current.join("、"));
            self.description.push_str("在画面中。");
        }
        if changed {
            self.changes.clone_from(&self.description);
        } else {
            for name in &self.cast {
                if !current.contains(name) {
                    self.changes.push_str(&format!("{name}离开画面。"));
                }
            }
            for name in &current {
                if !self.cast.contains(name) {
                    self.changes.push_str(&format!("{name}出现。"));
                }
            }
        }
        self.cast = current;
        self.background.clone_from(&state.resource);
    }

    fn prepare_line(&mut self, ui: &Ui, lang: FontTarget) {
        let node = ui.engine.node();
        let ja = lang == FontTarget::Japanese;
        let speaker = ui.resolve_node_names(
            node,
            if ja {
                node.speaker_japanese()
            } else {
                &node.speaker
            },
            ja,
        );
        let body = ui.resolve_node_names(node, crate::ui::text::source_text(node, lang), ja);
        self.translated = !ja && body != crate::ui::text::source_text(node, FontTarget::Japanese);
        self.text = if speaker.is_empty() {
            body
        } else {
            format!("{speaker}，{body}")
        };
        self.line = Some(ui.line_started);
        self.language = Some(lang);
        self.pace = Pace::default();
        self.announced = false;
        self.announcement.clear();
        self.extra.clear();
        self.prefix.clone_from(&self.choice);
        self.prefix.push_str(&self.changes);
        self.chars = self.text.chars().count();
    }

    pub(super) fn present(&mut self, page: &mut Page, ui: &Ui, visible: bool) {
        if self.choice_line != Some(ui.line_started) {
            self.choice.clear();
        }
        let message =
            visible && ui.director.is_message() && !ui.director.state.effects.message_clear;
        self.scene(ui);
        let speaking = ui.audio.speaking();
        let now = ui.director.now_ms;
        let y = if visible { 64. } else { 0. };
        if !self.choice.is_empty() {
            page.status(
                "choice-feedback",
                &self.choice,
                [0., y, 540., 64.],
                !message,
            );
        }
        if !self.changes.is_empty() {
            self.stage_live = !message;
        }
        let x = if self.choice.is_empty() { 0. } else { 540. };
        if !self.description.is_empty() {
            page.status(
                "scene",
                &self.description,
                [x, y, 1280. - x, 64.],
                self.stage_live && !speaking && self.choice.is_empty(),
            );
        }
        if !message {
            return;
        }
        self.stage_live = false;
        let lang = ui.settings.text_mode.primary();
        if self.line != Some(ui.line_started) || self.language != Some(lang) {
            self.prepare_line(ui, lang);
        } else if !self.changes.is_empty() {
            // A portrait may enter halfway through a line. Never repeat
            // the sentence just to announce a change on stage.
            if self.announced {
                self.extra.clone_from(&self.changes);
                self.pace.reserve(now, self.extra.chars().count());
            } else {
                self.prefix.push_str(&self.changes);
            }
        }
        let live = self.pace.update(now, speaking, self.translated, self.chars);
        if !speaking && !self.announced {
            self.announced = true;
            self.pace.reserve(now, self.prefix.chars().count());
            if live {
                self.announcement.clone_from(&self.prefix);
                self.announcement.push_str(&self.text);
            } else {
                self.extra.clone_from(&self.prefix);
            }
        }
        let caption = if self.announcement.is_empty() {
            &self.text
        } else {
            &self.announcement
        };
        page.status("dialogue", caption, [80., 464., 1120., 220.], live);
        if !self.extra.is_empty() {
            page.status("stage-change", &self.extra, [80., 395., 1120., 55.], true);
        }
    }
}
