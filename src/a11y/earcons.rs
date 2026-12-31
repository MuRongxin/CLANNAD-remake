//! 6 枚极短自制耳标音：焦点、边界、分支、弹窗、确认、失败。
//!
//! 全部由代码合成（正弦 + 包络），**不新增任何音频文件**：因此
//! `packaging/audio-policy.json` 的 `self_authored_audio` 清单与
//! `tools/verify_audio_policy.py` 的媒体白名单都不需要改动，也不会碰到原版音频。
//! 只在无障碍激活且玩家开启耳标音时才会合成并播放。

/// 合成采样率。
pub const SAMPLE_RATE: u32 = 48_000;
/// 耳标音时长上限：必须短到不打断朗读。
pub const MAX_DURATION_MS: u64 = 160;
/// 同一枚耳标音的最小间隔，防止快速移动焦点时叠成一片。
pub const MIN_INTERVAL_MS: u64 = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Earcon {
    /// 焦点移动。
    Focus,
    /// 首尾边界顿音。
    Boundary,
    /// 分支选项出现。
    Choice,
    /// 模态弹窗打开或关闭。
    Modal,
    /// 确认取值。
    Confirm,
    /// 失败或不可用。
    Alert,
}

impl Earcon {
    pub const ALL: [Self; 6] = [
        Self::Focus,
        Self::Boundary,
        Self::Choice,
        Self::Modal,
        Self::Confirm,
        Self::Alert,
    ];

    /// 稳定标识。**不是文件路径**：耳标音没有文件。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Focus => "focus",
            Self::Boundary => "boundary",
            Self::Choice => "choice",
            Self::Modal => "modal",
            Self::Confirm => "confirm",
            Self::Alert => "alert",
        }
    }

    /// 高优先级：边界、弹窗与失败必须立刻出声，不能被一次焦点移动的 40 ms 限流吞掉。
    pub const fn is_urgent(self) -> bool {
        matches!(self, Self::Boundary | Self::Modal | Self::Alert)
    }

    pub const fn duration_ms(self) -> u64 {
        match self {
            Self::Focus => 45,
            Self::Boundary => 90,
            Self::Choice => 70,
            Self::Modal => 110,
            Self::Confirm => 60,
            Self::Alert => 120,
        }
    }

    const fn frequency(self) -> f64 {
        match self {
            Self::Focus => 880.,
            Self::Boundary => 220.,
            Self::Choice => 660.,
            Self::Modal => 330.,
            Self::Confirm => 990.,
            Self::Alert => 440.,
        }
    }

    const fn gain(self) -> f64 {
        match self {
            Self::Focus => 0.25,
            Self::Boundary => 0.30,
            Self::Choice => 0.26,
            Self::Modal => 0.30,
            Self::Confirm => 0.28,
            Self::Alert => 0.32,
        }
    }
}

/// 合成一枚耳标音：单声道 48 kHz，峰值不超过 1.0，尾巴收到 0 避免咔哒声。
pub fn synthesize(kind: Earcon) -> Vec<f32> {
    let samples = (u64::from(SAMPLE_RATE) * kind.duration_ms() / 1000) as usize;
    let attack = (u64::from(SAMPLE_RATE) * 4 / 1000) as usize;
    let frequency = kind.frequency();
    let gain = kind.gain();
    let tail = samples.saturating_sub(attack).max(1);
    let mut out = Vec::with_capacity(samples);
    for index in 0..samples {
        let time = index as f64 / f64::from(SAMPLE_RATE);
        let envelope = if index < attack {
            index as f64 / attack as f64
        } else {
            let decay = (index - attack) as f64 / tail as f64;
            (1. - decay) * (1. - decay)
        };
        let wave = (2. * std::f64::consts::PI * frequency * time).sin();
        out.push((wave * envelope * gain) as f32);
    }
    out
}

/// 耳标音调度。休眠态下既不合成也不分配。
#[derive(Default)]
pub struct Earcons {
    active: bool,
    enabled: bool,
    last_request_ms: Option<u64>,
}

impl Earcons {
    pub fn new() -> Self {
        Self::default()
    }

    /// 同步激活状态与玩家开关。
    pub fn configure(&mut self, active: bool, enabled: bool) {
        self.active = active;
        self.enabled = enabled;
    }

    pub fn is_armed(&self) -> bool {
        self.active && self.enabled
    }

