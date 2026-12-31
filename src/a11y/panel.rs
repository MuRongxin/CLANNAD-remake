//! 单层扁平「无障碍快捷面板」（`View::Accessibility`）的状态与交互。
//!
//! 面板只有一维单列列表：**零二级子页、零次级弹窗**，所有选项与滑块都在当前行
//! 左右切换并即时语音回读。末行固定是「恢复无障碍默认设置」，任何状态下按 `R`
//! 或激活这一行都能一键回到默认配置（防自我锁死）。
//!
//! 这里只有状态与交互，不碰任何像素：面板平时完全不出现，绘制与语义投影在
//! 平台适配阶段接入。

use super::earcons::Earcon;
use super::ids::{kind, layer, view, NodeId, Work};
use crate::settings::{AccessibilityMode, AccessibilitySettings, SpeechPolicy, VisualCueLevel};

/// 面板行数。全部行都在同一层暴露，没有子页。
pub const ROW_COUNT: usize = 9;

/// 语速与音量都按 0.1 一档调整，避免浮点累加漂移。
const RATE_TENTHS: (i32, i32) = (6, 20);
const VOLUME_TENTHS: (i32, i32) = (0, 10);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    Mode,
    SpeechPolicy,
    VisualCues,
    SpeakSpeaker,
    SpeakSecondary,
    Rate,
    Volume,
    Earcons,
    ResetDefaults,
}

impl Row {
    pub const ALL: [Self; ROW_COUNT] = [
        Self::Mode,
        Self::SpeechPolicy,
        Self::VisualCues,
        Self::SpeakSpeaker,
        Self::SpeakSecondary,
        Self::Rate,
        Self::Volume,
        Self::Earcons,
        Self::ResetDefaults,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Mode => 0,
            Self::SpeechPolicy => 1,
            Self::VisualCues => 2,
            Self::SpeakSpeaker => 3,
            Self::SpeakSecondary => 4,
            Self::Rate => 5,
            Self::Volume => 6,
            Self::Earcons => 7,
            Self::ResetDefaults => 8,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// 行的可访问名称。交互节点不许匿名，因此这里必须非空。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mode => "输出模式",
            Self::SpeechPolicy => "朗读策略",
            Self::VisualCues => "演出描述",
            Self::SpeakSpeaker => "播报说话人",
            Self::SpeakSecondary => "朗读副语言",
            Self::Rate => "语速",
            Self::Volume => "朗读音量",
            Self::Earcons => "耳标音",
            Self::ResetDefaults => "恢复无障碍默认设置",
        }
    }

    /// 动作行：只接受确认，不接受左右切换。
    pub const fn is_reset(self) -> bool {
        matches!(self, Self::ResetDefaults)
    }
}

/// 面板交互产生的事件。调用方负责播报、落盘与同步。
#[derive(Clone, Debug, PartialEq)]
pub enum PanelEvent {
    /// 立即语音回读。
    Readback(String),
    /// 耳标音请求。
    Earcon(Earcon),
    /// 设置已变更，需要落盘并同步到朗读协调器。
    Changed(AccessibilitySettings),
    /// 触到边界：滑块两端或列表首尾。
    Boundary,
    /// 已恢复默认。
    Reset,
}

/// 一行的语义视图：稳定 id、可访问名称、当前值与真实序号。
#[derive(Clone, Debug, PartialEq)]
pub struct RowView {
    pub row: Row,
    pub id: NodeId,
    pub label: &'static str,
    pub value: String,
    /// 从 1 开始的真实序号。
    pub position: usize,
    /// 集合总大小。
    pub size: usize,
}

/// 面板状态。整份结构只含标量，休眠态下不分配。
pub struct Panel {
    work: Work,
    focus: usize,
    settings: AccessibilitySettings,
}

impl Panel {
    pub fn new(work: Work, settings: AccessibilitySettings) -> Self {
        Self {
            work,
            focus: 0,
            settings,
        }
    }

    pub fn settings(&self) -> AccessibilitySettings {
        self.settings
    }

    /// 外部改动（例如读盘）之后回填。
    pub fn sync(&mut self, settings: AccessibilitySettings) {
        self.settings = settings;
    }

