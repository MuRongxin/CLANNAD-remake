//! 平台无关的无障碍核心（Android 与 Windows 共用）。
//!
//! 平台适配层只做三件事：把语义树推给系统、把系统动作回传、把朗读交给 TTS。
//! 语义投影、朗读时机与面板逻辑全部在这里，双端 100% 同构。
//!
//! **休眠态零运行时税**：`a11y_active == false` 时不构造语义树、不分配堆内存、
//! 不初始化 TTS、不响应任何单字母快捷键。平台层必须先问
//! [`A11yRuntime::a11y_active`]，或把整段逻辑包进
//! [`A11yRuntime::update_if_active`]，让一般玩家完全无感。

pub mod android;
pub mod diff;
pub mod earcons;
pub mod ids;
pub mod narration;
pub mod panel;
pub mod timeline_list;
pub mod tree;

// 门面 re-export：平台适配层（A2）只依赖 `a11y::` 这一层，
// 部分条目在 A1 还没有调用方，这里显式放行未使用告警。
#[allow(unused_imports)]
pub use diff::{
    anonymous_interactive_nodes, dialogue_static, normalize_text, physical_bounds, SemanticNode,
    TreeDiff, TypewriterFilter,
};
pub use earcons::{Earcon, Earcons};
pub use ids::{NodeId, Work};
#[allow(unused_imports)]
pub use narration::{
    Announcement, AnnouncementKind, Cue, Language, LineInput, NarrationCoordinator, Output, Phase,
    StatusInput,
};
#[allow(unused_imports)]
pub use panel::{Panel, PanelEvent, Row, RowView};

use crate::settings::AccessibilitySettings;

/// 首次自动激活时的一句指引，只播一次（零视觉改动）。
///
/// Android 靠 TalkBack 手势：上下滑动操作菜单；桌面端没有系统手势，用 `Shift+A`
/// 一步直开面板。是否已播报随 [`crate::settings::AccessibilitySettings::hint_spoken`]
/// 落盘，跨进程只播一次。
#[cfg(target_os = "android")]
pub const FIRST_ACTIVATION_HINT: &str = "已开启无障碍模式，上下滑动操作菜单可打开无障碍设置";
#[cfg(not(target_os = "android"))]
pub const FIRST_ACTIVATION_HINT: &str = "已开启无障碍模式，按 Shift+A 打开无障碍设置";

/// 回传动作队列上限：平台层连点不该积压成一次翻十页。
pub const MAX_PENDING_ACTIONS: usize = 8;

/// 无障碍是怎么被打开的。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activation {
    /// 精准检测到读屏（触摸浏览或语音反馈服务）。
    ScreenReaderDetected,
    /// 玩家手动开启内置自发声。
    SelfVoicing,
}

/// 平台层回传的动作。语义层只排队，不直接依赖 `ui::Action`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum A11yAction {
    /// 重听原版配音。
    ReplayVoice,
    /// 重读中文台词。
    SpeakTranslation,
    /// 朗读日文原文。
    SpeakSecondary,
    /// 播报当前状态（日期/场景/人物）。
    StatusReport,
    OpenHistory,
    QuickSave,
    ToggleAuto,
    /// 一步直开单层无障碍面板。
    OpenPanel,
    OpenPauseMenu,
    /// 历史条目：重听这一句的原版配音。
    HistoryReplayVoice,
    /// 历史条目：从这一句继续。
    HistoryContinue,
    /// 历史条目：收藏这一句。
    HistoryFavorite,
    CycleOutputMode,
    CycleSpeechPolicy,
    /// 面板内防锁死一键重置。
    ResetPanelDefaults,
}

/// 无障碍快捷键（物理键位）。是否生效由 [`A11yRuntime::shortcut`] 门控。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShortcutKey {
    ShiftA,
    ShiftV,
    ShiftS,
    R,
    V,
    I,
    B,
    A,
}

/// 按键上下文。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct KeyContext {
    /// 焦点在无障碍面板内。
    pub in_panel: bool,
    /// 正在文本输入（搜索框等）：所有无障碍快捷键让路。
    pub text_input: bool,
    /// 正在阅读剧情。
    pub reading: bool,
}

