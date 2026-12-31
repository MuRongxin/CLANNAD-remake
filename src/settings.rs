use crate::audio::AudioSettings;
use crate::fonts::TextMode;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkPreferences {
    pub hd_art: bool,
    pub original_art: bool,
    pub cast: ([bool; 20], [f32; 20]),
}

impl Default for WorkPreferences {
    fn default() -> Self {
        Self {
            hd_art: true,
            original_art: false,
            cast: ([true; 20], [1.; 20]),
        }
    }
}

/// 副屏纸面的取色方式。
///
/// <p>只影响下屏那层纸，不动上屏演出一根线。`Auto` 从当前场景的主色相里取
/// 一点点染上去——明度和对比度都锁死，所以「染色」不会把纸变成糖纸；
/// `Classic` 是本体那张雾蓝卡片的颜色，色弱或单纯不喜欢动态色时用它；
/// `Night` 是深色页，正文反色，留给玩家自己选。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubscreenTheme {
    #[default]
    Auto,
    Classic,
    Night,
}

impl SubscreenTheme {
    /// 顶栏那个小色块点一下走到的下一个。顺序固定，玩家按两下就能回到原处。
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Classic,
            Self::Classic => Self::Night,
            Self::Night => Self::Auto,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Classic => "classic",
            Self::Night => "night",
        }
    }
}

/// 无障碍输出模式。
///
/// `Auto` 只在精准检测到读屏（触摸浏览，或存在语音反馈型无障碍服务）时自动启用；
/// 密码管理器、跳广告插件这类只让 `isEnabled()` 为真的应用不会触发它。
/// `Off` 彻底关闭；`ScreenReaderOnly` / `SelfVoicing` 由玩家在无障碍面板里手动选定。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessibilityMode {
    #[default]
    Auto,
    ScreenReaderOnly,
    SelfVoicing,
    Off,
}

/// 朗读策略。默认 `VoiceThenTranslation`：原版日语配音播完，停顿 180 ms 后接中文朗读。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechPolicy {
    #[default]
    VoiceThenTranslation,
    AllPreferPrimary,
    UnvoicedOnly,
}

/// 无声演出的听觉描述级别。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualCueLevel {
    Off,
    #[default]
    Standard,
    Detailed,
}

/// 未知取值一律回落到默认，绝不让一份无障碍配置把整份设置文件判为损坏。
///
/// 无障碍配置被整体重置等于让视障玩家突然失去朗读，代价远高于「忽略一个
/// 未来版本才认识的取值」。这里先用 `untagged` 试已知形状，再吞掉其余一切。
#[derive(Deserialize)]
#[serde(untagged)]
enum Lenient<T> {
    Known(T),
    Unknown(serde::de::IgnoredAny),
}

fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(match Lenient::<T>::deserialize(deserializer)? {
        Lenient::Known(value) => value,
        Lenient::Unknown(_) => T::default(),
    })
}

macro_rules! accessibility_cycle {
    ($name:ident, $variants:expr, $keys:expr) => {
        impl $name {
            pub const ALL: [Self; $variants.len()] = $variants;
            /// 与 serde 序列化结果一致，供面板与日志使用。
            pub fn key(self) -> &'static str {
                let index = Self::ALL
                    .iter()
                    .position(|candidate| *candidate == self)
                    .unwrap_or(0);
                $keys[index]
            }
            /// 面板里左右切换用；两端回绕，保证玩家总能回到原处。
            pub fn next(self) -> Self {
                let index = Self::ALL
                    .iter()
                    .position(|candidate| *candidate == self)
                    .unwrap_or(0);
                Self::ALL[(index + 1) % Self::ALL.len()]
            }
            pub fn previous(self) -> Self {
                let index = Self::ALL
                    .iter()
                    .position(|candidate| *candidate == self)
                    .unwrap_or(0);
                Self::ALL[(index + Self::ALL.len() - 1) % Self::ALL.len()]
            }
        }
    };
}

accessibility_cycle!(
    AccessibilityMode,
    [
        Self::Auto,
        Self::ScreenReaderOnly,
        Self::SelfVoicing,
        Self::Off
    ],
    ["auto", "screen_reader_only", "self_voicing", "off"]
);
accessibility_cycle!(
    SpeechPolicy,
    [
        Self::VoiceThenTranslation,
        Self::AllPreferPrimary,
        Self::UnvoicedOnly
    ],
    ["voice_then_translation", "all_prefer_primary", "unvoiced_only"]
);
accessibility_cycle!(
    VisualCueLevel,
    [Self::Off, Self::Standard, Self::Detailed],
    ["off", "standard", "detailed"]
);

