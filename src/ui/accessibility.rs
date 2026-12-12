//! Semantic counterpart of the last presented frame. Only the game thread owns
//! actions. The platform receives immutable nodes and sends back opaque IDs.
mod editor;
mod navigation;
mod range;
mod settings;
use super::{Action, Frame, Rect, Signal, Ui, View};
use accesskit::{
    Action as Request, ActionRequest, Live, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate,
};
use navigation::Navigation;
use range::Range;
use std::{collections::HashMap, time::Instant};

const ROOT: NodeId = NodeId(0);
const CANVAS: Rect = [0., 0., 1280., 720.];

#[derive(Clone, Copy, PartialEq)]
enum Layer {
    Main,
    Settings(
        usize,
        Option<crate::fonts::FontTarget>,
        Option<crate::fonts::FontColor>,
        bool,
        bool,
    ),
    Import(u8),
    History(bool, bool),
    Gallery(usize, bool, bool),
    Memory,
}

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Game(View, Option<(Instant, usize, bool)>, Layer),
    #[cfg(windows)]
    Setup,
}

impl Screen {
    fn current(ui: &Ui) -> Self {
        Self::Game(
            ui.view,
            (ui.view == View::Play).then(|| (ui.line_started, ui.director.cursor(), ui.hidden)),
            match ui.view {
                View::Settings | View::Fonts => Layer::Settings(
                    ui.settings_tab,
                    ui.font_dropdown,
                    ui.font_color_picker,
                    ui.panel.reset.is_some(),
                    ui.inputs.edit.is_some(),
                ),
                View::LegacyImport => Layer::Import(ui.legacy_import.reader_stage()),
                View::History => Layer::History(ui.history.languages_open, ui.history.rewinding()),
                View::CgGallery => {
                    let (group, full, clean) = ui.cg_gallery.reader_mode();
                    Layer::Gallery(group, full, clean)
                }
                View::Achievements if ui.achievements.reader_memory() => Layer::Memory,
                _ => Layer::Main,
            },
        )
    }
}

#[derive(Clone, Debug)]
enum Target {
    Read,
    Range(Range),
    Navigate(Navigation),
    Game(Action),
    ScrollImport(isize),
    #[cfg(windows)]
    Setup(super::audio_setup::Control),
}

struct Item {
    key: String,
    node: Node,
    target: Option<Target>,
    focused: bool,
}

struct Page {
    name: &'static str,
    geometry: (f32, f32, f32),
    items: Vec<Item>,
}

impl Page {
    fn new(name: &'static str, geometry: (f32, f32, f32)) -> Self {
        Self {
            name,
            geometry,
            items: Vec::new(),
        }
    }

    fn bounds(&self, [x, y, w, h]: Rect) -> accesskit::Rect {
        let (s, ox, oy) = self.geometry;
        accesskit::Rect::new(
            (x * s + ox).into(),
            (y * s + oy).into(),
            ((x + w) * s + ox).into(),
            ((y + h) * s + oy).into(),
        )
    }

    fn status(&mut self, key: &str, text: &str, rect: Rect, live: bool) {
        if text.trim().is_empty() {
            return;
        }
        let mut node = Node::new(Role::Label);
        node.set_value(text);
        node.add_action(Request::Focus);
        node.set_bounds(self.bounds(rect));
        if live {
            node.set_live(Live::Polite);
        }
        self.items.push(Item {
            key: key.into(),
            node,
            target: Some(Target::Read),
            focused: false,
        });
    }

    fn control(
        &mut self,
        label: String,
        rect: Rect,
        target: Target,
        focused: bool,
        checked: Option<bool>,
    ) {
        if label.trim().is_empty() {
            return;
        }
        let mut node = Node::new(if checked.is_some() {
            Role::CheckBox
        } else {
            Role::Button
        });
        node.set_label(label);
        node.set_bounds(self.bounds(rect));
        node.add_action(Request::Focus);
        node.add_action(Request::Click);
        if let Some(checked) = checked {
            node.set_toggled(checked.into());
        }
        self.items.push(Item {
            key: format!("{target:?}"),
            node,
            target: Some(target),
            focused,
        });
    }
}

#[derive(Default)]
pub(crate) struct Tree {
    screen: Option<Screen>,
    next_id: u64,
    ids: HashMap<String, NodeId>,
    previous: HashMap<NodeId, Node>,
    targets: Vec<(NodeId, Target)>,
    focus: Option<NodeId>,
    ui_focus: Option<NodeId>,
    explicit_focus: bool,
}

