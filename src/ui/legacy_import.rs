//! Import wizard for saves read from an original SiglusEngine installation.
//!
//! The wizard never writes during planning; `解析` only decodes and reports.
//! `写入` performs the import after the user has seen exactly what will happen.

use super::*;
use super::settings_design::color;
use clannad_remake::legacy;
use winit::keyboard::{Key, NamedKey};
use clannad_legacy::apply::{self};
use clannad_legacy::plan::{self, Conflict, ImportPlan, Selection};

/// Which text field currently receives keystrokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Root,
    SteamStats,
    Selection,
}

#[derive(Clone, Debug)]
pub enum Control {
    Open,
    Focus(Field),
    Browse(Field),
    Detect(Field),
    Conflict(Conflict),
    Analyse,
    Apply,
    Back,
}

/// Stage of the wizard, so the same screen can report progress and results.
#[derive(Default)]
pub enum Stage {
    #[default]
    Editing,
    Planned(Box<ImportPlan>),
    /// Slots are written one per frame so the window keeps repainting.
    Running,
    Done(Box<Report>),
}

#[derive(Default)]
pub struct Report {
    pub slots: usize,
    pub flags: usize,
    pub achievements: usize,
    pub cg: usize,
    pub music: usize,
    pub read_nodes: usize,
    pub skipped: usize,
    pub failed: usize,
}

pub struct State {
    pub root: String,
    pub steam_stats: String,
    pub selection: String,
    pub conflict: Conflict,
    pub stage: Stage,
    pub focus: Field,
    pub note: String,
    pub scroll: usize,
    /// Slot writes still queued by [`Control::Apply`], drained one per frame.
    queue: std::collections::VecDeque<(usize, String)>,
    total: usize,
    written: usize,
    failed: usize,
    applied: Option<apply::Applied>,
    plan: Option<ImportPlan>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            root: String::new(),
            steam_stats: String::new(),
            selection: String::new(),
            conflict: Conflict::Overwrite,
            stage: Stage::Editing,
            focus: Field::Root,
            note: "先填写原版安装目录；该目录只会被读取。".into(),
            scroll: 0,
            queue: std::collections::VecDeque::new(),
            total: 0,
            written: 0,
            failed: 0,
            applied: None,
            plan: None,
        }
    }
}

const INK: [u8; 4] = [35, 63, 53, 255];
const MUTED: [u8; 4] = [96, 118, 106, 255];
const QUIET: [u8; 4] = [136, 152, 143, 255];
const CARD: [f32; 4] = [0.972, 0.976, 0.960, 0.97];
const FIELD: [f32; 4] = [1.0, 1.0, 0.995, 1.0];

/// One paper card, sized like the archive screens so the dialog belongs to them.
const PANEL: Rect = [120., 24., 1040., 672.];
const INNER_X: f32 = 156.;
const FIELD_W: f32 = 640.;
const FIELD_Y: f32 = 150.;
const ROW_H: f32 = 78.;
const PREVIEW_ROWS: usize = 5;

fn card_rect(row: usize) -> Rect {
    [INNER_X, 470. + row as f32 * 26., 968., 24.]
}

impl Ui {
    pub(super) fn open_legacy_import(&mut self) {
        self.view = View::LegacyImport;
    }