/// 当前作品槽位。追加篇章的节点 id 与本篇天然隔离。
pub fn current_work() -> Work {
    match clannad_remake::content::active_work() {
        clannad_update::WorkId::Main => Work::Main,
        clannad_update::WorkId::TomoyoAfter => Work::TomoyoAfter,
        clannad_update::WorkId::Hikari => Work::Hikari,
    }
}

/// 无障碍门面。休眠态下所有入口都是空操作。
pub struct A11yRuntime {
    active: bool,
    settings: AccessibilitySettings,
    work: Work,
    narration: NarrationCoordinator,
    panel: Panel,
    earcons: Earcons,
    diff: TreeDiff,
    typewriter: TypewriterFilter,
    actions: Vec<A11yAction>,
    /// 首次指引是否已播报。启动时取持久化值；本进程一旦播过就不再回退。
    hint_spoken: bool,
}

impl A11yRuntime {
    pub fn new(settings: AccessibilitySettings) -> Self {
        let work = current_work();
        Self {
            active: false,
            settings,
            work,
            narration: NarrationCoordinator::new(settings),
            panel: Panel::new(work, settings),
            earcons: Earcons::new(),
            diff: TreeDiff::new(),
            typewriter: TypewriterFilter::new(),
            actions: Vec::new(),
            hint_spoken: settings.hint_spoken,
        }
    }

    /// 是否已激活。平台层的一切语义工作都必须先过这一关。
    pub fn a11y_active(&self) -> bool {
        self.active
    }

    pub fn settings(&self) -> AccessibilitySettings {
        self.settings
    }

    /// 首次指引是否已播报。平台层在 `activate` 返回指引后据此落盘。
    pub fn hint_spoken(&self) -> bool {
        self.hint_spoken
    }

    pub fn work(&self) -> Work {
        self.work
    }

    pub fn set_work(&mut self, work: Work) {
        self.work = work;
        self.panel.set_work(work);
    }

    /// 同步配置（读盘、面板改动落盘后回填）。
    pub fn sync_settings(&mut self, settings: AccessibilitySettings) {
        // 一份旧配置不能把已经播过的首次指引重新打开。
        self.hint_spoken |= settings.hint_spoken;
        let mut settings = settings;
        settings.hint_spoken = self.hint_spoken;
        self.settings = settings;
        self.narration.set_settings(settings);
        self.panel.sync(settings);
        self.earcons.configure(self.active, settings.earcons);
    }

    /// 休眠态自检：未激活、无待回传动作、未占用朗读通道、没有已发布的语义树。
    pub fn is_inert(&self) -> bool {
        !self.active
            && self.actions.is_empty()
            && !self.narration.narrating()
            && self.diff.is_empty()
    }

    /// 激活。自动检测到读屏时首次返回一句指引，之后不再重复。
    pub fn activate(&mut self, now_ms: u64, source: Activation) -> Option<Announcement> {
        let was_active = self.active;
        self.active = true;
        self.earcons.configure(true, self.settings.earcons);
        if was_active {
            return None;
        }
        match source {
            Activation::ScreenReaderDetected if !self.hint_spoken => {
                self.hint_spoken = true;
                // 平台层据此落盘：跨进程只播一次。
                self.settings.hint_spoken = true;
                self.narration
                    .announce_notice(
                        now_ms,
                        FIRST_ACTIVATION_HINT.to_owned(),
                        AnnouncementKind::Guidance,
                    )
                    .into_iter()
                    .next()
            }
            _ => None,
        }
    }

    /// 回到休眠态：丢弃队列、朗读状态与已发布语义树，不留任何后续影响。
    pub fn deactivate(&mut self) {
        self.active = false;
        self.narration = NarrationCoordinator::new(self.settings);
        self.panel = Panel::new(self.work, self.settings);
        self.earcons = Earcons::new();
        self.diff.reset();
        self.typewriter.reset();
        self.actions.clear();
    }

