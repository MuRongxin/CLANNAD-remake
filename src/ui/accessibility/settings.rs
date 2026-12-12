use super::{Action, Frame, Page, Rect, Target, Ui, text_inside};
use crate::{
    audio::{PreviewMix, VOICE_CHARACTERS},
    fonts::FontTarget,
    ui::{
        bindings::BindingAction,
        settings::{SETTINGS_TABS, SettingChange},
        settings_input::{ResetScope, SliderTarget},
    },
};

fn tab(id: usize) -> &'static str {
    SETTINGS_TABS
        .iter()
        .find(|(i, _)| *i == id)
        .map_or("设置", |(_, name)| name)
}

fn language(target: FontTarget) -> &'static str {
    match target {
        FontTarget::Game => "中文",
        FontTarget::Japanese => "日文",
        FontTarget::Ui => "界面",
    }
}

fn character(i: usize) -> &'static str {
    VOICE_CHARACTERS[i].name
}

pub(super) fn slider_name(target: SliderTarget) -> String {
    use SliderTarget::*;
    match target {
        FontSize(lang) => format!("{}字号", language(lang)),
        FontColor(lang, kind, component) => format!(
            "{}{}，{}通道",
            language(lang),
            kind.label(),
            ["红", "绿", "蓝"][component]
        ),
        TextSpeed => "文字显示速度，每秒字数".into(),
        Opacity => "对话框不透明度".into(),
        Audio(bus) => bus.label().into(),
        Duck => "配音时背景音乐音量".into(),
        Character(i) => format!("{}语音音量", character(i)),
    }
}

fn step(target: SliderTarget, delta: f32) -> String {
    let verb = if delta > 0. { "提高" } else { "降低" };
    format!("{verb}{}", slider_name(target))
}

fn setting(
    ui: &Ui,
    change: &SettingChange,
    checked: &mut Option<bool>,
    selected: &mut Option<bool>,
) -> String {
    use SettingChange::*;
    let s = &ui.settings;
    let (name, value) = match *change {
        InstantText => ("立即显示整句", s.instant_text),
        ShowDate => ("显示日期", s.show_date),
        SkipUnread => ("允许快进未读文字", s.skip_unread),
        WheelAdvance => ("滚轮推进剧情", s.wheel_advance),
        ClickSkipTransitions => ("点击跳过转场", s.click_skip_transitions),
        NoWindowAnimation => ("关闭窗口动画", s.no_window_animation),
        ReduceCpu => ("降低处理器占用", s.reduce_cpu),
        #[cfg(target_os = "android")]
        ImportHdArt => return "导入高清资源包".into(),
        HdArt => ("高清画面", s.hd_art),
        BgmDucking => ("角色说话时降低背景音乐音量", s.audio.bgm_ducking),
        MuteUnfocused => ("后台静音", s.audio.mute_unfocused),
        ContinueVoice => ("推进剧情后继续播放语音", s.audio.continue_voice),
        AudioEnabled(bus) => (bus.label(), s.audio.enabled[bus.index()]),
        CharacterEnabled(i) => (character(i), s.audio.character_enabled[i]),
        OriginalArt(original) => {
            *selected = Some(s.original_art == original);
            return if original {
                "原版画面"
            } else {
                "重绘画面"
            }
            .into();
        }
        Fullscreen(full) => {
            *selected = Some(s.fullscreen == full);
            return if full { "全屏" } else { "窗口" }.into();
        }
        TransitionSpeed(i) => {
            *selected = Some(if s.no_transition_animation {
                i == 2
            } else {
                s.transition_speed == i
            });
            return format!("转场速度，{}", ["正常", "加快", "无动画"][i]);
        }
        AutoSpeed(i) => {
            *selected = Some(s.auto_speed == i);
            return format!("自动阅读等待，{}", ["较长", "较短", "不等待"][i]);
        }
        FontSize(t, delta) => return step(SliderTarget::FontSize(t), delta),
        FontColor(t, kind, c, delta) => return step(SliderTarget::FontColor(t, kind, c), delta),
        TextSpeed(delta) => return step(SliderTarget::TextSpeed, delta),
        WindowOpacity(delta) => return step(SliderTarget::Opacity, delta),
        AudioVolume(bus, delta) => return step(SliderTarget::Audio(bus), delta),
        DuckVolume(delta) => return step(SliderTarget::Duck, delta),
        CharacterVolume(i, delta) => return step(SliderTarget::Character(i), delta),
    };
    *checked = Some(value);
    name.into()
}

