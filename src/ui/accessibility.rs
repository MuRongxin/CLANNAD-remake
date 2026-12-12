//! Semantic counterpart of the last presented frame. Only the game thread owns
//! actions. The platform receives immutable nodes and sends back opaque IDs.
use super::{Action, Frame, Rect, Signal, Ui, View};
use accesskit::{
    Action as Request, ActionRequest, Live, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate,
};
use std::{collections::HashMap, time::Instant};

const ROOT: NodeId = NodeId(0);
const CANVAS: Rect = [0., 0., 1280., 720.];

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Game(View, Option<(Instant, usize, bool)>, bool),
    #[cfg(windows)]
    Setup,
}

impl Screen {
    fn current(ui: &Ui) -> Self {
        Self::Game(
            ui.view,
            (ui.view == View::Play).then(|| (ui.line_started, ui.director.cursor(), ui.hidden)),
            ui.panel.reset.is_some(),
        )
    }
}

#[derive(Clone, Debug)]
enum Target {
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
        node.set_bounds(self.bounds(rect));
        if live {
            node.set_live(Live::Polite);
        }
        self.items.push(Item {
            key: key.into(),
            node,
            target: None,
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
            self.targets.first().and_then(|(id, target)| {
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
        }
        self.publish(Screen::Setup, page)
    }

    #[cfg(windows)]
    pub(crate) fn setup_request(
        &mut self,
        setup: &mut super::audio_setup::State,
        request: ActionRequest,
    ) -> bool {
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
        for text in &frame.text {
            match text.id.as_str() {
                "import.intro" | "import.review" | "chapter" | "confirm_detail" => {
                    page.status(&text.id, &text.value, text.rect, false)
                }
                "import.feedback" | "panel_heading" | "reset_heading" => {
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
        if ui.view != View::LegacyImport
            && let Some((message, _)) = &ui.toast
        {
            page.status("toast", message, [240., 30., 800., 50.], true);
        }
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
            Request::Click => {
                self.explicit_focus = false;
                let target = target.clone();
                self.targets.clear();
                Some(target)
            }
            _ => None,
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn key(&mut self, ui: &mut Ui, key: &winit::keyboard::Key) -> Option<Signal> {
        use winit::keyboard::{Key, NamedKey};
        if self.screen != Some(Screen::current(ui)) || self.targets.is_empty() {
            return None;
        }
        let current = self
            .targets
            .iter()
            .position(|(id, _)| Some(*id) == self.focus);
        match key {
            Key::Named(NamedKey::Tab)
                if matches!(
                    ui.view,
                    View::Title
                        | View::Play
                        | View::Extras
                        | View::LegacyImport
                        | View::Save
                        | View::Load
                ) =>
            {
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
        match self.request(Screen::current(ui), request) {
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
            [0., 0., 1280., 452.],
            Target::Game(Action::Advance),
            false,
            None,
        );
        if !visible {
            self.control(
                "游戏菜单".into(),
                [1090., 630., 180., 80.],
                Target::Game(Action::Open(View::Pause)),
                false,
                None,
            );
        }
    }

    fn button(&mut self, ui: &Ui, frame: &Frame, index: usize, action: &Action, rect: Rect) {
        use super::legacy_import::Control;
        use Action::*;
        let mut focused = match ui.view {
            View::Pause => ui.menu.selection == index,
            View::Extras => ui.extras.focus == Some(index),
            _ => ui.panel.focus == Some(rect),
        };
        let mut checked = None;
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
            ArchivePage(page) => format!("第 {} 页", page + 1),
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
            HistoryVoice(_) => "重听这句语音".into(),
            _ => text_inside(frame, rect),
        };
        self.control(name, rect, Target::Game(target), focused, checked);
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
        ui.perform(Action::ToggleDialogue);
        render(&mut tree, &mut ui);
        assert!(!tree.previous.contains_key(&line));
        id(&tree, "显示对话框");
        let _ = std::fs::remove_dir_all(path);
    }
}