    pub(super) fn legacy_import_control(&mut self, control: Control) -> Signal {
        let state = &mut self.legacy_import;
        match control {
            Control::Open => {
                self.open_legacy_import();
                return Signal::None;
            }
            Control::Focus(field) => state.focus = field,
            Control::Browse(target) => {
                state.focus = target;
                let picked = match target {
                    Field::Root => pick_directory(),
                    Field::SteamStats => pick_file(),
                    Field::Selection => None,
                };
                if let Some(path) = picked {
                    match target {
                        Field::Root => state.root = path,
                        Field::SteamStats => state.steam_stats = path,
                        Field::Selection => {}
                    }
                    let cleaned = display_path(std::path::Path::new(&state.steam_stats));
                    if target == Field::SteamStats {
                        state.steam_stats = cleaned;
                    }
                    state.stage = Stage::Editing;
                    state.note = "已填入所选路径，点“解析”继续。".into();
                }
            }
            Control::Detect(target) => {
                state.focus = target;
                if target == Field::SteamStats {
                    let root = state.root.trim().to_string();
                    match find_stats((!root.is_empty()).then_some(root.as_str())) {
                        Some(path) => {
                            state.steam_stats = path.clone();
                            state.stage = Stage::Editing;
                            state.note = format!("已找到 Steam 统计：{path}");
                        }
                        None => {
                            state.note =
                                "没找到 Steam 统计文件，可以点“浏览…”手动选择。".into()
                        }
                    }
                    return Signal::None;
                }
                match crate::audio::setup::steam_installs(
                    &std::sync::atomic::AtomicBool::new(false),
                ) {
                    Ok(found) if !found.is_empty() => {
                        state.root = display_path(&found[0]);
                        state.stage = Stage::Editing;
                        state.note = if found.len() > 1 {
                            format!("找到 {} 个安装，已填入第一个：{}", found.len(), state.root)
                        } else {
                            format!("已找到原版目录：{}", state.root)
                        };
                    }
                    Ok(_) => {
                        state.note = "Steam 库里没有找到 CLANNAD，请手动选择目录。".into()
                    }
                    Err(error) => state.note = format!("自动查找失败：{error}"),
                }
            }
            Control::Conflict(conflict) => {
                state.conflict = conflict;
                // Any policy change invalidates a previous preview.
                state.stage = Stage::Editing;
            }
            Control::Back => {
                self.view = View::Settings;
                return Signal::None;
            }
            Control::Analyse => return self.legacy_import_analyse(),
            Control::Apply => return self.legacy_import_apply(),
        }
        Signal::None
    }

    pub(super) fn legacy_import_key(&mut self, key: &Key) -> Option<Signal> {
        let ctrl = self.settings_ctrl();
        let state = &mut self.legacy_import;
        match key {
            Key::Named(NamedKey::Escape) => return Some(self.perform(Action::Back)),
            Key::Named(NamedKey::Tab) => {
                state.focus = match state.focus {
                    Field::Root => Field::SteamStats,
                    Field::SteamStats => Field::Selection,
                    Field::Selection => Field::Root,
                };
                return Some(Signal::None);
            }
            Key::Named(NamedKey::Backspace) if ctrl => {
                // A pasted path is long and often wrong; clear it in one go.
                state.field_mut().clear();
                state.stage = Stage::Editing;
                return Some(Signal::None);
            }
            Key::Named(NamedKey::Backspace) => {
                state.field_mut().pop();
                return Some(Signal::None);
            }
            Key::Named(NamedKey::Enter) => {
                return Some(match state.stage {
                    Stage::Editing => self.perform(Action::LegacyImport(Control::Analyse)),
                    _ => self.perform(Action::LegacyImport(Control::Apply)),
                });
            }
            Key::Named(NamedKey::ArrowDown) => {
                scroll_plan(state, 1);
                return Some(Signal::None);
            }
            Key::Named(NamedKey::ArrowUp) => {
                scroll_plan(state, -1);
                return Some(Signal::None);
            }
            Key::Character(text) if ctrl => {
                if text.eq_ignore_ascii_case("v") {
                    match clipboard_text() {
                        Ok(pasted) => {
                            let cleaned: String = pasted
                                .chars()
                                .filter(|c| !c.is_control())
                                .collect();
                            let text = cleaned.trim().trim_matches('"');
                            if !text.is_empty() {
                                let field = state.field_mut();
                                field.clear();
                                field.push_str(text);
                                state.stage = Stage::Editing;
                                state.note = "已粘贴路径，点“解析”继续。".into();
                            }
                        }
                        Err(error) => state.note = format!("无法读取剪贴板：{error}"),
                    }
                }
                return Some(Signal::None);
            }
            Key::Character(text) => {
                for ch in text.chars() {
                    if !ch.is_control() {
                        state.field_mut().push(ch);
                    }
                }
                return Some(Signal::None);
            }
            _ => return None,
        }
    }