impl Tree {
    // Never recycle a removed ID. A queued click from a previous dialogue or
    // modal must not activate a new control that happens to occupy its place.
    fn publish(&mut self, screen: Screen, page: Page) -> TreeUpdate {
        let initial = self.previous.is_empty();
        if self.screen != Some(screen) {
            self.ids.clear();
            self.focus = None;
            self.ui_focus = None;
            self.explicit_focus = false;
        }
        self.screen = Some(screen);
        self.targets.clear();
        let mut previous_ids = std::mem::take(&mut self.ids);
        let mut nodes = HashMap::new();
        let mut order = Vec::new();
        let mut focused = None;
        let bounds = page.bounds(CANVAS);
        for item in page.items {
            if self.ids.contains_key(&item.key) {
                continue;
            }
            let id = previous_ids.remove(&item.key).unwrap_or_else(|| {
                self.next_id += 1;
                NodeId(self.next_id)
            });
            self.ids.insert(item.key, id);
            if let Some(target) = item.target {
                self.targets.push((id, target));
                if item.focused {
                    focused = Some(id);
                }
            }
            nodes.insert(id, item.node);
            order.push(id);
        }
        if self.ui_focus != focused {
            self.ui_focus = focused;
            self.explicit_focus = false;
            if focused.is_some() {
                self.focus = focused;
            }
        }
        if self.focus.is_some_and(|id| !nodes.contains_key(&id)) {
            self.explicit_focus = false;
        }
        // Repeated keyboard focus events on "continue" would interrupt
        // live dialogue. Leave focus at the window until navigation starts.
        self.focus = self.focus.filter(|id| nodes.contains_key(id)).or_else(|| {
            self.targets
                .iter()
                .find(|(_, t)| !matches!(t, Target::Read))
                .and_then(|(id, target)| {
                    (!matches!(target, Target::Game(Action::Advance | Action::Choice(_))))
                        .then_some(*id)
                })
        });
        let mut root = Node::new(Role::Window);
        root.set_label(page.name);
        root.set_bounds(bounds);
        root.set_children(order);
        nodes.insert(ROOT, root);
        let changes = nodes
            .iter()
            .filter(|(id, node)| self.previous.get(id) != Some(node))
            .map(|(&id, node)| (id, node.clone()))
            .collect();
        self.previous = nodes;
        TreeUpdate {
            nodes: changes,
            tree: initial.then(|| TreeInfo::new(ROOT)),
            tree_id: TreeId::ROOT,
            focus: self.focus.unwrap_or(ROOT),
        }
    }

    #[cfg(windows)]
    pub(crate) fn setup(
        &mut self,
        setup: &super::audio_setup::State,
        frame: &Frame,
        geometry: (f32, f32, f32),
    ) -> TreeUpdate {
        let mut page = Page::new("导入原版游戏资源", geometry);
        for text in &frame.text {
            if matches!(
                text.id.as_str(),
                "audio-setup-heading" | "audio-setup-import-description" | "audio-setup-status"
            ) || text.id.starts_with("audio-setup-help-")
            {
                page.status(
                    &text.id,
                    &text.value,
                    text.rect,
                    text.id == "audio-setup-status",
                );
            }
        }
        for (control, rect, name, focused, checked) in setup.accessible_controls() {
            page.control(name, rect, Target::Setup(control), focused, checked);
            if control == super::audio_setup::Control::Input
                && let Some(item) = page.items.last_mut()
            {
                editor::configure(&mut item.node, "原版游戏位置", setup.accessible_path());
            }
        }
        self.publish(Screen::Setup, page)
    }

    #[cfg(windows)]
    pub(crate) fn setup_request(
        &mut self,
        setup: &mut super::audio_setup::State,
        request: ActionRequest,
    ) -> bool {
        if self.screen == Some(Screen::Setup)
            && request.target_tree == TreeId::ROOT
            && self.targets.iter().any(|(id, t)| {
                *id == request.target_node
                    && matches!(t, Target::Setup(super::audio_setup::Control::Input))
            })
        {
            if request.action == Request::Focus {
                setup.activate(super::audio_setup::Control::Input);
            } else if request.action == Request::SetValue
                && let Some(accesskit::ActionData::Value(ref text)) = request.data
            {
                setup.set_input(text.chars().filter(|c| !c.is_control()).collect());
                return false;
            }
        }
        if let Some(Target::Setup(control)) = self.request(Screen::Setup, request) {
            return setup.activate(control);
        }
        false
    }

