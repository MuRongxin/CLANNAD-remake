//! Import wizard for saves read from an original SiglusEngine installation.
//!
//! The wizard never writes during planning; `解析` only decodes and reports.
//! `写入` performs the import after the user has seen exactly what will happen.

use super::*;
use clannad_legacy::apply::{self};
use clannad_legacy::plan::{self, Conflict, ImportPlan, Selection};
use clannad_remake::legacy;
use glyphon::Weight;
use winit::keyboard::{Key, NamedKey};

/// Which text field currently receives keystrokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Root,
    SteamStats,
    Selection,
}

#[derive(Clone, Debug)]
pub enum Control {
    Start,
    Focus(Field),
    Browse(Field),
    Detect(Field),
    Conflict(Conflict),
    Analyse,
    Apply,
}

/// Stage of the wizard, so the same screen can report progress and results.
#[derive(Default)]
pub enum Stage {
    Offer,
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
    first_run: bool,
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
            conflict: Conflict::Skip,
            stage: Stage::Editing,
            focus: Field::Root,
            note: "选择原版安装目录后，点击「预览导入」。".into(),
            scroll: 0,
            first_run: false,
            queue: std::collections::VecDeque::new(),
            total: 0,
            written: 0,
            failed: 0,
            applied: None,
            plan: None,
        }
    }
}

const PANEL: Rect = [70., 55., 1140., 610.];
const SOURCE_X: f32 = 112.;
const PREVIEW_X: f32 = 696.;
const PREVIEW_W: f32 = 458.;
const PREVIEW_ROWS: usize = 5;

impl Ui {
    pub(crate) fn offer_legacy_import(&mut self, root: &std::path::Path) {
        self.legacy_import = State {
            stage: Stage::Offer,
            root: display_path(root),
            first_run: true,
            ..State::default()
        };
        self.perform(Action::Open(View::LegacyImport));
    }

    pub(super) fn reset_legacy_import(&mut self) {
        self.legacy_import.first_run = false;
        self.legacy_import.stage = Stage::Editing;
        self.legacy_import.note = "选择原版安装目录后，点击「预览导入」。".into();
    }