    /// Decode the installation and build a plan. Nothing is written here.
    fn legacy_import_analyse(&mut self) -> Signal {
        let root = strip_verbatim(self.legacy_import.root.trim());
        if root.is_empty() {
            self.legacy_import.note = "请先填写原版安装目录。".into();
            return Signal::None;
        }
        let stats = strip_verbatim(self.legacy_import.steam_stats.trim());
        let stats = (!stats.is_empty()).then(|| std::path::PathBuf::from(stats));
        let selection = match Selection::parse(&self.legacy_import.selection) {
            Ok(selection) => selection,
            Err(error) => {
                self.legacy_import.note = format!("导入范围无效：{error}");
                return Signal::None;
            }
        };
        let snapshot = match legacy::Snapshot::read(&root, stats) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.legacy_import.note = format!("无法读取原版存档：{error}");
                return Signal::None;
            }
        };
        let occupied = apply::occupied_slots(&self.save_dir);
        match plan::build(&snapshot, &selection, self.legacy_import.conflict, &occupied) {
            Ok(plan) => {
                self.legacy_import.note = format!(
                    "解析完成：{} 个存档位可导入，{} 个跳过。确认后点“写入”。",
                    plan.importable_slots().count(),
                    plan.slots.len() - plan.importable_slots().count()
                );
                self.legacy_import.stage = Stage::Planned(Box::new(plan));
            }
            Err(error) => self.legacy_import.note = format!("无法生成导入计划：{error}"),
        }
        Signal::None
    }

    /// Queue the previewed plan: account progress now, archive slots one per frame.
    fn legacy_import_apply(&mut self) -> Signal {
        let Stage::Planned(plan) = &self.legacy_import.stage else {
            self.legacy_import.note = "请先点“解析”生成预览。".into();
            return Signal::None;
        };
        let plan = plan.clone();
        if let Err(error) = apply::ensure_capacity(&plan) {
            self.legacy_import.note = format!("无法写入：{error}");
            return Signal::None;
        }
        let applied = match apply::apply_progress(&plan, &self.save_dir) {
            Ok(applied) => applied,
            Err(error) => {
                self.legacy_import.note = format!("写入失败：{error}");
                return Signal::None;
            }
        };
        let queue: std::collections::VecDeque<(usize, String)> = plan
            .importable_slots()
            .filter_map(|slot| slot.node_id.clone().map(|node| (slot.target_slot, node)))
            .collect();
        let state = &mut self.legacy_import;
        state.total = queue.len();
        state.written = 0;
        state.failed = 0;
        state.queue = queue;
        state.applied = Some(applied);
        state.plan = Some(*plan);
        state.stage = Stage::Running;
        state.note = format!("正在写入存档位 0/{} …", state.total);
        Signal::None
    }

    /// Mouse wheel over the preview list.
    pub(super) fn legacy_import_wheel(&mut self, y: f32) {
        if y == 0. {
            return;
        }
        scroll_plan(&mut self.legacy_import, if y > 0. { -2 } else { 2 });
    }

    /// Advance a queued import by one slot. Calling this once per frame keeps the
    /// window repainting while a hundred slots are rebuilt through the director.
    pub(super) fn legacy_import_tick(&mut self) {
        if !matches!(self.legacy_import.stage, Stage::Running) {
            return;
        }
        let Some((target, node)) = self.legacy_import.queue.pop_front() else {
            self.finish_legacy_import();
            return;
        };
        let overwrite = self.legacy_import.conflict == Conflict::Overwrite;
        let mut director = self.director.clone();
        match legacy::slots::slot_snapshot(&mut director, &node) {
            Ok(snapshot) => match legacy::slots::write_slot(
                &self.save_dir,
                target,
                &snapshot,
                overwrite,
            ) {
                Ok(true) => self.legacy_import.written += 1,
                Ok(false) => {}
                Err(_) => self.legacy_import.failed += 1,
            },
            Err(_) => self.legacy_import.failed += 1,
        }
        let state = &self.legacy_import;
        let done = state.written + state.failed;
        self.legacy_import.note = format!("正在写入存档位 {done}/{} …", state.total);
    }

    /// Record the manifest, then reload every screen that caches the save files.
    ///
    /// The UI keeps achievements, heard music and gallery markers in memory, so
    /// writing the files alone would be invisible until a restart — and the next
    /// in-game save would overwrite them with the stale cache.
    fn finish_legacy_import(&mut self) {
        let Some(plan) = self.legacy_import.plan.take() else {
            self.legacy_import.stage = Stage::Editing;
            return;
        };
        let stamp = clannad_remake::legacy_cli::now_stamp();
        let stats = self.legacy_import.steam_stats.clone();
        let stats = (!stats.trim().is_empty()).then(|| stats.trim().to_string());
        if let Err(error) =
            apply::write_manifest(&plan, &self.save_dir, "savedata_zh", stats.as_deref(), &stamp)
        {
            self.legacy_import.note = format!("写入完成，但清单保存失败：{error}");
        }
        let applied = self.legacy_import.applied.take().unwrap_or_default();
        let written = self.legacy_import.written;
        let failed = self.legacy_import.failed;
        self.reload_imported_progress();
        self.legacy_import.stage = Stage::Done(Box::new(Report {
            slots: written,
            flags: applied.flags,
            achievements: applied.achievements,
            cg: applied.cg,
            music: applied.music,
            read_nodes: applied.read_nodes,
            skipped: plan.slots.len() - plan.importable_slots().count() + failed,
            failed,
        }));
        self.legacy_import.note = if self.legacy_import.steam_stats.trim().is_empty() {
            "写入完成。没有提供 Steam 统计，成就记为“已从旧进度补记”，不含原始时间。".into()
        } else {
            "写入完成，成就可以显示原版的解锁时间。".into()
        };
    }

    /// Re-read everything the import just wrote into the remake profile.
    fn reload_imported_progress(&mut self) {
        self.story_progress = super::progress::load(&self.story_progress_path, &self.director);
        self.achievements = achievements::State::load(&self.save_dir, &self.story_progress);
        self.music_room = music_room::State::load(&self.save_dir);
        self.cg_gallery = cg_gallery::State::load(&self.save_dir);
        self.read_progress = crate::settings::read_json(&self.read_progress_path)
            .unwrap_or_else(|error| {
                eprintln!("无法重新读取已读记录：{error}");
                None
            })
            .unwrap_or_default();
        self.install_story_globals();
    }

}