pub(super) fn describe(
    ui: &Ui,
    action: &Action,
    frame: &Frame,
    rect: Rect,
    checked: &mut Option<bool>,
    selected: &mut Option<bool>,
) -> String {
    use Action::*;
    let fonts = &ui.font_preferences;
    match action {
        SettingsTab(id) => {
            *selected = Some(ui.settings_tab == *id);
            tab(*id).into()
        }
        Setting(change) => setting(ui, change, checked, selected),
        SelectVoice(i) => {
            *selected = Some(ui.settings_design.character == *i);
            format!(
                "{}，语音{}",
                character(*i),
                if ui.settings.audio.character_enabled[*i] {
                    "开启"
                } else {
                    "关闭"
                }
            )
        }
        ScrollVoice(delta) => if *delta > 0. {
            "下一组角色"
        } else {
            "上一组角色"
        }
        .into(),
        VoicePreview(i) => format!("试听{}语音", character(*i)),
        SettingsShortcut(i) => {
            *selected = Some(ui.settings_design.shortcut == *i);
            let shortcuts = crate::bindings::Shortcut::ALL;
            if let Some(shortcut) = shortcuts.get(*i) {
                let keys = ui
                    .settings
                    .bindings
                    .get(*shortcut)
                    .iter()
                    .map(|k| crate::bindings::label(k))
                    .collect::<Vec<_>>()
                    .join("，");
                format!(
                    "{}，{}",
                    shortcut.title(),
                    if keys.is_empty() { "未绑定" } else { &keys }
                )
            } else {
                let (keys, name, detail) =
                    crate::ui::settings_design::FIXED_GUIDE[*i - shortcuts.len()];
                format!("{name}，{keys}，{detail}")
            }
        }
        Binding(binding) => match binding {
            BindingAction::Edit(group, i) => {
                let key = ui
                    .settings
                    .bindings
                    .get(*group)
                    .get(*i)
                    .map_or("添加快捷键", |k| crate::bindings::label(k));
                format!("{}，{key}", group.title())
            }
            BindingAction::Input(key) => format!("指定按键，{}", crate::bindings::label(key)),
            BindingAction::Cancel => "取消修改快捷键".into(),
            BindingAction::Remove => "解除绑定".into(),
            BindingAction::Confirm => text_inside(frame, rect),
        },
        RequestReset(scope) => match scope {
            ResetScope::All => "重置全部设置".into(),
            ResetScope::Page(id) => format!("重置{}", tab(*id)),
            ResetScope::Character(i) => format!("重置{}的语音设置", character(*i)),
            ResetScope::Bindings => "重置快捷键".into(),
        },
        ResetSettings | ConfirmReset => "确认重置".into(),
        CancelReset => "取消重置".into(),
        AudioPreview(mode) => match mode {
            PreviewMix::Music => "试听音乐",
            PreviewMix::Voice => "试听配音",
            PreviewMix::Both => "同时试听音乐与配音",
        }
        .into(),
        ReplayPreview => "重新预览文字效果".into(),
        TextMode(mode) => {
            *selected = Some(*mode == ui.settings.text_mode);
            format!("文本语言，{}", mode.label())
        }
        FontEditTarget(t) => {
            *selected = Some(ui.font_edit_target == *t);
            format!("编辑{}字体", language(*t))
        }
        SelectFont(t, name) => {
            *selected = Some(fonts.family(*t) == name);
            name.clone()
        }
        FontDropdown(t) => format!("{}字体，{}", language(*t), fonts.family(*t)),
        FontDropdownScroll(delta) => if *delta < 0 {
            "上一组字体"
        } else {
            "下一组字体"
        }
        .into(),
        FontScope(all) => {
            *selected = Some(*all == ui.font_browser.all);
            if *all {
                "全部字体"
            } else {
                "仅显示支持当前语言的字体"
            }
            .into()
        }
        FontSearch => "搜索字体".into(),
        FontSizeInput => format!("输入字号，当前 {}", fonts.size(ui.font_edit_target)),
        FontSizeReset(t) => format!("重置{}字号", language(*t)),
        FontStyle(t, outline) => {
            *checked = Some(if *outline {
                fonts.outline(*t)
            } else {
                fonts.bold(*t)
            });
            if *outline { "描边" } else { "粗体" }.into()
        }
        FontShadow(t) => {
            *checked = Some(fonts.shadow(*t));
            "阴影".into()
        }
        OpenFontColor(kind) => format!("选择{}", kind.label()),
        CloseFontColor => "关闭颜色选择".into(),
        FontColorPreset([r, g, b]) => format!("预设颜色，红 {r}，绿 {g}，蓝 {b}"),
        ResetFonts => "重置字体".into(),
        _ => text_inside(frame, rect),
    }
}

pub(super) fn supplemental(page: &mut Page, ui: &Ui) {
    if ui.panel.reset.is_some() || ui.font_color_picker.is_some() {
        return;
    }
    if let Some(t) = ui.font_dropdown {
        let offset = ui.font_dropdown_offset;
        let count = ui.font_browser.matches.len();
        let visible = crate::ui::fonts::VISIBLE_FONTS;
        if !ui
            .buttons
            .iter()
            .any(|b| matches!(b.action, Action::FontSearch))
        {
            return;
        }
        for (enabled, delta, label, y) in [
            (offset > 0, -1, "上一组字体", 310.),
            (offset + visible < count, 1, "下一组字体", 490.),
        ] {
            if enabled {
                page.control(
                    label.into(),
                    [1100., y, 54., 48.],
                    Target::Game(Action::FontDropdownScroll(delta * visible as i32)),
                    false,
                    None,
                );
            }
        }
        page.control(
            "关闭字体列表".into(),
            [1030., 240., 112., 45.],
            Target::Game(Action::FontDropdown(t)),
            false,
            None,
        );
    } else if ui.settings_tab == 3
        && ui
            .buttons
            .iter()
            .any(|b| matches!(b.action, Action::SelectVoice(_)))
    {
        let offset = ui.settings_design.voice_scroll_target;
        for (enabled, delta, name, y) in [
            (offset > 0., -38., "上一组角色", 255.),
            (offset < 38., 38., "下一组角色", 545.),
        ] {
            if enabled {
                page.control(
                    name.into(),
                    [663., y, 40., 39.],
                    Target::Game(Action::ScrollVoice(delta)),
                    false,
                    None,
                );
            }
        }
    }
}
