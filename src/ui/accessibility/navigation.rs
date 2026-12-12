use super::{Action, Frame, Page, Rect, Target, Ui, View, range::Range};
use crate::ui::timeline::Control;

#[derive(Clone, Copy, Debug)]
pub(super) enum Navigation {
    Music(isize),
    Gallery(isize),
    Compare,
    Achievements(isize),
    MapScroll(bool, isize),
    PlayFrom(usize),
}

impl Navigation {
    pub(super) fn run(self, ui: &mut Ui) {
        match self {
            Self::Music(delta) => ui.scroll_music(delta * 9),
            Self::Gallery(delta) => ui.cg_gallery.reader_gallery_page(delta),
            Self::Compare => ui.cg_gallery.reader_compare(),
            Self::Achievements(delta) => ui.achievements.reader_achievement_scroll(delta),
            Self::MapScroll(directory, delta) => ui.timeline.reader_pan(directory, delta),
            Self::PlayFrom(i) => {
                // Never infer a launch from two rapid reader activations.
                if ui
                    .timeline
                    .reader_detail()
                    .is_some_and(|(current, _, _)| current == i)
                {
                    ui.play_from_timeline(i);
                }
            }
        }
    }
}

impl Page {
    fn pages(
        &mut self,
        area: Rect,
        enabled: (bool, bool),
        name: &str,
        command: impl Fn(isize) -> Navigation,
    ) {
        let [x, y, w, h] = area;
        for (show, d, verb, top) in [
            (enabled.0, -1, "上一页", y),
            (enabled.1, 1, "下一页", y + h - 42.),
        ] {
            if show {
                self.control(
                    format!("{name}，{verb}"),
                    [x + w - 24., top, 24., 42.],
                    Target::Navigate(command(d)),
                    false,
                    None,
                );
            }
        }
    }