/// Move the preview window, clamped to the visible window size.
fn scroll_plan(state: &mut State, delta: isize) {
    let Stage::Planned(plan) = &state.stage else {
        return;
    };
    let max = plan.slots.len().saturating_sub(PREVIEW_ROWS);
    state.scroll = (state.scroll as isize + delta).clamp(0, max as isize) as usize;
}

impl State {
    fn value(&self, field: Field) -> &String {
        match field {
            Field::Root => &self.root,
            Field::SteamStats => &self.steam_stats,
            Field::Selection => &self.selection,
        }
    }

    fn field_mut(&mut self) -> &mut String {
        match self.focus {
            Field::Root => &mut self.root,
            Field::SteamStats => &mut self.steam_stats,
            Field::Selection => &mut self.selection,
        }
    }
}

impl Ui {
    pub(super) fn draw_legacy_import(&mut self, f: &mut Frame) {
        // The archive screens put a paper card over the artwork; reuse that shape
        // so this dialog looks like part of the game rather than a form.
        f.rect([0., 0., 1280., 720.], [0.075, 0.106, 0.098, 0.86]);
        f.rect(PANEL, [0.972, 0.976, 0.958, 1.]);
        f.rect([PANEL[0], PANEL[1], PANEL[2], 3.], color([46, 108, 83], 1.));

        f.text("import.title", "从旧存档导入", [INNER_X, 52., 600., 38.], 25., INK);
        f.text(
            "import.subtitle",
            "读取《CLANNAD》原版的存档、成就与图鉴。原版目录只会被读取，不会被修改。",
            [INNER_X, 92., 960., 24.],
            13.,
            MUTED,
        );

        self.draw_import_field(f, 0, "原版安装目录", true);
        self.draw_import_field(f, 1, "Steam 统计文件（可选，例：…\\Steam\\appcache\\stats\\UserGameStats_*_324160.bin）", true);
        self.draw_import_field(f, 2, "导入范围（空 = 全部，7 = 单个，3-17 = 区间）", false);

        f.text(
            "import.conflict.label",
            "存档位冲突时",
            [INNER_X, 372., 260., 22.],
            13.,
            MUTED,
        );
        for (index, (conflict, caption)) in [
            (Conflict::Overwrite, "覆盖已有存档"),
            (Conflict::Append, "追加到空位"),
            (Conflict::Skip, "跳过"),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = [INNER_X + index as f32 * 160., 394., 150., 34.];
            let selected = self.legacy_import.conflict == conflict;
            f.rect(rect, if selected { [1., 1., 0.996, 1.] } else { CARD });
            if selected {
                f.rect(
                    [rect[0], rect[1] + rect[3] - 3., rect[2], 3.],
                    color([46, 108, 83], 1.),
                );
            }
            f.text(
                format!("import.conflict{index}"),
                caption,
                [rect[0], rect[1] + 8., rect[2], 22.],
                14.,
                if selected { INK } else { MUTED },
            );
            self.buttons.push(Button {
                rect,
                action: Action::LegacyImport(Control::Conflict(conflict)),
            });
        }

        let scroll = self.legacy_import.scroll;
        match &self.legacy_import.stage {
            Stage::Editing => {
                f.text(
                    "import.empty",
                    "填好目录后点“解析”，这里会逐格列出原版存档会落到哪里。",
                    [INNER_X, 470., 968., 24.],
                    14.,
                    QUIET,
                );
            }
            Stage::Planned(plan) => draw_import_plan(f, plan, scroll),
            Stage::Running => {
                let state = &self.legacy_import;
                let done = state.written + state.failed;
                let total = state.total.max(1);
                let ratio = done as f32 / total as f32;
                f.text("import.running", "正在写入存档位…", [INNER_X, 452., 500., 26.], 18., INK);
                f.rect([INNER_X, 492., 968., 10.], [0.90, 0.92, 0.90, 1.]);
                f.rect(
                    [INNER_X, 492., 968. * ratio.max(0.01), 10.],
                    color([46, 108, 83], 1.),
                );
                f.text(
                    "import.running.count",
                    format!("{done} / {}", state.total),
                    [INNER_X, 512., 400., 24.],
                    14.,
                    MUTED,
                );
                f.text(
                    "import.running.hint",
                    "写入期间请不要关闭窗口；完成后会自动刷新成就、音乐与图鉴。",
                    [INNER_X, 540., 900., 24.],
                    13.,
                    QUIET,
                );
            }
            Stage::Done(report) => {
                f.text("import.done", "写入完成", [INNER_X, 452., 400., 26.], 18., INK);
                for (index, line) in [
                    format!("存档位 {}", report.slots),
                    format!("剧情旗标 {}", report.flags),
                    format!("成就 {}", report.achievements),
                    format!("CG {}", report.cg),
                    format!("音乐 {}", report.music),
                    format!("已读节点 {}", report.read_nodes),
                    format!("跳过 {} / 失败 {}", report.skipped, report.failed),
                ]
                .into_iter()
                .enumerate()
                {
                    f.text(
                        format!("import.done{index}"),
                        line,
                        [INNER_X + (index % 3) as f32 * 320., 492. + (index / 3) as f32 * 30., 310., 24.],
                        14.,
                        INK,
                    );
                }
                f.text(
                    "import.done.hint",
                    "回到菜单后，在“读取”里可以看到带“旧存档”角标的存档位。",
                    [INNER_X, 576., 900., 24.],
                    13.,
                    MUTED,
                );
            }
        }

        let busy = matches!(self.legacy_import.stage, Stage::Running);
        let can_apply = matches!(self.legacy_import.stage, Stage::Planned(_));
        for (index, (caption, control, enabled)) in [
            ("解析", Control::Analyse, !busy),
            ("写入", Control::Apply, can_apply),
            ("返回", Control::Back, !busy),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = [INNER_X + index as f32 * 150., 630., 138., 40.];
            f.rect(
                rect,
                if enabled {
                    [0.955, 0.968, 0.945, 1.]
                } else {
                    [0.90, 0.91, 0.90, 1.]
                },
            );
            f.styled_text(
                format!("import.action{index}"),
                caption,
                [rect[0], rect[1] + 9., rect[2], 24.],
                15.,
                if enabled { INK } else { QUIET },
                TextStyle {
                    centered: true,
                    ..Default::default()
                },
            );
            if enabled {
                self.buttons.push(Button {
                    rect,
                    action: Action::LegacyImport(control),
                });
            }
        }

        f.text(
            "import.note",
            self.legacy_import.note.clone(),
            [INNER_X, 676., 968., 18.],
            12.,
            MUTED,
        );
    }