    pub(crate) fn update(
        &mut self,
        ui: &Ui,
        frame: &Frame,
        geometry: (f32, f32, f32),
    ) -> TreeUpdate {
        let mut page = Page::new(view_name(ui.view), geometry);
        if ui.view == View::Title
            && !ui.title.ready()
            && ui.title.pending.is_none()
            && ui.buttons.is_empty()
        {
            page.control(
                "跳过开场动画".into(),
                CANVAS,
                Target::Game(Action::SkipTitle),
                false,
                None,
            );
        }
        if ui.view == View::Play && !ui.menu.closing() {
            page.story(ui, frame);
        }
        let start = frame.menu_underlay_end.map_or(0, |(_, n)| n);
        for text in &frame.text[start..] {
            if text.color[3] == 0 {
                continue;
            }
            match text.id.as_str() {
                "import.intro" | "import.review" | "chapter" | "confirm_detail" => {
                    page.status(&text.id, &text.value, text.rect, false)
                }
                "panel_heading"
                    if ui.panel.reset.is_none()
                        && ui.font_color_picker.is_none()
                        && ui.font_dropdown.is_none()
                        && !ui.history.languages_open =>
                {
                    page.status(&text.id, &text.value, text.rect, true)
                }
                "import.feedback" | "reset_heading" => {
                    page.status(&text.id, &text.value, text.rect, true)
                }
                _ => {}
            }
        }
        // A choice is a decision point. Put it ahead of the reading toolbar
        // in traversal order, but never select an answer on entry.
        for (index, button) in ui.buttons.iter().enumerate() {
            if matches!(button.action, Action::Choice(_)) {
                page.button(ui, frame, index, &button.action, button.rect);
            }
        }
        for (index, button) in ui.buttons.iter().enumerate() {
            if !matches!(button.action, Action::Choice(_)) {
                page.button(ui, frame, index, &button.action, button.rect);
            }
        }
        if ui.view == View::LegacyImport {
            let (up, down) = ui.legacy_import.scroll_available();
            for (available, delta, name, y) in
                [(up, -1, "向上滚动", 294.), (down, 1, "向下滚动", 415.)]
            {
                if available {
                    page.control(
                        name.into(),
                        [1000., y, 20., 75.],
                        Target::ScrollImport(delta),
                        false,
                        None,
                    );
                }
            }
        }
        if !ui.history.languages_open
            && ui.panel.reset.is_none()
            && ui.view != View::LegacyImport
            && let Some((message, _)) = &ui.toast
        {
            page.status("toast", message, [240., 30., 800., 50.], true);
        }
        if ui.view == View::Play && !ui.menu.closing() && !ui.hidden && !ui.is_fast_forwarding() {
            page.story_shortcuts(ui, frame);
        }
        page.navigation(ui, frame);
        self.publish(Screen::current(ui), page)
    }

    fn request(&mut self, screen: Screen, request: ActionRequest) -> Option<Target> {
        if self.screen != Some(screen) || request.target_tree != TreeId::ROOT {
            return None;
        }
        let (id, target) = self
            .targets
            .iter()
            .find(|(id, _)| *id == request.target_node)?;
        match request.action {
            Request::Focus => {
                self.focus = Some(*id);
                self.explicit_focus = true;
                None
            }
            Request::Click if !matches!(target, Target::Read | Target::Range(_)) => {
                // A focused control can be used again after the next frame
                // (for example, the same next-page button in a long list).
                self.explicit_focus &= self.focus == Some(*id);
                let target = target.clone();
                self.targets.clear();
                Some(target)
            }
            _ => None,
        }
    }

    pub(crate) fn key(&mut self, ui: &mut Ui, key: &winit::keyboard::Key) -> Option<Signal> {
        use winit::keyboard::{Key, NamedKey};
        if self.screen != Some(Screen::current(ui)) || self.targets.is_empty() {
            // Never let a second activation fall through to the game's
            // default Enter binding while the new frame is pending.
            return (self.explicit_focus && matches!(key, Key::Named(NamedKey::Enter)))
                .then_some(Signal::None);
        }
        let current = self
            .targets
            .iter()
            .position(|(id, _)| Some(*id) == self.focus);
        match key {
            Key::Named(NamedKey::Tab) if ui.inputs.edit.is_none() => {
                let count = self.targets.len();
                let next = if ui.panel.shift {
                    (current.unwrap_or(0) + count - 1) % count
                } else {
                    current.map_or(0, |i| (i + 1) % count)
                };
                self.focus = Some(self.targets[next].0);
                self.explicit_focus = true;
                Some(Signal::None)
            }
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
                if self.explicit_focus && matches!(self.targets[current?].1, Target::Range(_)) =>
            {
                let target_node = self.targets[current?].0;
                let action = if matches!(key, Key::Named(NamedKey::ArrowLeft)) {
                    Request::Decrement
                } else {
                    Request::Increment
                };
                Some(self.perform(
                    ui,
                    ActionRequest {
                        action,
                        target_node,
                        target_tree: TreeId::ROOT,
                        data: None,
                    },
                ))
            }
            Key::Named(NamedKey::Enter) if self.explicit_focus => {
                let target_node = self.targets[current?].0;
                Some(self.perform(
                    ui,
                    ActionRequest {
                        action: Request::Click,
                        target_tree: TreeId::ROOT,
                        target_node,
                        data: None,
                    },
                ))
            }
            Key::Named(NamedKey::Shift) => None,
            _ => {
                self.explicit_focus = false;
                None
            }
        }
    }

