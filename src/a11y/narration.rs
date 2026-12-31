//! `VoiceThenTranslation` 朗读协调器、状态速报、无声演出描述与 BCP-47 语言标注。
//!
//! 这里是「原声配音之后接中文朗读」的唯一决策点，平台无关、不碰音频设备：
//! 调用方把「语音是否真的起播 / 是否播完」翻译成事件喂进来，再把产出的
//! [`Announcement`] 写进门控的 `LIVE_ANNOUNCER` 节点或交给内置 TTS。
//!
//! 关键约定：
//!
//! * 静态正文节点（`DIALOGUE_STATIC`）不带 LiveRegion，新节点进入瞬间就是完整正文；
//! * 实时播报只走 `LIVE_ANNOUNCER`，由本模块在准确时刻发出，因此不会盖住日语配音；
//! * 每次开口都带单调递增的 `generation`，迟到的旧回调一律丢弃。

use super::diff::normalize_text;
use super::ids::NodeId;
use crate::settings::{AccessibilitySettings, SpeechPolicy, VisualCueLevel};
use accesskit::Live;

/// 原版配音结束后到中文朗读之间的呼吸间隔。
pub const PAUSE_GAP_MS: u64 = 180;
/// 语音迟迟没有实际起播时的兜底：超过这个时间就不再空等。
pub const VOICE_START_GRACE_MS: u64 = 500;
/// 1.0 倍语速下中文朗读的估算速度（字/秒），只用于外部读屏模式估算收尾时机。
pub const CHARS_PER_SECOND: f64 = 4.0;
/// 估算时长的下限，避免一两个字被算成瞬间读完。
pub const MIN_SPEECH_MS: u64 = 300;
/// 内置自发声收不到结束回调时的安全余量。
pub const CALLBACK_SAFETY_MS: u64 = 2_000;
/// 等待台词读完的场景描述最多排几条，超出的直接丢弃。
pub const MAX_DEFERRED: usize = 4;

/// 朗读语言。标注用 BCP-47，Android 侧据此切换 TTS 语言。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    SimplifiedChinese,
    Japanese,
}

impl Language {
    pub const fn bcp47(self) -> &'static str {
        match self {
            Self::SimplifiedChinese => "zh-Hans",
            Self::Japanese => "ja",
        }
    }

    /// 文本模式决定主朗读语言：`仅日文` / `双语·日文主体` 必须标 `ja`，
    /// 否则系统 TTS 会用中文音读日文，玩家一个字都听不懂。
    pub const fn from_text_mode(mode: crate::fonts::TextMode) -> Self {
        match mode {
            crate::fonts::TextMode::Japanese | crate::fonts::TextMode::BilingualJapanese => {
                Self::Japanese
            }
            _ => Self::SimplifiedChinese,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnnouncementKind {
    /// 台词主语言朗读。
    Dialogue,
    /// 台词副语言（日文原文）朗读。
    Secondary,
    /// 状态速报。
    Status,
    /// 无声演出描述。
    Cue,
    /// 无障碍面板回读。
    Panel,
    /// 首次激活指引。
    Guidance,
}

/// 一次播报请求。`generation` 与 [`NarrationCoordinator::generation`] 对齐。
#[derive(Clone, Debug, PartialEq)]
pub struct Announcement {
    pub generation: u64,
    pub kind: AnnouncementKind,
    pub text: String,
    pub language: Language,
    pub live: Live,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Idle,
    /// 有配音节点且语音已请求起播，等待原声。
    WaitingForVoice,
    /// 原声播完，等待 180 ms 呼吸间隔。
    PauseGap,
    /// 中文朗读进行中。
    SpeakingTranslation,
}

/// 谁在出声：外部读屏（收不到结束事件）还是内置自发声（有回调）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Output {
    ScreenReader,
    SelfVoicing,
}

/// 一句台词进入协调器的输入。
#[derive(Clone, Debug, PartialEq)]
pub struct LineInput {
    /// `DIALOGUE_STATIC` 节点 id。
    pub node: NodeId,
    /// 说话人；空串表示旁白。
    pub speaker: String,
    /// 主语言正文。
    pub text: String,
    /// 主语言正文用哪种语言朗读。默认简体中文；
    /// `TextMode::Japanese` / `BilingualJapanese` 必须传 [`Language::Japanese`]。
    pub primary_language: Language,
    /// 副语言原文，可选。
    pub secondary: Option<String>,
    /// 副语言原文的朗读语言。默认日文；主语言读日文时传简体中文。
    pub secondary_language: Language,
    /// 配音 clip id；`None` 表示这一句没有配音。
    pub voice: Option<String>,
    /// 该角色的语音当前是否可闻（未被静音、总音量非 0）。
    pub voice_audible: bool,
}

impl LineInput {
    pub fn unvoiced(node: NodeId, speaker: &str, text: &str) -> Self {
        Self {
            node,
            speaker: speaker.to_owned(),
            text: text.to_owned(),
            primary_language: Language::SimplifiedChinese,
            secondary: None,
            secondary_language: Language::Japanese,
            voice: None,
            voice_audible: false,
        }
    }

    pub fn voiced(node: NodeId, speaker: &str, text: &str, clip: &str, audible: bool) -> Self {
        Self {
            node,
            speaker: speaker.to_owned(),
            text: text.to_owned(),
            primary_language: Language::SimplifiedChinese,
            secondary: None,
            secondary_language: Language::Japanese,
            voice: Some(clip.to_owned()),
            voice_audible: audible,
        }
    }

    pub fn with_secondary(mut self, secondary: &str) -> Self {
        self.secondary = Some(secondary.to_owned());
        self
    }

    /// 主语言正文的朗读语言；日文主体模式必须标 `ja`。
    pub fn with_primary_language(mut self, language: Language) -> Self {
        self.primary_language = language;
        self
    }

    /// 副语言原文的朗读语言；默认日文。
    pub fn with_secondary_language(mut self, language: Language) -> Self {
        self.secondary_language = language;
        self
    }
}

/// 无声演出里值得用耳朵知道的事。
#[derive(Clone, Debug, PartialEq)]
pub enum Cue {
    Date { date: String },
    Choices { options: Vec<String> },
    SaveResult { slot: usize, saved: bool },
    LoadResult { slot: usize, loaded: bool },
    Achievement { title: String },
    Orb { lit: u8, total: u8 },
    /// 无台词过场里新角色登场。
    CharacterAppears { name: String },
    SpriteEnter { name: String },
    SpriteLeave { name: String },
    EventCg { title: String },
    Movie { title: String, skippable: bool },
}

/// 状态速报的输入。
#[derive(Clone, Copy, Debug)]
pub struct StatusInput<'a> {
    pub work: &'a str,
    pub date: &'a str,
    pub scene: &'a str,
    pub cast: &'a [&'a str],
    pub automatic: bool,
    pub skipping: bool,
}