    pub fn work(&self) -> Work {
        self.work
    }

    pub fn set_work(&mut self, work: Work) {
        self.work = work;
    }

    pub fn row_count(&self) -> usize {
        ROW_COUNT
    }

    /// 面板恒为单层：没有子页可进，也就没有子页可退。
    pub const fn is_flat(&self) -> bool {
        true
    }

    pub fn focus(&self) -> Row {
        Row::from_index(self.focus).unwrap_or(Row::Mode)
    }

    pub fn focus_index(&self) -> usize {
        self.focus
    }

    /// 把焦点直接放到某一行，**不产生任何事件**。
    ///
    /// 读屏激活某个具体面板行时用：先静默对齐焦点，再由 `activate` / `adjust`
    /// 产出那一次回读，否则玩家会先听到一次「焦点移动」再听到真正的结果。
    pub fn focus_row(&mut self, row: Row) {
        self.focus = row.index();
    }

    /// 行的稳定节点 id。
    ///
    /// 位段都在范围内（行号远小于 40 位键上限），`None` 分支只是防御；
    /// 单测保证九条 id 互不相同。
    pub fn row_id(&self, row: Row) -> NodeId {
        NodeId::new(
            self.work,
            view::ACCESSIBILITY,
            layer::CONTROL,
            kind::PANEL_ROW,
            row.index() as u64,
        )
        .unwrap_or_else(|| NodeId::root(self.work))
    }

    /// 全部行，一维扁平。
    pub fn rows(&self) -> Vec<RowView> {
        Row::ALL
            .iter()
            .map(|&row| RowView {
                row,
                id: self.row_id(row),
                label: row.label(),
                value: self.value_text(row),
                position: row.index() + 1,
                size: ROW_COUNT,
            })
            .collect()
    }

    pub fn value_text(&self, row: Row) -> String {
        match row {
            Row::Mode => mode_label(self.settings.mode).to_owned(),
            Row::SpeechPolicy => policy_label(self.settings.speech_policy).to_owned(),
            Row::VisualCues => cue_label(self.settings.visual_cues).to_owned(),
            Row::SpeakSpeaker => on_off(self.settings.speak_speaker),
            Row::SpeakSecondary => on_off(self.settings.speak_secondary_language),
            Row::Rate => format!("{:.1} 倍", self.settings.tts_rate),
            Row::Volume => format!("{:.0}%", self.settings.tts_volume * 100.),
            Row::Earcons => on_off(self.settings.earcons),
            Row::ResetDefaults => "按确认恢复默认".to_owned(),
        }
    }

    /// 当前焦点行的完整回读：名称、取值与真实序号。
    pub fn readback(&self) -> String {
        let row = self.focus();
        format!(
            "{}：{}，第 {}/{} 项",
            row.label(),
            self.value_text(row),
            row.index() + 1,
            ROW_COUNT
        )
    }

    /// 上下移动焦点，首尾回绕并给出边界顿音，保证永远走得到「恢复默认」。
    pub fn move_focus(&mut self, delta: i32) -> Vec<PanelEvent> {
        if delta == 0 {
            return Vec::new();
        }
        let size = ROW_COUNT as i32;
        let target = self.focus as i32 + delta;
        let wrapped = target < 0 || target >= size;
        self.focus = target.rem_euclid(size) as usize;
        let mut events = vec![PanelEvent::Earcon(if wrapped {
            Earcon::Boundary
        } else {
            Earcon::Focus
        })];
        if wrapped {
            events.push(PanelEvent::Boundary);
        }
        events.push(PanelEvent::Readback(self.readback()));
        events
    }