    pub(crate) fn perform(&mut self, ui: &mut Ui, request: ActionRequest) -> Signal {
        let screen = Screen::current(ui);
        if self.screen != Some(screen) || request.target_tree != TreeId::ROOT {
            return Signal::None;
        }
        if matches!(
            request.action,
            Request::Increment | Request::Decrement | Request::SetValue
        ) && let Some((_, Target::Range(range))) = self
            .targets
            .iter()
            .find(|(id, _)| *id == request.target_node)
        {
            return range.adjust(ui, &request);
        }
        if let Some((_, Target::Game(action))) = self
            .targets
            .iter()
            .find(|(id, _)| *id == request.target_node)
        {
            if request.action == Request::SetValue
                && let Some(accesskit::ActionData::Value(ref text)) = request.data
            {
                editor::replace(ui, action, text);
                return Signal::None;
            }
            #[cfg(target_os = "android")]
            if request.action == Request::Click
                && let Some((title, value)) = editor::field(ui, action)
            {
                crate::android_accessibility::edit(
                    request.target_node,
                    title,
                    &value,
                    matches!(action, Action::FontSizeInput),
                );
                return Signal::None;
            }
        }
        match self.request(screen, request) {
            Some(Target::Navigate(command)) => {
                command.run(ui);
                Signal::None
            }
            Some(Target::Game(action)) => {
                if matches!(action, Action::Advance) && ui.director.is_message() && !ui.hidden {
                    ui.reveal_all = true;
                }
                ui.perform(action)
            }
            Some(Target::ScrollImport(delta)) => {
                ui.legacy_import.scroll_accessible(delta);
                Signal::None
            }
            _ => Signal::None,
        }
    }
}

fn view_name(view: View) -> &'static str {
    match view {
        View::Title => "主菜单",
        View::Play => "剧情",
        View::Pause => "游戏菜单",
        View::TitleConfirm => "返回标题画面",
        View::Save => "存档",
        View::Load => "读取存档",
        View::History => "历史记录",
        View::Settings => "设置",
        View::Fonts => "字体",
        View::Scenes => "场景",
        View::End => "结束",
        View::Credits => "制作人员",
        View::Extras => "附加内容",
        View::MusicRoom => "音乐鉴赏",
        View::CgGallery => "CG 鉴赏",
        View::Achievements => "本地成就",
        View::Timeline => "时间线",
        View::QuitConfirm => "退出游戏",
        View::Continue => "继续游戏",
        View::LegacyImport => "游戏存档导入",
    }
}

impl Page {
    fn story(&mut self, ui: &Ui, frame: &Frame) {
        let choices = ui.director.choice_options();
        if !choices.is_empty() {
            self.status(
                "choices",
                &format!("请选择，共 {} 项", choices.len()),
                [80., 40., 480., 44.],
                true,
            );
            return;
        }
        if ui.hidden {
            self.control(
                "显示对话框".into(),
                CANVAS,
                Target::Game(Action::ToggleDialogue),
                false,
                None,
            );
            return;
        }
        if ui.is_fast_forwarding() {
            self.control(
                "停止快进".into(),
                [0., 0., 1280., 450.],
                Target::Game(Action::Skip),
                false,
                None,
            );
            return;
        }
        let visible = frame.text.iter().any(|t| t.id == "continue_marker");
        if visible && ui.director.is_message() && !ui.director.state.effects.message_clear {
            // Resolve names and language from this message only. The animated
            // glyph count must never cause partial or repeated announcements.
            let node = ui.engine.node();
            let lang = ui.settings.text_mode.primary();
            let ja = lang == crate::fonts::FontTarget::Japanese;
            let speaker = ui.resolve_node_names(
                node,
                if ja {
                    node.speaker_japanese()
                } else {
                    &node.speaker
                },
                ja,
            );
            let body = ui.resolve_node_names(node, super::text::source_text(node, lang), ja);
            let line = if speaker.is_empty() {
                body
            } else {
                format!("{speaker}，{body}")
            };
            self.status(
                "dialogue",
                &line,
                [80., 464., 1120., 220.],
                !ui.audio.speaking(),
            );
        }
        self.control(
            "继续剧情".into(),
            if visible {
                [0., 64., 1280., 388.]
            } else {
                [0., 0., 1280., 452.]
            },
            Target::Game(Action::Advance),
            false,
            None,
        );
    }

    fn story_shortcuts(&mut self, ui: &Ui, frame: &Frame) {
        // TalkBack owns multi-finger gestures. Provide the same actions
        // through the normal game dispatcher, without requiring a keyboard.
        if !ui
            .buttons
            .iter()
            .any(|b| matches!(b.action, Action::Open(View::Pause)))
        {
            self.control(
                "游戏菜单".into(),
                [1090., 630., 180., 80.],
                Target::Game(Action::Open(View::Pause)),
                false,
                None,
            );
        }
        if !ui.director.choice_options().is_empty()
            || !frame.text.iter().any(|t| t.id == "continue_marker")
        {
            return;
        }
        for (x, name, action) in [
            (0., "隐藏对话框", Action::ToggleDialogue),
            (320., "回看上一句", Action::Rollback),
            (640., "快速存档，覆盖原快速存档", Action::Save(0)),
            (960., "读取快速存档", Action::Load(0)),
        ] {
            if matches!(action, Action::Rollback) && ui.engine.history_nodes().next_back().is_none()
            {
                continue;
            }
            self.control(
                name.into(),
                [x, 0., 320., 64.],
                Target::Game(action),
                false,
                None,
            );
        }
    }