    pub(super) fn navigation(&mut self, ui: &Ui, frame: &Frame) {
        match ui.view {
            View::History if ui.history.rewinding() => {
                self.control(
                    "完成回溯".into(),
                    super::CANVAS,
                    Target::Game(Action::FinishHistoryJump),
                    false,
                    None,
                );
            }
            View::MusicRoom => {
                let (up, down, area) = ui.music_room.reader_track_page();
                self.pages(area, (up, down), "曲目", Navigation::Music);
                for seek in [false, true] {
                    let (_, _, rect) = ui.music_room.reader_player(seek);
                    let range = if seek { Range::Seek } else { Range::Volume };
                    range.show(self, ui, rect, false);
                }
            }
            View::CgGallery => {
                let (current, up, down, compare) = ui.cg_gallery.reader_album();
                self.status("picture", &current, [420., 74., 680., 42.], true);
                self.pages(
                    [0., 115., 308., 506.],
                    (up, down),
                    "图组",
                    Navigation::Gallery,
                );
                if let Some(rect) = compare {
                    self.control(
                        "切换上一张和当前图片进行对比".into(),
                        rect,
                        Target::Navigate(Navigation::Compare),
                        false,
                        None,
                    );
                }
                if !ui.buttons.iter().any(|b| matches!(b.action, Action::Back)) {
                    self.control(
                        "返回".into(),
                        [1140., 12., 120., 50.],
                        Target::Game(Action::Back),
                        false,
                        None,
                    );
                }
            }
            View::Achievements => {
                let (up, down, area) = ui.achievements.reader_achievement_pages();
                self.pages(area, (up, down), "成就列表", Navigation::Achievements);
            }
            View::Timeline => {
                let map = &ui.timeline;
                self.pages(
                    [0., 175., 206., 360.],
                    map.reader_scroll(true),
                    "路线目录",
                    |d| Navigation::MapScroll(true, d),
                );
                self.pages(
                    [230., 86., 1040., 440.],
                    map.reader_scroll(false),
                    "共通段落",
                    |d| Navigation::MapScroll(false, d),
                );
                for (next, name, x) in [(false, "上一个节点", 214.), (true, "下一个节点", 382.)]
                {
                    if let Some(i) = map.reader_adjacent(next) {
                        self.control(
                            name.into(),
                            [x, 683., 158., 36.],
                            Target::Game(Action::Timeline(Control::Target(i))),
                            false,
                            None,
                        );
                    }
                }
                if let Some((i, label, y)) = map.reader_detail() {
                    self.control(
                        format!("从这里开始游戏，{label}"),
                        [17., y + 10., 144., 83.],
                        Target::Navigate(Navigation::PlayFrom(i)),
                        false,
                        None,
                    );
                    self.control(
                        "关闭节点详情".into(),
                        [1150., y + 5., 120., 40.],
                        Target::Game(Action::Timeline(Control::Blank)),
                        false,
                        None,
                    );
                }
                self.control(
                    "读取存档".into(),
                    [12., 680., 150., 38.],
                    Target::Game(Action::Open(View::Load)),
                    false,
                    None,
                );
            }
            View::Settings | View::Fonts => super::settings::supplemental(self, ui),
            _ => {}
        }

        let start = frame.menu_underlay_end.map_or(0, |(_, n)| n);
        for text in &frame.text[start..] {
            let id = text.id.as_str();
            if text.color[3] == 0 || text.value.trim().is_empty() {
                continue;
            }
            let live = match ui.view {
                View::Credits if id.starts_with("staff_") => false,
                View::End if id == "end_note" => true,
                View::Play
                    if !ui.is_fast_forwarding()
                        && !ui.hidden
                        && (id == "achievement.notice.title"
                            || id == "calendar.date"
                            || id.starts_with("skill.master")
                            || id.starts_with("tv.subtitles.")
                            || (id.starts_with("card.")
                                && text.font == ui.settings.text_mode.primary())) =>
                {
                    true
                }
                View::Timeline if matches!(id, "tl-detail-title" | "tl-empty") => true,
                View::Timeline if matches!(id, "tl-detail-meta" | "tl-detail-shared") => false,
                View::Achievements if ui.achievements.reader_memory() => {
                    if id != "ach.memory.caption" {
                        continue;
                    }
                    true
                }
                View::Achievements if id.starts_with("ach.detail.") || id == "ach.list.title" => {
                    id == "ach.detail.title"
                }
                View::LegacyImport
                    if id.starts_with("import.total.") || id.starts_with("import.failure.") =>
                {
                    false
                }
                View::History
                    if !ui.history.languages_open
                        && matches!(
                            id,
                            "empty_history" | "history_range" | "history_date" | "history_section"
                        ) =>
                {
                    id == "empty_history"
                }
                View::Continue
                    if matches!(
                        id,
                        "review_empty"
                            | "review_page"
                            | "review_count"
                            | "review_selected_chapter"
                            | "review_note"
                    ) =>
                {
                    id == "review_empty"
                }
                View::Settings
                    if ui.panel.reset.is_none()
                        && matches!(id, "keyboard_detail_key" | "keyboard_detail") =>
                {
                    ui.inputs.edit.is_some()
                }
                View::LegacyImport
                    if matches!(
                        id,
                        "import.conflict_hint"
                            | "import.no_slots"
                            | "import.note"
                            | "import.source_hint"
                            | "import.failed_title"
                    ) =>
                {
                    false
                }
                View::LegacyImport if id.starts_with("import.slot.") && id.ends_with(".source") => {
                    let Some(index) = id.split('.').nth(2).and_then(|v| v.parse::<usize>().ok())
                    else {
                        continue;
                    };
                    if ui.buttons.iter().any(|b| matches!(&b.action, Action::LegacyImport(crate::ui::legacy_import::Control::Toggle(i)) if *i == index)) {
                        continue;
                    }
                    let status = frame
                        .text
                        .iter()
                        .find(|t| t.id == format!("import.slot.{index}.status"))
                        .map_or("", |t| t.value.as_str());
                    self.status(id, &format!("{}，{status}", text.value), text.rect, false);
                    continue;
                }
                _ => continue,
            };
            self.status(id, &text.value, text.rect, live);
        }
    }
}

impl Target {
    pub(super) fn page_direction(&self) -> Option<bool> {
        use Action::*;
        match self {
            Target::ScrollImport(d) => Some(*d > 0),
            Target::Navigate(
                Navigation::Music(d)
                | Navigation::Gallery(d)
                | Navigation::Achievements(d)
                | Navigation::MapScroll(_, d),
            ) => Some(*d > 0),
            Target::Game(
                Scroll(d) | FontDropdownScroll(d) | ReviewPage(d) | ReviewChapterPage(d),
            ) => Some(*d > 0),
            Target::Game(ScrollVoice(d)) => Some(*d > 0.),
            Target::Game(ArchivePage(_)) => Some(true),
            _ => None,
        }
    }

    pub(super) fn list_row(&self) -> bool {
        use crate::ui::{achievements, cg_gallery, legacy_import, music_room};
        use Action::*;
        matches!(
            self,
            Target::Game(
                HistoryJump(_)
                    | Save(_)
                    | Load(_)
                    | SelectFont(..)
                    | SelectVoice(_)
                    | ReviewGroup(_)
                    | ReviewChapter(_)
                    | Jump(_)
                    | Calendar(_)
                    | Music(music_room::Control::Track(_))
                    | Gallery(cg_gallery::Control::Group(_))
                    | Achievement(achievements::Control::Pick(_))
                    | Timeline(Control::Passage(_) | Control::Route(_))
                    | LegacyImport(legacy_import::Control::Toggle(_))
            )
        )
    }
}