    /// 左右切换当前行的取值。滑块触到两端时给出边界顿音且不再移动。
    pub fn adjust(&mut self, delta: i32) -> Vec<PanelEvent> {
        if delta == 0 || self.focus().is_reset() {
            return Vec::new();
        }
        let step = if delta > 0 { 1 } else { -1 };
        let before = self.settings;
        let mut settings = self.settings;
        let mut boundary = false;
        match self.focus() {
            Row::Mode => {
                settings.mode = if step > 0 {
                    settings.mode.next()
                } else {
                    settings.mode.previous()
                };
            }
            Row::SpeechPolicy => {
                settings.speech_policy = if step > 0 {
                    settings.speech_policy.next()
                } else {
                    settings.speech_policy.previous()
                };
            }
            Row::VisualCues => {
                settings.visual_cues = if step > 0 {
                    settings.visual_cues.next()
                } else {
                    settings.visual_cues.previous()
                };
            }
            Row::SpeakSpeaker => settings.speak_speaker = !settings.speak_speaker,
            Row::SpeakSecondary => {
                settings.speak_secondary_language = !settings.speak_secondary_language
            }
            Row::Earcons => settings.earcons = !settings.earcons,
            Row::Rate => {
                let tenths = (settings.tts_rate * 10.).round() as i32 + step;
                let clamped = tenths.clamp(RATE_TENTHS.0, RATE_TENTHS.1);
                boundary = clamped != tenths;
                settings.tts_rate = clamped as f32 / 10.;
            }
            Row::Volume => {
                let tenths = (settings.tts_volume * 10.).round() as i32 + step;
                let clamped = tenths.clamp(VOLUME_TENTHS.0, VOLUME_TENTHS.1);
                boundary = clamped != tenths;
                settings.tts_volume = clamped as f32 / 10.;
            }
            Row::ResetDefaults => return Vec::new(),
        }
        settings.normalize();
        // 滑块顶在边界上再推一次：取值没变就不必落盘，只给边界顿音与回读。
        let changed = settings != before;
        self.settings = settings;
        let mut events = vec![PanelEvent::Earcon(if boundary {
            Earcon::Boundary
        } else {
            Earcon::Confirm
        })];
        if boundary {
            events.push(PanelEvent::Boundary);
        }
        if changed {
            events.push(PanelEvent::Changed(settings));
        }
        events.push(PanelEvent::Readback(self.readback()));
        events
    }

    /// 确认：开关与枚举前进一档，动作行执行重置。
    pub fn activate(&mut self) -> Vec<PanelEvent> {
        if self.focus().is_reset() {
            self.reset_defaults()
        } else {
            self.adjust(1)
        }
    }

    /// 防锁死一键重置：任何焦点、任何取值下都能回到默认配置。
    pub fn reset_defaults(&mut self) -> Vec<PanelEvent> {
        self.settings = AccessibilitySettings::default();
        vec![
            PanelEvent::Earcon(Earcon::Confirm),
            PanelEvent::Reset,
            PanelEvent::Changed(self.settings),
            PanelEvent::Readback("已恢复无障碍默认设置".to_owned()),
        ]
    }
}

fn on_off(value: bool) -> String {
    if value { "开".to_owned() } else { "关".to_owned() }
}

pub const fn mode_label(mode: AccessibilityMode) -> &'static str {
    match mode {
        AccessibilityMode::Auto => "自动（检测到读屏时启用）",
        AccessibilityMode::ScreenReaderOnly => "仅读屏",
        AccessibilityMode::SelfVoicing => "内置自发声",
        AccessibilityMode::Off => "关闭",
    }
}

pub const fn policy_label(policy: SpeechPolicy) -> &'static str {
    match policy {
        SpeechPolicy::VoiceThenTranslation => "原声之后接中文",
        SpeechPolicy::AllPreferPrimary => "全部朗读中文",
        SpeechPolicy::UnvoicedOnly => "仅朗读无配音句",
    }
}