/// 无障碍配置。整份结构只含标量，`Copy` 即可，休眠态下不产生任何堆分配。
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessibilitySettings {
    /// `Auto`（精准检测到读屏时自动启用）/ `ScreenReaderOnly` / `SelfVoicing` / `Off`
    #[serde(deserialize_with = "lenient")]
    pub mode: AccessibilityMode,
    /// `VoiceThenTranslation` / `AllPreferPrimary` / `UnvoicedOnly`
    #[serde(deserialize_with = "lenient")]
    pub speech_policy: SpeechPolicy,
    /// `Off` / `Standard` / `Detailed`
    #[serde(deserialize_with = "lenient")]
    pub visual_cues: VisualCueLevel,
    pub speak_speaker: bool,
    pub speak_secondary_language: bool,
    pub tts_rate: f32,
    pub tts_volume: f32,
    pub earcons: bool,
    /// 首次自动激活指引是否已经播报过。落盘后跨进程只播一次；
    /// 面板「恢复无障碍默认设置」会把它一并归零，等于允许重新播报一次。
    #[serde(default)]
    pub hint_spoken: bool,
}

impl Default for AccessibilitySettings {
    fn default() -> Self {
        Self {
            mode: AccessibilityMode::Auto,
            speech_policy: SpeechPolicy::VoiceThenTranslation,
            visual_cues: VisualCueLevel::Standard,
            speak_speaker: true,
            speak_secondary_language: false,
            tts_rate: 1.1,
            tts_volume: 0.9,
            earcons: true,
            hint_spoken: false,
        }
    }
}

impl AccessibilitySettings {
    pub const RATE_MIN: f32 = 0.6;
    pub const RATE_MAX: f32 = 2.0;
    pub const VOLUME_MIN: f32 = 0.;
    pub const VOLUME_MAX: f32 = 1.;

    pub fn normalize(&mut self) {
        self.tts_rate = finite_clamp(self.tts_rate, Self::RATE_MIN, Self::RATE_MAX, 1.1);
        self.tts_volume = finite_clamp(self.tts_volume, Self::VOLUME_MIN, Self::VOLUME_MAX, 0.9);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub text_speed: f32,
    pub instant_text: bool,
    pub text_mode: TextMode,
    /// Original presets: 140/600 ms, 70/300 ms, 0/100 ms.
    pub auto_speed: usize,
    /// Original scene/window animation timing: normal, half, disabled.
    pub transition_speed: usize,
    pub no_transition_animation: bool,
    pub no_window_animation: bool,
    pub window_opacity: f32,
    pub show_date: bool,
    pub clean_reading: bool,
    /// 掌机双屏：副屏接管阅读（对白、选项、工具栏）时，上屏只留演出。
    /// 副屏没挂上、或这里关掉，上屏照旧画完整的对白框——单屏机永远走这条。
    pub subscreen_reader: bool,
    /// 副屏纸面的取色方式，见 [`SubscreenTheme`]。
    pub subscreen_theme: SubscreenTheme,
    pub skip_unread: bool,
    pub mark_choices: bool,
    pub hide_spoilers: bool,
    pub wheel_advance: bool,
    pub bindings: crate::bindings::Bindings,
    pub gamepad: clannad_remake::gamepad::Config,
    pub click_skip_transitions: bool,
    pub reduce_cpu: bool,
    pub hd_art: bool,
    // The inactive work's art choices travel with the shared settings.
    pub(crate) other_hd_art: bool,
    pub(crate) other_original_art: bool,
    pub original_art: bool,
    pub fullscreen: bool,
    pub window_size: usize,
    pub audio: AudioSettings,
    // On disk audio always holds CLANNAD's cast. While After is open
    // the other cast is parked here so the shared sliders can stay live.
    pub(crate) other_cast: ([bool; 20], [f32; 20]),
    /// Per-work art/cast preferences for additional expansions (e.g. Hikari).
    pub(crate) work_prefs: BTreeMap<String, WorkPreferences>,
    /// Unified online update route preference (Auto / P2P / GH-Proxy / GitHub Direct).
    pub update_route: clannad_update::download::RoutePolicy,
    /// 无障碍配置。旧版 settings.json 没有这个键，按默认值补齐；
    /// 整块写坏（类型不对、结构未知）也只回落默认，绝不把整份设置判为损坏。
    #[serde(default, deserialize_with = "lenient")]
    pub accessibility: AccessibilitySettings,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            text_speed: 27.,
            instant_text: false,
            text_mode: TextMode::Chinese,
            auto_speed: 1,
            transition_speed: 0,
            no_transition_animation: false,
            no_window_animation: false,
            window_opacity: 0.86,
            show_date: true,
            clean_reading: false,
            subscreen_reader: true,
            subscreen_theme: SubscreenTheme::Auto,
            skip_unread: false,
            mark_choices: true,
            hide_spoilers: true,
            wheel_advance: true,
            bindings: Default::default(),
            gamepad: Default::default(),
            click_skip_transitions: false,
            reduce_cpu: false,
            hd_art: true,
            other_hd_art: true,
            other_original_art: false,
            original_art: false,
            fullscreen: false,
            window_size: 1,
            audio: AudioSettings::default(),
            other_cast: ([true; 20], [1.; 20]),
            work_prefs: BTreeMap::new(),
            update_route: clannad_update::download::RoutePolicy::Auto,
            accessibility: AccessibilitySettings::default(),
        }
    }
}
pub const WINDOW_SIZES: [(u32, u32); 4] = [(960, 540), (1280, 720), (1600, 900), (1920, 1080)];