    fn button(&mut self, ui: &Ui, frame: &Frame, index: usize, action: &Action, rect: Rect) {
        use super::legacy_import::Control;
        use Action::*;
        // Modal hit blockers cover the canvas but are not interactive content.
        if ui.view == View::Settings
            && ui.inputs.edit.is_some()
            && ui.panel.reset.is_none()
            && !matches!(action, Binding(_))
        {
            return;
        }
        if ui.history.languages_open
            && ui.view == View::History
            && (!matches!(action, HistoryLanguage(_) | HistoryLanguages) || rect[2] > 1200.)
        {
            return;
        }
        if matches!(ui.view, View::Settings | View::Fonts)
            && ui.font_dropdown.is_some()
            && !matches!(
                action,
                FontSearch
                    | FontScope(_)
                    | SelectFont(..)
                    | FontDropdownScroll(_)
                    | FontDropdown(_)
            )
        {
            return;
        }
        if matches!(action, CloseFontColor) && rect[2] > 1200. {
            return;
        }
        let mut focused = match ui.view {
            View::Pause => ui.menu.selection == index,
            View::Extras => ui.extras.focus == Some(index),
            View::Settings | View::Fonts | View::QuitConfirm | View::TitleConfirm => {
                let local = ui.menu.local_rect(false, rect);
                ui.panel
                    .focus
                    .is_some_and(|r| r.iter().zip(local).all(|(a, b)| (*a - b).abs() < 0.05))
            }
            _ => false,
        };
        let mut checked = None;
        let mut selected = None;
        let mut target = action.clone();
        let name = match action {
            Ignore => return,
            TitleSelect(i) => {
                focused = ui.title.focused() == Some(*i);
                [
                    "开始游戏",
                    "读取存档",
                    "时间线",
                    "设置",
                    "附加内容",
                    "退出游戏",
                ][*i]
                    .into()
            }
            Choice(i) => {
                let Some(option) = ui.director.choice_options().get(*i) else {
                    return;
                };
                focused = ui.choices.focused(ui.cursor) == Some(*i);
                let text = if ui.settings.text_mode.primary() == crate::fonts::FontTarget::Japanese
                {
                    ui.engine
                        .japanese_choice(option.text_id)
                        .unwrap_or(&option.text)
                } else {
                    &option.text
                };
                format!(
                    "第 {} 项，{}{}",
                    i + 1,
                    text,
                    option.level_suffix(&ui.director.state.flags)
                )
            }
            Open(View::Title) => "返回标题".into(),
            Open(View::LegacyImport) => "导入原版存档".into(),
            Open(view) => view_name(*view).into(),
            Back if ui.view == View::Pause => "继续游戏".into(),
            Back if ui.view == View::LegacyImport => text_inside(frame, rect),
            Back | CancelReset
                if matches!(ui.view, View::TitleConfirm | View::QuitConfirm)
                    || ui.panel.reset.is_some() =>
            {
                "取消".into()
            }
            Back | ReturnFromSettings | CloseHistory => "返回".into(),
            Start(_) => "开始游戏".into(),
            StartAfterStory => "后日谈".into(),
            Quit => "退出游戏".into(),
            Continue => "继续游戏".into(),
            Replay => "重听语音".into(),
            Skip => if ui.is_fast_forwarding() {
                "停止快进"
            } else {
                "快进"
            }
            .into(),
            Auto => if ui.automatic {
                "停止自动播放"
            } else {
                "自动播放"
            }
            .into(),
            ArchivePage(page) => {
                selected = Some(ui.archive.page == *page);
                format!("第 {} 页", page + 1)
            }
            PickArchive(slot) | Save(slot) => {
                // A reader activation is already an intentional invocation.
                // Don't require two consecutive TalkBack double-taps.
                if matches!(action, PickArchive(_)) {
                    target = Load(*slot);
                }
                focused = ui.archive.selection == Some(*slot);
                ui.archive.accessible_slot(*slot)
            }
            LegacyImport(Control::Toggle(i)) => {
                focused = ui.legacy_import.row_focused(*i);
                checked = ui.legacy_import.selected(*i);
                text_inside(frame, rect)
            }
            LegacyImport(Control::Focus) => format!("原存档位置，{}", text_inside(frame, rect)),
            LegacyImport(Control::Browse) => "选择原存档目录".into(),
            Scroll(delta) => if *delta < 0 {
                "向上滚动"
            } else {
                "向下滚动"
            }
            .into(),
            Binding(
                crate::ui::bindings::BindingAction::Cancel
                | crate::ui::bindings::BindingAction::Confirm
                | crate::ui::bindings::BindingAction::Remove,
            ) => {
                let index = usize::from(!matches!(
                    action,
                    Binding(crate::ui::bindings::BindingAction::Cancel)
                ));
                focused = ui
                    .inputs
                    .edit
                    .as_ref()
                    .is_some_and(|edit| edit.focused_tool == Some(index));
                settings::describe(ui, action, frame, rect, &mut checked, &mut selected)
            }
            HistoryJump(i) => {
                focused = ui.history.focus == Some(*i);
                format!("{}，回到这句", ui.history.reader_line(*i))
            }
            HistoryVoice(id) => {
                let verb = if ui.audio.previewing_clip(id) {
                    "停止重听"
                } else {
                    "重听"
                };
                format!("{verb}，{}", ui.history.reader_voice(id))
            }
            HistoryLanguages => {
                if ui.history.languages_open {
                    "关闭语言列表".into()
                } else {
                    format!("历史记录语言，{}", ui.history.mode.label())
                }
            }
            HistoryLanguage(mode) => {
                selected = Some(ui.history.mode == *mode);
                mode.label().into()
            }
            FinishHistoryJump => "完成回溯".into(),
            Slider(t) => return Range::Setting(*t).show(self, ui, rect, focused),
            Music(c) => {
                let (label, active) = ui.music_room.reader_track(c);
                selected = active;
                label
            }
            Gallery(c) => {
                let (label, active) = ui.cg_gallery.reader_picture(c);
                selected = active;
                label
            }
            Achievement(c) => {
                let (label, active) = ui.achievements.reader_achievement(*c);
                selected = active;
                label
            }
            Timeline(c) => {
                use crate::ui::timeline::Control as Map;
                match c {
                    Map::Blank => return,
                    // The pointer's double-click handler also starts playback.
                    // Reader activation always opens details first.
                    Map::Pick(i) => target = Timeline(Map::Target(*i)),
                    _ => {}
                }
                let (label, active) = ui.timeline.reader_control(c);
                selected = active;
                label
            }
            ReviewPage(d) => if *d < 0 {
                "上一页剧情"
            } else {
                "下一页剧情"
            }
            .into(),
            ReviewChapterPage(d) => if *d < 0 {
                "上一组章节"
            } else {
                "下一组章节"
            }
            .into(),
            ReviewSearch => "搜索章节".into(),
            ReviewClearSearch => "清空章节搜索".into(),
            ReviewGroup(_) | ReviewChapter(_) | Jump(_) | Calendar(_) => {
                selected = match action {
                    ReviewGroup(i) => Some(ui.review_group == *i),
                    ReviewChapter(i) => Some(ui.review_browser.chapter == *i),
                    _ => None,
                };
                ui.reader_review(action)
                    .unwrap_or_else(|| text_inside(frame, rect))
            }
            LegacyImport(Control::Detect) => "自动查找原存档".into(),
            LegacyImport(Control::Analyse) => "预览导入".into(),
            LegacyImport(Control::Retry) => "重试失败项".into(),
            LegacyImport(Control::Edit) => "返回修改".into(),
            LegacyImport(Control::Apply) => "确认导入".into(),
            Advance => "继续剧情".into(),
            Rollback => "回看上一句".into(),
            ToggleDialogue => if ui.hidden {
                "显示对话框"
            } else {
                "隐藏对话框"
            }
            .into(),
            Fullscreen => "切换全屏".into(),
            Load(slot) => format!("读取存档位 {slot:02}"),
            SkipTitle => "跳过开场动画".into(),
            _ => settings::describe(ui, action, frame, rect, &mut checked, &mut selected),
        };
        if name.trim().is_empty() {
            return;
        }
        self.control(name, rect, Target::Game(target), focused, checked);
        if let Some(item) = self.items.last_mut() {
            if let Some(value) = selected {
                if matches!(action, SettingsTab(_)) {
                    item.node.set_role(Role::Tab);
                }
                item.node.set_selected(value);
            }
            if let Some((name, value)) = editor::field(ui, action) {
                editor::configure(&mut item.node, name, &value);
            }
            if matches!(action, Timeline(_) | HistoryVoice(_)) {
                // A detail link and a graph node can point to the same target.
                item.key = format!("control:{action:?}");
            }
        }
    }
}