    /// 只有激活且开启时才返回可播放的 PCM；其余情况不分配、不合成。
    pub fn request(&mut self, kind: Earcon, now_ms: u64) -> Option<Vec<f32>> {
        if !self.is_armed() {
            return None;
        }
        // 40 ms 限流只防「快速移动焦点叠成一片」；边界、弹窗与失败这类高优先级
        // 耳标绝不能被一次焦点移动吞掉，否则玩家会漏掉关键提示。
        if !kind.is_urgent()
            && self
                .last_request_ms
                .is_some_and(|last| now_ms.saturating_sub(last) < MIN_INTERVAL_MS)
        {
            return None;
        }
        self.last_request_ms = Some(now_ms);
        Some(synthesize(kind))
    }

    pub fn reset(&mut self) {
        self.last_request_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_six_short_self_authored_earcons() {
        assert_eq!(Earcon::ALL.len(), 6);
        // 焦点、边界、分支、弹窗、确认、失败一个都不能少。
        let ids: Vec<&str> = Earcon::ALL.iter().map(|kind| kind.id()).collect();
        assert_eq!(
            ids,
            ["focus", "boundary", "choice", "modal", "confirm", "alert"]
        );
        for kind in Earcon::ALL {
            assert!(kind.duration_ms() <= MAX_DURATION_MS);
            // 标识是纯名字，不是文件路径：耳标音不落盘、不进发行包。
            assert!(!kind.id().contains('/') && !kind.id().contains('.'));
            let pcm = synthesize(kind);
            let expected = (u64::from(SAMPLE_RATE) * kind.duration_ms() / 1000) as usize;
            assert_eq!(pcm.len(), expected);
            assert!(pcm.iter().any(|sample| sample.abs() > 0.05), "{kind:?} 必须是听得见的");
            assert!(
                pcm.iter().all(|sample| sample.abs() <= 1.),
                "{kind:?} 峰值不得超过 1.0"
            );
            assert!(
                pcm.last().is_some_and(|sample| sample.abs() < 0.01),
                "{kind:?} 尾巴必须收到 0，避免咔哒声"
            );
            // 合成是确定性的：同一枚耳标音两次结果一致。
            assert_eq!(pcm, synthesize(kind));
        }
    }

    #[test]
    fn a_dormant_or_disabled_scheduler_never_synthesizes() {
        let mut earcons = Earcons::new();
        assert!(!earcons.is_armed());
        assert_eq!(earcons.request(Earcon::Focus, 0), None);
        // 只开开关、不激活：一般玩家的耳标音开关不会凭空出声。
        earcons.configure(false, true);
        assert_eq!(earcons.request(Earcon::Focus, 0), None);
        earcons.configure(true, false);
        assert_eq!(earcons.request(Earcon::Focus, 0), None);
        earcons.configure(true, true);
        assert!(earcons.request(Earcon::Focus, 0).is_some());
        earcons.configure(false, true);
        assert_eq!(earcons.request(Earcon::Confirm, 1_000), None);
    }

    #[test]
    fn rapid_requests_are_rate_limited() {
        let mut earcons = Earcons::new();
        earcons.configure(true, true);
        assert!(earcons.request(Earcon::Focus, 100).is_some());
        assert_eq!(earcons.request(Earcon::Focus, 100 + MIN_INTERVAL_MS - 1), None);
        assert!(earcons.request(Earcon::Focus, 100 + MIN_INTERVAL_MS).is_some());
        earcons.reset();
        assert!(earcons.request(Earcon::Focus, 101).is_some());
    }

    #[test]
    fn an_urgent_earcon_is_never_swallowed_by_the_focus_throttle() {
        let mut earcons = Earcons::new();
        earcons.configure(true, true);
        assert!(earcons.request(Earcon::Focus, 100).is_some());
        // 焦点刚响过：普通耳标被限流，高优先级耳标照常出声。
        assert_eq!(earcons.request(Earcon::Confirm, 110), None);
        assert_eq!(earcons.request(Earcon::Choice, 110), None);
        for urgent in [Earcon::Boundary, Earcon::Modal, Earcon::Alert] {
            assert!(
                earcons.request(urgent, 110).is_some(),
                "{urgent:?} 不能被 40 ms 限流吞掉"
            );
        }
        assert!(Earcon::Boundary.is_urgent());
        assert!(Earcon::Modal.is_urgent());
        assert!(Earcon::Alert.is_urgent());
        assert!(!Earcon::Focus.is_urgent());
        assert!(!Earcon::Choice.is_urgent());
        assert!(!Earcon::Confirm.is_urgent());
    }
}