/// 按字数与语速估算朗读时长。外部读屏模式下用来判断「读完了没有」。
pub fn estimate_ms(text: &str, rate: f32) -> u64 {
    let chars = text.chars().filter(|ch| !ch.is_whitespace()).count() as f64;
    let rate = if rate.is_finite() && rate > 0. {
        f64::from(rate)
    } else {
        1.
    };
    let ms = (chars / (CHARS_PER_SECOND * rate) * 1000.) as u64;
    ms.max(MIN_SPEECH_MS)
}

/// 状态速报：作品 · 日期 · 场景标题 · 在场人物 · 自动/快进状态。
pub fn status_report(input: &StatusInput) -> String {
    let mut text = String::new();
    text.push_str(input.work);
    if !input.date.is_empty() {
        text.push_str(" · ");
        text.push_str(input.date);
    }
    if !input.scene.is_empty() {
        text.push_str(" · ");
        text.push_str(input.scene);
    }
    if !input.cast.is_empty() {
        text.push_str(" · 在场：");
        text.push_str(&input.cast.join("、"));
    }
    text.push_str(if input.automatic {
        " · 自动阅读：开"
    } else {
        " · 自动阅读：关"
    });
    text.push_str(if input.skipping {
        " · 快进：开"
    } else {
        " · 快进：关"
    });
    text
}

/// 把一条演出线索翻译成一句听得懂的话；当前级别不该播报时返回 `None`。
pub fn describe_cue(cue: &Cue, level: VisualCueLevel) -> Option<String> {
    if matches!(level, VisualCueLevel::Off) {
        return None;
    }
    let detailed = matches!(level, VisualCueLevel::Detailed);
    Some(match cue {
        Cue::Date { date } => format!("日期：{date}"),
        Cue::Choices { options } => {
            let first = options.first().map(String::as_str).unwrap_or("");
            format!("出现 {} 个选项，第 1 项：{first}", options.len())
        }
        Cue::SaveResult { slot, saved } => {
            if *saved {
                format!("已保存到第 {slot} 号存档")
            } else {
                "保存失败".to_owned()
            }
        }
        Cue::LoadResult { slot, loaded } => {
            if *loaded {
                format!("已读取第 {slot} 号存档")
            } else {
                "读档失败".to_owned()
            }
        }
        Cue::Achievement { title } => format!("解锁成就：{title}"),
        Cue::Orb { lit, total } => format!("光玉点亮，当前 {lit}/{total} 颗"),
        Cue::CharacterAppears { name } => format!("{name}登场"),
        Cue::SpriteEnter { name } if detailed => format!("{name}出现"),
        Cue::SpriteLeave { name } if detailed => format!("{name}离开"),
        Cue::EventCg { title } if detailed => format!("画面：{title}"),
        Cue::Movie { title, skippable } if detailed => {
            if *skippable {
                format!("播放影片：{title}，可跳过")
            } else {
                format!("播放影片：{title}")
            }
        }
        _ => return None,
    })
}

/// 选项必须打断正在念的上一句，否则玩家会错过分支。
pub fn cue_live(cue: &Cue) -> Live {
    match cue {
        Cue::Choices { .. } => Live::Assertive,
        _ => Live::Polite,
    }
}

struct Line {
    #[allow(dead_code)]
    node: NodeId,
    speaker: String,
    text: String,
    primary_language: Language,
    secondary: Option<String>,
    secondary_language: Language,
    #[allow(dead_code)]
    voice: Option<String>,
    /// 说话人相对上一句发生了变化：带前缀。
    prefix: bool,
}

/// 「原声之后接中文」的完整状态机。
pub struct NarrationCoordinator {
    settings: AccessibilitySettings,
    output: Output,
    generation: u64,
    phase: Phase,
    line: Option<Line>,
    last_speaker: String,
    phase_started_ms: u64,
    voice_confirmed: bool,
    spoken_primary: bool,
    spoken_secondary: bool,
    speech_deadline_ms: Option<u64>,
    /// 正在播报的非台词内容：（代际，收尾时刻）。
    extra: Option<(u64, u64)>,
    deferred: Vec<Cue>,
}

impl NarrationCoordinator {
    pub fn new(settings: AccessibilitySettings) -> Self {
        Self {
            settings,
            output: Output::ScreenReader,
            generation: 0,
            phase: Phase::Idle,
            line: None,
            last_speaker: String::new(),
            phase_started_ms: 0,
            voice_confirmed: false,
            spoken_primary: false,
            spoken_secondary: false,
            speech_deadline_ms: None,
            extra: None,
            deferred: Vec::new(),
        }
    }