// Some menus draw a composite label with several text runs per hit region.
// Only include visible text from the active surface, never the outgoing menu.
fn text_inside(frame: &Frame, rect: Rect) -> String {
    let start = frame.menu_underlay_end.map_or(0, |(_, text)| text);
    frame.text[start..]
        .iter()
        .filter(|text| {
            let [x, y, w, h] = text.rect;
            let point = (x + w * 0.5, y + h * 0.5);
            text.color[3] != 0
                && super::contains(rect, point)
                && text.clip.is_none_or(|clip| super::contains(clip, point))
                && text.value.chars().any(char::is_alphanumeric)
        })
        .map(|text| text.value.trim())
        .collect::<Vec<_>>()
        .join("，")
}

#[cfg(test)]
mod tests {
    use super::super::tests::temporary_ui;
    use super::*;

    fn render(tree: &mut Tree, ui: &mut Ui) -> TreeUpdate {
        let frame = ui.frame();
        tree.update(ui, &frame, (1., 0., 0.))
    }

    fn request(id: NodeId, action: Request) -> ActionRequest {
        ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: id,
            data: None,
        }
    }

    fn id(tree: &Tree, name: &str) -> NodeId {
        *tree
            .previous
            .iter()
            .find(|(_, node)| node.label() == Some(name))
            .unwrap()
            .0
    }

    #[test]
    fn title_is_stable_and_first_run_dialog_rejects_old_actions() {
        let (mut ui, path) = temporary_ui("accessibility-modal");
        ui.perform(Action::SkipTitle);
        let mut tree = Tree::default();
        let update = render(&mut tree, &mut ui);
        assert!(update.tree.is_some());
        let start = id(&tree, "开始游戏");
        assert_eq!(tree.targets.len(), 6);
        assert!(render(&mut tree, &mut ui).nodes.is_empty());
        ui.offer_legacy_import();
        tree.perform(&mut ui, request(start, Request::Click));
        assert_eq!(ui.view, View::LegacyImport);
        let update = render(&mut tree, &mut ui);
        assert!(!tree.previous.contains_key(&start));
        assert!(update.tree.is_none());
        let skip = id(&tree, "暂时跳过");
        let tab = winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab);
        let before = tree.focus;
        assert!(tree.key(&mut ui, &tab).is_some());
        assert_ne!(tree.focus, before);
        assert_eq!(ui.view, View::LegacyImport);
        tree.perform(&mut ui, request(skip, Request::Focus));
        assert_eq!(ui.view, View::LegacyImport);
        tree.perform(&mut ui, request(skip, Request::Click));
        assert_ne!(ui.view, View::LegacyImport);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn focus_never_selects_a_choice_and_stale_click_cannot_advance() {
        let (mut ui, path) = temporary_ui("accessibility-choice");
        ui.perform(Action::Jump("chapter1.02520".into()));
        ui.perform(Action::Advance);
        let mut tree = Tree::default();
        render(&mut tree, &mut ui);
        let choices: Vec<_> = tree
            .targets
            .iter()
            .filter_map(|(id, target)| {
                matches!(target, Target::Game(Action::Choice(_))).then_some(*id)
            })
            .collect();
        assert_eq!(choices.len(), 2);
        assert!(
            !tree
                .targets
                .iter()
                .any(|(_, t)| matches!(t, Target::Game(Action::Advance)))
        );
        let before = ui.director.snapshot();
        tree.perform(&mut ui, request(choices[0], Request::Focus));
        assert_eq!(render(&mut tree, &mut ui).focus, choices[0]);
        assert_eq!(before, ui.director.snapshot());
        tree.perform(&mut ui, request(choices[0], Request::Click));
        assert_eq!(ui.engine.node().id, "chapter1.02900");
        let after = ui.director.snapshot();
        render(&mut tree, &mut ui);
        tree.perform(&mut ui, request(choices[1], Request::Click));
        assert_eq!(after, ui.director.snapshot());
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn dialogue_does_not_repeat_during_reveal_or_leak_when_hidden() {
        let (mut ui, path) = temporary_ui("accessibility-line");
        ui.perform(Action::Jump("hill.question".into()));
        ui.reveal_all = false;
        let mut tree = Tree::default();
        render(&mut tree, &mut ui);
        let line = tree.ids["dialogue"];
        assert!(!tree.previous[&line].value().unwrap().is_empty());
        ui.reveal_all = true;
        let update = render(&mut tree, &mut ui);
        assert!(update.nodes.iter().all(|(id, _)| *id != line));
        let hide = id(&tree, "隐藏对话框");
        let save = id(&tree, "快速存档，覆盖原快速存档");
        tree.perform(&mut ui, request(save, Request::Focus));
        assert!(!ui.slot(0).exists());
        tree.perform(&mut ui, request(hide, Request::Focus));
        let enter = winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter);
        assert!(tree.key(&mut ui, &enter).is_some());
        assert!(tree.key(&mut ui, &enter).is_some());
        render(&mut tree, &mut ui);
        assert!(!tree.previous.contains_key(&line));
        assert!(!tree.previous.contains_key(&save));
        let show = id(&tree, "显示对话框");
        tree.perform(&mut ui, request(show, Request::Click));
        render(&mut tree, &mut ui);
        assert!(tree.ids.contains_key("dialogue"));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn sliders_support_reader_adjustment_without_touch_or_invalid_values() {
        use crate::ui::settings_input::SliderTarget;
        let (mut ui, path) = temporary_ui("reader-slider");
        ui.perform(Action::Open(View::Settings));
        let mut tree = Tree::default();
        let mut page = Page::new("设置", (1.5, 32., 24.));
        let target = Range::Setting(SliderTarget::Opacity);
        target.show(&mut page, &ui, [100., 50., 160., 28.], true);
        let id = tree.publish(Screen::current(&ui), page).focus;
        let node = &tree.previous[&id];
        assert_eq!(node.role(), Role::Slider);
        assert_eq!(
            node.bounds(),
            Some(accesskit::Rect::new(182., 99., 422., 141.))
        );
        assert_eq!(node.max_numeric_value(), Some(100.));
        let original = ui.settings.window_opacity;
        tree.perform(&mut ui, request(id, Request::Focus));
        assert_eq!(ui.settings.window_opacity, original);
        let mut set = request(id, Request::SetValue);
        set.data = Some(accesskit::ActionData::NumericValue(72.));
        tree.perform(&mut ui, set.clone());
        assert!((ui.settings.window_opacity - 0.72).abs() < 0.001);
        tree.perform(&mut ui, request(id, Request::Increment));
        assert!((ui.settings.window_opacity - 0.73).abs() < 0.001);
        set.data = Some(accesskit::ActionData::NumericValue(f64::NAN));
        tree.perform(&mut ui, set);
        assert!((ui.settings.window_opacity - 0.73).abs() < 0.001);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn history_language_picker_is_modal_and_restores_content() {
        let (mut ui, path) = temporary_ui("reader-history");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::History));
        let mut tree = Tree::default();
        render(&mut tree, &mut ui);
        let before = tree
            .targets
            .iter()
            .find(|(_, t)| matches!(t, Target::Game(Action::CloseHistory)))
            .unwrap()
            .0;
        ui.perform(Action::HistoryLanguages);
        render(&mut tree, &mut ui);
        assert!(tree.targets.iter().all(|(_, t)| matches!(
            t,
            Target::Game(Action::HistoryLanguages | Action::HistoryLanguage(_)) | Target::Read
        )));
        tree.perform(&mut ui, request(before, Request::Click));
        assert!(ui.history.languages_open);
        let choice = tree
            .targets
            .iter()
            .find(|(_, t)| matches!(t, Target::Game(Action::HistoryLanguage(_))))
            .unwrap()
            .0;
        tree.perform(&mut ui, request(choice, Request::Click));
        assert!(!ui.history.languages_open);
        render(&mut tree, &mut ui);
        assert!(!tree.previous.contains_key(&choice));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn inspecting_a_timeline_node_twice_never_starts_a_story() {
        use crate::ui::timeline::Control;
        let (mut ui, path) = temporary_ui("reader-timeline");
        ui.perform(Action::Open(View::Timeline));
        ui.perform(Action::Timeline(Control::Locate));
        let mut tree = Tree::default();
        let before = ui.director.snapshot();
        for _ in 0..2 {
            let mut page = Page::new("时间线", (1., 0., 0.));
            page.button(
                &ui,
                &Frame::default(),
                0,
                &Action::Timeline(Control::Pick(0)),
                [8., 65., 290., 100.],
            );
            let id = tree.publish(Screen::current(&ui), page).focus;
            tree.perform(&mut ui, request(id, Request::Click));
            assert_eq!(ui.view, View::Timeline);
            assert_eq!(before, ui.director.snapshot());
        }
        assert_eq!(ui.timeline.reader_detail().unwrap().0, 0);
        render(&mut tree, &mut ui);
        assert!(
            tree.targets
                .iter()
                .any(|(_, t)| matches!(t, Target::Navigate(Navigation::PlayFrom(0))))
        );
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn text_edit_replaces_query_and_rejects_old_input_after_closing() {
        let (mut ui, path) = temporary_ui("reader-edit");
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::FontDropdown(crate::fonts::FontTarget::Game));
        let mut tree = Tree::default();
        let mut page = Page::new("字体", (1., 0., 0.));
        page.button(
            &ui,
            &Frame::default(),
            0,
            &Action::FontSearch,
            [0., 0., 150., 30.],
        );
        let id = tree.publish(Screen::current(&ui), page).focus;
        assert_eq!(tree.previous[&id].role(), Role::TextInput);
        let mut edit = request(id, Request::SetValue);
        for value in ["旧值", "宋体"] {
            edit.data = Some(accesskit::ActionData::Value(value.into()));
            tree.perform(&mut ui, edit.clone());
            assert_eq!(ui.font_browser.query, value);
        }
        ui.perform(Action::FontDropdown(crate::fonts::FontTarget::Game));
        edit.data = Some(accesskit::ActionData::Value("过期".into()));
        tree.perform(&mut ui, edit);
        assert_ne!(ui.font_browser.query, "过期");
        let _ = std::fs::remove_dir_all(path);
    }
}
