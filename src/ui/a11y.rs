//! `Ui` → 语义树的适配器与无障碍接线。
//!
//! 这一层只做翻译，不碰任何像素：`src/ui.rs` 的绘制代码一行不改，语义树完全从
//! 「当前帧已经画出来的按钮与文字」+「既有列表状态」推导。
//!
//! 三条硬规则：
//!
//! * **休眠态零运行时税**：`Ui::a11y` 是 `Option<State>`，未激活时为 `None`。
//!   每帧投影与朗读 tick 都以一次 `is_none()` 判断开头，不构造语义树、
//!   不分配堆内存、不初始化 TTS、不播耳标音。
//! * **单字母快捷键双重门控**：`R`/`V`/`I`/`B`/`A` 必须同时满足
//!   `a11y_active == true` 且玩家没有把这个字母绑进 `Settings::bindings`。
//!   `Shift+A` 始终可用（防锁死）。
//! * **模态陷阱**：无障碍面板与 `Pause`/`TitleConfirm`/`QuitConfirm`/确认弹窗
//!   开启时，语义根只挂接这一层，底层节点被整体摘除。

use super::settings_input::SliderTarget;
use super::{Action, Signal, Ui, View};
use crate::a11y::{
    android::Snapshot,
    current_work,
    ids::{key_from_str, kind, layer, view as slot, NodeId, Work},
    narration::{Announcement, AnnouncementKind, Cue, Language, LineInput, StatusInput},
    panel::{PanelEvent, Row as PanelRow},
    timeline_list::{paging_node_id, row_node_id, RowInput, WindowInput, MAX_WINDOW_ITEMS},
    tree::{
        a11y_action_for, control_node_id, custom_action, custom_actions, invariant_violations,
        project_page, ControlInput, CustomActionMount, DialogueInput, GroupInput, PageInput,
    },
    A11yAction, A11yRuntime, Activation, Earcon, KeyContext, ShortcutKey,
};
use crate::render::{Frame, Rect};
use crate::settings::AccessibilitySettings;
use accesskit::{Action as PlatformAction, CustomAction, Live, Role, TreeUpdate};
use winit::keyboard::{Key, NamedKey};

/// 激活后才存在的无障碍状态。整份结构只在激活那一刻构造一次。
pub(super) struct State {
    runtime: A11yRuntime,
    /// 单层扁平无障碍面板是否开着（模态层）。
    panel_open: bool,
    /// 门控播报器当前文本：只在朗读协调器决定的时刻写入，绝不随台词变化。
    announcer: String,
    /// 平台适配层待取走的播报请求。
    outbox: Vec<Announcement>,
    /// 平台适配层待取走的语义树增量。
    update: Option<TreeUpdate>,
    /// 平台适配层待播放的耳标音（全部代码合成，不新增音频文件）。
    earcons: Vec<Vec<f32>>,
    /// 已送进朗读协调器的台词节点（换行检测）。
    line: Option<NodeId>,
    /// 上一帧原声是否在播（起播/播完边沿）。
    voice_audible: bool,
    /// 引擎位置被回退、读档或跳转改写：下一帧必须重新进入台词节点。
    ///
    /// 只清 `line` 不够：回退再前进会回到同一个节点 id，`line != Some(node)`
    /// 的换行检测会漏掉这一次，玩家就再也听不到这一句。
    line_reset: bool,
    /// 窗口列表条目 → 既有 `Action`：读屏激活条目时走同一条通路，不另开一套逻辑。
    row_actions: Vec<(NodeId, Action)>,
    /// 普通控件 → 既有 `Action`（滑块除外：它只接受增减，不接受点击）。
    control_actions: Vec<(NodeId, Action)>,
    /// 滑块控件 → 既有 `SliderTarget`：读屏的增减动作直接改设置。
    slider_actions: Vec<(NodeId, SliderTarget)>,
    /// 翻窗节点 →（列表键，向后翻）。
    paging: Vec<(NodeId, String, bool)>,
    /// 读屏翻窗覆盖：每张列表的既有锚点、实际偏移与可见总数。
    ///
    /// 玩家自己滚动列表（锚点变化）时覆盖作废，窗口重新跟回既有状态。
    windows: Vec<WindowState>,
    /// 演出线索的边沿检测：只在真的变化时播报一次。
    last_date: String,
    choices_open: bool,
    last_movie: Option<String>,
    last_cg: Option<String>,
    last_achievement: Option<u8>,
    last_orbs: usize,
    modal: bool,
    /// 最近一次投影的整页快照：Android 桥接整页推送，Java 侧不做增量合并。
    snapshot: Option<Snapshot>,
    /// 快照是否脏了：只有脏了才推给 Java，避免每帧跨一次 JNI。
    snapshot_dirty: bool,
}

impl State {
    fn new(runtime: A11yRuntime) -> Self {
        Self {
            runtime,
            panel_open: false,
            announcer: String::new(),
            outbox: Vec::new(),
            update: None,
            earcons: Vec::new(),
            line: None,
            voice_audible: false,
            line_reset: false,
            row_actions: Vec::new(),
            control_actions: Vec::new(),
            slider_actions: Vec::new(),
            paging: Vec::new(),
            windows: Vec::new(),
            last_date: String::new(),
            choices_open: false,
            last_movie: None,
            last_cg: None,
            last_achievement: None,
            last_orbs: 0,
            modal: false,
            snapshot: None,
            snapshot_dirty: false,
        }
    }

    fn publish(&mut self, announcements: Vec<Announcement>) {
        for announcement in announcements {
            self.announcer = announcement.text.clone();
            self.outbox.push(announcement);
        }
    }

    fn notice(&mut self, now_ms: u64, text: String, kind: AnnouncementKind) {
        let out = self
            .runtime
            .narration_mut()
            .map(|narration| narration.announce_notice(now_ms, text, kind))
            .unwrap_or_default();
        self.publish(out);
    }

    fn earcon(&mut self, kind: Earcon, now_ms: u64) {
        if let Some(samples) = self.runtime.request_earcon(kind, now_ms) {
            self.earcons.push(samples);
        }
    }

    /// 无声演出线索：台词还在读时排队，读完再补播；分支选项立刻抢占。
    fn cue(&mut self, now_ms: u64, cue: Cue) {
        let out = self
            .runtime
            .narration_mut()
            .map(|narration| narration.announce_cue(now_ms, cue))
            .unwrap_or_default();
        self.publish(out);
    }

    /// 换行：上一句的原声边沿不能算到这一句头上。
    ///
    /// 连续两句都有配音、玩家在第一句还没播完就推进时，这里必须在**同一帧**
    /// 立刻确认第二句的起播；否则协调器的 500 ms 兜底会把第二句的中文抢读出来，
    /// 直接违反「原声播完再接中文」。
    pub(super) fn enter_line(&mut self, now_ms: u64, input: LineInput, speaking: bool) {
        self.line = Some(input.node);
        self.voice_audible = false;
        let out = self.runtime.enter_line(now_ms, input);
        self.publish(out);
        if speaking {
            self.runtime.voice_started();
            self.voice_audible = true;
        }
    }

    /// 原声起播/播完边沿。
    pub(super) fn sync_voice(&mut self, now_ms: u64, speaking: bool) {
        if speaking && !self.voice_audible {
            self.runtime.voice_started();
        } else if !speaking && self.voice_audible {
            let out = self.runtime.voice_finished(now_ms);
            self.publish(out);
        }
        self.voice_audible = speaking;
    }

    pub(super) fn runtime(&self) -> &A11yRuntime {
        &self.runtime
    }

    pub(super) fn runtime_mut(&mut self) -> &mut A11yRuntime {
        &mut self.runtime
    }

    pub(super) fn panel_open(&self) -> bool {
        self.panel_open
    }

    pub(super) fn take_announcements(&mut self) -> Vec<Announcement> {
        std::mem::take(&mut self.outbox)
    }

    pub(super) fn take_update(&mut self) -> Option<TreeUpdate> {
        self.update.take()
    }

    pub(super) fn take_earcons(&mut self) -> Vec<Vec<f32>> {
        std::mem::take(&mut self.earcons)
    }

    /// 读屏激活某个列表条目时对应的既有 `Action`。
    pub(super) fn row_action(&self, id: NodeId) -> Option<&Action> {
        self.row_actions
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .map(|(_, action)| action)
    }

    /// 读屏激活某个普通控件时对应的既有 `Action`。
    pub(super) fn control_action(&self, id: NodeId) -> Option<&Action> {
        self.control_actions
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .map(|(_, action)| action)
    }

    /// 读屏对某个滑块做增减时对应的既有 `SliderTarget`。
    pub(super) fn slider_action(&self, id: NodeId) -> Option<SliderTarget> {
        self.slider_actions
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .map(|(_, target)| *target)
    }

    /// 读屏翻窗：返回这个节点所属的列表键与方向。
    pub(super) fn paging_action(&self, id: NodeId) -> Option<(&str, bool)> {
        self.paging
            .iter()
            .find(|(candidate, _, _)| *candidate == id)
            .map(|(_, key, forward)| (key.as_str(), *forward))
    }

    fn remember_window(&mut self, key: &str, anchor: usize, offset: usize, total: usize) {
        self.windows.retain(|window| window.key != key);
        self.windows.push(WindowState {
            key: key.to_owned(),
            anchor,
            offset,
            total,
        });
    }
}

/// 视图 → `ids::view` 槽位。22 个既有 `View` 一一对应，编号只增不改。
fn view_slot(view: View) -> u8 {
    match view {
        View::Title => slot::TITLE,
        View::Play => slot::PLAY,
        View::Pause => slot::PAUSE,
        View::TitleConfirm => slot::TITLE_CONFIRM,
        View::Save => slot::SAVE,
        View::Load => slot::LOAD,
        View::History => slot::HISTORY,
        View::Settings => slot::SETTINGS,
        View::Fonts => slot::FONTS,
        View::Scenes => slot::SCENES,
        View::End => slot::END,
        View::Credits => slot::CREDITS,
        View::Extras => slot::EXTRAS,
        View::MusicRoom => slot::MUSIC_ROOM,
        View::CgGallery => slot::CG_GALLERY,
        View::Achievements => slot::ACHIEVEMENTS,
        View::Timeline => slot::TIMELINE,
        View::BookTimeline => slot::BOOK_TIMELINE,
        View::BookGallery => slot::BOOK_GALLERY,
        View::QuitConfirm => slot::QUIT_CONFIRM,
        View::Continue => slot::CONTINUE,
        View::LegacyImport => slot::LEGACY_IMPORT,
    }
}

/// 视图的中文名：读屏播报「已返回 <界面名>」与模态层标题都用它。
fn view_title(view: View) -> &'static str {
    match view {
        View::Title => "标题",
        View::Play => "阅读",
        View::Pause => "暂停菜单",
        View::TitleConfirm => "返回标题确认",
        View::Save => "存档",
        View::Load => "读档",
        View::History => "历史记录",
        View::Settings => "设置",
        View::Fonts => "字体",
        View::Scenes => "场景",
        View::End => "结局",
        View::Credits => "制作人员",
        View::Extras => "附加内容",
        View::MusicRoom => "音乐鉴赏室",
        View::CgGallery => "CG 鉴赏",
        View::Achievements => "成就",
        View::Timeline => "剧情时间线",
        View::BookTimeline => "追加篇章时间线",
        View::BookGallery => "追加篇章画册",
        View::QuitConfirm => "退出确认",
        View::Continue => "继续游戏",
        View::LegacyImport => "旧版存档导入",
    }
}

/// `[x, y, w, h]` → `[x0, y0, x1, y1]`。
fn bounds(rect: Rect) -> [f64; 4] {
    [
        f64::from(rect[0]),
        f64::from(rect[1]),
        f64::from(rect[0] + rect[2]),
        f64::from(rect[1] + rect[3]),
    ]
}