    pub(super) fn legacy_import_control(&mut self, control: Control) -> Signal {
        let state = &mut self.legacy_import;
        if state.running() {
            return Signal::None;
        }
        match control {
            Control::Start => state.stage = Stage::Editing,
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
                    state.note = "已选择路径。点击「预览导入」继续。".into();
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
                            state.note = "没找到 Steam 统计文件，可以点“浏览…”手动选择。".into()
                        }
                    }
                    return Signal::None;
                }
                match crate::audio::setup::steam_installs(&std::sync::atomic::AtomicBool::new(
                    false,
                )) {
                    Ok(found) if !found.is_empty() => {
                        state.root = display_path(&found[0]);
                        state.stage = Stage::Editing;
                        state.note = if found.len() > 1 {
                            format!("找到 {} 个安装，已填入第一个：{}", found.len(), state.root)
                        } else {
                            format!("已找到原版目录：{}", state.root)
                        };
                    }
                    Ok(_) => state.note = "Steam 库里没有找到 CLANNAD，请手动选择目录。".into(),
                    Err(error) => state.note = format!("自动查找失败：{error}"),
                }
            }
            Control::Conflict(conflict) => {
                state.conflict = conflict;
                // Any policy change invalidates a previous preview.
                state.stage = Stage::Editing;
            }
            Control::Analyse => return self.legacy_import_analyse(),
            Control::Apply => return self.legacy_import_apply(),
        }
        Signal::None
    }

    pub(super) fn legacy_import_key(&mut self, key: &Key) -> Option<Signal> {
        let ctrl = self.settings_ctrl();
        let state = &mut self.legacy_import;
        if state.running() {
            return Some(Signal::None);
        }
        if matches!(state.stage, Stage::Offer | Stage::Done(_)) {
            return Some(match key {
                Key::Named(NamedKey::Escape) => self.perform(Action::Back),
                Key::Named(NamedKey::Enter) if matches!(state.stage, Stage::Offer) => {
                    self.perform(Action::LegacyImport(Control::Start))
                }
                Key::Named(NamedKey::Enter) => self.perform(Action::Back),
                _ => Signal::None,
            });
        }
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
                    Stage::Planned(_) => self.perform(Action::LegacyImport(Control::Apply)),
                    _ => Signal::None,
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
                            let cleaned: String =
                                pasted.chars().filter(|c| !c.is_control()).collect();
                            let text = cleaned.trim().trim_matches('"');
                            if !text.is_empty() {
                                let field = state.field_mut();
                                field.clear();
                                field.push_str(text);
                                state.stage = Stage::Editing;
                                state.note = "已粘贴。点击「预览导入」继续。".into();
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
                        state.stage = Stage::Editing;
                    }
                }
                return Some(Signal::None);
            }
            _ => return None,
        }
    }

    /// Decode the installation and build a plan. Nothing is written here.
    fn legacy_import_analyse(&mut self) -> Signal {
        self.legacy_import.stage = Stage::Editing;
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
        match plan::build(
            &snapshot,
            &selection,
            self.legacy_import.conflict,
            &occupied,
        ) {
            Ok(plan) => {
                self.legacy_import.note = format!(
                    "可导入 {} 个档位，跳过 {} 个。核对预览后确认导入。",
                    plan.importable_slots().count(),
                    plan.slots.len() - plan.importable_slots().count()
                );
                self.legacy_import.scroll = 0;
                self.legacy_import.stage = Stage::Planned(Box::new(plan));
            }
            Err(error) => self.legacy_import.note = format!("无法生成导入计划：{error}"),
        }
        Signal::None
    }

    /// Queue the previewed plan: account progress now, archive slots one per frame.
    fn legacy_import_apply(&mut self) -> Signal {
        let Stage::Planned(plan) = &self.legacy_import.stage else {
            self.legacy_import.note = "请先点击「预览导入」。".into();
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
            Ok(snapshot) => {
                match legacy::slots::write_slot(&self.save_dir, target, &snapshot, overwrite) {
                    Ok(true) => self.legacy_import.written += 1,
                    Ok(false) => {}
                    Err(_) => self.legacy_import.failed += 1,
                }
            }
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
        if let Err(error) = apply::write_manifest(
            &plan,
            &self.save_dir,
            "savedata_zh",
            stats.as_deref(),
            &stamp,
        ) {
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
    pub(super) fn running(&self) -> bool {
        matches!(self.stage, Stage::Running)
    }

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
        self.menu_surface(f, PANEL);
        let ink = self.menu.palette.ink;
        let muted = if self.menu.palette.dark {
            [197, 213, 225, 255]
        } else {
            [61, 82, 76, 255]
        };

        if matches!(self.legacy_import.stage, Stage::Offer) {
            f.text(
                "import.ready",
                "原版资源已就绪",
                [140., 143., 800., 28.],
                17.,
                muted,
            );
            f.styled_text(
                "import.offer",
                "把过去的进度一起带过来。",
                [138., 189., 970., 62.],
                37.,
                ink,
                TextStyle {
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            f.text(
                "import.offer.description",
                "将原版存档、成就与图鉴记录带入重制版。",
                [140., 289., 985., 35.],
                20.,
                ink,
            );
            f.text(
                "import.offer.later",
                "也可以先进入游戏，之后在 Extras 中导入。",
                [140., 332., 985., 32.],
                18.,
                muted,
            );
            self.import_button(
                f,
                "import.skip",
                "暂时跳过",
                [767., 562., 164., 45.],
                Action::Back,
                false,
                false,
            );
            self.import_button(
                f,
                "import.start",
                "导入原版存档",
                [951., 562., 213., 45.],
                Action::LegacyImport(Control::Start),
                true,
                false,
            );
            return;
        }

        let busy = self.legacy_import.running();
        let first_run = self.legacy_import.first_run;
        let completed = matches!(self.legacy_import.stage, Stage::Done(_));
        let is_planned = matches!(self.legacy_import.stage, Stage::Planned(_));
        f.styled_text(
            "import.title",
            "导入原版存档",
            [SOURCE_X, 81., 680., 56.],
            33.,
            ink,
            TextStyle {
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        f.text(
            "import.subtitle",
            "确认来源和档位，再导入进度。",
            [SOURCE_X, 133., 575., 29.],
            16.,
            muted,
        );
        f.text(
            "import.origin",
            if first_run { "首次设置" } else { "Extras" },
            [1053., 101., 105., 27.],
            15.,
            muted,
        );
        f.rect([SOURCE_X, 176., 1044., 1.], self.menu_accent(0.55));
        f.rect([672., 194., 486., 368.], self.menu_control(false));
        f.text(
            "import.source",
            "存档来源",
            [SOURCE_X, 191., 250., 31.],
            21.,
            ink,
        );

        let readonly = busy || completed;
        self.draw_import_field(
            f,
            Field::Root,
            "原版游戏目录",
            "选择 CLANNAD 原版安装目录",
            [SOURCE_X, 259., 346., 40.],
            readonly,
            muted,
        );
        self.draw_import_field(
            f,
            Field::SteamStats,
            "Steam 成就统计（可选）",
            "用于保留成就解锁时间",
            [SOURCE_X, 337., 346., 40.],
            readonly,
            muted,
        );
        self.draw_import_field(
            f,
            Field::Selection,
            "存档范围",
            "全部，例如 0-4",
            [SOURCE_X, 417., 158., 40.],
            readonly,
            muted,
        );
        for (i, field) in [Field::Root, Field::SteamStats].into_iter().enumerate() {
            let y = if i == 0 { 259. } else { 337. };
            self.import_button(
                f,
                &format!("import.browse{i}"),
                "浏览",
                [470., y, 76., 40.],
                Action::LegacyImport(Control::Browse(field)),
                false,
                readonly,
            );
            self.import_button(
                f,
                &format!("import.detect{i}"),
                "自动查找",
                [551., y, 102., 40.],
                Action::LegacyImport(Control::Detect(field)),
                false,
                readonly,
            );
        }
        f.text(
            "import.conflict.label",
            "已有同名档位",
            [289., 390., 345., 28.],
            15.,
            muted,
        );
        for (i, (policy, caption)) in [
            (Conflict::Skip, "保留现有"),
            (Conflict::Append, "导入到空位"),
            (Conflict::Overwrite, "覆盖现有"),
        ]
        .into_iter()
        .enumerate()
        {
            self.import_button(
                f,
                &format!("import.conflict{i}"),
                caption,
                [289. + i as f32 * 122., 417., 114., 40.],
                Action::LegacyImport(Control::Conflict(policy)),
                self.legacy_import.conflict == policy,
                readonly,
            );
        }
        f.text(
            "import.readonly",
            "原版目录仅用于读取。",
            [SOURCE_X, 478., 490., 26.],
            15.,
            muted,
        );
        let title = match self.legacy_import.stage {
            Stage::Running => "正在导入",
            Stage::Done(_) => "导入完成",
            _ => "导入预览",
        };
        f.text(
            "import.preview.title",
            title,
            [PREVIEW_X, 212., PREVIEW_W, 35.],
            22.,
            ink,
        );
        match &self.legacy_import.stage {
            Stage::Offer => unreachable!("the initial offer has its own layout"),
            Stage::Editing => {
                f.text(
                    "import.preview.empty",
                    "先确认要带走哪些进度",
                    [PREVIEW_X, 294., PREVIEW_W, 36.],
                    19.,
                    ink,
                );
                f.text(
                    "import.preview.hint",
                    "预览会显示档位、冲突处理结果及图鉴进度。",
                    [PREVIEW_X, 340., PREVIEW_W, 30.],
                    15.,
                    muted,
                );
            }
            Stage::Planned(plan) => self.draw_import_plan(f, plan, ink, muted),
            Stage::Running => {
                let state = &self.legacy_import;
                let done = state.total.saturating_sub(state.queue.len());
                let ratio = done as f32 / state.total.max(1) as f32;
                f.text(
                    "import.progress.count",
                    format!("{done} / {} 个档位", state.total),
                    [PREVIEW_X, 279., PREVIEW_W, 27.],
                    16.,
                    ink,
                );
                f.rect([PREVIEW_X, 323., PREVIEW_W, 7.], self.menu_control(true));
                f.rect(
                    [PREVIEW_X, 323., PREVIEW_W * ratio, 7.],
                    self.menu_accent(0.95),
                );
            }
            Stage::Done(report) => {
                for (i, line) in [
                    format!("已导入档位 {}", report.slots),
                    format!("成就 {}", report.achievements),
                    format!("CG {}", report.cg),
                    format!("音乐 {}", report.music),
                    format!("剧情旗标 {}", report.flags),
                    format!("已读节点 {}", report.read_nodes),
                    format!("跳过 {} / 失败 {}", report.skipped, report.failed),
                ]
                .into_iter()
                .enumerate()
                {
                    f.text(
                        format!("import.done{i}"),
                        line,
                        [
                            PREVIEW_X + (i % 2) as f32 * 223.,
                            267. + (i / 2) as f32 * 42.,
                            220.,
                            30.,
                        ],
                        17.,
                        ink,
                    );
                }
                f.text(
                    "import.done.hint",
                    "导入的档位会出现在「读取」中。",
                    [PREVIEW_X, 451., PREVIEW_W, 29.],
                    15.,
                    muted,
                );
            }
        }

        f.rect([SOURCE_X, 582., 1044., 1.], self.menu_accent(0.55));
        f.text(
            "import.note",
            &self.legacy_import.note,
            [SOURCE_X, 604., 620., 33.],
            14.,
            muted,
        );
        let back = if first_run {
            if completed {
                "进入游戏"
            } else {
                "暂时跳过"
            }
        } else {
            "返回 Extras"
        };
        if completed {
            self.import_button(
                f,
                "import.back",
                back,
                [994., 599., 164., 42.],
                Action::Back,
                true,
                false,
            );
        } else {
            self.import_button(
                f,
                "import.back",
                back,
                [814., 599., 158., 42.],
                Action::Back,
                false,
                busy,
            );
            let (label, control) = if is_planned {
                let label = if self.legacy_import.conflict == Conflict::Overwrite {
                    "确认覆盖并导入"
                } else {
                    "确认导入"
                };
                (label, Control::Apply)
            } else {
                ("预览导入", Control::Analyse)
            };
            self.import_button(
                f,
                "import.submit",
                label,
                [989., 599., 169., 42.],
                Action::LegacyImport(control),
                true,
                busy,
            );
        }
    }

    fn draw_import_field(
        &mut self,
        f: &mut Frame,
        field: Field,
        label: &str,
        placeholder: &str,
        rect: Rect,
        readonly: bool,
        muted: [u8; 4],
    ) {
        let [x, y, width, height] = rect;
        let focused = !readonly && self.legacy_import.focus == field;
        f.text(
            format!("import.label.{field:?}"),
            label,
            [x, y - 27., width, 27.],
            15.,
            muted,
        );
        f.rect(rect, self.menu_control(focused));
        f.rect(
            [x, y + height - 1., width, 1.],
            self.menu_accent(if focused { 1. } else { 0.4 }),
        );
        let value = self.legacy_import.value(field);
        let display = if value.is_empty() { placeholder } else { value };
        f.text(
            format!("import.field.{field:?}"),
            display,
            [x + 10., y + 7., width - 20., height - 7.],
            15.,
            if value.is_empty() {
                muted
            } else {
                self.menu.palette.ink
            },
        );
        if !readonly {
            self.buttons.push(Button {
                rect,
                action: Action::LegacyImport(Control::Focus(field)),
            });
        }
    }

    fn import_button(
        &mut self,
        f: &mut Frame,
        id: &str,
        caption: &str,
        rect: Rect,
        action: Action,
        primary: bool,
        disabled: bool,
    ) {
        let [x, y, width, height] = rect;
        let hover = !disabled && contains(rect, self.menu.local_point(false, self.cursor));
        f.rect(rect, self.menu_control(!disabled && (primary || hover)));
        if !disabled && (primary || hover) {
            f.rect(
                [x, y + height - 2., width, 2.],
                self.menu_accent(if hover { 1. } else { 0.72 }),
            );
        }
        let mut ink = self.menu.palette.ink;
        if disabled {
            ink[3] = 120;
        }
        f.styled_text(
            id,
            caption,
            [x + 3., y + 7., width - 6., height - 7.],
            15.,
            ink,
            TextStyle {
                centered: true,
                weight: if primary {
                    Weight::SEMIBOLD
                } else {
                    Weight::NORMAL
                },
                ..Default::default()
            },
        );
        if !disabled {
            self.buttons.push(Button { rect, action });
        }
    }

    fn draw_import_plan(&self, f: &mut Frame, plan: &ImportPlan, ink: [u8; 4], muted: [u8; 4]) {
        let summary = [
            ("可导入档位", plan.importable_slots().count()),
            ("成就", plan.progress.achievements.len()),
            ("已解锁 CG", plan.progress.cg.len()),
        ];
        for (i, (label, count)) in summary.into_iter().enumerate() {
            let x = PREVIEW_X + i as f32 * 154.;
            f.rect([x, 252., 144., 56.], self.menu_control(true));
            f.text(
                format!("import.metric.label{i}"),
                label,
                [x + 10., 256., 124., 23.],
                13.,
                muted,
            );
            f.text(
                format!("import.metric.value{i}"),
                count.to_string(),
                [x + 10., 277., 124., 27.],
                19.,
                ink,
            );
        }
        let offset = self.legacy_import.scroll;
        for (i, slot) in plan
            .slots
            .iter()
            .skip(offset)
            .take(PREVIEW_ROWS)
            .enumerate()
        {
            let y = 318. + i as f32 * 30.;
            let description = if let Some(reason) = slot.blocked.as_deref() {
                format!("跳过 · {reason}")
            } else {
                format!("重制版档位 {:02}", slot.target_slot)
            };
            f.text(
                format!("import.slot.{i}"),
                format!("原版 {:04}", slot.source_index),
                [PREVIEW_X, y, 98., 24.],
                14.,
                ink,
            );
            f.text(
                format!("import.dest.{i}"),
                description,
                [PREVIEW_X + 105., y, PREVIEW_W - 112., 24.],
                13.,
                muted,
            );
            f.rect([PREVIEW_X, y + 25., PREVIEW_W, 1.], self.menu_accent(0.28));
        }
        if plan.slots.len() > PREVIEW_ROWS {
            f.text(
                "import.preview.scroll",
                "使用滚轮或方向键查看其余档位",
                [PREVIEW_X, 477., PREVIEW_W, 25.],
                13.,
                muted,
            );
        }
        f.text(
            "import.timeline_note",
            "可从导入位置继续。之前的分支历史无法恢复。",
            [PREVIEW_X, 521., PREVIEW_W, 25.],
            13.,
            muted,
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
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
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
        ui.perform(Action::Open(View::LegacyImport));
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
        assert_eq!(
            ui.legacy_import.root, "ab",
            "typing must not leak between fields"
        );

        ui.legacy_import_key(&Key::Named(NamedKey::Tab));
        assert_eq!(ui.legacy_import.focus, Field::Selection);
        ui.legacy_import_key(&Key::Named(NamedKey::Tab));
        assert_eq!(ui.legacy_import.focus, Field::Root, "Tab must wrap");

        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy44_conflict_change_invalidates_a_previous_preview() {
        let (mut ui, path) = wizard("legacy-wizard-44");
        ui.perform(Action::Open(View::LegacyImport));
        ui.legacy_import.stage = Stage::Planned(Box::default());
        assert!(matches!(ui.legacy_import.stage, Stage::Planned(_)));

        ui.perform(Action::LegacyImport(Control::Conflict(Conflict::Append)));
        assert!(matches!(ui.legacy_import.stage, Stage::Editing));
        assert_eq!(ui.legacy_import.conflict, Conflict::Append);

        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy45_back_returns_to_extras() {
        let (mut ui, path) = wizard("legacy-wizard-45");
        ui.perform(Action::Open(View::Extras));
        ui.perform(Action::Open(View::LegacyImport));
        ui.perform(Action::Back);
        assert_eq!(ui.view, View::Extras);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy46_analyse_without_a_directory_explains_the_problem() {
        let (mut ui, path) = wizard("legacy-wizard-46");
        ui.perform(Action::Open(View::LegacyImport));
        ui.legacy_import.root.clear();
        ui.perform(Action::LegacyImport(Control::Analyse));
        assert!(ui.legacy_import.note.contains("原版安装目录"));
        assert!(matches!(ui.legacy_import.stage, Stage::Editing));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy47_analyse_rejects_an_invalid_selection() {
        let (mut ui, path) = wizard("legacy-wizard-47");
        ui.perform(Action::Open(View::LegacyImport));
        ui.legacy_import.root = "/nonexistent".into();
        ui.legacy_import.selection = "9-3".into();
        ui.perform(Action::LegacyImport(Control::Analyse));
        assert!(ui.legacy_import.note.contains("导入范围无效"));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy48_apply_without_a_preview_is_refused() {
        let (mut ui, path) = wizard("legacy-wizard-48");
        ui.perform(Action::Open(View::LegacyImport));
        ui.perform(Action::LegacyImport(Control::Apply));
        assert!(ui.legacy_import.note.contains("预览导入"));
        assert!(matches!(ui.legacy_import.stage, Stage::Editing));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn legacy49_escape_leaves_the_wizard() {
        let (mut ui, path) = wizard("legacy-wizard-49");
        ui.perform(Action::Open(View::LegacyImport));
        assert_eq!(ui.view, View::LegacyImport);
        ui.legacy_import_key(&Key::Named(NamedKey::Escape));
        assert_ne!(ui.view, View::LegacyImport);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn first_setup_can_skip_import_and_reopen_it_from_extras() {
        let (mut ui, path) = wizard("legacy-first-setup");
        ui.settings.no_window_animation = true;
        ui.offer_legacy_import(std::path::Path::new("original-game"));
        assert_eq!(ui.view, View::LegacyImport);
        assert!(matches!(ui.legacy_import.stage, Stage::Offer));
        assert_eq!(ui.legacy_import.root, "original-game");
        assert!(ui.frame().text.iter().any(|text| text.value == "暂时跳过"));
        ui.legacy_import_key(&Key::Named(NamedKey::Escape));
        assert_eq!(ui.view, View::Title);
        assert!(!ui.save_dir.join("import-manifest.json").exists());

        ui.perform(Action::Open(View::Extras));
        ui.frame();
        let entry = ui
            .buttons
            .iter()
            .find(|button| matches!(button.action, Action::Open(View::LegacyImport)))
            .expect("Extras contains the import entry");
        ui.perform(entry.action.clone());
        assert!(matches!(ui.legacy_import.stage, Stage::Editing));
        assert!(
            ui.frame()
                .text
                .iter()
                .any(|text| text.value == "返回 Extras")
        );
        ui.perform(Action::Back);
        assert_eq!(ui.view, View::Extras);
        let _ = std::fs::remove_dir_all(path);
    }
}