impl Settings {
    pub fn normalize(&mut self) {
        self.text_speed = finite_clamp(self.text_speed, 10., 120., 27.);
        self.window_opacity = finite_clamp(self.window_opacity, 0., 1., 0.86);
        self.auto_speed = self.auto_speed.min(2);
        self.transition_speed = self.transition_speed.min(2);
        // Old preset 2 disabled both kinds of animation. Preserve that result
        // while migrating to independently editable scene/window switches.
        if self.transition_speed == 2 {
            self.transition_speed = 0;
            self.no_transition_animation = true;
            self.no_window_animation = true;
        }
        self.window_size = self.window_size.min(WINDOW_SIZES.len() - 1);
        self.audio.normalize();
        self.bindings.normalize();
        self.gamepad.normalize();
        self.accessibility.normalize();
    }
    pub fn auto_wait_ms(&self, characters: usize) -> u64 {
        let (per_char, minimum) = [(140, 600), (70, 300), (0, 100)][self.auto_speed.min(2)];
        (characters as u64).saturating_mul(per_char).max(minimum)
    }
    pub fn swap_work(&mut self) {
        std::mem::swap(&mut self.hd_art, &mut self.other_hd_art);
        std::mem::swap(&mut self.original_art, &mut self.other_original_art);
        std::mem::swap(&mut self.audio.character_enabled, &mut self.other_cast.0);
        std::mem::swap(&mut self.audio.character_volumes, &mut self.other_cast.1);
    }

    pub fn load(path: &Path) -> Result<Self> {
        let mut settings: Self = read_json(path)?.unwrap_or_default();
        if clannad_remake::content::active().is_some() {
            settings.swap_work();
        }
        settings.normalize();
        Ok(settings)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        if clannad_remake::content::active().is_some() {
            let mut saved = self.clone();
            saved.swap_work();
            return write_json(path, &saved);
        }
        write_json(path, self)
    }
}

pub fn finite_clamp(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .context("设置文件损坏"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("无法读取设置"),
    }
}
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::create_dir_all(path.parent().context("设置路径无效")?)?;
    let temporary = path.with_extension("tmp");
    let mut file = fs::File::create(&temporary).context("无法创建设置文件")?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path).context("无法保存设置")
}