    /// 只有激活时才执行 `f`。休眠态下零分配、零副作用。
    pub fn update_if_active<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        self.active.then(|| f(self))
    }

    /// 供 `Audio::set_narrating` 同步用的（代际，是否占用）。
    pub fn narration_flag(&self) -> (u64, bool) {
        (self.narration.generation(), self.narration.narrating())
    }

    pub fn narration(&self) -> &NarrationCoordinator {
        &self.narration
    }

    /// 激活后才给出可变句柄，休眠态返回 `None`。
    pub fn narration_mut(&mut self) -> Option<&mut NarrationCoordinator> {
        self.active.then_some(&mut self.narration)
    }

    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    pub fn panel_mut(&mut self) -> Option<&mut Panel> {
        self.active.then_some(&mut self.panel)
    }

    pub fn enter_line(&mut self, now_ms: u64, line: LineInput) -> Vec<Announcement> {
        if !self.active {
            return Vec::new();
        }
        self.narration.enter_line(now_ms, line)
    }

    pub fn tick(&mut self, now_ms: u64) -> Vec<Announcement> {
        if !self.active {
            return Vec::new();
        }
        self.narration.tick(now_ms)
    }

    pub fn cancel(&mut self) {
        if !self.active {
            return;
        }
        self.narration.cancel();
    }

    pub fn voice_started(&mut self) {
        if !self.active {
            return;
        }
        self.narration.voice_started();
    }

    pub fn voice_finished(&mut self, now_ms: u64) -> Vec<Announcement> {
        if !self.active {
            return Vec::new();
        }
        self.narration.voice_finished(now_ms)
    }

    pub fn speak_now(&mut self, now_ms: u64) -> Vec<Announcement> {
        if !self.active {
            return Vec::new();
        }
        self.narration.speak_now(now_ms)
    }

    pub fn finished(&mut self, now_ms: u64, generation: u64) -> Vec<Announcement> {
        if !self.active {
            return Vec::new();
        }
        self.narration.finished(now_ms, generation)
    }

    /// 耳标音请求：休眠态或玩家关闭时返回 `None`，不合成、不分配。
    pub fn request_earcon(&mut self, kind: Earcon, now_ms: u64) -> Option<Vec<f32>> {
        if !self.active {
            return None;
        }
        self.earcons.request(kind, now_ms)
    }

    /// 抗打字机抖动：同一节点的同一份完整正文只算一次变化。
    pub fn line_changed(&mut self, id: NodeId, full_text: &str) -> bool {
        if !self.active {
            return false;
        }
        self.typewriter.changed(id, full_text)
    }

    /// 产出一次增量语义树更新；休眠态下不构造任何节点。
    pub fn project(
        &mut self,
        root: NodeId,
        focus: NodeId,
        nodes: &[SemanticNode],
    ) -> Option<accesskit::TreeUpdate> {
        if !self.active {
            return None;
        }
        self.diff.update(root, focus, nodes)
    }

    /// 平台层回传动作。休眠态一律丢弃，连点去重，队列有上限。
    pub fn push_action(&mut self, action: A11yAction) {
        if !self.active || self.actions.len() >= MAX_PENDING_ACTIONS {
            return;
        }
        if self.actions.last() == Some(&action) {
            return;
        }
        self.actions.push(action);
    }

    /// 取走待分发动作。休眠态返回空队列。
    pub fn take_actions(&mut self) -> Vec<A11yAction> {
        if !self.active {
            return Vec::new();
        }
        std::mem::take(&mut self.actions)
    }

    /// 快捷键门控：休眠态只认 `Shift+A`（一步直开面板），单字母一律不响应。
    pub fn shortcut(&self, key: ShortcutKey, context: KeyContext) -> Option<A11yAction> {
        if context.text_input {
            return None;
        }
        match key {
            ShortcutKey::ShiftA => Some(A11yAction::OpenPanel),
            _ if !self.active => None,
            ShortcutKey::ShiftV => Some(A11yAction::CycleOutputMode),
            ShortcutKey::ShiftS => Some(A11yAction::CycleSpeechPolicy),
            ShortcutKey::R if context.in_panel => Some(A11yAction::ResetPanelDefaults),
            ShortcutKey::R if context.reading => Some(A11yAction::SpeakTranslation),
            ShortcutKey::V if context.reading => Some(A11yAction::ReplayVoice),
            ShortcutKey::I if context.reading => Some(A11yAction::StatusReport),
            ShortcutKey::B if context.reading => Some(A11yAction::OpenHistory),
            ShortcutKey::A if context.reading => Some(A11yAction::ToggleAuto),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