    pub fn settings(&self) -> AccessibilitySettings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: AccessibilitySettings) {
        self.settings = settings;
    }

    pub fn output(&self) -> Output {
        self.output
    }

    pub fn set_output(&mut self, output: Output) {
        self.output = output;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 是否正在占用朗读通道：三个阶段与任何在途播报都算。
    ///
    /// 调用方据此驱动 `Audio::set_narrating`，让 180 ms `bgm_ducking` 与 `Auto` 翻页等待全程托底。
    pub fn narrating(&self) -> bool {
        self.phase != Phase::Idle || self.extra.is_some()
    }

    pub fn deferred_len(&self) -> usize {
        self.deferred.len()
    }

    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    /// 新台词进入。换行会作废一切在途播报，并让代际前进。
    pub fn enter_line(&mut self, now_ms: u64, input: LineInput) -> Vec<Announcement> {
        self.next_generation();
        self.phase_started_ms = now_ms;
        self.voice_confirmed = false;
        self.spoken_primary = false;
        self.spoken_secondary = false;
        self.speech_deadline_ms = None;
        self.extra = None;
        self.deferred.clear();
        // 说话人变化才带前缀；连续同一说话人省略重复人名。
        let prefix = input.speaker != self.last_speaker;
        self.last_speaker = input.speaker.clone();
        let voiced = input.voice.is_some();
        let audible = voiced && input.voice_audible;
        self.line = Some(Line {
            node: input.node,
            speaker: input.speaker,
            text: normalize_text(&input.text),
            primary_language: input.primary_language,
            secondary: input.secondary.map(|text| normalize_text(&text)),
            secondary_language: input.secondary_language,
            voice: input.voice,
            prefix,
        });
        let policy = self.settings.speech_policy;
        if matches!(policy, SpeechPolicy::UnvoicedOnly) && voiced {
            // 懂日语玩家：有配音的句子只听原声，不读中文。
            self.phase = Phase::Idle;
            return Vec::new();
        }
        if audible && matches!(policy, SpeechPolicy::VoiceThenTranslation) {
            self.phase = Phase::WaitingForVoice;
            return Vec::new();
        }
        // 无配音、角色被静音、配音总音量为 0，或策略要求直接读中文：0 ms 直播。
        self.begin_translation(now_ms, false)
    }

    /// 语音已实际起播（`Audio::speaking()` 为真）。
    pub fn voice_started(&mut self) {
        if self.phase == Phase::WaitingForVoice {
            self.voice_confirmed = true;
        }
    }

    /// 语音已播完（`Audio::speaking()` 变假）。
    pub fn voice_finished(&mut self, now_ms: u64) -> Vec<Announcement> {
        match self.phase {
            Phase::WaitingForVoice if self.voice_confirmed => {
                self.phase = Phase::PauseGap;
                self.phase_started_ms = now_ms;
                Vec::new()
            }
            Phase::WaitingForVoice => {
                // 语音没能真正起播：不空等，直接读中文。
                self.begin_translation(now_ms, false)
            }
            _ => Vec::new(),
        }
    }

    /// 每帧推进：呼吸间隔、起播兜底、估算收尾与排队的演出描述。
    pub fn tick(&mut self, now_ms: u64) -> Vec<Announcement> {
        let mut out = Vec::new();
        match self.phase {
            Phase::WaitingForVoice => {
                // 兜底只针对「迟迟没有实际起播」。一旦确认原声真的起播，
                // 就必须等它播完：否则长台词会在 500 ms 处被抢读，
                // 直接违反「原声播完再接中文」。
                if !self.voice_confirmed
                    && now_ms.saturating_sub(self.phase_started_ms) >= VOICE_START_GRACE_MS
                {
                    out.extend(self.begin_translation(now_ms, false));
                }
            }
            Phase::PauseGap => {
                if now_ms.saturating_sub(self.phase_started_ms) >= PAUSE_GAP_MS {
                    out.extend(self.begin_translation(now_ms, false));
                }
            }
            Phase::SpeakingTranslation => {
                if self.speech_deadline_ms.is_some_and(|deadline| now_ms >= deadline) {
                    out.extend(self.complete_speech(now_ms));
                }
            }
            Phase::Idle => {}
        }
        if self.extra.is_some_and(|(_, deadline)| now_ms >= deadline) {
            self.extra = None;
        }
        out.extend(self.drain_deferred(now_ms));
        out
    }

    /// 立即朗读本句中文（原声还在播就跳过原声）；同一句连按第二次读副语言。
    pub fn speak_now(&mut self, now_ms: u64) -> Vec<Announcement> {
        let Some(line) = self.line.as_ref() else {
            return Vec::new();
        };
        let secondary = self.spoken_primary && !self.spoken_secondary && line.secondary.is_some();
        self.next_generation();
        self.extra = None;
        self.deferred.clear();
        self.voice_confirmed = false;
        self.begin_translation(now_ms, secondary)
    }

    /// 明确要求朗读副语言原文（TalkBack 自定义动作「朗读日文原文」）。
    pub fn speak_secondary(&mut self, now_ms: u64) -> Vec<Announcement> {
        if self.line.as_ref().is_none_or(|line| line.secondary.is_none()) {
            return Vec::new();
        }
        self.next_generation();
        self.extra = None;
        self.deferred.clear();
        self.voice_confirmed = false;
        self.begin_translation(now_ms, true)
    }

    /// 玩家推进、回退或进菜单：取消待播中文，代际前进。
    pub fn cancel(&mut self) {
        self.next_generation();
        self.phase = Phase::Idle;
        self.line = None;
        self.speech_deadline_ms = None;
        self.extra = None;
        self.deferred.clear();
        self.voice_confirmed = false;
        self.spoken_primary = false;
        self.spoken_secondary = false;
    }

    /// 朗读结束回调。代际不匹配一律丢弃：上一句的回调晚到不能清掉下一句的占用。
    pub fn finished(&mut self, now_ms: u64, generation: u64) -> Vec<Announcement> {
        if generation != self.generation {
            return Vec::new();
        }
        if self.phase == Phase::SpeakingTranslation {
            return self.complete_speech(now_ms);
        }
        if self.extra.is_some_and(|(active, _)| active == generation) {
            self.extra = None;
            return self.drain_deferred(now_ms);
        }
        Vec::new()
    }

    /// 状态速报：玩家明确要求，立刻插队。
    pub fn announce_status(&mut self, now_ms: u64, input: &StatusInput) -> Vec<Announcement> {
        self.preempt(
            now_ms,
            status_report(input),
            AnnouncementKind::Status,
            Live::Polite,
        )
    }

    /// 面板回读、首次激活指引等：玩家明确要求，立刻插队。
    pub fn announce_notice(
        &mut self,
        now_ms: u64,
        text: String,
        kind: AnnouncementKind,
    ) -> Vec<Announcement> {
        self.preempt(now_ms, text, kind, Live::Polite)
    }

    /// 无声演出描述：台词还在读时排队，读完再补播，绝不把台词中文挤掉。
    ///
    /// 例外：`cue_live(&cue) == Live::Assertive`（分支选项）**立刻抢占**，
    /// 绝不排进 `deferred`——玩家正在选分支，错过就回不去了。
    pub fn announce_cue(&mut self, now_ms: u64, cue: Cue) -> Vec<Announcement> {
        if describe_cue(&cue, self.settings.visual_cues).is_none() {
            return Vec::new();
        }
        if cue_live(&cue) == Live::Assertive {
            // 作废在途台词朗读；已经排队的礼貌描述保留，选项念完再补。
            self.phase = Phase::Idle;
            self.speech_deadline_ms = None;
            self.voice_confirmed = false;
            return self.emit_cue(now_ms, &cue);
        }
        if self.phase != Phase::Idle || self.extra.is_some() {
            if self.deferred.len() < MAX_DEFERRED {
                self.deferred.push(cue);
            }
            return Vec::new();
        }
        self.emit_cue(now_ms, &cue)
    }

    fn begin_translation(&mut self, now_ms: u64, secondary: bool) -> Vec<Announcement> {
        let composed = self
            .line
            .as_ref()
            .and_then(|line| self.compose(line, secondary));
        let Some((text, language)) = composed else {
            self.phase = Phase::Idle;
            self.speech_deadline_ms = None;
            return Vec::new();
        };
        let generation = self.generation;
        let deadline = self.deadline(now_ms, &text);
        self.phase = Phase::SpeakingTranslation;
        self.phase_started_ms = now_ms;
        self.speech_deadline_ms = Some(deadline);
        if secondary {
            self.spoken_secondary = true;
        } else {
            self.spoken_primary = true;
        }
        vec![Announcement {
            generation,
            kind: if secondary {
                AnnouncementKind::Secondary
            } else {
                AnnouncementKind::Dialogue
            },
            text,
            language,
            live: Live::Polite,
        }]
    }

    fn complete_speech(&mut self, now_ms: u64) -> Vec<Announcement> {
        self.speech_deadline_ms = None;
        if self.settings.speak_secondary_language
            && !self.spoken_secondary
            && self.line.as_ref().is_some_and(|line| line.secondary.is_some())
        {
            // 主/副语言绝不共用同一个代际：主语言的迟到回调不能清掉副语言的占用，
            // 副语言的回调也不能被当成主语言的收尾。
            self.next_generation();
            let mut out = self.begin_translation(now_ms, true);
            if self.phase == Phase::Idle {
                out.extend(self.drain_deferred(now_ms));
            }
            return out;
        }
        self.phase = Phase::Idle;
        // 台词读完且还有排队的演出描述：立刻接上，不留一帧 narrating() == false 的空窗。
        self.drain_deferred(now_ms)
    }

    /// 朗读通道空闲时立刻弹出下一条排队的演出描述。
    fn drain_deferred(&mut self, now_ms: u64) -> Vec<Announcement> {
        let mut out = Vec::new();
        while self.phase == Phase::Idle && self.extra.is_none() && !self.deferred.is_empty() {
            let cue = self.deferred.remove(0);
            out.extend(self.emit_cue(now_ms, &cue));
        }
        out
    }

    fn compose(&self, line: &Line, secondary: bool) -> Option<(String, Language)> {
        if secondary {
            // 副语言只读原文：主语言的人名混进另一种语言的句子会被读错。
            let body = line.secondary.as_deref()?;
            return (!body.is_empty()).then(|| (body.to_owned(), line.secondary_language));
        }
        if line.text.is_empty() {
            return None;
        }
        let mut text = String::with_capacity(line.text.len() + line.speaker.len() + 3);
        if self.settings.speak_speaker && line.prefix && !line.speaker.is_empty() {
            text.push_str(&line.speaker);
            text.push('：');
        }
        text.push_str(&line.text);
        Some((text, line.primary_language))
    }

    fn deadline(&self, now_ms: u64, text: &str) -> u64 {
        let estimate = estimate_ms(text, self.settings.tts_rate);
        match self.output {
            // 外部读屏收不到结束事件：按字数与语速估算。
            Output::ScreenReader => now_ms.saturating_add(estimate),
            // 内置自发声等回调；三倍估算加固定余量只是丢失回调时的兜底。
            Output::SelfVoicing => now_ms
                .saturating_add(estimate.saturating_mul(3))
                .saturating_add(CALLBACK_SAFETY_MS),
        }
    }

    fn preempt(
        &mut self,
        now_ms: u64,
        text: String,
        kind: AnnouncementKind,
        live: Live,
    ) -> Vec<Announcement> {
        // 玩家明确要求立刻播报：作废在途台词朗读，台词可用 R 重读。
        self.phase = Phase::Idle;
        self.speech_deadline_ms = None;
        self.voice_confirmed = false;
        self.deferred.clear();
        self.emit(now_ms, text, kind, Language::SimplifiedChinese, live)
    }

    fn emit_cue(&mut self, now_ms: u64, cue: &Cue) -> Vec<Announcement> {
        let Some(text) = describe_cue(cue, self.settings.visual_cues) else {
            return Vec::new();
        };
        let live = cue_live(cue);
        self.emit(now_ms, text, AnnouncementKind::Cue, Language::SimplifiedChinese, live)
    }

    fn emit(
        &mut self,
        now_ms: u64,
        text: String,
        kind: AnnouncementKind,
        language: Language,
        live: Live,
    ) -> Vec<Announcement> {
        let generation = self.next_generation();
        let deadline = self.deadline(now_ms, &text);
        self.extra = Some((generation, deadline));
        vec![Announcement {
            generation,
            kind,
            text,
            language,
            live,
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::ids::{kind, layer, view, Work};

    fn node(key: u64) -> NodeId {
        NodeId::new(Work::Main, view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, key).unwrap()
    }

    fn coordinator() -> NarrationCoordinator {
        NarrationCoordinator::new(AccessibilitySettings::default())
    }

    #[test]
    fn a_voiced_line_waits_for_the_voice_then_pauses_before_the_translation() {
        let mut narration = coordinator();
        let out = narration.enter_line(
            0,
            LineInput::voiced(node(1), "古河渚", "早上好。", "041400260", true),
        );
        assert!(out.is_empty(), "原声起播前不许抢读中文");
        assert_eq!(narration.phase(), Phase::WaitingForVoice);
        assert!(narration.narrating());

        narration.voice_started();
        assert!(narration.tick(1_000).is_empty(), "原声还在播");
        assert_eq!(narration.phase(), Phase::WaitingForVoice);
        // 500 ms 兜底只管「没起播」；已确认起播的原声再长也不许被抢读。
        assert!(narration.tick(30_000).is_empty(), "原声还在播");
        assert_eq!(narration.phase(), Phase::WaitingForVoice);

        assert!(narration.voice_finished(3_000).is_empty());
        assert_eq!(narration.phase(), Phase::PauseGap);
        assert!(narration.narrating());
        assert!(narration.tick(3_000 + PAUSE_GAP_MS - 1).is_empty(), "179 ms 还不开口");

        let out = narration.tick(3_000 + PAUSE_GAP_MS);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, AnnouncementKind::Dialogue);
        assert_eq!(out[0].text, "古河渚：早上好。");
        assert_eq!(out[0].language, Language::SimplifiedChinese);
        assert_eq!(out[0].live, Live::Polite);
        assert_eq!(out[0].generation, narration.generation());
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);
        assert!(narration.narrating());
    }

    #[test]
    fn an_unvoiced_line_reads_at_once() {
        let mut narration = coordinator();
        let out = narration.enter_line(0, LineInput::unvoiced(node(1), "冈崎朋也", "……"));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text, "冈崎朋也：……");
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);
        assert!(narration.narrating());
    }

    #[test]
    fn a_muted_character_never_makes_the_player_wait() {
        let mut narration = coordinator();
        // 有配音文件，但角色被静音或配音总音量为 0。
        let out = narration.enter_line(
            0,
            LineInput::voiced(node(1), "古河渚", "早上好。", "041400260", false),
        );
        assert_eq!(out.len(), 1, "静音角色 0 ms 直接读中文");
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);
    }

    #[test]
    fn a_voice_that_never_becomes_audible_falls_through() {
        // 播完事件先到（语音没能起播）：立刻读中文。
        let mut narration = coordinator();
        narration.enter_line(
            0,
            LineInput::voiced(node(1), "古河渚", "早上好。", "041400260", true),
        );
        let out = narration.voice_finished(10);
        assert_eq!(out.len(), 1);
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);

        // 既没有起播也没有播完：兜底时限后同样不空等。
        let mut narration = coordinator();
        narration.enter_line(
            0,
            LineInput::voiced(node(2), "古河渚", "早上好。", "041400260", true),
        );
        assert!(narration.tick(VOICE_START_GRACE_MS - 1).is_empty());
        assert_eq!(narration.tick(VOICE_START_GRACE_MS).len(), 1);
    }

    #[test]
    fn advancing_cancels_the_pending_translation_and_bumps_the_generation() {
        for stage in 0..3 {
            let mut narration = coordinator();
            narration.enter_line(
                0,
                LineInput::voiced(node(1), "古河渚", "早上好。", "041400260", true),
            );
            let before = narration.generation();
            match stage {
                0 => {
                    narration.voice_started();
                }
                1 => {
                    narration.voice_started();
                    narration.voice_finished(100);
                    assert_eq!(narration.phase(), Phase::PauseGap);
                }
                _ => {
                    narration.voice_started();
                    narration.voice_finished(100);
                    narration.tick(100 + PAUSE_GAP_MS);
                    assert_eq!(narration.phase(), Phase::SpeakingTranslation);
                }
            }
            narration.cancel();
            assert_eq!(narration.phase(), Phase::Idle);
            assert!(!narration.narrating(), "取消后立刻释放朗读通道");
            assert!(narration.generation() > before, "取消必须让代际前进");
            assert!(narration.tick(10_000).is_empty(), "取消后不许再冒出待播中文");
        }
    }

    #[test]
    fn a_stale_finish_callback_never_clears_the_current_line() {
        let mut narration = coordinator();
        narration.enter_line(0, LineInput::unvoiced(node(1), "冈崎朋也", "第一句。"));
        let stale = narration.generation();
        narration.enter_line(1_000, LineInput::unvoiced(node(2), "冈崎朋也", "第二句。"));
        assert!(narration.generation() > stale);
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);

        // 上一句的结束回调晚到：必须被丢弃。
        assert!(narration.finished(1_100, stale).is_empty());
        assert_eq!(narration.phase(), Phase::SpeakingTranslation, "旧回调不能清掉新句的占用");
        assert!(narration.narrating());

        // 当前代际的回调才生效。
        assert!(narration.finished(1_200, narration.generation()).is_empty());
        assert_eq!(narration.phase(), Phase::Idle);
        assert!(!narration.narrating());
    }

    #[test]
    fn speak_now_skips_the_voice_and_a_second_press_reads_the_secondary_language() {
        let mut narration = coordinator();
        narration.enter_line(
            0,
            LineInput::voiced(node(1), "古河渚", "早上好。", "041400260", true)
                .with_secondary("おはよう。"),
        );
        narration.voice_started();
        let first = narration.speak_now(50);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].kind, AnnouncementKind::Dialogue);
        assert_eq!(first[0].text, "古河渚：早上好。");
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);

        let second = narration.speak_now(60);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].kind, AnnouncementKind::Secondary);
        assert_eq!(second[0].text, "おはよう。");
        assert_eq!(second[0].language, Language::Japanese);
        assert_ne!(second[0].generation, first[0].generation);

        // 没有副语言文本时连按不会重复播报。
        let mut narration = coordinator();
        narration.enter_line(0, LineInput::unvoiced(node(2), "冈崎朋也", "只有中文。"));
        let first = narration.speak_now(10);
        let second = narration.speak_now(20);
        assert_eq!(first[0].kind, AnnouncementKind::Dialogue);
        assert_eq!(second[0].kind, AnnouncementKind::Dialogue);
    }

    #[test]
    fn policies_change_how_long_the_player_waits() {
        let mut settings = AccessibilitySettings::default();
        settings.speech_policy = SpeechPolicy::AllPreferPrimary;
        let mut narration = NarrationCoordinator::new(settings);
        let out = narration.enter_line(
            0,
            LineInput::voiced(node(1), "古河渚", "早上好。", "041400260", true),
        );
        assert_eq!(out.len(), 1, "全部朗读：不等原声");
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);

        settings.speech_policy = SpeechPolicy::UnvoicedOnly;
        let mut narration = NarrationCoordinator::new(settings);
        assert!(
            narration
                .enter_line(
                    0,
                    LineInput::voiced(node(2), "古河渚", "早上好。", "041400260", true)
                )
                .is_empty(),
            "仅无配音句：有配音的句子不读中文"
        );
        assert_eq!(narration.phase(), Phase::Idle);
        assert!(!narration.narrating());
        let out = narration.enter_line(10, LineInput::unvoiced(node(3), "旁白", "无配音的一句。"));
        assert_eq!(out.len(), 1, "无配音句照常朗读");
    }

    #[test]
    fn the_speaker_prefix_only_appears_when_the_speaker_changes() {
        let mut narration = coordinator();
        let first = narration.enter_line(0, LineInput::unvoiced(node(1), "古河渚", "第一句。"));
        assert_eq!(first[0].text, "古河渚：第一句。");
        let same = narration.enter_line(10, LineInput::unvoiced(node(2), "古河渚", "第二句。"));
        assert_eq!(same[0].text, "第二句。", "连续同一说话人省略人名");
        let changed = narration.enter_line(20, LineInput::unvoiced(node(3), "冈崎朋也", "第三句。"));
        assert_eq!(changed[0].text, "冈崎朋也：第三句。");
        let narration_line = narration.enter_line(30, LineInput::unvoiced(node(4), "", "旁白一句。"));
        assert_eq!(narration_line[0].text, "旁白一句。", "旁白没有人名可念");

        // 关掉说话人播报后一律不带前缀。
        let mut settings = AccessibilitySettings::default();
        settings.speak_speaker = false;
        let mut narration = NarrationCoordinator::new(settings);
        let out = narration.enter_line(0, LineInput::unvoiced(node(5), "古河渚", "早上好。"));
        assert_eq!(out[0].text, "早上好。");
    }

    #[test]
    fn the_secondary_language_follows_the_primary_only_when_enabled() {
        let mut settings = AccessibilitySettings::default();
        settings.speak_secondary_language = true;
        let mut narration = NarrationCoordinator::new(settings);
        let out = narration.enter_line(
            0,
            LineInput::unvoiced(node(1), "古河渚", "早上好。").with_secondary("おはよう。"),
        );
        assert_eq!(out[0].kind, AnnouncementKind::Dialogue);
        let generation = out[0].generation;
        let follow = narration.finished(10, generation);
        assert_eq!(follow.len(), 1, "开启副语言后主语言读完自动接原文");
        assert_eq!(follow[0].kind, AnnouncementKind::Secondary);
        assert_eq!(follow[0].language, Language::Japanese);
        assert!(narration.narrating());
        // 副语言也读完后才释放朗读通道。
        let done = narration.finished(20, follow[0].generation);
        assert!(done.is_empty());
        assert_eq!(narration.phase(), Phase::Idle);
    }

    #[test]
    fn an_external_reader_finishes_on_the_estimate_while_self_voicing_waits_for_the_callback() {
        let mut narration = coordinator();
        assert_eq!(narration.output(), Output::ScreenReader);
        let out = narration.enter_line(0, LineInput::unvoiced(node(1), "", "一二三四五六七八。"));
        let estimate = estimate_ms(&out[0].text, narration.settings().tts_rate);
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);
        assert!(narration.tick(estimate - 1).is_empty());
        assert!(narration.tick(estimate).is_empty());
        assert_eq!(narration.phase(), Phase::Idle, "外部读屏按估算收尾");

        let mut narration = coordinator();
        narration.set_output(Output::SelfVoicing);
        let out = narration.enter_line(0, LineInput::unvoiced(node(2), "", "一二三四五六七八。"));
        let generation = out[0].generation;
        assert!(
            narration.tick(estimate * 3 + CALLBACK_SAFETY_MS - 1).is_empty()
                || narration.phase() == Phase::SpeakingTranslation
        );
        assert_eq!(narration.phase(), Phase::SpeakingTranslation, "自发声等回调，不按估算收尾");
        narration.finished(estimate, generation);
        assert_eq!(narration.phase(), Phase::Idle);
    }

    #[test]
    fn status_reports_list_work_date_scene_cast_and_modes() {
        let report = status_report(&StatusInput {
            work: "CLANNAD",
            date: "4 月 15 日，星期二",
            scene: "序章",
            cast: &["冈崎朋也", "古河渚"],
            automatic: true,
            skipping: false,
        });
        assert_eq!(
            report,
            "CLANNAD · 4 月 15 日，星期二 · 序章 · 在场：冈崎朋也、古河渚 · 自动阅读：开 · 快进：关"
        );
        let mut narration = coordinator();
        narration.enter_line(0, LineInput::unvoiced(node(1), "", "一句。"));
        let out = narration.announce_status(
            5,
            &StatusInput {
                work: "CLANNAD",
                date: "",
                scene: "",
                cast: &[],
                automatic: false,
                skipping: true,
            },
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, AnnouncementKind::Status);
        assert_eq!(out[0].text, "CLANNAD · 自动阅读：关 · 快进：开");
        assert_eq!(narration.phase(), Phase::Idle, "状态速报插队并作废在途台词朗读");
        assert!(narration.narrating(), "状态速报本身仍占用朗读通道");
        assert!(narration.finished(6, out[0].generation).is_empty());
        assert!(!narration.narrating());
    }

    #[test]
    fn cue_descriptions_respect_the_level() {
        let date = Cue::Date {
            date: "4 月 15 日，星期二".into(),
        };
        let choices = Cue::Choices {
            options: vec!["去食堂".into(), "去图书室".into()],
        };
        let sprite = Cue::SpriteEnter {
            name: "古河渚".into(),
        };
        let cg = Cue::EventCg {
            title: "坡道上的相遇".into(),
        };
        assert_eq!(describe_cue(&date, VisualCueLevel::Off), None);
        assert_eq!(
            describe_cue(&date, VisualCueLevel::Standard).as_deref(),
            Some("日期：4 月 15 日，星期二")
        );
        assert_eq!(
            describe_cue(&choices, VisualCueLevel::Standard).as_deref(),
            Some("出现 2 个选项，第 1 项：去食堂")
        );
        assert_eq!(cue_live(&choices), Live::Assertive);
        assert_eq!(cue_live(&date), Live::Polite);
        assert_eq!(describe_cue(&sprite, VisualCueLevel::Standard), None);
        assert_eq!(
            describe_cue(&sprite, VisualCueLevel::Detailed).as_deref(),
            Some("古河渚出现")
        );
        assert_eq!(
            describe_cue(&cg, VisualCueLevel::Detailed).as_deref(),
            Some("画面：坡道上的相遇")
        );
        assert_eq!(
            describe_cue(
                &Cue::Movie {
                    title: "片头".into(),
                    skippable: true
                },
                VisualCueLevel::Detailed
            )
            .as_deref(),
            Some("播放影片：片头，可跳过")
        );
        assert_eq!(
            describe_cue(&Cue::Orb { lit: 3, total: 13 }, VisualCueLevel::Standard).as_deref(),
            Some("光玉点亮，当前 3/13 颗")
        );
        assert_eq!(
            describe_cue(
                &Cue::SaveResult {
                    slot: 2,
                    saved: false
                },
                VisualCueLevel::Standard
            )
            .as_deref(),
            Some("保存失败")
        );
    }

    #[test]
    fn cues_queue_behind_a_line_and_flow_the_instant_it_finishes() {
        let mut narration = coordinator();
        narration.enter_line(
            0,
            LineInput::voiced(node(1), "古河渚", "早上好。", "041400260", true),
        );
        narration.voice_started();
        // 台词还在等原声：演出描述排队，绝不抢在中文之前。
        assert!(
            narration
                .announce_cue(
                    10,
                    Cue::Date {
                        date: "4 月 16 日".into()
                    }
                )
                .is_empty()
        );
        assert_eq!(narration.deferred_len(), 1);
        narration.voice_finished(100);
        let out = narration.tick(100 + PAUSE_GAP_MS);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, AnnouncementKind::Dialogue, "台词优先");
        let generation = out[0].generation;
        // 台词读完的同一刻就接上排队的演出描述：不允许出现一帧 narrating() == false 的空窗。
        let out = narration.finished(200, generation);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, AnnouncementKind::Cue);
        assert_eq!(out[0].text, "日期：4 月 16 日");
        assert!(narration.narrating(), "衔接期间朗读通道不许释放");
        assert_eq!(narration.deferred_len(), 0);
        // 之后的 tick 不再重复播报。
        assert!(narration.tick(210).is_empty());
    }

    #[test]
    fn the_deferred_queue_is_bounded() {
        let mut narration = coordinator();
        narration.enter_line(0, LineInput::unvoiced(node(1), "", "一句。"));
        for index in 0..(MAX_DEFERRED + 3) {
            narration.announce_cue(
                10,
                Cue::Achievement {
                    title: format!("成就 {index}"),
                },
            );
        }
        assert_eq!(narration.deferred_len(), MAX_DEFERRED);
    }

    #[test]
    fn language_tags_are_bcp47() {
        assert_eq!(Language::SimplifiedChinese.bcp47(), "zh-Hans");
        assert_eq!(Language::Japanese.bcp47(), "ja");
    }

    #[test]
    fn an_empty_line_releases_the_channel_instead_of_stalling() {
        let mut narration = coordinator();
        let out = narration.enter_line(0, LineInput::unvoiced(node(1), "古河渚", "   "));
        assert!(out.is_empty());
        assert_eq!(narration.phase(), Phase::Idle);
        assert!(!narration.narrating());
    }

    #[test]
    fn the_secondary_language_never_shares_the_primary_generation() {
        let mut settings = AccessibilitySettings::default();
        settings.speak_secondary_language = true;
        let mut narration = NarrationCoordinator::new(settings);
        let out = narration.enter_line(
            0,
            LineInput::unvoiced(node(1), "古河渚", "早上好。").with_secondary("おはよう。"),
        );
        let primary_gen = out[0].generation;
        let follow = narration.finished(10, primary_gen);
        assert_eq!(follow.len(), 1);
        assert_eq!(follow[0].kind, AnnouncementKind::Secondary);
        assert!(
            follow[0].generation > primary_gen,
            "主/副语言绝不共用同一个代际：{} vs {primary_gen}",
            follow[0].generation
        );
        // 主语言的迟到回调不能清掉副语言的占用。
        assert!(narration.finished(11, primary_gen).is_empty());
        assert_eq!(narration.phase(), Phase::SpeakingTranslation);
        assert!(narration.narrating());
        // 只有副语言自己的代际才能收尾。
        assert!(narration.finished(20, follow[0].generation).is_empty());
        assert_eq!(narration.phase(), Phase::Idle);
    }

    #[test]
    fn an_assertive_cue_preempts_the_line_instead_of_queueing() {
        let mut narration = coordinator();
        let out = narration.enter_line(0, LineInput::unvoiced(node(1), "古河渚", "早上好。"));
        let line_generation = out[0].generation;
        assert!(
            narration
                .announce_cue(
                    10,
                    Cue::Date {
                        date: "4 月 16 日".into()
                    }
                )
                .is_empty()
        );
        assert_eq!(narration.deferred_len(), 1, "礼貌描述照常排队");
        let out = narration.announce_cue(
            20,
            Cue::Choices {
                options: vec!["去食堂".into(), "去图书室".into()],
            },
        );
        assert_eq!(out.len(), 1, "分支选项必须立刻抢占，绝不进 deferred");
        assert_eq!(out[0].kind, AnnouncementKind::Cue);
        assert_eq!(out[0].live, Live::Assertive);
        assert!(out[0].generation > line_generation, "抢占必须让代际前进");
        assert_eq!(narration.phase(), Phase::Idle, "在途台词朗读被作废");
        assert!(narration.narrating(), "选项播报本身仍占用朗读通道");
        // 已经排队的礼貌描述没有被抢占丢掉：选项念完再补。
        assert_eq!(narration.deferred_len(), 1);
        let done = narration.finished(30, out[0].generation);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].text, "日期：4 月 16 日");
    }

    #[test]
    fn the_primary_language_follows_the_text_mode() {
        use crate::fonts::TextMode;
        assert_eq!(
            Language::from_text_mode(TextMode::Chinese),
            Language::SimplifiedChinese
        );
        assert_eq!(
            Language::from_text_mode(TextMode::BilingualChinese),
            Language::SimplifiedChinese
        );
        assert_eq!(
            Language::from_text_mode(TextMode::Japanese),
            Language::Japanese
        );
        assert_eq!(
            Language::from_text_mode(TextMode::BilingualJapanese),
            Language::Japanese
        );

        let mut narration = coordinator();
        let out = narration.enter_line(
            0,
            LineInput::unvoiced(node(1), "古河渚", "おはよう。")
                .with_primary_language(Language::from_text_mode(TextMode::Japanese)),
        );
        assert_eq!(out[0].language, Language::Japanese, "日文主体必须标 ja");
        assert_eq!(out[0].language.bcp47(), "ja");

        // 主语言读日文时，副语言（中文译文）必须标回简体中文。
        let mut settings = AccessibilitySettings::default();
        settings.speak_secondary_language = true;
        let mut narration = NarrationCoordinator::new(settings);
        let out = narration.enter_line(
            0,
            LineInput::unvoiced(node(2), "古河渚", "おはよう。")
                .with_primary_language(Language::Japanese)
                .with_secondary("早上好。")
                .with_secondary_language(Language::SimplifiedChinese),
        );
        assert_eq!(out[0].language, Language::Japanese);
        let follow = narration.finished(10, out[0].generation);
        assert_eq!(follow[0].language, Language::SimplifiedChinese);
    }
}