/// Separate from saves so loading/rolling back a game cannot erase the read log.
#[derive(Default, Serialize, Deserialize)]
pub struct ReadProgress {
    #[serde(default)]
    pub nodes: BTreeSet<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spoiler_protection_defaults_on_and_respects_explicit_opt_out() {
        assert!(Settings::default().hide_spoilers);
        assert!(serde_json::from_str::<Settings>("{}").unwrap().hide_spoilers);
        let saved: Settings = serde_json::from_str(r#"{"hide_spoilers":false}"#).unwrap();
        assert!(!saved.hide_spoilers);
    }

    #[test]
    fn legacy_instant_animation_preset_migrates_without_changing_appearance() {
        let mut settings: Settings = serde_json::from_str(r#"{"transition_speed":2}"#).unwrap();
        settings.normalize();
        assert_eq!(settings.transition_speed, 0);
        assert!(settings.no_transition_animation && settings.no_window_animation);
        settings.no_window_animation = false;
        settings.normalize();
        assert!(!settings.no_window_animation);
        assert!(settings.no_transition_animation);
    }

    #[test]
    fn automatic_presets_use_the_original_maximum_wait_rule() {
        let mut settings = Settings::default();
        assert_eq!(settings.auto_wait_ms(1), 300);
        assert_eq!(settings.auto_wait_ms(20), 1400);
        settings.auto_speed = 0;
        assert_eq!(settings.auto_wait_ms(20), 2800);
        settings.auto_speed = 2;
        assert_eq!(settings.auto_wait_ms(20), 100);
    }
    #[test]
    fn settings_normalize_and_round_trip_without_affecting_fonts_or_progress() {
        let path = std::env::temp_dir().join(format!(
            "clannad-settings-{}/settings.json",
            std::process::id()
        ));
        let mut settings = Settings::default();
        settings.text_speed = 900.;
        settings.window_opacity = -1.;
        settings.auto_speed = 99;
        settings.normalize();
        assert_eq!(settings.text_speed, 120.);
        assert_eq!(settings.window_opacity, 0.);
        assert_eq!(settings.auto_speed, 2);
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn accessibility_defaults_match_the_documented_contract() {
        let accessibility = AccessibilitySettings::default();
        assert_eq!(accessibility.mode, AccessibilityMode::Auto);
        assert_eq!(
            accessibility.speech_policy,
            SpeechPolicy::VoiceThenTranslation
        );
        assert_eq!(accessibility.visual_cues, VisualCueLevel::Standard);
        assert!(accessibility.speak_speaker);
        assert!(!accessibility.speak_secondary_language);
        assert_eq!(accessibility.tts_rate, 1.1);
        assert_eq!(accessibility.tts_volume, 0.9);
        assert!(accessibility.earcons);
        assert!(!accessibility.hint_spoken, "首次指引默认尚未播报");
        assert_eq!(Settings::default().accessibility, accessibility);
    }

    #[test]
    fn an_old_settings_file_without_accessibility_loads_with_the_defaults() {
        let legacy = r#"{"text_speed":30.0,"auto_speed":2,"hide_spoilers":false}"#;
        let settings: Settings = serde_json::from_str(legacy).unwrap();
        assert_eq!(settings.accessibility, AccessibilitySettings::default());
        assert_eq!(settings.text_speed, 30.);
        assert_eq!(settings.auto_speed, 2);
        assert!(!settings.hide_spoilers);
        // 空对象同样成立。
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap().accessibility,
            AccessibilitySettings::default()
        );
    }

    #[test]
    fn accessibility_survives_a_save_and_load_round_trip() {
        let path = std::env::temp_dir().join(format!(
            "clannad-a11y-settings-{}/settings.json",
            std::process::id()
        ));
        let mut settings = Settings::default();
        settings.accessibility.mode = AccessibilityMode::SelfVoicing;
        settings.accessibility.speech_policy = SpeechPolicy::UnvoicedOnly;
        settings.accessibility.visual_cues = VisualCueLevel::Detailed;
        settings.accessibility.speak_speaker = false;
        settings.accessibility.speak_secondary_language = true;
        settings.accessibility.tts_rate = 1.7;
        settings.accessibility.tts_volume = 0.4;
        settings.accessibility.earcons = false;
        settings.accessibility.hint_spoken = true;
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn unknown_or_invalid_accessibility_values_never_reject_the_whole_file() {
        // 未来版本才认识的取值、类型不对的取值都回落到默认，绝不把整份设置判为损坏。
        let forward = r#"{"accessibility":{"mode":"haptic_only","speech_policy":"voice_then_translation","visual_cues":7,"tts_rate":9.0,"tts_volume":-1.0}}"#;
        let mut settings: Settings = serde_json::from_str(forward).unwrap();
        settings.normalize();
        assert_eq!(settings.accessibility.mode, AccessibilityMode::Auto);
        assert_eq!(
            settings.accessibility.speech_policy,
            SpeechPolicy::VoiceThenTranslation
        );
        assert_eq!(settings.accessibility.visual_cues, VisualCueLevel::Standard);
        assert_eq!(settings.accessibility.tts_rate, AccessibilitySettings::RATE_MAX);
        assert_eq!(settings.accessibility.tts_volume, AccessibilitySettings::VOLUME_MIN);
        // 非数值同样回落，不会让读取失败。
        let broken = r#"{"accessibility":{"mode":null,"speech_policy":[],"visual_cues":{},"tts_rate":"fast"}}"#;
        let mut settings: Settings = serde_json::from_str(broken).unwrap();
        settings.normalize();
        assert_eq!(settings.accessibility, AccessibilitySettings::default());
    }

    #[test]
    fn accessibility_keys_match_the_serialized_form_and_cycle_at_both_ends() {
        assert_eq!(
            serde_json::to_string(&AccessibilityMode::ScreenReaderOnly).unwrap(),
            "\"screen_reader_only\""
        );
        assert_eq!(AccessibilityMode::ScreenReaderOnly.key(), "screen_reader_only");
        assert_eq!(SpeechPolicy::VoiceThenTranslation.key(), "voice_then_translation");
        assert_eq!(VisualCueLevel::Detailed.key(), "detailed");
        assert_eq!(AccessibilityMode::Auto.next(), AccessibilityMode::ScreenReaderOnly);
        assert_eq!(AccessibilityMode::Auto.previous(), AccessibilityMode::Off);
        assert_eq!(AccessibilityMode::Off.next(), AccessibilityMode::Auto);
        assert_eq!(VisualCueLevel::Off.next(), VisualCueLevel::Standard);
        assert_eq!(VisualCueLevel::Detailed.next(), VisualCueLevel::Off);
        assert_eq!(SpeechPolicy::UnvoicedOnly.next(), SpeechPolicy::VoiceThenTranslation);
    }
}