fn overlap(a: Rect, b: Rect) -> f32 {
    let left = a[0].max(b[0]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let top = a[1].max(b[1]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    (right - left).max(0.) * (bottom - top).max(0.)
}

/// 动作兜底中文名。
///
/// 正常情况下按钮名称取自这一帧里与它重叠的文字；只有纯图标按钮才落到这里，
/// 因此这张表必须覆盖全部动作，绝不能留空——匿名交互节点由单测拦截。
fn action_label(action: &Action) -> String {
    match action {
        Action::Customize(_) => "自定义".to_owned(),
        Action::Update(_) => "内容更新".to_owned(),
        Action::Controller(_) => "手柄设置".to_owned(),
        Action::LegacyImport(_) => "旧版存档导入".to_owned(),
        Action::Start(_) => "开始游戏".to_owned(),
        Action::StartAfterStory => "开始 After Story".to_owned(),
        Action::TomoyoAfter => "智代 After".to_owned(),
        Action::Jump(_) => "跳转到剧情".to_owned(),
        Action::Calendar(_) => "日历".to_owned(),
        Action::Continue => "继续".to_owned(),
        Action::Advance => "推进对话".to_owned(),
        Action::Rollback => "回看上一句".to_owned(),
        Action::Open(view) => format!("打开{}", view_title(*view)),
        Action::Back => "返回".to_owned(),
        Action::Save(slot) => format!("存档槽位 {}", slot + 1),
        Action::Load(slot) => format!("读档槽位 {}", slot + 1),
        Action::ArchivePage(page) => format!("存档第 {} 页", page + 1),
        Action::PickArchive(index) => format!("选择存档 {}", index + 1),
        Action::ArchiveMode(_) => "存档模式切换".to_owned(),
        Action::ArchiveRead => "读取所选存档".to_owned(),
        Action::ArchiveDecide(_) => "确认存档操作".to_owned(),
        Action::Auto => "自动阅读".to_owned(),
        Action::Replay => "重听原版配音".to_owned(),
        Action::SelectFont(_, _) => "选择字体".to_owned(),
        Action::FontDropdown(_) => "字体下拉列表".to_owned(),
        Action::FontDropdownScroll(_) => "滚动字体列表".to_owned(),
        Action::FontScope(_) => "字体作用范围".to_owned(),
        Action::FontSearch => "搜索字体".to_owned(),
        Action::ResetFonts => "恢复默认字体".to_owned(),
        Action::FontStyle(_, _) => "字体样式".to_owned(),
        Action::TextMode(_) => "文本语言模式".to_owned(),
        Action::FontEditTarget(_) => "字体编辑对象".to_owned(),
        Action::FontSizeInput => "输入字号".to_owned(),
        Action::FontSizeReset(_) => "重置字号".to_owned(),
        Action::FontShadow(_) => "字体阴影".to_owned(),
        Action::OpenFontColor(_) => "打开字体颜色".to_owned(),
        Action::CloseFontColor => "关闭字体颜色".to_owned(),
        Action::FontColorPreset(_) => "字体颜色预设".to_owned(),
        Action::PickHd => "选择高清立绘".to_owned(),
        Action::SetHd(_) => "高清立绘开关".to_owned(),
        Action::SettingsTab(index) => format!("设置分页 {}", index + 1),
        Action::Setting(_) => "设置项".to_owned(),
        Action::SelectVoice(index) => format!("角色语音 {}", index + 1),
        Action::ScrollVoice(_) => "滚动角色语音".to_owned(),
        Action::SettingsShortcut(index) => format!("快捷键槽位 {}", index + 1),
        Action::Binding(_) => "键位设置".to_owned(),
        Action::ToggleDialogue => "隐藏对话框".to_owned(),
        Action::ReturnFromSettings => "从设置返回".to_owned(),
        Action::VoicePreview(index) => format!("试听角色语音 {}", index + 1),
        Action::ResetSettings => "恢复默认设置".to_owned(),
        Action::RequestReset(_) => "请求重置设置".to_owned(),
        Action::CancelReset => "取消重置".to_owned(),
        Action::ConfirmReset => "确认重置".to_owned(),
        Action::Slider(_) => "滑块".to_owned(),
        Action::AudioPreview(_) => "试听音量".to_owned(),
        Action::ReplayPreview => "重听试听".to_owned(),
        Action::Skip => "快进".to_owned(),
        Action::HistoryVoice(_) => "重听这一句的配音".to_owned(),
        Action::HistoryJump(index) => format!("从第 {} 条继续", index + 1),
        Action::FavoriteLine(index) => format!("收藏第 {} 条", index + 1),
        Action::FinishHistoryJump => "完成历史跳转".to_owned(),
        Action::CloseHistory => "关闭历史记录".to_owned(),
        Action::HistoryLanguages => "历史记录语言".to_owned(),
        Action::HistoryLanguage(_) => "切换历史记录语言".to_owned(),
        Action::Scroll(_) => "滚动".to_owned(),
        Action::Choice(index) => format!("选项 {}", index + 1),
        Action::Quit => "退出游戏".to_owned(),
        Action::Fullscreen => "切换全屏".to_owned(),
        Action::Music(_) => "音乐鉴赏".to_owned(),
        Action::Gallery(_) => "CG 鉴赏".to_owned(),
        Action::Achievement(_) => "成就".to_owned(),
        Action::Timeline(_) => "时间线".to_owned(),
        Action::BookPage(_) => "追加篇章翻页".to_owned(),
        Action::BookMap(_) => "追加篇章地图".to_owned(),
        Action::BookImage(_) => "追加篇章图片".to_owned(),
        Action::ReturnToMain => "返回本篇".to_owned(),
        Action::SkipTitle => "跳过标题".to_owned(),
        // 标题菜单的文字是贴图（`title_lettering`），`a11y_button_label` 找不到
        // 可重叠的文本层，只能落到这里；必须给出真实菜单名，否则读屏只会念
        // 「第 N 项」，盲人玩家无法知道哪一项是开始游戏、哪一项是退出。
        Action::TitleSelect(index) => match index {
            0 => "开始游戏".to_owned(),
            1 => "读取存档".to_owned(),
            2 => "时间线".to_owned(),
            3 => "环境设置".to_owned(),
            4 => "特别收录".to_owned(),
            5 => "退出游戏".to_owned(),
            _ => format!("标题菜单第 {} 项", index + 1),
        },
        Action::ReviewGroup(index) => format!("回顾分组 {}", index + 1),
        Action::ReviewPage(_) => "回顾翻页".to_owned(),
        Action::ReviewChapter(_) => "回顾章节".to_owned(),
        Action::ReviewChapterPage(_) => "回顾章节翻页".to_owned(),
        Action::ReviewSearch => "搜索回顾".to_owned(),
        Action::ReviewClearSearch => "清空搜索".to_owned(),
        // `Action::Ignore` 是纯拦截区，在投影前就被摘掉，不会走到这里。
        Action::Ignore => "忽略".to_owned(),
    }
}

/// 历史条目级动作。
///
/// `has_voice == false` 的行不挂「重听这一句的配音」：给玩家一个点了没反应的
/// 动作，比不给更糟。
fn history_row_actions(has_voice: bool) -> Vec<CustomAction> {
    let mut out = Vec::new();
    if has_voice {
        out.push(CustomAction {
            id: custom_action::HISTORY_REPLAY_VOICE,
            description: "重听这一句的配音".to_owned(),
        });
    }
    out.push(CustomAction {
        id: custom_action::HISTORY_CONTINUE,
        description: "从这一句继续".to_owned(),
    });
    out.push(CustomAction {
        id: custom_action::HISTORY_FAVORITE,
        description: "收藏这一句".to_owned(),
    });
    out
}

fn work_title() -> String {
    clannad_remake::content::active_work().title().to_owned()
}

/// `director.state.date` 形如「4月14日 · 第一章」：日期与章节各取一半。
fn split_date(raw: &str) -> (String, String) {
    match raw.split_once('·') {
        Some((date, scene)) => (date.trim().to_owned(), scene.trim().to_owned()),
        None => (raw.trim().to_owned(), String::new()),
    }
}

/// 列表访问器给无障碍投影的窗口视图。
///
/// **只有窗口内的 ≤24 条携带字符串**。时间线有 6,700 个剧情节点，逐帧为全部
/// 条目克隆可访问名称，等于给无障碍模式白加一份与列表长度成正比的堆开销。
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ListWindow {
    /// 可见条目总数（防剧透隐藏的不计入）。
    pub total: usize,
    /// 既有状态给出的窗口起点（未应用读屏翻窗覆盖）。
    pub anchor: usize,
    /// 实际窗口起点（已按总数夹紧）。
    pub offset: usize,
    /// 窗口内条目：稳定键、可访问名称、取值。
    pub rows: Vec<(String, String, String)>,
    /// 读屏当前聚焦条目的稳定键；不在可见集合里时为 `None`。
    pub focus: Option<String>,
}

/// 把「锚点偏移 + 读屏翻窗覆盖」夹紧成窗口区间 `[offset, end)`。
///
/// 列表访问器统一走这里：可见总数、窗口起点与窗口大小只有一处实现，
/// 六个列表不会各自夹错。
pub(super) fn a11y_window(total: usize, anchor: usize, window: Option<usize>) -> (usize, usize) {
    let offset = window.unwrap_or(anchor).min(total.saturating_sub(1));
    let end = offset.saturating_add(MAX_WINDOW_ITEMS).min(total);
    (offset, end)
}

/// 一张列表窗口的读屏状态：既有锚点、实际偏移与可见总数。
#[derive(Clone, Debug, PartialEq)]
struct WindowState {
    key: String,
    anchor: usize,
    offset: usize,
    total: usize,
}

/// 一个控件的语义外形：角色、状态、取值、可接受的动作与节点种类。
struct ControlShape {
    role: Role,
    selected: Option<bool>,
    toggled: Option<bool>,
    value: String,
    actions: Vec<PlatformAction>,
    /// 节点种类位段：滑块走 `kind::SLIDER`，其余走 `kind::BUTTON`。
    kind: u8,
    /// 滑块目标；非滑块为 `None`。
    target: Option<SliderTarget>,
}

/// 一张窗口列表的投影产物：窗口输入 + 回传表。
struct ListProjection {
    input: WindowInput,
    /// 条目节点 id → 条目稳定键。
    row_ids: Vec<(NodeId, String)>,
    /// 翻窗节点 id →（向后翻）。只记录真正会被投影出来的翻窗节点。
    paging_ids: Vec<(NodeId, bool)>,
    /// 读屏当前聚焦条目的节点 id。
    focus: Option<NodeId>,
    /// 既有锚点偏移（判定读屏翻窗覆盖是否还有效）。
    anchor: usize,
}

/// 一次投影里需要回传给平台层的「节点 id → 既有动作」映射。
#[derive(Default)]
struct NodeMaps {
    rows: Vec<(NodeId, Action)>,
    controls: Vec<(NodeId, Action)>,
    sliders: Vec<(NodeId, SliderTarget)>,
    paging: Vec<(NodeId, String, bool)>,
    /// 列表键 →（锚点偏移，实际窗口偏移，可见总数）。
    windows: Vec<(String, usize, usize, usize)>,
}

impl Ui {
    /// 是否已激活。平台层的一切语义工作都必须先过这一关。
    pub(crate) fn a11y_active(&self) -> bool {
        self.a11y.is_some()
    }

    pub(super) fn a11y_state(&self) -> Option<&State> {
        self.a11y.as_ref()
    }

    pub(super) fn a11y_state_mut(&mut self) -> Option<&mut State> {
        self.a11y.as_mut()
    }

    /// 平台层取走待播报内容。休眠态零分配：只有一次 `is_none()` 判断。
    pub(crate) fn a11y_take_announcements(&mut self) -> Vec<Announcement> {
        match self.a11y.as_mut() {
            Some(state) => state.take_announcements(),
            None => Vec::new(),
        }
    }

    /// 平台层取走待播放的耳标音（全部代码合成，零新增音频文件）。
    pub(crate) fn a11y_take_earcons(&mut self) -> Vec<Vec<f32>> {
        match self.a11y.as_mut() {
            Some(state) => state.take_earcons(),
            None => Vec::new(),
        }
    }

    /// 平台层取走脏了的整页快照；没脏就返回 `None`，一次 JNI 都不跨。
    pub(crate) fn a11y_take_snapshot(&mut self) -> Option<Snapshot> {
        let state = self.a11y.as_mut()?;
        if !std::mem::take(&mut state.snapshot_dirty) {
            return None;
        }
        state.snapshot.clone()
    }

    /// 激活。平台层精准检测到读屏时用 `ScreenReaderDetected`，
    /// 玩家手动开启内置自发声时用 `SelfVoicing`。
    pub(crate) fn a11y_activate(&mut self, source: Activation) {
        if self.a11y.is_some() {
            return;
        }
        let now = self.director.now_ms;
        let mut runtime = A11yRuntime::new(self.settings.accessibility);
        let hint = runtime.activate(now, source);
        let mut state = State::new(runtime);
        if let Some(announcement) = hint {
            state.announcer = announcement.text.clone();
            state.outbox.push(announcement);
        }
        // 边沿检测以「激活这一刻的现状」为起点：激活本身不许补播一串
        // 「日期变了」「影片开始」的假线索。
        state.last_date = self.director.state.date.clone();
        state.last_orbs = self.a11y_orbs().0;
        state.last_cg = self.a11y_event_cg_title().map(str::to_owned);
        state.last_movie = self
            .director
            .state
            .effects
            .movie
            .as_ref()
            .map(|movie| movie.resource.clone());
        state.choices_open = !self.director.choice_options().is_empty();
        state.last_achievement = self.achievements.a11y_notice_id();
        state.modal = self.a11y_modal(self.view);
        let spoken = state.runtime.hint_spoken();
        self.a11y = Some(state);
        if spoken != self.settings.accessibility.hint_spoken {
            // 首次指引跨进程只播一次：播过就落盘。
            self.settings.accessibility.hint_spoken = spoken;
            self.save_settings();
        }
    }

    /// 回到休眠态：整个 `State` 直接丢弃，不留任何后续影响。
    ///
    /// 丢弃之前必须**以当前最大代际**释放朗读通道：`Audio::set_narrating`
    /// 会丢弃代际更小的调用，只清状态不清通道的话，BGM ducking 与 `Auto`
    /// 翻页等待会永远卡在「朗读还在出声」。
    pub(crate) fn a11y_deactivate(&mut self) {
        let Some(state) = self.a11y.take() else {
            return;
        };
        let generation = state
            .runtime
            .narration_flag()
            .0
            .max(self.audio.narration_generation());
        self.audio.set_narrating(generation, false);
    }

    /// 引擎位置被回退、读档或跳转改写：下一帧必须重新进入台词节点。
    pub(super) fn a11y_reset_line(&mut self) {
        if let Some(state) = self.a11y.as_mut() {
            state.line_reset = true;
        }
    }

    /// 标题页光玉「已点亮 / 总数」（无障碍播报用）。
    fn a11y_orbs(&self) -> (usize, usize) {
        self.title_orb_counts()
    }

    /// 当前是否正显示事件 CG；有则返回它的可读名称。
    ///
    /// 资源 id 在引擎里没有显示名映射，这里只查既有 CG 相册的分组标题：
    /// 查不到就不播报，绝不把 `CGNG10` 这种 id 当成人话念给玩家听。
    fn a11y_event_cg_title(&self) -> Option<&'static str> {
        let resource = self.director.state.resource.as_str();
        if !resource.starts_with("CG") {
            return None;
        }
        super::cg_gallery::artwork_title(resource)
    }

    /// 无障碍快捷键路由。返回 `true` 表示这一下按键已被无障碍消费。
    pub(super) fn a11y_route_shortcut(&mut self, key: &Key) -> bool {
        // 文本输入态（字体搜索、键位捕获）下所有无障碍快捷键让路。
        if self.text_search_active() || self.inputs.edit.is_some() {
            return false;
        }
        let Key::Character(character) = key else {
            return false;
        };
        let mut chars = character.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if chars.next().is_some() {
            return false;
        }
        // 全程不分配：休眠态下这一步必须零堆分配。
        let upper = first.to_ascii_uppercase();
        let shift = self.panel.shift;
        let shortcut = match (shift, upper) {
            (true, 'A') => ShortcutKey::ShiftA,
            (true, 'V') => ShortcutKey::ShiftV,
            (true, 'S') => ShortcutKey::ShiftS,
            (false, 'R') => ShortcutKey::R,
            (false, 'V') => ShortcutKey::V,
            (false, 'I') => ShortcutKey::I,
            (false, 'B') => ShortcutKey::B,
            (false, 'A') => ShortcutKey::A,
            _ => return false,
        };
        if shortcut == ShortcutKey::ShiftA {
            // 始终可用：休眠态下这一步就是唯一的唤醒入口（防锁死）。
            if self.a11y.is_none() {
                self.a11y_activate(Activation::SelfVoicing);
            }
            self.a11y_toggle_panel();
            return true;
        }
        // 休眠态：单字母与 Shift+V/S 一律不响应，且不分配任何内存。
        let panel_open = match self.a11y.as_ref() {
            Some(state) => state.panel_open,
            None => return false,
        };
        // 单字母键一律让路玩家自定义键位：玩家绑了就不能被无障碍抢走。
        //
        // 面板打开时例外：模态层里的 `R` 是防锁死一键重置，让路给玩家改键
        // 等于把最后一条逃生通道也交出去。
        if !shift && !panel_open {
            let mut buffer = [0u8; 4];
            if self
                .settings
                .bindings
                .owner(upper.encode_utf8(&mut buffer))
                .is_some()
            {
                return false;
            }
        }
        let context = KeyContext {
            in_panel: panel_open,
            text_input: false,
            reading: self.view == View::Play,
        };
        let action = match self.a11y.as_mut() {
            Some(state) => state.runtime.shortcut(shortcut, context),
            None => None,
        };
        let Some(action) = action else {
            return false;
        };
        self.a11y_dispatch(action, None);
        true
    }

    /// 面板打开时键盘完整拦截：任何按键都不许穿透到底层界面。
    ///
    /// 模态层一旦漏键，方向键就会同时推进剧情、Enter 就会同时点到底层按钮，
    /// 玩家在面板里改一个开关却把对话翻走了。
    pub(super) fn a11y_panel_key(&mut self, key: &Key) -> bool {
        let Some(state) = self.a11y.as_ref() else {
            return false;
        };
        if !state.panel_open {
            return false;
        }
        let now = self.director.now_ms;
        if matches!(key, Key::Named(NamedKey::Escape)) {
            if let Some(state) = self.a11y.as_mut() {
                state.panel_open = false;
            }
            let title = view_title(self.view);
            self.a11y_notice(format!("已返回{title}"));
            return true;
        }
        let events = {
            let Some(state) = self.a11y.as_mut() else {
                return true;
            };
            let Some(panel) = state.runtime.panel_mut() else {
                return true;
            };
            match key {
                Key::Named(NamedKey::ArrowUp) => panel.move_focus(-1),
                Key::Named(NamedKey::ArrowDown) => panel.move_focus(1),
                Key::Named(NamedKey::ArrowLeft) => panel.adjust(-1),
                Key::Named(NamedKey::ArrowRight) => panel.adjust(1),
                Key::Named(NamedKey::Enter | NamedKey::Space) => panel.activate(),
                // 其余按键一律吃掉：模态层不许穿透到底层界面。
                _ => return true,
            }
        };
        self.a11y_panel_events(events, now);
        true
    }

    fn a11y_toggle_panel(&mut self) {
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        state.panel_open = !state.panel_open;
        if state.panel_open {
            let readback = state.runtime.panel().readback();
            state.notice(
                now,
                format!("无障碍快捷设置。{readback}"),
                AnnouncementKind::Panel,
            );
        } else {
            state.notice(
                now,
                "已关闭无障碍快捷设置".to_owned(),
                AnnouncementKind::Panel,
            );
        }
    }

    fn a11y_cancel(&mut self) {
        if let Some(state) = self.a11y.as_mut() {
            state.runtime.cancel();
        }
    }

    fn a11y_notice(&mut self, text: String) {
        let now = self.director.now_ms;
        if let Some(state) = self.a11y.as_mut() {
            state.notice(now, text, AnnouncementKind::Panel);
        }
    }

    fn a11y_speak(&mut self, secondary: bool) {
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        let out = state
            .runtime
            .narration_mut()
            .map(|narration| {
                if secondary {
                    narration.speak_secondary(now)
                } else {
                    narration.speak_now(now)
                }
            })
            .unwrap_or_default();
        state.publish(out);
    }

    /// 状态速报：作品 · 日期 · 场景 · 在场人物 · 自动/快进状态。
    fn a11y_status_report(&mut self) {
        let now = self.director.now_ms;
        let work = work_title();
        let (date, scene) = split_date(&self.director.state.date);
        // 立绘资源 id 在引擎里没有显示名映射，因此在场人物只报当前说话人，
        // 绝不凭资源 id 编造名字。
        let speaker = if self.view == View::Play {
            self.dialogue_speaker(self.engine.node())
        } else {
            String::new()
        };
        let cast: Vec<&str> = if speaker.trim().is_empty() {
            Vec::new()
        } else {
            vec![speaker.as_str()]
        };
        let automatic = self.automatic;
        let skipping = self.skipping;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        let input = StatusInput {
            work: &work,
            date: &date,
            scene: &scene,
            cast: &cast,
            automatic,
            skipping,
        };
        let out = state
            .runtime
            .narration_mut()
            .map(|narration| narration.announce_status(now, &input))
            .unwrap_or_default();
        state.publish(out);
    }

    fn a11y_panel_cycle(&mut self, row: PanelRow) {
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        let delta = row.index() as i32 - state.runtime.panel().focus_index() as i32;
        let mut events = state
            .runtime
            .panel_mut()
            .map(|panel| panel.move_focus(delta))
            .unwrap_or_default();
        events.extend(
            state
                .runtime
                .panel_mut()
                .map(|panel| panel.adjust(1))
                .unwrap_or_default(),
        );
        self.a11y_panel_events(events, now);
    }

    fn a11y_panel_reset(&mut self) {
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        let events = state
            .runtime
            .panel_mut()
            .map(|panel| panel.reset_defaults())
            .unwrap_or_default();
        self.a11y_panel_events(events, now);
    }

    fn a11y_panel_events(&mut self, events: Vec<PanelEvent>, now: u64) {
        let mut changed: Option<AccessibilitySettings> = None;
        if let Some(state) = self.a11y.as_mut() {
            for event in events {
                match event {
                    PanelEvent::Readback(text) => {
                        state.notice(now, text, AnnouncementKind::Panel);
                    }
                    PanelEvent::Earcon(kind) => state.earcon(kind, now),
                    // `Panel` 已经在产生 `Boundary` / `Reset` 的同一次调用里
                    // 给出过耳标音与回读：这里再补一次就是同一件事响两遍。
                    PanelEvent::Boundary | PanelEvent::Reset => {}
                    PanelEvent::Changed(settings) => {
                        state.runtime.sync_settings(settings);
                        changed = Some(settings);
                    }
                }
            }
        }
        let Some(settings) = changed else {
            return;
        };
        self.settings.accessibility = settings;
        self.save_settings();
        if settings.mode == crate::settings::AccessibilityMode::Off {
            // 玩家明确关掉输出：回到休眠态，零残留。丢弃状态之前必须先以
            // 当前最大代际释放朗读通道，否则 BGM ducking 与 `Auto` 等待会
            // 永远卡在「朗读还在出声」。
            self.a11y_deactivate();
        }
    }

    /// 平台层回传动作的分发。全部走既有 `Action` 通路，不另开一套逻辑。
    ///
    /// `target` 是被操作的那个节点：历史条目级动作必须按它定位行，
    /// 不能依赖可能为 `None` 的 `history.focus`——读屏焦点和游戏焦点是两回事。
    fn a11y_dispatch(&mut self, action: A11yAction, target: Option<NodeId>) -> Signal {
        match action {
            A11yAction::OpenPanel => {
                self.a11y_toggle_panel();
                Signal::None
            }
            A11yAction::ReplayVoice => {
                self.a11y_cancel();
                self.perform(Action::Replay)
            }
            A11yAction::SpeakTranslation => {
                self.a11y_speak(false);
                Signal::None
            }
            A11yAction::SpeakSecondary => {
                self.a11y_speak(true);
                Signal::None
            }
            A11yAction::StatusReport => {
                self.a11y_status_report();
                Signal::None
            }
            A11yAction::OpenHistory => {
                self.a11y_cancel();
                self.perform(Action::Open(View::History))
            }
            A11yAction::QuickSave => self.perform(Action::Save(0)),
            A11yAction::ToggleAuto => {
                let signal = self.perform(Action::Auto);
                let text = if self.automatic {
                    "自动阅读：开"
                } else {
                    "自动阅读：关"
                };
                self.a11y_notice(text.to_owned());
                signal
            }
            A11yAction::OpenPauseMenu => {
                self.a11y_cancel();
                self.perform(Action::Open(View::Pause))
            }
            A11yAction::HistoryReplayVoice => {
                let clip = self
                    .a11y_history_row(target)
                    .and_then(|index| self.history.a11y_row_voice(index));
                match clip {
                    Some(clip) => self.perform(Action::HistoryVoice(clip)),
                    None => Signal::None,
                }
            }
            A11yAction::HistoryContinue => match self.a11y_history_row(target) {
                Some(index) => {
                    self.a11y_cancel();
                    self.perform(Action::HistoryJump(index))
                }
                None => Signal::None,
            },
            A11yAction::HistoryFavorite => match self.a11y_history_row(target) {
                Some(index) => self.perform(Action::FavoriteLine(index)),
                None => Signal::None,
            },
            A11yAction::CycleOutputMode => {
                self.a11y_panel_cycle(PanelRow::Mode);
                Signal::None
            }
            A11yAction::CycleSpeechPolicy => {
                self.a11y_panel_cycle(PanelRow::SpeechPolicy);
                Signal::None
            }
            A11yAction::ResetPanelDefaults => {
                self.a11y_panel_reset();
                Signal::None
            }
        }
    }

    /// 条目级历史动作作用于哪一行：优先按被操作的节点定位。
    fn a11y_history_row(&self, target: Option<NodeId>) -> Option<usize> {
        let state = self.a11y.as_ref()?;
        if let Some(target) = target {
            return state.row_actions.iter().find_map(|(id, action)| {
                (*id == target).then_some(action).and_then(|action| match action {
                    Action::HistoryJump(index) => Some(*index),
                    _ => None,
                })
            });
        }
        self.history.a11y_focus()
    }

    /// 面板行节点 → 面板行。面板打开时才认，其余节点一律不认。
    fn a11y_panel_row(&self, target: NodeId) -> Option<PanelRow> {
        let state = self.a11y.as_ref()?;
        if !state.panel_open {
            return None;
        }
        let panel = state.runtime.panel();
        PanelRow::ALL
            .iter()
            .copied()
            .find(|row| panel.row_id(*row) == target)
    }

    /// 读屏翻窗：真正推进或回退列表窗口偏移，并回读新的范围。
    fn a11y_page_window(&mut self, key: &str, forward: bool) {
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        let Some(window) = state.windows.iter_mut().find(|window| window.key == key) else {
            return;
        };
        let last = window.total.saturating_sub(1);
        window.offset = if forward {
            window.offset.saturating_add(MAX_WINDOW_ITEMS).min(last)
        } else {
            window.offset.saturating_sub(MAX_WINDOW_ITEMS)
        };
        let text = format!(
            "已翻到第 {} 至 {} 项，共 {} 项",
            window.offset + 1,
            window.offset.saturating_add(MAX_WINDOW_ITEMS).min(window.total),
            window.total
        );
        state.notice(now, text, AnnouncementKind::Panel);
    }

    /// 平台层回传节点动作的**统一入口**。
    ///
    /// 读屏点按钮、翻列表、操作面板行、执行条目级自定义动作，全部从这里进；
    /// 每一类都回到既有的 `Action` / `Panel` / `SliderTarget` 通路，不另开一套逻辑。
    pub(crate) fn a11y_perform_node_action(
        &mut self,
        target: NodeId,
        action: PlatformAction,
        custom: Option<i32>,
    ) -> Signal {
        // 休眠态零工作：不查表、不分配、不播报。
        if self.a11y.is_none() {
            return Signal::None;
        }
        let now = self.director.now_ms;
        if let Some(id) = custom {
            let Some(action) = a11y_action_for(id) else {
                return Signal::None;
            };
            return self.a11y_dispatch(action, Some(target));
        }
        // 面板行：按被操作的节点路由，不看当前焦点行。
        if let Some(row) = self.a11y_panel_row(target) {
            let events = {
                let Some(state) = self.a11y.as_mut() else {
                    return Signal::None;
                };
                let Some(panel) = state.runtime.panel_mut() else {
                    return Signal::None;
                };
                panel.focus_row(row);
                match action {
                    PlatformAction::Increment => panel.adjust(1),
                    PlatformAction::Decrement => panel.adjust(-1),
                    _ => panel.activate(),
                }
            };
            self.a11y_panel_events(events, now);
            return Signal::None;
        }
        // 翻窗节点：真正推进/回退列表窗口偏移。
        if matches!(action, PlatformAction::ScrollUp | PlatformAction::ScrollDown) {
            let paging = self
                .a11y
                .as_ref()
                .and_then(|state| state.paging_action(target))
                .map(|(key, forward)| (key.to_owned(), forward));
            if let Some((key, forward)) = paging {
                self.a11y_page_window(&key, forward);
            }
            return Signal::None;
        }
        // 滑块只接受增减：`perform(Action::Slider)` 是空操作，点它没有意义。
        if matches!(action, PlatformAction::Increment | PlatformAction::Decrement) {
            let slider = self
                .a11y
                .as_ref()
                .and_then(|state| state.slider_action(target));
            if let Some(slider) = slider {
                let (min, max, step) = Ui::slider_range(slider);
                let old = self.slider_value(slider);
                let next = if matches!(action, PlatformAction::Increment) {
                    old + step
                } else {
                    old - step
                }
                .clamp(min, max);
                if (next - old).abs() > f32::EPSILON {
                    return self.change_setting(Ui::slider_change(slider, next - old));
                }
            }
            return Signal::None;
        }
        if !matches!(action, PlatformAction::Click) {
            return Signal::None;
        }
        let ui_action = self.a11y.as_ref().and_then(|state| {
            state
                .control_action(target)
                .or_else(|| state.row_action(target))
                .cloned()
        });
        match ui_action {
            Some(action) => self.perform(action),
            None if self.a11y_advance_target(target) => {
                // 推进与其他读屏动作一样：先取消在途朗读，再走既有 Action 通路。
                self.a11y_cancel();
                self.perform(Action::Advance)
            }
            None => Signal::None,
        }
    }

    /// 读屏双击正文或页面根：阅读页里等价于既有的 `Action::Advance`。
    ///
    /// 有分支选项或模态层时返回 false：这时双击正文只能读文本，不能替玩家
    /// 做任何推进/选择决定。
    fn a11y_advance_target(&self, target: NodeId) -> bool {
        self.view == View::Play
            && !self.a11y_modal(self.view)
            && self.director.choice_options().is_empty()
            && target.view() == slot::PLAY
            && matches!(target.kind(), kind::ROOT | kind::DIALOGUE_STATIC)
    }

    /// 平台层 TTS 结束回调。代际不匹配的迟到回调一律丢弃。
    pub(crate) fn a11y_speech_finished(&mut self, generation: u64) {
        if self.a11y.is_none() {
            return;
        }
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        let out = state.runtime.finished(now, generation);
        state.publish(out);
        let (generation, narrating) = state.runtime.narration_flag();
        self.audio.set_narrating(generation, narrating);
    }

    /// 每帧朗读推进。休眠态下只有一次 `is_none()` 判断，零分配、零副作用。
    pub(super) fn a11y_tick(&mut self) {
        // 休眠态：只有一次 `is_none()` 判断，绝不构造台词输入、不分配堆内存。
        if self.a11y.is_none() {
            return;
        }
        self.a11y_step();
        self.a11y_cues();
        let Some(state) = self.a11y.as_ref() else {
            return;
        };
        let (generation, narrating) = state.runtime.narration_flag();
        // 朗读通道占用必须先于 `audio.update_mix`：180 ms BGM ducking 与
        // `Auto` 等待都靠它。
        self.audio.set_narrating(generation, narrating);
    }

    fn a11y_step(&mut self) {
        let speaking = self.audio.speaking();
        self.a11y_step_with(speaking);
    }

    /// `speaking` 抽成参数：原声边沿逻辑必须能在没有声卡的测试里被验证。
    fn a11y_step_with(&mut self, speaking: bool) {
        let now = self.director.now_ms;
        let work = current_work();
        let line = self.a11y_line_input();
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        // 每帧同步作品槽位：切换作品后旧作品的身份不能继续用。
        state.runtime.set_work(work);
        let reset = std::mem::take(&mut state.line_reset);
        if reset || line.is_none() {
            // 离开阅读区、回退或读档：作废在途朗读，并让下一句重新进入协调器。
            if state.line.take().is_some() || reset {
                state.runtime.cancel();
                state.voice_audible = false;
            }
        }
        if let Some(input) = line
            && state.line != Some(input.node)
        {
            state.enter_line(now, input, speaking);
        }
        state.sync_voice(now, speaking);
        let out = state.runtime.tick(now);
        state.publish(out);
    }

    /// 无声演出线索：只在边沿上播报一次，绝不逐帧刷屏。
    fn a11y_cues(&mut self) {
        if self.a11y.is_none() {
            return;
        }
        let now = self.director.now_ms;
        let reading = self.view == View::Play;

        // —— 只读阶段：先算出这一帧的边沿，避免边借用边改状态 ——
        // 标题页激活时引擎还没有日期（`last_date` 记成空串）。旧判据要求
        // `!last_date.is_empty()`，于是整局游戏一次日期都不会播报：现在只要
        // 「在阅读区、日期非空、且与上次记下的不同」就算一次边沿。
        let date = (reading
            && !self.director.state.date.is_empty()
            && self
                .a11y
                .as_ref()
                .is_some_and(|state| state.last_date != self.director.state.date))
        .then(|| self.director.state.date.clone());

        let options = self.director.choice_options();
        let choices_open = !options.is_empty();
        let choices = (reading
            && choices_open
            && self
                .a11y
                .as_ref()
                .is_some_and(|state| !state.choices_open))
        .then(|| options.iter().map(|option| option.text.clone()).collect::<Vec<_>>());

        let movie_resource = self
            .director
            .state
            .effects
            .movie
            .as_ref()
            .map(|movie| movie.resource.as_str());
        let movie = (reading
            && self
                .a11y
                .as_ref()
                .is_some_and(|state| state.last_movie.as_deref() != movie_resource))
        .then(|| {
            movie_resource.map(|resource| {
                // 「可跳过」完全复用既有快进规则：真结局片尾与记忆影片（SZZC）
                // 期间 `update_skipping` 直接返回，这两段一律按不可跳过播报。
                let skippable = resource != "SZZC"
                    && self.director.state.effects.true_credits.is_none();
                (resource.to_owned(), skippable)
            })
        })
        .flatten();

        let cg_title = self.a11y_event_cg_title();
        let cg = (reading
            && self
                .a11y
                .as_ref()
                .is_some_and(|state| state.last_cg.as_deref() != cg_title))
        .then(|| cg_title.map(str::to_owned))
        .flatten();

        let notice_id = self.achievements.a11y_notice_id();
        let achievement = (self
            .a11y
            .as_ref()
            .is_some_and(|state| state.last_achievement != notice_id)
            && notice_id.is_some())
        .then(|| self.achievements.a11y_notice_title())
        .flatten();

        let orbs = self.a11y_orbs();
        let orb = (self.view == View::Title
            && self
                .a11y
                .as_ref()
                .is_some_and(|state| state.last_orbs != orbs.0))
        .then_some(orbs);

        let modal = self.a11y_modal(self.view);

        // —— 可写阶段：把边沿变成播报，并记住新的现状 ——
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        if state.modal != modal {
            state.modal = modal;
            state.earcon(Earcon::Modal, now);
        }
        if let Some(date) = date {
            state.last_date.clone_from(&date);
            state.cue(now, Cue::Date { date });
        }
        state.choices_open = choices_open;
        if let Some(options) = choices {
            // 分支选项必须立刻打断：玩家正在选分支，错过就回不去了。
            state.earcon(Earcon::Choice, now);
            state.cue(now, Cue::Choices { options });
        }
        if let Some((resource, skippable)) = movie {
            state.last_movie = Some(resource.clone());
            state.cue(
                now,
                Cue::Movie {
                    title: super::cg_gallery::artwork_title(&resource)
                        .map_or(resource, str::to_owned),
                    skippable,
                },
            );
        } else if movie_resource.is_none() {
            state.last_movie = None;
        }
        if let Some(title) = cg {
            state.last_cg = Some(title.clone());
            state.cue(now, Cue::EventCg { title });
        } else if cg_title.is_none() {
            state.last_cg = None;
        }
        if notice_id != state.last_achievement {
            state.last_achievement = notice_id;
            if let Some(title) = achievement {
                state.cue(now, Cue::Achievement { title });
            }
        }
        if let Some((lit, total)) = orb {
            state.last_orbs = lit;
            if lit > 0 {
                state.cue(
                    now,
                    Cue::Orb {
                        lit: lit.min(u8::MAX as usize) as u8,
                        total: total.min(u8::MAX as usize) as u8,
                    },
                );
            }
        }
    }

    /// 存档结果播报（`Ui::save` 与读档完成后调用）。
    pub(super) fn a11y_cue_save(&mut self, slot: usize, saved: bool) {
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        state.earcon(if saved { Earcon::Confirm } else { Earcon::Alert }, now);
        state.cue(now, Cue::SaveResult { slot, saved });
    }

    /// 读档结果播报。槽位未知（从存档浏览器按路径读取）时只给耳标音与行重置。
    pub(super) fn a11y_cue_load(&mut self, slot: Option<usize>, loaded: bool) {
        let now = self.director.now_ms;
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        state.earcon(if loaded { Earcon::Confirm } else { Earcon::Alert }, now);
        if let Some(slot) = slot {
            state.cue(now, Cue::LoadResult { slot, loaded });
        }
        // 读档改写了引擎位置：下一帧必须重新进入台词节点。
        state.line_reset = true;
    }

    fn a11y_line_input(&self) -> Option<LineInput> {
        // 《智代 After》同样是正文阅读：之前用 `book.linked` 一刀切掉，
        // 追加篇章的整条朗读链路就断了。
        if self.view != View::Play {
            return None;
        }
        let node = self.engine.node();
        let work = current_work();
        let id = NodeId::new(
            work,
            slot::PLAY,
            layer::CONTENT,
            kind::DIALOGUE_STATIC,
            key_from_str(&node.id),
        )
        .unwrap_or_else(|| NodeId::root(work));
        let zh = self.resolve_node_names(node, &node.text, false);
        let ja = self.resolve_node_names(node, node.japanese(), true);
        let japanese_primary =
            self.settings.text_mode.primary() == crate::fonts::FontTarget::Japanese;
        let (primary, secondary) = if japanese_primary { (ja, zh) } else { (zh, ja) };
        let speaker = self.dialogue_speaker(node);
        let voice = node.voice.clone();
        // 角色被静音或语音总音量为 0：协调器 0 ms 直接读中文，不空等。
        let audible = voice.as_deref().is_some_and(|clip| {
            self.audio.available()
                && self
                    .settings
                    .audio
                    .voice_gain(crate::audio::voice_actor(clip), true)
                    > 0.
        });
        let input = match voice.as_deref() {
            Some(clip) => LineInput::voiced(id, &speaker, &primary, clip, audible),
            None => LineInput::unvoiced(id, &speaker, &primary),
        };
        let input = input
            .with_primary_language(Language::from_text_mode(self.settings.text_mode))
            .with_secondary_language(if japanese_primary {
                Language::SimplifiedChinese
            } else {
                Language::Japanese
            });
        Some(if secondary.trim().is_empty() {
            input
        } else {
            input.with_secondary(&secondary)
        })
    }

    /// 每帧语义投影。休眠态下只有一次 `is_none()` 判断，不构造任何节点。
    ///
    /// **坐标契约**：写进树里的 `bounds` 一律是逻辑 1280×720 坐标（与
    /// `Ui::buttons`、`Frame::text` 同一套，与窗口大小、缩放无关）。
    /// 平台适配层必须先用 [`crate::a11y::physical_bounds`] 换算成物理像素
    /// 再交给系统，否则读屏的触摸探索会点错位置。
    pub(super) fn a11y_project(&mut self, frame: &Frame) {
        if self.a11y.is_none() {
            return;
        }
        // 单次构建：页面输入与回传动作表共用同一份窗口。每帧不再把 6,700 个
        // 剧情节点的可访问名称克隆两遍。
        let (input, maps) = self.a11y_build(frame);
        let projection = project_page(&input);
        debug_assert!(
            invariant_violations(&projection).is_empty(),
            "语义树违反不变量：{:?}",
            invariant_violations(&projection)
        );
        let Some(state) = self.a11y.as_mut() else {
            return;
        };
        state.row_actions = maps.rows;
        state.control_actions = maps.controls;
        state.slider_actions = maps.sliders;
        state.paging = maps.paging;
        for (key, anchor, offset, total) in maps.windows {
            state.remember_window(&key, anchor, offset, total);
        }
        if let Some(update) = state
            .runtime
            .project(projection.root, projection.focus, &projection.nodes)
        {
            state.update = Some(update);
        }
        // 整页快照：只有语义树真的变了才标脏。Java 侧不做增量合并，
        // 每帧重推既白跨一次 JNI 字符串，又会让读屏焦点反复重建。
        let changed = state.snapshot.as_ref().is_none_or(|current| {
            current.root != projection.root
                || current.focus != projection.focus
                || current.view != input.view
                || current.title != input.title
                || current.modal != input.modal
                || current.nodes != projection.nodes
        });
        if changed {
            state.snapshot = Some(Snapshot {
                root: projection.root,
                focus: projection.focus,
                view: input.view,
                title: input.title,
                modal: input.modal,
                nodes: projection.nodes,
            });
            state.snapshot_dirty = true;
        }
    }

    /// 这一帧里哪些按钮已经由窗口列表代表，不再单独导出。
    ///
    /// 画布上的剧情卡片、曲目行、分组行与窗口列表是同一批控件：两边都导出既会
    /// 让读屏看到重复节点，又会在拉远时间线时把成百上千张卡片塞进语义树，
    /// 直接违反「任意时刻最多暴露 ≤24 项」的硬上限。
    fn a11y_row_represented(&self, action: &Action) -> bool {
        match (self.view, action) {
            (View::Timeline, Action::Timeline(super::timeline::Control::Pick(_))) => true,
            // 画布背景与拖拽区：纯装饰，不是控件。
            (View::Timeline, Action::Timeline(super::timeline::Control::Blank)) => true,
            (View::BookTimeline, Action::BookMap(super::book::Control::Pick(_, _))) => true,
            (View::MusicRoom, Action::Music(super::music_room::Control::Track(_))) => true,
            (View::CgGallery, Action::Gallery(super::cg_gallery::Control::Group(_))) => true,
            (View::CgGallery, Action::Gallery(super::cg_gallery::Control::Frame(_))) => true,
            (
                View::History,
                Action::HistoryJump(_) | Action::FavoriteLine(_) | Action::HistoryVoice(_),
            ) => true,
            (View::BookGallery, Action::BookImage(_)) => true,
            // 分支选项由「分支选项」窗口列表代表：按钮与条目是同一批控件，
            // 两边都导出等于让读屏把同一个选项念两遍。
            (View::Play, Action::Choice(_)) => true,
            _ => false,
        }
    }

    /// 列表条目键（稳定序号）→ 既有 `Action`。
    fn a11y_row_ui_action(&self, key: &str) -> Option<Action> {
        let index: usize = key.parse().ok()?;
        Some(match self.view {
            View::History => Action::HistoryJump(index),
            View::MusicRoom => Action::Music(super::music_room::Control::Track(index)),
            View::CgGallery => Action::Gallery(super::cg_gallery::Control::Group(index)),
            View::Timeline => Action::Timeline(super::timeline::Control::Pick(index)),
            View::BookTimeline => Action::BookMap(super::book::Control::Pick(index, None)),
            View::BookGallery => Action::BookImage(Some(index)),
            View::Play => Action::Choice(index),
            _ => return None,
        })
    }

    /// 把当前帧翻译成平台无关的 `PageInput`。
    ///
    /// 语义树完全由「这一帧已经画出来的按钮与文字」+「既有列表状态」推导，
    /// 不新增任何可见元素。
    pub(super) fn a11y_page_input(&self, frame: &Frame) -> PageInput {
        self.a11y_build(frame).0
    }

    /// 一次投影的全部产物：页面输入 + 平台层回传用的动作表。
    fn a11y_build(&self, frame: &Frame) -> (PageInput, NodeMaps) {
        let work = current_work();
        let announcer = self
            .a11y
            .as_ref()
            .map(|state| state.announcer.clone())
            .unwrap_or_default();
        let mut maps = NodeMaps::default();
        if let Some(state) = &self.a11y
            && state.panel_open
        {
            return (self.a11y_panel_page(work, announcer, state), maps);
        }
        let view = self.view;
        let mut groups = Vec::new();
        let controls = self.a11y_controls(frame, &mut maps);
        // 焦点先算：`controls` 马上要移进分组里。
        let mut focus_id = self.a11y_focus_control(&controls, &maps);
        if !controls.is_empty() {
            groups.push(GroupInput {
                key: "controls".to_owned(),
                label: format!("{}控件", view_title(view)),
                role: Role::Toolbar,
                controls,
                list: None,
                window: None,
            });
        }
        if let Some(list) = self.a11y_list(view) {
            let ListProjection {
                input,
                row_ids,
                paging_ids,
                focus,
                anchor,
            } = list;
            for (id, key) in row_ids {
                if let Some(action) = self.a11y_row_ui_action(&key) {
                    maps.rows.push((id, action));
                }
            }
            for (id, forward) in paging_ids {
                maps.paging.push((id, input.key.clone(), forward));
            }
            maps.windows
                .push((input.key.clone(), anchor, input.offset, input.total));
            if focus_id.is_none() {
                focus_id = focus;
            }
            groups.push(GroupInput {
                key: "list".to_owned(),
                label: input.label.clone(),
                role: Role::List,
                controls: Vec::new(),
                list: None,
                window: Some(input),
            });
        }
        let advance = view == View::Play
            && !self.a11y_modal(view)
            && self.director.choice_options().is_empty();
        let page = PageInput {
            work,
            view: view_slot(view),
            title: view_title(view).to_owned(),
            modal: self.a11y_modal(view),
            dialogue: self.a11y_dialogue(view),
            announcer,
            advance,
            groups,
            custom_actions: custom_actions(self.a11y_mount(view)),
            focus_id,
        };
        (page, maps)
    }

    /// 既有页面的当前焦点 → `PageInput::focus_id`。
    ///
    /// 设置页、确认弹窗与浮层都用 `panel.focus` 记录键盘焦点矩形；标题菜单
    /// 记在 `TitleState` 里。读屏初始焦点必须落在玩家真正看着的那个控件上，
    /// 否则一进页面就要从头滑一遍。
    fn a11y_focus_control(
        &self,
        controls: &[ControlInput],
        maps: &NodeMaps,
    ) -> Option<NodeId> {
        if let Some(rect) = self.panel.focus {
            let target = bounds(rect);
            if let Some(control) = controls
                .iter()
                .find(|control| control.bounds == Some(target))
            {
                return control.id;
            }
        }
        if self.view == View::Title {
            let selection = self.title.a11y_focus();
            if let Some((id, _)) = maps.controls.iter().find(|(_, action)| {
                matches!(action, Action::TitleSelect(index) if Some(*index) == selection)
            }) {
                return Some(*id);
            }
        }
        None
    }

    /// 模态陷阱：这一层开着时底层节点被整体摘除。
    ///
    /// 判据必须是**真实的弹窗状态**，不能是「某个动画曾经开始过」：
    /// 确认弹窗的淡入计时器在关闭后不会复位，用它当判据会让普通页面
    /// 永远被当成模态层。
    fn a11y_modal(&self, view: View) -> bool {
        matches!(view, View::Pause | View::TitleConfirm | View::QuitConfirm)
            || self.panel.reset.is_some()
            || self.panel.hd_prompt.is_some()
            || (matches!(view, View::Save | View::Load) && self.archive.confirming())
            || self.updates.open()
            || self.art_editor.is_some()
    }

    fn a11y_mount(&self, view: View) -> CustomActionMount {
        let reading = view == View::Play;
        CustomActionMount {
            // 标题页、阅读区、暂停页都要挂「无障碍快捷设置」。
            open_panel: matches!(view, View::Title | View::Play | View::Pause),
            reading,
            has_voice: reading && self.engine.node().voice.is_some(),
            bilingual: reading && self.settings.text_mode.bilingual(),
            pause_menu: reading,
        }
    }

    fn a11y_dialogue(&self, view: View) -> Option<DialogueInput> {
        if view != View::Play {
            return None;
        }
        let node = self.engine.node();
        let zh = self.resolve_node_names(node, &node.text, false);
        let ja = self.resolve_node_names(node, node.japanese(), true);
        let japanese_primary =
            self.settings.text_mode.primary() == crate::fonts::FontTarget::Japanese;
        Some(DialogueInput {
            key: node.id.clone(),
            speaker: self.dialogue_speaker(node),
            // 静态正文永远填完整文本：抗打字机抖动。
            text: if japanese_primary { ja } else { zh },
            language: Language::from_text_mode(self.settings.text_mode).bcp47(),
        })
    }

    fn a11y_controls(&self, frame: &Frame, maps: &mut NodeMaps) -> Vec<ControlInput> {
        let work = current_work();
        let slot = view_slot(self.view);
        let mut seen: Vec<String> = Vec::new();
        let mut out = Vec::new();
        for button in &self.buttons {
            if matches!(button.action, Action::Ignore) {
                // 纯拦截区不是控件，不进语义树（装饰元素屏蔽）。
                continue;
            }
            if self.a11y_row_represented(&button.action) {
                // 已由窗口列表代表的行/卡片不重复导出。
                continue;
            }
            let debug = format!("{:?}", button.action);
            let occurrence = seen.iter().filter(|key| **key == debug).count();
            seen.push(debug.clone());
            // 身份由「动作 + 同名出现序号」决定，与坐标、窗口大小无关。
            let key = format!("{debug}#{occurrence}");
            let shape = self.a11y_control_shape(&button.action);
            // id 显式给出：投影器与回传动作表共用 `control_node_id` 这一套公式，
            // 读屏回传的节点一定能对上树里的控件。
            let id = control_node_id(work, slot, "controls", &key, shape.kind);
            match shape.target {
                Some(target) => maps.sliders.push((id, target)),
                None => maps.controls.push((id, button.action.clone())),
            }
            out.push(ControlInput {
                key,
                id: Some(id),
                position_in_set: None,
                size_of_set: None,
                label: self.a11y_button_label(button.rect, frame, &button.action),
                value: shape.value,
                role: shape.role,
                selected: shape.selected,
                toggled: shape.toggled,
                expanded: None,
                disabled: false,
                bounds: Some(bounds(button.rect)),
                actions: shape.actions,
                custom_actions: Vec::new(),
            });
        }
        out
    }

    /// 一个控件的语义外形：角色、状态、取值、可接受的动作与节点种类。
    fn a11y_control_shape(&self, action: &Action) -> ControlShape {
        if let Action::Slider(target) = action {
            // 滑块带当前值与增减动作：读屏可以直接调，不必去拖一个看不见的把手。
            let (min, max, _) = Ui::slider_range(*target);
            let value = self.slider_value(*target);
            let percent = if max > min {
                ((value - min) / (max - min) * 100.).round()
            } else {
                0.
            };
            return ControlShape {
                role: Role::Slider,
                selected: None,
                toggled: None,
                value: format!("{percent:.0}%"),
                // `perform(Action::Slider)` 是空操作：滑块只接受增减，不接受点击。
                actions: vec![PlatformAction::Increment, PlatformAction::Decrement],
                kind: kind::SLIDER,
                target: Some(*target),
            };
        }
        let (role, selected, toggled) = match action {
            Action::SettingsTab(index) => (Role::Tab, Some(*index == self.settings_tab), None),
            Action::Auto => (Role::Switch, None, Some(self.automatic)),
            Action::Skip => (Role::Switch, None, Some(self.skipping)),
            Action::ToggleDialogue => (Role::Switch, None, Some(!self.hidden)),
            Action::ArchiveMode(on)
            | Action::SetHd(on)
            | Action::FontScope(on)
            | Action::FontStyle(_, on) => (Role::Switch, None, Some(*on)),
            _ => (Role::Button, None, None),
        };
        ControlShape {
            role,
            selected,
            toggled,
            value: String::new(),
            actions: vec![PlatformAction::Click],
            kind: kind::BUTTON,
            target: None,
        }
    }

    fn a11y_button_label(&self, rect: Rect, frame: &Frame, action: &Action) -> String {
        // 优先用这一帧里与按钮重叠最多的文字：纯图标按钮在画面上通常紧挨着自己的标签。
        let mut best: Option<(f32, &str)> = None;
        for text in &frame.text {
            if text.value.trim().is_empty() {
                continue;
            }
            let area = overlap(rect, text.rect);
            if area <= 0. {
                continue;
            }
            if best.is_none_or(|(current, _)| area > current) {
                best = Some((area, text.value.as_str()));
            }
        }
        if let Some((_, value)) = best {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        action_label(action)
    }

    /// 大列表窗口虚拟化：真实总数与真实偏移都从既有状态取，导出恒 ≤24 项。
    ///
    /// **只对窗口内的条目构造字符串**：6,700 个剧情节点逐帧克隆可访问名称，
    /// 等于给无障碍模式白加一份与列表长度成正比的堆开销。
    fn a11y_list(&self, view: View) -> Option<ListProjection> {
        let key = match view {
            View::Play => "choices",
            View::History => "history",
            View::MusicRoom => "music-room",
            View::CgGallery => "cg-groups",
            View::Timeline => "timeline-scenes",
            View::BookTimeline if self.book.linked => "book-scenes",
            View::BookGallery if self.book.linked => "book-images",
            _ => return None,
        };
        let build = |window: Option<usize>| -> Option<(&'static str, &'static str, u8, ListWindow)> {
            Some(match view {
                View::Play => {
                    let options = self.director.choice_options();
                    if options.is_empty() {
                        return None;
                    }
                    // 分支选项必须立刻打断：玩家正在选分支，错过就回不去了。
                    let total = options.len();
                    let (offset, end) = a11y_window(total, 0, window);
                    let rows = options[offset..end]
                        .iter()
                        .enumerate()
                        .map(|(index, option)| {
                            ((offset + index).to_string(), option.text.clone(), String::new())
                        })
                        .collect();
                    (
                        "分支选项",
                        "分支选项",
                        0,
                        ListWindow {
                            total,
                            anchor: 0,
                            offset,
                            rows,
                            focus: None,
                        },
                    )
                }
                View::History => ("历史记录", "历史记录", 2, self.history.a11y_list(window)),
                View::MusicRoom => (
                    "曲目列表",
                    "曲目列表",
                    2,
                    self.music_room.a11y_list(window),
                ),
                View::CgGallery => ("CG 分组", "CG 分组", 2, self.cg_gallery.a11y_list(window)),
                View::Timeline => (
                    "剧情场景",
                    "剧情场景",
                    2,
                    self.timeline.a11y_list(window),
                ),
                View::BookTimeline => (
                    "追加篇章场景",
                    "追加篇章场景",
                    2,
                    self.book.map.a11y_list(window),
                ),
                _ => (
                    "追加篇章画册",
                    "追加篇章画册",
                    2,
                    self.book.a11y_gallery(window),
                ),
            })
        };
        let stored = self
            .a11y
            .as_ref()
            .and_then(|state| state.windows.iter().find(|window| window.key == key));
        let mut built = build(stored.map(|window| window.offset))?;
        if let Some(stored) = stored
            && stored.anchor != built.3.anchor
        {
            // 玩家自己滚动了列表：读屏翻窗覆盖作废，按新的锚点重建一次。
            built = build(None)?;
        }
        let (label, _, depth, window) = built;
        let work = current_work();
        let slot = view_slot(view);
        let history = view == View::History;
        let rows: Vec<RowInput> = window
            .rows
            .iter()
            .enumerate()
            .map(|(index, (row_key, row_label, value))| {
                let position = window.offset + index;
                let label = if row_label.trim().is_empty() && value.trim().is_empty() {
                    format!("第 {} 条", position + 1)
                } else {
                    row_label.clone()
                };
                RowInput {
                    key: row_key.clone(),
                    label,
                    value: value.clone(),
                    depth,
                    selected: None,
                    disabled: false,
                    bounds: None,
                    actions: vec![PlatformAction::Click],
                    custom_actions: if history {
                        // 条目级动作按行挂：没有配音的行不挂「重听这一句的配音」，
                        // 否则读屏会给玩家一个点了没反应的动作。
                        let index: usize = row_key.parse().unwrap_or(0);
                        history_row_actions(self.history.a11y_row_voice(index).is_some())
                    } else {
                        Vec::new()
                    },
                    visible: true,
                }
            })
            .collect();
        let row_ids = rows
            .iter()
            .map(|row| (row_node_id(work, slot, key, depth, &row.key), row.key.clone()))
            .collect();
        let end = window.offset.saturating_add(rows.len());
        let mut paging_ids = Vec::new();
        if window.offset > 0 {
            paging_ids.push((paging_node_id(work, slot, key, false), false));
        }
        if end < window.total {
            paging_ids.push((paging_node_id(work, slot, key, true), true));
        }
        let focus = window.focus.as_deref().and_then(|focus_key| {
            rows.iter()
                .find(|row| row.key == focus_key)
                .map(|row| row_node_id(work, slot, key, depth, &row.key))
        });
        Some(ListProjection {
            input: WindowInput {
                key: key.to_owned(),
                label: label.to_owned(),
                total: window.total,
                offset: window.offset,
                rows,
                live: if view == View::Play {
                    Live::Assertive
                } else {
                    Live::Off
                },
            },
            row_ids,
            paging_ids,
            focus,
            anchor: window.anchor,
        })
    }

    fn a11y_panel_page(&self, work: Work, announcer: String, state: &State) -> PageInput {
        let panel = state.runtime.panel();
        let focus = panel.focus();
        let controls = panel
            .rows()
            .into_iter()
            .map(|row| ControlInput {
                key: format!("panel-row-{}", row.row.index()),
                // 面板行身份以 `Panel::row_id` 为准，不另起一套。
                id: Some(row.id),
                position_in_set: Some(row.position - 1),
                size_of_set: Some(row.size),
                label: row.label.to_owned(),
                value: row.value,
                role: if row.row.is_reset() {
                    Role::Button
                } else {
                    Role::ListItem
                },
                selected: Some(row.row == focus),
                toggled: None,
                expanded: None,
                disabled: false,
                bounds: None,
                // 取值行接受增减：读屏不必先移动焦点再按确认，直接就能改。
                actions: if row.row.is_reset() {
                    vec![PlatformAction::Click]
                } else {
                    vec![
                        PlatformAction::Click,
                        PlatformAction::Increment,
                        PlatformAction::Decrement,
                    ]
                },
                custom_actions: Vec::new(),
            })
            .collect();
        PageInput {
            work,
            view: slot::ACCESSIBILITY,
            title: "无障碍快捷设置".to_owned(),
            modal: true,
            dialogue: None,
            announcer,
            advance: false,
            groups: vec![GroupInput {
                key: "panel".to_owned(),
                label: "无障碍快捷设置".to_owned(),
                role: Role::List,
                controls,
                list: None,
                window: None,
            }],
            custom_actions: Vec::new(),
            focus_id: Some(panel.row_id(focus)),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::tests::temporary_ui;
    use super::*;
    use crate::a11y::anonymous_interactive_nodes;
    use crate::a11y::ids::{kind, layer};
    use crate::a11y::tests::allocations_during;
    use crate::a11y::timeline_list::MAX_WINDOW_ITEMS;
    use crate::a11y::tree::{invariant_violations, Projection};

    /// 全部 22 个既有 `View`。
    const ALL_VIEWS: [View; 22] = [
        View::Title,
        View::Play,
        View::Pause,
        View::TitleConfirm,
        View::Save,
        View::Load,
        View::History,
        View::Settings,
        View::Fonts,
        View::Scenes,
        View::End,
        View::Credits,
        View::Extras,
        View::MusicRoom,
        View::CgGallery,
        View::Achievements,
        View::Timeline,
        View::BookTimeline,
        View::BookGallery,
        View::QuitConfirm,
        View::Continue,
        View::LegacyImport,
    ];

    fn project(ui: &Ui, frame: &Frame) -> Projection {
        project_page(&ui.a11y_page_input(frame))
    }

    #[test]
    fn every_view_projects_a_valid_tree() {
        let (mut ui, path) = temporary_ui("a11y-all-views");
        for view in ALL_VIEWS {
            if view == View::Timeline {
                // 时间线画布要求先建立可见性表（既有前置条件，与无障碍无关）。
                ui.open_timeline();
            }
            ui.view = view;
            let frame = ui.frame();
            let projection = project(&ui, &frame);
            assert_eq!(
                invariant_violations(&projection),
                Vec::<String>::new(),
                "{view:?} 的语义树违反不变量"
            );
            assert!(
                anonymous_interactive_nodes(&projection.nodes).is_empty(),
                "{view:?} 出现匿名交互节点"
            );
            for node in &projection.nodes {
                assert_eq!(node.id.work(), Some(current_work()));
            }
            // 同一页面重复投影必须得到完全相同的节点与 id：不许随坐标、
            // 窗口大小、滚动位置或调用顺序漂移。
            let again = project(&ui, &frame);
            assert_eq!(again, projection, "{view:?} 的 NodeId 发生漂移");
        }
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn the_accessibility_panel_is_a_flat_modal_layer() {
        let (mut ui, path) = temporary_ui("a11y-panel");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);

        let frame = ui.frame();
        let reading = project(&ui, &frame);
        assert_eq!(invariant_violations(&reading), Vec::<String>::new());
        assert!(!reading.nodes.iter().any(|node| node.modal));

        ui.a11y_toggle_panel();
        let frame = ui.frame();
        let panel = project(&ui, &frame);
        assert_eq!(invariant_violations(&panel), Vec::<String>::new());
        let root = panel
            .nodes
            .iter()
            .find(|node| node.id == panel.root)
            .unwrap();
        assert_eq!(root.children.len(), 1, "模态开启时根只挂模态层");
        let container = panel
            .nodes
            .iter()
            .find(|node| node.id == root.children[0])
            .unwrap();
        assert!(container.modal);
        assert_eq!(container.role, Role::AlertDialog);
        assert_eq!(container.id.view(), slot::ACCESSIBILITY);
        // 单层扁平：9 行，没有二级子页。
        let rows = panel
            .nodes
            .iter()
            .filter(|node| node.id.kind() == kind::PANEL_ROW)
            .count();
        assert_eq!(rows, 9);
        // 底层阅读页节点被整体摘除。
        assert!(
            !panel
                .nodes
                .iter()
                .any(|node| node.id.kind() == kind::DIALOGUE_STATIC)
        );
        // 焦点落在当前面板行上，且行 id 与 `Panel::row_id` 一致。
        let state = ui.a11y_state().unwrap();
        assert_eq!(panel.focus, state.runtime().panel().row_id(state.runtime().panel().focus()));
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn a_dormant_ui_never_allocates_when_projecting_or_ticking() {
        let (mut ui, path) = temporary_ui("a11y-dormant");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        let frame = ui.frame();
        assert!(!ui.a11y_active());
        let (count, ()) = allocations_during(|| {
            ui.a11y_project(&frame);
            ui.a11y_tick();
            for key in ["r", "v", "i", "b", "a"] {
                assert!(!ui.a11y_route_shortcut(&Key::Character(key.into())));
            }
        });
        assert_eq!(count, 0, "休眠态下投影、朗读 tick 与单字母键都不应分配堆内存");
        assert!(ui.a11y_state().is_none());
        assert!(!ui.audio.narrating(), "休眠态不得占用朗读通道");
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn single_letter_shortcuts_need_activation_and_a_free_key() {
        let (mut ui, path) = temporary_ui("a11y-shortcuts");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        // 休眠态：单字母一律不响应，也不唤醒。
        for key in ["r", "v", "i", "b", "a"] {
            assert!(!ui.a11y_route_shortcut(&Key::Character(key.into())));
        }
        assert!(!ui.a11y_active());

        // Shift+A 始终可用：休眠态下就是唯一的唤醒入口。
        ui.set_settings_shift(true);
        assert!(ui.a11y_route_shortcut(&Key::Character("A".into())));
        ui.set_settings_shift(false);
        assert!(ui.a11y_active());
        assert!(ui.a11y_state().unwrap().panel_open());

        // 面板内 R 是防锁死一键重置。
        assert!(ui.a11y_route_shortcut(&Key::Character("r".into())));
        ui.a11y_toggle_panel();
        // 阅读态 R 立即朗读本句中文。
        assert!(ui.a11y_route_shortcut(&Key::Character("r".into())));

        // 玩家把 R 绑走之后，无障碍必须让路。
        ui.settings
            .bindings
            .assign(crate::bindings::Shortcut::Hide, 1, "R", true);
        assert!(
            !ui.a11y_route_shortcut(&Key::Character("r".into())),
            "与玩家自定义键位冲突时必须让路"
        );
        // 不冲突的键仍然生效。
        assert!(ui.a11y_route_shortcut(&Key::Character("i".into())));
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn the_play_page_separates_static_dialogue_from_the_gated_announcer() {
        let (mut ui, path) = temporary_ui("a11y-play");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        let frame = ui.frame();
        let projection = project(&ui, &frame);
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let static_node = projection
            .nodes
            .iter()
            .find(|node| node.id.kind() == kind::DIALOGUE_STATIC)
            .expect("阅读页必须有 DIALOGUE_STATIC");
        assert_eq!(static_node.live, Live::Off, "静态正文不带 LiveRegion");
        assert!(!static_node.value.is_empty(), "静态正文进入瞬间就是完整全文");
        let announcer = projection
            .nodes
            .iter()
            .find(|node| node.id.kind() == kind::LIVE_ANNOUNCER)
            .expect("阅读页必须有 LIVE_ANNOUNCER");
        assert_eq!(announcer.live, Live::Polite);
        assert_eq!(static_node.id.layer(), layer::CONTENT);
        assert_eq!(announcer.id.layer(), layer::LIVE);
        let container = projection
            .nodes
            .iter()
            .find(|node| node.id == projection.root)
            .and_then(|root| {
                projection
                    .nodes
                    .iter()
                    .find(|node| Some(node.id) == root.children.first().copied())
            })
            .unwrap();
        assert!(
            container
                .custom_actions
                .iter()
                .any(|action| action.description == "无障碍快捷设置"),
            "阅读页必须挂「无障碍快捷设置」"
        );
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn an_active_reading_line_takes_the_narration_channel() {
        let (mut ui, path) = temporary_ui("a11y-narration");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        assert!(!ui.audio.narrating(), "休眠态不得占用朗读通道");
        ui.a11y_activate(Activation::SelfVoicing);
        ui.a11y_tick();
        assert!(
            ui.audio.narration_generation() > 0,
            "激活后台词必须进入朗读协调器并同步代际"
        );
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn the_timeline_window_never_exports_more_than_a_window() {
        let (mut ui, path) = temporary_ui("a11y-timeline");
        ui.settings.hide_spoilers = false;
        ui.open_timeline();
        ui.view = View::Timeline;
        let frame = ui.frame();
        let projection = project(&ui, &frame);
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let items: Vec<_> = projection
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .collect();
        assert!(items.len() <= MAX_WINDOW_ITEMS, "导出 {} 项", items.len());
        assert!(
            items.first().unwrap().size_of_set.unwrap() > 6_000,
            "集合总数必须是真实总数，而不是窗口大小"
        );
        // 6,700 个剧情节点在语义树里只占一个窗口：列表子树 ≤32 个节点。
        let list_nodes = projection
            .nodes
            .iter()
            .filter(|node| {
                node.role == Role::List
                    || node.role == Role::ListItem
                    || node.id.layer() == layer::WINDOW
            })
            .count();
        assert!(
            list_nodes <= 32,
            "6,700 节点时间线的列表子树导出 {list_nodes} 个节点，超过 32"
        );
        // 画布卡片不重复导出：整页节点数与 6,700 无关，只与屏幕上的真实控件数有关。
        assert!(
            projection.nodes.len() <= 96,
            "整页导出 {} 个节点，虚拟化失效",
            projection.nodes.len()
        );
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn window_list_items_map_back_to_existing_actions() {
        let (mut ui, path) = temporary_ui("a11y-row-actions");
        ui.settings.hide_spoilers = false;
        ui.open_timeline();
        ui.view = View::Timeline;
        ui.a11y_activate(Activation::SelfVoicing);
        let frame = ui.frame();
        let projection = project(&ui, &frame);
        let state = ui.a11y_state().unwrap();
        assert!(
            !state.row_actions.is_empty(),
            "窗口列表条目必须能回传成既有 Action"
        );
        assert!(
            state
                .row_actions
                .iter()
                .all(|(_, action)| matches!(action, Action::Timeline(crate::ui::timeline::Control::Pick(_)))),
            "时间线条目必须回到既有 `Control::Pick`"
        );
        for (id, _) in &state.row_actions {
            assert!(
                projection.nodes.iter().any(|node| node.id == *id),
                "回传表里的 id 必须真的在树里"
            );
        }
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn the_timeline_shield_hides_every_unvisited_node() {
        let (mut ui, path) = temporary_ui("a11y-shield");
        ui.settings.hide_spoilers = true;
        ui.open_timeline();
        ui.view = View::Timeline;
        let frame = ui.frame();
        let projection = project(&ui, &frame);
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let items = projection
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .count();
        assert_eq!(items, 0, "全新存档下所有节点都被防剧透护盾隐藏");
        let list = projection
            .nodes
            .iter()
            .find(|node| node.role == Role::List)
            .unwrap();
        assert_eq!(list.size_of_set, Some(0), "隐藏条目不得计入集合总数");
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn history_rows_carry_item_level_actions() {
        let (mut ui, path) = temporary_ui("a11y-history");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        // 推进几句：历史里必须同时有带配音与不带配音的行，否则这条断言测不出差别。
        for _ in 0..6 {
            ui.perform(Action::Advance);
        }
        ui.perform(Action::Open(View::History));
        ui.a11y_activate(Activation::SelfVoicing);
        let frame = ui.frame();
        let projection = project(&ui, &frame);
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let rows = ui.a11y_state().unwrap().row_actions.clone();
        let mut seen_voiced = false;
        let mut seen_silent = false;
        for node in projection
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
        {
            assert!(
                !node.label.trim().is_empty() || !node.value.trim().is_empty(),
                "历史条目不许匿名"
            );
            let index = rows
                .iter()
                .find_map(|(id, action)| match action {
                    Action::HistoryJump(index) if *id == node.id => Some(*index),
                    _ => None,
                })
                .expect("每个历史条目都必须能回传成既有 Action::HistoryJump");
            let has_voice = ui.history.a11y_row_voice(index).is_some();
            // 条目级动作按行挂：有配音的行 3 条；没有配音的行不挂「重听这一句的配音」
            // ——给玩家一个点了没反应的动作，比不给更糟。
            assert_eq!(
                node.custom_actions.len(),
                if has_voice { 3 } else { 2 },
                "第 {index} 条的条目级动作数量不对"
            );
            assert_eq!(
                node.custom_actions
                    .iter()
                    .any(|action| action.id == custom_action::HISTORY_REPLAY_VOICE),
                has_voice,
                "「重听这一句的配音」必须与该行是否真的有配音一致"
            );
            assert!(
                node.custom_actions
                    .iter()
                    .any(|action| action.id == custom_action::HISTORY_CONTINUE)
            );
            assert!(
                node.custom_actions
                    .iter()
                    .any(|action| action.id == custom_action::HISTORY_FAVORITE)
            );
            seen_voiced |= has_voice;
            seen_silent |= !has_voice;
        }
        assert!(
            seen_voiced && seen_silent,
            "测试前提：历史里必须同时有带配音与不带配音的行"
        );
        std::fs::remove_dir_all(path).ok();
    }

    /// ① 连续两句有配音台词：第一句还没播完就推进时，第二句必须在同一帧重新确认
    /// 原声起播，否则协调器的 500 ms 兜底会把第二句的中文抢读出来。
    #[test]
    fn a_second_voiced_line_is_never_read_over_its_own_voice() {
        let (mut ui, path) = temporary_ui("a11y-voice-gap");
        ui.a11y_activate(Activation::SelfVoicing);
        let work = current_work();
        let node = |id: &str| {
            NodeId::new(
                work,
                slot::PLAY,
                layer::CONTENT,
                kind::DIALOGUE_STATIC,
                key_from_str(id),
            )
            .unwrap()
        };
        {
            let state = ui.a11y_state_mut().unwrap();
            // 第一句：原声已确认起播，500 ms 兜底不得抢读。
            state.enter_line(
                0,
                LineInput::voiced(node("chapter1.00700"), "渚", "第一句", "clip-a", true),
                true,
            );
            assert!(
                state
                    .runtime
                    .tick(crate::a11y::narration::VOICE_START_GRACE_MS)
                    .is_empty(),
                "已确认起播的台词不许在 500 ms 处抢读"
            );
            assert_eq!(
                state.runtime.narration().phase(),
                crate::a11y::Phase::WaitingForVoice
            );

            // 第一句还没播完就推进到第二句：换行必须立刻重新确认起播。
            state.enter_line(
                700,
                LineInput::voiced(node("chapter1.00710"), "渚", "第二句", "clip-b", true),
                true,
            );
            assert!(
                state
                    .runtime
                    .tick(700 + crate::a11y::narration::VOICE_START_GRACE_MS)
                    .is_empty(),
                "第二句必须等自己的原声播完，不能被 500 ms 兜底抢读"
            );
            assert_eq!(
                state.runtime.narration().phase(),
                crate::a11y::Phase::WaitingForVoice
            );

            // 原声播完 → 180 ms 呼吸 → 中文。
            state.sync_voice(2_000, false);
            assert_eq!(
                state.runtime.narration().phase(),
                crate::a11y::Phase::PauseGap
            );
            assert!(
                state
                    .runtime
                    .tick(2_000 + crate::a11y::narration::PAUSE_GAP_MS - 1)
                    .is_empty(),
                "呼吸间隔没到不读"
            );
            let spoken = state
                .runtime
                .tick(2_000 + crate::a11y::narration::PAUSE_GAP_MS);
            assert_eq!(spoken.len(), 1, "原声播完 180 ms 后必须接中文");
            assert!(spoken[0].text.contains("第二句"));

            // 反证：原声迟迟没有真正起播时，500 ms 兜底必须照常生效。
            state.enter_line(
                3_000,
                LineInput::voiced(node("chapter1.00720"), "渚", "第三句", "clip-c", true),
                false,
            );
            let fallback = state
                .runtime
                .tick(3_000 + crate::a11y::narration::VOICE_START_GRACE_MS);
            assert_eq!(fallback.len(), 1, "原声没起播时 500 ms 兜底必须生效");
            assert!(fallback[0].text.contains("第三句"));
        }

        // Ui 层：换行那一帧就必须把 speaking 传进 enter_line，不能晚一帧。
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_step_with(true);
        let state = ui.a11y_state().unwrap();
        assert!(state.voice_audible, "换行那一帧必须立刻确认原声起播");
        assert!(state.line.is_some());
        std::fs::remove_dir_all(path).ok();
    }

    /// ② 《智代 After》等追加篇章同样是正文阅读：book.linked 不得把台词从语义树
    /// 与朗读协调器里一刀切掉。
    #[test]
    fn a_linked_book_still_exports_and_narrates_its_dialogue() {
        let (mut ui, path) = temporary_ui("a11y-linked");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        ui.book.linked = true;

        let frame = ui.frame();
        let projection = project(&ui, &frame);
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let static_node = projection
            .nodes
            .iter()
            .find(|node| node.id.kind() == kind::DIALOGUE_STATIC)
            .expect("追加篇章的阅读页必须导出 DIALOGUE_STATIC");
        assert_eq!(static_node.live, Live::Off, "静态正文不带 LiveRegion");
        assert!(!static_node.value.is_empty());
        assert!(
            projection
                .nodes
                .iter()
                .any(|node| node.id.kind() == kind::LIVE_ANNOUNCER),
            "门控播报器必须与静态正文分开导出"
        );

        ui.a11y_tick();
        assert!(
            ui.a11y_state().unwrap().line.is_some(),
            "追加篇章台词必须进入朗读协调器"
        );
        assert!(ui.audio.narration_generation() > 0);
        assert!(ui.audio.narrating(), "朗读进行中必须占用朗读通道");

        ui.book.linked = false;
        std::fs::remove_dir_all(path).ok();
    }

    /// ③ 模态判据必须是真实的弹窗状态：确认弹窗关掉之后，普通页面立刻不再是模态层
    /// （旧的淡入计时器在关闭后不会复位，用它当判据会让页面永远被当成模态）。
    #[test]
    fn a_closed_confirmation_never_leaves_the_page_modal() {
        let (mut ui, path) = temporary_ui("a11y-modal");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Settings;
        ui.a11y_activate(Activation::SelfVoicing);

        assert!(!ui.a11y_modal(View::Settings), "普通设置页不是模态层");
        let plain_frame = ui.frame();
        let plain = project(&ui, &plain_frame);
        assert!(!plain.nodes.iter().any(|node| node.modal));

        ui.perform(Action::RequestReset(
            crate::ui::settings_input::ResetScope::All,
        ));
        assert!(ui.panel.reset.is_some());
        assert!(ui.a11y_modal(View::Settings), "确认弹窗开着时必须是模态层");
        let open_frame = ui.frame();
        let open = project(&ui, &open_frame);
        assert!(open.nodes.iter().any(|node| node.modal));

        ui.perform(Action::CancelReset);
        assert!(ui.panel.reset.is_none());
        assert!(
            !ui.a11y_modal(View::Settings),
            "弹窗关掉后必须立刻退出模态"
        );
        let closed_frame = ui.frame();
        let closed = project(&ui, &closed_frame);
        assert!(!closed.nodes.iter().any(|node| node.modal));
        assert_eq!(invariant_violations(&closed), Vec::<String>::new());
        std::fs::remove_dir_all(path).ok();
    }

    /// ④ 面板是模态层：打开时上下/左右驱动面板，Enter 与其余按键一律不得穿透到底层
    /// 界面（否则玩家在面板里改一个开关却把对话翻走了）。
    #[test]
    fn an_open_panel_swallows_every_key() {
        let (mut ui, path) = temporary_ui("a11y-panel-keys");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        ui.reveal_all = false;
        let node = ui.engine.node().id.clone();

        ui.a11y_toggle_panel();
        assert!(ui.a11y_state().unwrap().panel_open());

        // ArrowDown 驱动面板焦点。
        assert!(matches!(
            ui.key_pressed(&Key::Named(NamedKey::ArrowDown)),
            Signal::None
        ));
        assert_eq!(
            ui.a11y_state().unwrap().runtime().panel().focus(),
            PanelRow::SpeechPolicy
        );

        // ArrowRight 改当前行取值。
        let before = ui.settings.accessibility.speech_policy;
        assert!(matches!(
            ui.key_pressed(&Key::Named(NamedKey::ArrowRight)),
            Signal::None
        ));
        assert_ne!(ui.settings.accessibility.speech_policy, before);

        // Enter 不得穿透到底层阅读区。
        assert!(matches!(
            ui.key_pressed(&Key::Named(NamedKey::Enter)),
            Signal::None
        ));
        assert!(!ui.reveal_all, "面板打开时 Enter 不得推进剧情");
        assert_eq!(ui.engine.node().id, node);

        // 其余按键一律吃掉。
        assert!(matches!(
            ui.key_pressed(&Key::Character("z".into())),
            Signal::None
        ));
        assert_eq!(ui.engine.node().id, node);
        assert!(ui.a11y_state().unwrap().panel_open());

        // Escape 关闭面板并播报「已返回阅读」。
        ui.key_pressed(&Key::Named(NamedKey::Escape));
        assert!(!ui.a11y_state().unwrap().panel_open());
        let spoken = ui.a11y_state_mut().unwrap().take_announcements();
        assert!(
            spoken
                .iter()
                .any(|announcement| announcement.text.contains("已返回阅读")),
            "关闭面板必须播报已返回的界面名"
        );

        // 面板关闭后同一个 Enter 必须照常推进。
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(ui.reveal_all, "面板关闭后 Enter 必须恢复推进剧情");
        std::fs::remove_dir_all(path).ok();
    }

    /// ⑤ 停用必须以当前最大代际释放朗读通道：只丢状态不清通道的话，BGM ducking 与
    /// Auto 翻页等待会永远卡在「朗读还在出声」。
    #[test]
    fn deactivating_releases_the_narration_channel() {
        // —— 直接停用 ——
        let (mut ui, path) = temporary_ui("a11y-release");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        ui.a11y_tick();
        assert!(ui.audio.narrating(), "朗读进行中必须占用朗读通道");
        ui.a11y_deactivate();
        assert!(!ui.a11y_active());
        assert!(
            !ui.audio.narrating(),
            "停用必须以当前最大代际释放朗读通道"
        );
        assert!(!ui.audio.speaking_or_narrating());
        std::fs::remove_dir_all(path).ok();

        // —— 面板里把输出模式切到「关闭」 ——
        let (mut ui, path) = temporary_ui("a11y-release-off");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        ui.a11y_tick();
        assert!(ui.audio.narrating());
        ui.a11y_toggle_panel();
        let mode_row = ui
            .a11y_state()
            .unwrap()
            .runtime()
            .panel()
            .row_id(PanelRow::Mode);
        for _ in 0..4 {
            if !ui.a11y_active() {
                break;
            }
            ui.a11y_perform_node_action(mode_row, PlatformAction::Increment, None);
        }
        assert_eq!(
            ui.settings.accessibility.mode,
            crate::settings::AccessibilityMode::Off
        );
        assert!(!ui.a11y_active(), "切到关闭必须回到休眠态");
        assert!(!ui.audio.narrating(), "切到关闭同样必须释放朗读通道");
        std::fs::remove_dir_all(path).ok();
    }

    /// ⑥-a 分支选项由「分支选项」窗口列表代表一次：画面上真的画了按钮，但语义树里
    /// 不得再单独导出，否则读屏会把同一个选项念两遍。
    #[test]
    fn branch_choices_are_exported_exactly_once() {
        let (mut ui, path) = temporary_ui("a11y-choices");
        ui.perform(Action::Jump("chapter1.02520".into()));
        ui.view = View::Play;
        ui.perform(Action::Advance);
        let option_texts: Vec<String> = ui
            .director
            .choice_options()
            .iter()
            .map(|option| option.text.clone())
            .collect();
        assert_eq!(option_texts.len(), 2, "测试前提：必须真的停在分支闸门上");

        ui.a11y_activate(Activation::SelfVoicing);
        let frame = ui.frame();
        assert_eq!(
            ui.buttons
                .iter()
                .filter(|button| matches!(button.action, Action::Choice(_)))
                .count(),
            2,
            "画面上确实画了分支按钮"
        );
        assert!(
            ui.a11y_state()
                .unwrap()
                .control_actions
                .iter()
                .all(|(_, action)| !matches!(action, Action::Choice(_))),
            "分支按钮不得与窗口列表重复导出"
        );
        assert_eq!(
            ui.a11y_state()
                .unwrap()
                .row_actions
                .iter()
                .filter(|(_, action)| matches!(action, Action::Choice(_)))
                .count(),
            2
        );

        let projection = project(&ui, &frame);
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let items: Vec<_> = projection
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .collect();
        assert_eq!(items.len(), 2, "语义树里每个选项只出现一次");
        for (index, item) in items.iter().enumerate() {
            assert_eq!(item.label, option_texts[index]);
            assert_eq!(item.position_in_set, Some(index));
            assert_eq!(item.size_of_set, Some(2));
        }

        // 通过统一入口点第一个选项：走既有 Action::Choice，不另开一套逻辑。
        let first = ui
            .a11y_state()
            .unwrap()
            .row_actions
            .iter()
            .find(|(_, action)| matches!(action, Action::Choice(0)))
            .map(|(id, _)| *id)
            .expect("第一个选项必须能回传成既有 Action::Choice");
        ui.a11y_perform_node_action(first, PlatformAction::Click, None);
        assert!(
            ui.director.choice_options().is_empty(),
            "读屏点选项必须真的做出选择"
        );
        assert_eq!(ui.engine.node().id, "chapter1.02900");
        std::fs::remove_dir_all(path).ok();
    }

    /// ⑥-b 读屏翻窗：统一入口必须真正推进/回退窗口偏移，并回读真实范围。
    #[test]
    fn the_unified_entry_really_pages_a_windowed_list() {
        fn window_of(ui: &Ui) -> WindowState {
            ui.a11y_state()
                .unwrap()
                .windows
                .iter()
                .find(|window| window.key == "timeline-scenes")
                .cloned()
                .expect("时间线必须登记窗口状态")
        }

        let (mut ui, path) = temporary_ui("a11y-paging");
        ui.settings.hide_spoilers = false;
        ui.open_timeline();
        ui.view = View::Timeline;
        ui.a11y_activate(Activation::SelfVoicing);
        ui.frame();

        let before = window_of(&ui);
        assert_eq!(before.offset, 0);
        assert!(
            before.total > MAX_WINDOW_ITEMS,
            "测试前提：时间线必须超过一个窗口"
        );

        let forward = ui
            .a11y_state()
            .unwrap()
            .paging
            .iter()
            .find(|(_, _, forward)| *forward)
            .map(|(id, _, _)| *id)
            .expect("超出窗口的列表必须导出「下一窗」节点");
        ui.a11y_perform_node_action(forward, PlatformAction::ScrollDown, None);

        let after = window_of(&ui);
        assert_eq!(after.offset, MAX_WINDOW_ITEMS, "翻窗必须真的推进偏移");
        assert_eq!(after.total, before.total, "集合总数不变");
        let spoken: Vec<String> = ui
            .a11y_state_mut()
            .unwrap()
            .take_announcements()
            .into_iter()
            .map(|announcement| announcement.text)
            .collect();
        assert!(
            spoken.iter().any(|text| text.contains("已翻到第 25 至 48 项")),
            "翻窗必须回读新的真实范围：{spoken:?}"
        );

        // 重新投影：窗口真的前进了，导出仍然 ≤24 项，集合元信息仍是真实总数。
        let frame = ui.frame();
        let projection = project(&ui, &frame);
        let items: Vec<_> = projection
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .collect();
        assert_eq!(items.len(), MAX_WINDOW_ITEMS);
        assert_eq!(items[0].position_in_set, Some(MAX_WINDOW_ITEMS));
        assert_eq!(items[0].size_of_set, Some(before.total));
        assert!(
            ui.a11y_state()
                .unwrap()
                .paging
                .iter()
                .any(|(_, _, forward)| !*forward),
            "前进之后必须出现「上一窗」节点"
        );

        // 往回翻：偏移回到 0。
        let backward = ui
            .a11y_state()
            .unwrap()
            .paging
            .iter()
            .find(|(_, _, forward)| !*forward)
            .map(|(id, _, _)| *id)
            .expect("必须能往回翻");
        ui.a11y_perform_node_action(backward, PlatformAction::ScrollUp, None);
        assert_eq!(window_of(&ui).offset, 0);
        std::fs::remove_dir_all(path).ok();
    }

    /// ⑥-c 统一入口：面板行按被操作的节点路由（不看当前焦点行），普通按钮回到既有
    /// Action 通路。
    #[test]
    fn the_unified_entry_drives_panel_rows_and_ordinary_buttons() {
        // —— 面板行 ——
        let (mut ui, path) = temporary_ui("a11y-entry-panel");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        ui.a11y_toggle_panel();
        assert_eq!(
            ui.a11y_state().unwrap().runtime().panel().focus(),
            PanelRow::Mode,
            "测试前提：焦点不在被操作的那一行上"
        );
        let earcons = ui
            .a11y_state()
            .unwrap()
            .runtime()
            .panel()
            .row_id(PanelRow::Earcons);
        let before = ui.settings.accessibility.earcons;
        ui.a11y_perform_node_action(earcons, PlatformAction::Increment, None);
        assert_ne!(
            ui.settings.accessibility.earcons, before,
            "面板行必须按被操作的节点生效"
        );
        assert_eq!(
            ui.a11y_state().unwrap().runtime().panel().focus(),
            PanelRow::Earcons,
            "焦点必须静默对齐到被操作的行"
        );
        // 滑块行只接受增减。
        let rate = ui
            .a11y_state()
            .unwrap()
            .runtime()
            .panel()
            .row_id(PanelRow::Rate);
        let rate_before = ui.settings.accessibility.tts_rate;
        ui.a11y_perform_node_action(rate, PlatformAction::Decrement, None);
        assert!(
            (ui.settings.accessibility.tts_rate - rate_before).abs() > f32::EPSILON,
            "滑块行必须接受增减"
        );
        ui.a11y_toggle_panel();
        std::fs::remove_dir_all(path).ok();

        // —— 普通按钮 ——
        let (mut ui, path) = temporary_ui("a11y-entry-button");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        for _ in 0..6 {
            ui.perform(Action::Advance);
        }
        ui.a11y_activate(Activation::SelfVoicing);
        ui.perform(Action::Open(View::History));
        ui.frame();
        assert_eq!(ui.view, View::History);
        let close = ui
            .a11y_state()
            .unwrap()
            .control_actions
            .iter()
            .find(|(_, action)| matches!(action, Action::CloseHistory))
            .map(|(id, _)| *id)
            .expect("历史页必须导出「关闭历史记录」按钮");
        ui.a11y_perform_node_action(close, PlatformAction::Click, None);
        assert_eq!(ui.view, View::Play, "读屏点按钮必须走既有 Action 通路");
        std::fs::remove_dir_all(path).ok();
    }

    /// ⑥-d 历史条目级动作必须作用于被操作的那一行，不能依赖可能为 None 的
    /// history.focus——读屏焦点和游戏焦点是两回事。
    #[test]
    fn history_item_actions_target_the_operated_row() {
        let (mut ui, path) = temporary_ui("a11y-history-item");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        for _ in 0..6 {
            ui.perform(Action::Advance);
        }
        ui.a11y_activate(Activation::SelfVoicing);
        ui.perform(Action::Open(View::History));
        ui.frame();

        assert_eq!(ui.history.a11y_focus(), None, "测试前提：游戏焦点为空");
        assert!(ui.direction_history.len() >= 2);
        let target = ui
            .a11y_state()
            .unwrap()
            .row_actions
            .iter()
            .find(|(_, action)| matches!(action, Action::HistoryJump(1)))
            .map(|(id, _)| *id)
            .expect("第 2 条历史必须能回传成既有 Action::HistoryJump");

        // 关掉窗口动画：跳转立刻落到目标行，便于断言「到底是哪一行」。
        ui.settings.no_window_animation = true;
        ui.a11y_perform_node_action(
            target,
            PlatformAction::Click,
            Some(custom_action::HISTORY_CONTINUE),
        );
        assert_eq!(
            ui.direction_history.len(),
            1,
            "必须跳到第 2 条，而不是当前焦点行"
        );
        assert_eq!(ui.engine.node().id, "chapter1.00710");
        assert_eq!(ui.view, View::Play);
        std::fs::remove_dir_all(path).ok();
    }

    /// 标题菜单是贴图文字，读屏拿不到文本层；必须回退到真实菜单名。
    #[test]
    fn title_menu_items_are_named_not_numbered() {
        let names = [
            "开始游戏",
            "读取存档",
            "时间线",
            "环境设置",
            "特别收录",
            "退出游戏",
        ];
        for (index, expected) in names.iter().enumerate() {
            assert_eq!(action_label(&Action::TitleSelect(index)), *expected);
        }
    }

    /// 读屏双击正文 / 页面根必须真的推进剧情，而不是点了个没反应的文字。
    #[test]
    fn clicking_the_dialogue_or_page_root_advances_the_story() {
        let (mut ui, path) = temporary_ui("a11y-advance-click");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        let start = ui.engine.node().id.clone();
        for attempt in 0..3 {
            let frame = ui.frame();
            let projection = project(&ui, &frame);
            let target = if attempt == 0 {
                projection
                    .nodes
                    .iter()
                    .find(|node| node.id.kind() == kind::DIALOGUE_STATIC)
                    .map(|node| node.id)
            } else {
                projection
                    .nodes
                    .iter()
                    .find(|node| node.id.kind() == kind::ROOT && node.id.view() == slot::PLAY)
                    .map(|node| node.id)
            }
            .expect("阅读页必须有可双击的目标");
            let node = projection.nodes.iter().find(|node| node.id == target).unwrap();
            assert!(
                node.actions.contains(&PlatformAction::Click),
                "阅读页双击目标必须声明可点击：{node:?}"
            );
            ui.a11y_perform_node_action(target, PlatformAction::Click, None);
            ui.frame();
            if ui.engine.node().id != start {
                break;
            }
        }
        assert_ne!(ui.engine.node().id, start, "读屏双击必须真的推进剧情");
        std::fs::remove_dir_all(path).ok();
    }

    /// 任务 0-1：玩家开着读屏从标题页启动时引擎还没有日期。旧判据要求
    /// last_date 非空，于是整局游戏一次日期都不会播报。
    #[test]
    fn a_date_change_after_activating_on_the_title_page_is_announced() {
        let (mut ui, path) = temporary_ui("a11y-date-after-title");
        ui.view = View::Title;
        // 真实启动时标题页还没有日期：临时 Ui 已经带着默认日期，这里清掉以复现。
        ui.director.state.date.clear();
        ui.a11y_activate(Activation::ScreenReaderDetected);
        assert_eq!(
            ui.a11y_state().unwrap().last_date,
            "",
            "测试前提：标题页激活时引擎还没有日期"
        );

        // 进入阅读：Jump 自己会把视图切到 Play 并恢复该节点的日期。
        ui.perform(Action::Jump("chapter1.00700".into()));
        assert_eq!(ui.view, View::Play);
        assert!(
            !ui.director.state.date.is_empty(),
            "测试前提：进入阅读后必须有日期"
        );
        ui.a11y_state_mut().unwrap().take_announcements();
        ui.a11y_tick();

        let date = ui.director.state.date.clone();
        assert_eq!(
            ui.a11y_state().unwrap().last_date,
            date,
            "日期边沿必须被记下，否则整局游戏都不会再播报日期"
        );
        let deferred = ui
            .a11y_state()
            .unwrap()
            .runtime()
            .narration()
            .deferred_len();
        let spoken: Vec<String> = ui
            .a11y_state_mut()
            .unwrap()
            .take_announcements()
            .into_iter()
            .map(|announcement| announcement.text)
            .collect();
        assert!(
            deferred > 0 || spoken.iter().any(|text| text.contains("日期")),
            "日期变化必须真的进入播报通路：{spoken:?}"
        );

        // 同一日期不会重复播报：边沿只算一次。
        ui.a11y_tick();
        let again: Vec<String> = ui
            .a11y_state_mut()
            .unwrap()
            .take_announcements()
            .into_iter()
            .map(|announcement| announcement.text)
            .collect();
        assert!(
            !again.iter().any(|text| text.contains("日期")),
            "同一日期不许重复播报：{again:?}"
        );
        std::fs::remove_dir_all(path).ok();
    }

    /// 任务 0-2：玩家把 R 绑走之后，阅读态的无障碍快捷键必须让路；但无障碍模态
    /// 面板打开时 R 是防锁死一键重置，不能被改键拦住。
    #[test]
    fn the_panel_reset_key_survives_a_player_rebinding_r() {
        let (mut ui, path) = temporary_ui("a11y-panel-reset-key");
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::SelfVoicing);
        ui.settings
            .bindings
            .assign(crate::bindings::Shortcut::Hide, 1, "R", true);

        // 阅读态：与玩家自定义键位冲突，必须让路。
        assert!(
            !ui.a11y_route_shortcut(&Key::Character("r".into())),
            "阅读态下与玩家改键冲突时必须让路"
        );

        // 面板打开：R 仍然是一键重置。
        ui.a11y_toggle_panel();
        assert!(ui.a11y_state().unwrap().panel_open());
        // 先把配置改乱，重置才有可观察的效果。
        ui.a11y_panel_key(&Key::Named(NamedKey::ArrowRight));
        assert_ne!(
            ui.settings.accessibility.mode,
            crate::settings::AccessibilityMode::Auto
        );
        assert!(
            ui.a11y_route_shortcut(&Key::Character("r".into())),
            "面板打开时 R 必须仍是一键重置，不能被玩家改键拦住"
        );
        assert_eq!(
            ui.settings.accessibility,
            crate::settings::AccessibilitySettings::default(),
            "一键重置必须把无障碍配置整体恢复默认"
        );
        assert!(ui.a11y_state().unwrap().panel_open(), "重置不许关掉面板");
        std::fs::remove_dir_all(path).ok();
    }

    /// A3 任务 1：Android 桥接整页推送，**只有语义树真的脏了才跨一次 JNI**。
    ///
    /// 每帧重推既白跨一次 JSON 字符串，又会让读屏的无障碍焦点反复重建；
    /// 反过来，漏推一次读屏就停在一棵已经作废的树上，点哪都不对。
    #[test]
    fn the_android_bridge_only_gets_a_snapshot_when_the_tree_really_changed() {
        let (mut ui, path) = temporary_ui("a11y-android-snapshot");

        // 休眠态：三个门面全部零分配，一个字节都不给平台层。
        assert!(!ui.a11y_active(), "测试前提：未激活");
        assert!(ui.a11y_take_snapshot().is_none());
        assert!(ui.a11y_take_announcements().is_empty());
        assert!(ui.a11y_take_earcons().is_empty());

        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.view = View::Play;
        ui.a11y_activate(Activation::ScreenReaderDetected);

        // 激活后第一帧必须推一次整页快照：缓存里还是空的，脏检测必然命中。
        let frame = ui.frame();
        let first = ui
            .a11y_take_snapshot()
            .expect("激活后第一帧必须推送整页快照");
        assert!(!first.nodes.is_empty(), "阅读页必须真的有节点");
        assert!(
            ui.a11y_take_snapshot().is_none(),
            "没脏就不许再跨一次 JNI"
        );

        // 同一帧重复投影：语义树不变，不许标脏，也不许换掉已缓存的那一份。
        let cached = ui.a11y_state().unwrap().snapshot.clone();
        ui.a11y_project(&frame);
        ui.a11y_project(&frame);
        assert_eq!(
            ui.a11y_state().unwrap().snapshot,
            cached,
            "同一帧重复投影不许改写已缓存的快照"
        );
        assert!(
            ui.a11y_take_snapshot().is_none(),
            "同一帧重复投影不许重复推送"
        );

        // 换页：语义树真的变了，必须重推，而且推的必须是新树。
        ui.view = View::Pause;
        let _ = ui.frame();
        let second = ui.a11y_take_snapshot().expect("换页后必须重推");
        assert_ne!(second, first, "重推的必须是新树，不能是同一份旧树");
        assert!(ui.a11y_take_snapshot().is_none());

        // 回到休眠态：整个 `State` 直接丢弃，门面全部回到零分配。
        ui.a11y_deactivate();
        assert!(!ui.a11y_active());
        assert!(ui.a11y_take_snapshot().is_none());
        assert!(ui.a11y_take_announcements().is_empty());
        assert!(ui.a11y_take_earcons().is_empty());

        std::fs::remove_dir_all(path).ok();
    }

    /// A3 任务 1：耳标音走现有 rodio 混音器（零新增音频文件），
    /// **没有声卡也绝不能 panic、不留半开状态、不占用朗读通道**。
    #[test]
    fn playing_an_earcon_without_a_sound_card_never_panics() {
        let (mut ui, path) = temporary_ui("a11y-earcon");
        assert!(
            !ui.audio.available(),
            "测试前提：测试夹具用 `Audio::inactive()`，没有声卡"
        );

        // 休眠态：不合成、不排队。
        assert!(ui.a11y_take_earcons().is_empty());

        ui.a11y_activate(Activation::SelfVoicing);

        // 空缓冲、整段静音与两条真耳标音都必须被安全吞掉。
        ui.audio.play_earcon(Vec::new());
        ui.audio.play_earcon(vec![0.0; 4_800]);
        ui.audio.play_earcon(crate::a11y::earcons::synthesize(Earcon::Focus));
        ui.audio.play_earcon(crate::a11y::earcons::synthesize(Earcon::Alert));

        assert!(
            !ui.audio.narrating(),
            "耳标音不许占用朗读通道：占用会让 BGM ducking 与 Auto 翻页永远卡住"
        );

        std::fs::remove_dir_all(path).ok();
    }
}