    fn draw_import_field(&mut self, f: &mut Frame, index: usize, label: &str, with_buttons: bool) {
        let field = [Field::Root, Field::SteamStats, Field::Selection][index];
        let y = FIELD_Y + index as f32 * ROW_H;
        f.text(
            format!("import.label{index}"),
            label,
            [INNER_X, y - 26., 900., 22.],
            13.,
            MUTED,
        );
        let rect = [INNER_X, y, FIELD_W, 38.];
        let focused = self.legacy_import.focus == field;
        f.rect(rect, if focused { [1., 1., 0.996, 1.] } else { FIELD });
        if focused {
            f.rect(
                [rect[0], rect[1] + rect[3] - 2., rect[2], 2.],
                color([46, 108, 83], 1.),
            );
        }
        let value = self.legacy_import.value(field);
        let (shown, ink) = if value.is_empty() {
            ("点此输入，Ctrl+V 粘贴，Ctrl+Backspace 清空", QUIET)
        } else {
            (value.as_str(), INK)
        };
        f.text(
            format!("import.value{index}"),
            shown,
            [rect[0] + 10., rect[1] + 9., rect[2] - 20., 24.],
            15.,
            ink,
        );
        self.buttons.push(Button {
            rect,
            action: Action::LegacyImport(Control::Focus(field)),
        });
        if with_buttons {
            self.import_side_button(
                f,
                "浏览…",
                [INNER_X + FIELD_W + 12., y, 92., 38.],
                Control::Browse(field),
                index * 2,
            );
            self.import_side_button(
                f,
                "自动查找",
                [INNER_X + FIELD_W + 112., y, 110., 38.],
                Control::Detect(field),
                index * 2 + 1,
            );
        }
    }