pub const fn cue_label(level: VisualCueLevel) -> &'static str {
    match level {
        VisualCueLevel::Off => "关闭",
        VisualCueLevel::Standard => "标准",
        VisualCueLevel::Detailed => "详细",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Panel {
        Panel::new(Work::Main, AccessibilitySettings::default())
    }

    fn readback_of(events: &[PanelEvent]) -> &str {
        events
            .iter()
            .find_map(|event| match event {
                PanelEvent::Readback(text) => Some(text.as_str()),
                _ => None,
            })
            .expect("每次交互都必须回读")
    }

    #[test]
    fn the_panel_is_one_flat_list_with_a_reset_row_and_named_rows() {
        let panel = panel();
        assert!(panel.is_flat());
        let rows = panel.rows();
        assert_eq!(rows.len(), ROW_COUNT);
        assert_eq!(rows.len(), panel.row_count());
        // 每一行都有非空名称与真实序号，没有任何二级入口。
        for (index, row) in rows.iter().enumerate() {
            assert!(!row.label.trim().is_empty(), "第 {index} 行匿名");
            assert!(!row.value.trim().is_empty(), "第 {index} 行没有取值");
            assert_eq!(row.position, index + 1);
            assert_eq!(row.size, ROW_COUNT);
            assert_eq!(row.id.kind(), kind::PANEL_ROW);
            assert_eq!(row.id.view(), view::ACCESSIBILITY);
        }
        assert_eq!(rows.last().map(|row| row.row), Some(Row::ResetDefaults));
        // id 互不相同，作品切换后整套 id 一起换。
        let mut ids: Vec<u64> = rows.iter().map(|row| row.id.raw()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ROW_COUNT);
        let mut other = panel;
        other.set_work(Work::TomoyoAfter);
        assert!(other.rows().iter().all(|row| row.id.work() == Some(Work::TomoyoAfter)));
        assert!(rows.iter().all(|row| row.id.work() == Some(Work::Main)));
    }

    #[test]
    fn focus_wraps_at_both_ends_and_reports_the_real_position() {
        let mut panel = panel();
        assert_eq!(panel.focus(), Row::Mode);
        let events = panel.move_focus(-1);
        assert_eq!(panel.focus(), Row::ResetDefaults);
        assert!(events.contains(&PanelEvent::Boundary));
        assert_eq!(
            readback_of(&events),
            "恢复无障碍默认设置：按确认恢复默认，第 9/9 项"
        );
        let events = panel.move_focus(1);
        assert_eq!(panel.focus(), Row::Mode);
        assert!(events.contains(&PanelEvent::Boundary));
        assert_eq!(readback_of(&events), "输出模式：自动（检测到读屏时启用），第 1/9 项");
        // 不回绕的普通移动只给焦点耳标音。
        let events = panel.move_focus(1);
        assert!(!events.contains(&PanelEvent::Boundary));
        assert_eq!(panel.focus(), Row::SpeechPolicy);
        assert!(panel.move_focus(0).is_empty());
    }

    #[test]
    fn every_row_switches_in_place_with_an_immediate_readback() {
        let mut panel = panel();
        // 枚举行：左右切换并回绕。
        let events = panel.adjust(1);
        assert!(events.contains(&PanelEvent::Changed(AccessibilitySettings {
            mode: AccessibilityMode::ScreenReaderOnly,
            ..AccessibilitySettings::default()
        })));
        assert_eq!(readback_of(&events), "输出模式：仅读屏，第 1/9 项");
        panel.adjust(-1);
        assert_eq!(panel.settings().mode, AccessibilityMode::Auto);
        // 开关行：任何方向都是翻转。
        panel.move_focus(3);
        assert_eq!(panel.focus(), Row::SpeakSpeaker);
        panel.adjust(1);
        assert!(!panel.settings().speak_speaker);
        assert_eq!(readback_of(&panel.adjust(-1)), "播报说话人：开，第 4/9 项");
        // 滑块行：按 0.1 一档，两端夹紧并给出边界。
        panel.move_focus(2);
        assert_eq!(panel.focus(), Row::Rate);
        assert_eq!(panel.settings().tts_rate, 1.1);
        panel.adjust(1);
        assert!((panel.settings().tts_rate - 1.2).abs() < 1e-6);
        for _ in 0..40 {
            panel.adjust(1);
        }
        assert_eq!(panel.settings().tts_rate, AccessibilitySettings::RATE_MAX);
        let events = panel.adjust(1);
        assert!(events.contains(&PanelEvent::Boundary));
        assert_eq!(panel.settings().tts_rate, AccessibilitySettings::RATE_MAX);
        // 动作行不接受左右切换：取值原样不动。
        panel.move_focus(3);
        assert_eq!(panel.focus(), Row::ResetDefaults);
        let before = panel.settings();
        assert!(panel.adjust(1).is_empty());
        assert!(panel.adjust(-1).is_empty());
        assert_eq!(panel.settings(), before);
    }

    #[test]
    fn the_volume_slider_never_leaves_its_range() {
        let mut panel = panel();
        panel.move_focus(6);
        assert_eq!(panel.focus(), Row::Volume);
        for _ in 0..20 {
            panel.adjust(-1);
        }
        assert_eq!(panel.settings().tts_volume, AccessibilitySettings::VOLUME_MIN);
        for _ in 0..20 {
            panel.adjust(1);
        }
        assert_eq!(panel.settings().tts_volume, AccessibilitySettings::VOLUME_MAX);
        // 零档不是一次交互：不给事件，但焦点行的回读随时可取。
        assert!(panel.adjust(0).is_empty());
        assert_eq!(panel.readback(), "朗读音量：100%，第 7/9 项");
    }

    #[test]
    fn reset_is_reachable_and_works_from_every_row_and_every_awful_state() {
        for start in 0..ROW_COUNT {
            let mut panel = panel();
            panel.move_focus(start as i32);
            // 最坏情况：全部关掉、语速音量拉到底、模式关闭。
            panel.sync(AccessibilitySettings {
                mode: AccessibilityMode::Off,
                speech_policy: SpeechPolicy::UnvoicedOnly,
                visual_cues: VisualCueLevel::Off,
                speak_speaker: false,
                speak_secondary_language: false,
                tts_rate: AccessibilitySettings::RATE_MIN,
                tts_volume: AccessibilitySettings::VOLUME_MIN,
                earcons: false,
                hint_spoken: false,
            });
            // 焦点不变，玩家不会迷失位置。
            assert_eq!(panel.focus_index(), start);
            let events = panel.reset_defaults();
            assert!(events.contains(&PanelEvent::Reset));
            assert_eq!(panel.settings(), AccessibilitySettings::default());
            assert_eq!(readback_of(&events), "已恢复无障碍默认设置");
            assert_eq!(panel.focus_index(), start);
            // 末行同样可以直接确认重置。
            let mut fresh = Panel::new(Work::Main, AccessibilitySettings::default());
            fresh.move_focus(-1);
            assert_eq!(fresh.focus(), Row::ResetDefaults);
            let events = fresh.activate();
            assert!(events.contains(&PanelEvent::Reset));
            assert_eq!(fresh.settings(), AccessibilitySettings::default());
        }
    }

    #[test]
    fn activating_an_ordinary_row_advances_it_by_one_step() {
        let mut panel = panel();
        let events = panel.activate();
        assert!(events.iter().any(|event| matches!(event, PanelEvent::Changed(_))));
        assert_eq!(panel.settings().mode, AccessibilityMode::ScreenReaderOnly);
    }

    #[test]
    fn a_slider_parked_at_its_boundary_never_reports_a_change() {
        let mut panel = panel();
        panel.move_focus(5);
        assert_eq!(panel.focus(), Row::Rate);
        for _ in 0..40 {
            panel.adjust(1);
        }
        assert_eq!(panel.settings().tts_rate, AccessibilitySettings::RATE_MAX);
        let before = panel.settings();
        let events = panel.adjust(1);
        assert!(events.contains(&PanelEvent::Boundary), "边界顿音照常给出");
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, PanelEvent::Changed(_))),
            "取值没变就不该写盘"
        );
        assert_eq!(panel.settings(), before);
        assert_eq!(readback_of(&events), "语速：2.0 倍，第 6/9 项");

        // 音量顶在下限同理。
        let mut panel = Panel::new(Work::Main, AccessibilitySettings::default());
        panel.move_focus(6);
        assert_eq!(panel.focus(), Row::Volume);
        for _ in 0..20 {
            panel.adjust(-1);
        }
        assert_eq!(panel.settings().tts_volume, AccessibilitySettings::VOLUME_MIN);
        let events = panel.adjust(-1);
        assert!(events.contains(&PanelEvent::Boundary));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, PanelEvent::Changed(_)))
        );
        // 取值真的动了，事件照常发出。
        let events = panel.adjust(1);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, PanelEvent::Changed(_)))
        );
    }
}