    fn import_side_button(&mut self, f: &mut Frame, caption: &str, rect: Rect, control: Control, id: usize) {
        f.rect(rect, CARD);
        f.styled_text(
            format!("import.side{id}"),
            caption,
            [rect[0], rect[1] + 9., rect[2], 22.],
            14.,
            MUTED,
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );
        self.buttons.push(Button {
            rect,
            action: Action::LegacyImport(control),
        });
    }
}

fn draw_import_plan(f: &mut Frame, plan: &ImportPlan, scroll: usize) {
        let count = plan.slots.len();
        let start = scroll.min(count.saturating_sub(1));
        let rows = PREVIEW_ROWS.min(count.saturating_sub(start));
        f.text(
            "import.plan.header",
            format!(
                "预览：{} 个存档位（可导入 {}）  原版号 → 重制版格位",
                count,
                plan.importable_slots().count()
            ),
            [INNER_X, 446., 968., 24.],
            14.,
            INK,
        );
        for row in 0..rows {
            let slot = &plan.slots[start + row];
            let rect = card_rect(row);
            f.rect(rect, CARD);
            let line = match (&slot.node_id, &slot.blocked) {
                (_, Some(reason)) => format!(
                    "{:04}  跳过：{}",
                    slot.source_index,
                    reason.lines().next().unwrap_or("无法导入")
                ),
                (Some(node), None) => format!(
                    "{:04}  →  存档位 {:3}   {}{}",
                    slot.source_index,
                    slot.target_slot,
                    node,
                    if slot.line_adjusted { "   (行+1)" } else { "" }
                ),
                (None, None) => format!("{:04}  →  未知", slot.source_index),
            };
            f.text(
                format!("import.plan{row}"),
                line,
                [rect[0] + 8., rect[1] + 3., rect[2] - 16., 22.],
                13.,
                if slot.blocked.is_some() { QUIET } else { INK },
            );
        }
        if count > rows {
            f.text(
                "import.plan.more",
                format!("还有 {} 条，用 ↑ ↓ 滚动", count - rows - start),
                [INNER_X, 604., 500., 22.],
                12.,
                QUIET,
            );
        }
    }

/// `canonicalize` on Windows returns `\\?\D:\...`; strip it for display and reuse.
fn strip_verbatim(text: &str) -> String {
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    text.to_string()
}

fn display_path(path: &std::path::Path) -> String {
    strip_verbatim(&path.display().to_string())
}

/// Locate Steam's `UserGameStats_*_324160.bin` from the game directory.
///
/// The file lives under `<steam>/appcache/stats`, which may be a different Steam
/// root than the library holding the game, so every ancestor is tried. A machine
/// can hold one file per account; the newest one is the account last played.
fn find_stats(game_root: Option<&str>) -> Option<String> {
    let root = game_root
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| {
            crate::audio::setup::steam_installs(&std::sync::atomic::AtomicBool::new(false))
                .ok()
                .and_then(|found| found.into_iter().next())
        })?;
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    for ancestor in root.ancestors().take(6) {
        let candidate = ancestor.join("appcache").join("stats");
        if candidate.is_dir() && !dirs.contains(&candidate) {
            dirs.push(candidate);
        }
    }
    let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            // `UserGameStatsSchema_324160.bin` is the schema, not a player's record.
            if !name.starts_with("UserGameStats_") || !name.ends_with("_324160.bin") {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if newest.as_ref().is_none_or(|(best, _)| modified > *best) {
                newest = Some((modified, path));
            }
        }
    }
    newest.map(|(_, path)| display_path(&path))
}

/// Native folder picker. Windows and Linux both ship `rfd`; other targets fall
/// back to typing a path.
#[cfg(any(target_os = "linux", windows))]
fn pick_directory() -> Option<String> {
    rfd::FileDialog::new()
        .set_title("选择原版游戏目录")
        .pick_folder()
        .map(|path| path.display().to_string())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn pick_directory() -> Option<String> {
    None
}

#[cfg(any(target_os = "linux", windows))]
fn pick_file() -> Option<String> {
    rfd::FileDialog::new()
        .set_title("选择 Steam 统计文件")
        .add_filter("Steam 统计文件", &["bin"])
        .pick_file()
        .map(|path| path.display().to_string())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn pick_file() -> Option<String> {
    None
}

#[cfg(any(target_os = "linux", windows))]
fn clipboard_text() -> Result<String, String> {
    arboard::Clipboard::new()
        .map_err(|error| error.to_string())?
        .get_text()
        .map_err(|error| error.to_string())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn clipboard_text() -> Result<String, String> {
    Err("当前平台尚未接入剪贴板。".into())
}

#[cfg(test)]

mod tests {
    use super::*;

    /// Each test needs its own directory: `temporary_ui` derives the path from
    /// the label and the process id, and the test harness runs tests in parallel.
    fn wizard(label: &str) -> (Ui, std::path::PathBuf) {
        super::super::tests::temporary_ui(label)
    }

    #[test]
    fn legacy43_focus_cycles_and_fields_accept_text() {
        let (mut ui, path) = wizard("legacy-wizard-43");
        ui.perform(Action::LegacyImport(Control::Open));
        assert_eq!(ui.view, View::LegacyImport);
        assert_eq!(ui.legacy_import.focus, Field::Root);

        ui.legacy_import_key(&Key::Character("abc".into()));
        assert_eq!(ui.legacy_import.root, "abc");

        ui.legacy_import_key(&Key::Named(NamedKey::Backspace));
        assert_eq!(ui.legacy_import.root, "ab");

        ui.legacy_import_key(&Key::Named(NamedKey::Tab));
        assert_eq!(ui.legacy_import.focus, Field::SteamStats);
        ui.legacy_import_key(&Key::Character("x".into()));
        assert_eq!(ui.legacy_import.steam_stats, "x");
        assert_eq!(ui.legacy_import.root, "ab", "typing must not leak between fields");

        ui.legacy_import_key(&Key::Named(NamedKey::Tab));
        assert_eq!(ui.legacy_import.focus, Field::Selection);
        ui.legacy_import_key(&Key::Named(NamedKey::Tab));
        assert_eq!(ui.legacy_import.focus, Field::Root, "Tab must wrap");

        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy44_conflict_change_invalidates_a_previous_preview() {
        let (mut ui, path) = wizard("legacy-wizard-44");
        ui.perform(Action::LegacyImport(Control::Open));
        ui.legacy_import.stage = Stage::Planned(Box::default());
        assert!(matches!(ui.legacy_import.stage, Stage::Planned(_)));

        ui.perform(Action::LegacyImport(Control::Conflict(Conflict::Append)));
        assert!(matches!(ui.legacy_import.stage, Stage::Editing));
        assert_eq!(ui.legacy_import.conflict, Conflict::Append);

        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy45_back_returns_to_settings() {
        let (mut ui, path) = wizard("legacy-wizard-45");
        ui.perform(Action::LegacyImport(Control::Open));
        ui.perform(Action::LegacyImport(Control::Back));
        assert_eq!(ui.view, View::Settings);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy46_analyse_without_a_directory_explains_the_problem() {
        let (mut ui, path) = wizard("legacy-wizard-46");
        ui.perform(Action::LegacyImport(Control::Open));
        ui.legacy_import.root.clear();
        ui.perform(Action::LegacyImport(Control::Analyse));
        assert!(ui.legacy_import.note.contains("原版安装目录"));
        assert!(matches!(ui.legacy_import.stage, Stage::Editing));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy47_analyse_rejects_an_invalid_selection() {
        let (mut ui, path) = wizard("legacy-wizard-47");
        ui.perform(Action::LegacyImport(Control::Open));
        ui.legacy_import.root = "/nonexistent".into();
        ui.legacy_import.selection = "9-3".into();
        ui.perform(Action::LegacyImport(Control::Analyse));
        assert!(ui.legacy_import.note.contains("导入范围无效"));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy48_apply_without_a_preview_is_refused() {
        let (mut ui, path) = wizard("legacy-wizard-48");
        ui.perform(Action::LegacyImport(Control::Open));
        ui.perform(Action::LegacyImport(Control::Apply));
        assert!(ui.legacy_import.note.contains("请先点"));
        assert!(matches!(ui.legacy_import.stage, Stage::Editing));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy49_escape_leaves_the_wizard() {
        let (mut ui, path) = wizard("legacy-wizard-49");
        ui.perform(Action::LegacyImport(Control::Open));
        assert_eq!(ui.view, View::LegacyImport);
        ui.legacy_import_key(&Key::Named(NamedKey::Escape));
        assert_ne!(ui.view, View::LegacyImport);
        let _ = std::fs::remove_dir_all(path);
    }
}
