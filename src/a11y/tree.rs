//! 页面语义投影器（平台无关，Android 与 Windows 双端 100% 同构）。
//!
//! 输入是平台无关的 [`PageInput`]（由 `src/ui/a11y.rs` 在无障碍激活时从 `Ui`
//! 现状翻译而来），输出是 [`Projection`]：窗口根 + 当前视图层 + 全部语义节点。
//!
//! 这里落实四条硬规则：
//!
//! * **模态陷阱**：根节点永远只挂接当前这一层；模态弹窗（`Pause` / `Confirm` /
//!   `TitleConfirm` / `QuitConfirm` / `View::Accessibility`）开启时底层节点被整体摘除，
//!   关闭后由调用方恢复原焦点。
//! * **静态正文与门控播报分离**：`DIALOGUE_STATIC` 不带 LiveRegion，新节点进入瞬间
//!   就是完整正文；实时播报只走 `LIVE_ANNOUNCER`（`Live::Polite`），由朗读协调器
//!   在准确时刻写入。
//! * **装饰元素不进树**：投影器只接受控件、正文与列表条目，背景、立绘、粒子、
//!   毛玻璃与拖拽区一律没有入口。
//! * **交互节点不许匿名**：纯图标按钮必须带非空中文名称，由
//!   [`invariant_violations`] 与单测拦截。

use super::diff::{anonymous_interactive_nodes, SemanticNode};
use super::ids::{key_from_str, kind, layer, NodeId, Work};
use super::timeline_list::{project_list, project_window, ListInput, WindowInput, MAX_WINDOW_ITEMS};
use super::A11yAction;
use accesskit::{Action, CustomAction, Live, Role};
use std::collections::HashSet;

/// TalkBack / UIA 自定义动作的稳定 id。**数值只增不改**：
/// 平台层按 id 回传动作，重新编号会让旧版客户端认错动作。
pub mod custom_action {
    pub const REPLAY_VOICE: i32 = 1;
    pub const SPEAK_TRANSLATION: i32 = 2;
    pub const SPEAK_SECONDARY: i32 = 3;
    pub const STATUS_REPORT: i32 = 4;
    pub const OPEN_HISTORY: i32 = 5;
    pub const QUICK_SAVE: i32 = 6;
    pub const TOGGLE_AUTO: i32 = 7;
    pub const OPEN_PANEL: i32 = 8;
    pub const OPEN_PAUSE_MENU: i32 = 9;
    /// 历史条目级动作：条目上直接挂，作用于读屏当前聚焦的那一条。
    pub const HISTORY_REPLAY_VOICE: i32 = 10;
    pub const HISTORY_CONTINUE: i32 = 11;
    pub const HISTORY_FAVORITE: i32 = 12;
}

/// 页面挂哪些自定义动作。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CustomActionMount {
    /// 「无障碍快捷设置」：标题页、阅读区、暂停页都要挂。
    pub open_panel: bool,
    /// 阅读页才挂其余动作。
    pub reading: bool,
    /// 当前台词有配音：动态挂载「重听原版配音」。
    pub has_voice: bool,
    /// 双语模式：额外挂载「朗读日文原文」。
    pub bilingual: bool,
    /// 阅读页挂「暂停菜单」。
    pub pause_menu: bool,
}

/// 按挂载规则生成自定义动作清单（顺序稳定，名称即读屏播报文本）。
pub fn custom_actions(mount: CustomActionMount) -> Vec<CustomAction> {
    let mut out = Vec::new();
    let mut push = |id: i32, description: &str| {
        out.push(CustomAction {
            id,
            description: description.to_owned(),
        });
    };
    if mount.reading {
        if mount.has_voice {
            push(custom_action::REPLAY_VOICE, "重听原版配音");
        }
        push(custom_action::SPEAK_TRANSLATION, "重读中文台词");
        if mount.bilingual {
            push(custom_action::SPEAK_SECONDARY, "朗读日文原文");
        }
        push(custom_action::STATUS_REPORT, "播报当前状态（日期/场景/人物）");
        push(custom_action::OPEN_HISTORY, "打开历史记录");
        push(custom_action::QUICK_SAVE, "快速存档");
        push(custom_action::TOGGLE_AUTO, "切换自动播放");
        if mount.pause_menu {
            push(custom_action::OPEN_PAUSE_MENU, "暂停菜单");
        }
    }
    if mount.open_panel {
        push(custom_action::OPEN_PANEL, "无障碍快捷设置");
    }
    out
}

/// 平台层回传的自定义动作 id → 语义层动作。
pub fn a11y_action_for(id: i32) -> Option<A11yAction> {
    Some(match id {
        custom_action::REPLAY_VOICE => A11yAction::ReplayVoice,
        custom_action::SPEAK_TRANSLATION => A11yAction::SpeakTranslation,
        custom_action::SPEAK_SECONDARY => A11yAction::SpeakSecondary,
        custom_action::STATUS_REPORT => A11yAction::StatusReport,
        custom_action::OPEN_HISTORY => A11yAction::OpenHistory,
        custom_action::QUICK_SAVE => A11yAction::QuickSave,
        custom_action::TOGGLE_AUTO => A11yAction::ToggleAuto,
        custom_action::OPEN_PANEL => A11yAction::OpenPanel,
        custom_action::OPEN_PAUSE_MENU => A11yAction::OpenPauseMenu,
        custom_action::HISTORY_REPLAY_VOICE => A11yAction::HistoryReplayVoice,
        custom_action::HISTORY_CONTINUE => A11yAction::HistoryContinue,
        custom_action::HISTORY_FAVORITE => A11yAction::HistoryFavorite,
        _ => return None,
    })
}

/// 一个交互控件。
#[derive(Clone, Debug, PartialEq)]
pub struct ControlInput {
    /// 页内稳定键：与屏幕坐标、窗口大小、滚动位置无关。
    pub key: String,
    /// 显式节点 id。面板行等已有稳定身份的控件直接给出，避免与
    /// `Panel::row_id` 之类的既有身份分叉。
    pub id: Option<NodeId>,
    /// 真实集合序号（0 起）与集合总数；缺省不写。
    pub position_in_set: Option<usize>,
    pub size_of_set: Option<usize>,
    /// 可访问名称。纯图标按钮必须给非空中文名。
    pub label: String,
    pub value: String,
    pub role: Role,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub expanded: Option<bool>,
    pub disabled: bool,
    pub bounds: Option<[f64; 4]>,
    pub actions: Vec<Action>,
    pub custom_actions: Vec<CustomAction>,
}

/// 一组控件（工具条、Tab、设置分区……）。
#[derive(Clone, Debug, PartialEq)]
pub struct GroupInput {
    pub key: String,
    pub label: String,
    pub role: Role,
    pub controls: Vec<ControlInput>,
    /// 大列表（完整集合）：交给窗口虚拟化处理，导出 ≤24 项 + 翻窗节点。
    pub list: Option<ListInput>,
    /// 大列表（惰性窗口）：调用方只为窗口内的 ≤24 项构造字符串。
    ///
    /// 与 `list` 二选一：同时给出时以 `window` 为准。UI 适配层每帧投影走这条，
    /// 避免为 6,700 个剧情节点逐帧克隆可访问名称。
    pub window: Option<WindowInput>,
}

/// 阅读页正文。
#[derive(Clone, Debug, PartialEq)]
pub struct DialogueInput {
    /// 台词节点 id（`NodeId` 的键来源）。
    pub key: String,
    pub speaker: String,
    /// **完整**正文：抗打字机抖动，投影器不关心当前显示到第几个字。
    pub text: String,
    /// BCP-47 语言标注。
    pub language: &'static str,
}

/// 一页的投影输入。
#[derive(Clone, Debug, PartialEq)]
pub struct PageInput {
    pub work: Work,
    /// `ids::view` 槽位。
    pub view: u8,
    /// 页面标题（读屏播报「已返回 <界面名>」用）。
    pub title: String,
    /// 模态弹窗或无障碍面板：开启时底层节点整体摘除。
    pub modal: bool,
    pub dialogue: Option<DialogueInput>,
    /// 门控播报器当前文本；没有待播内容时为空串。
    pub announcer: String,
    /// 阅读页可以双击正文或页面根节点推进（有分支选项或模态层时为 false）。
    pub advance: bool,
    pub groups: Vec<GroupInput>,
    /// 页面级自定义动作（挂在视图层上）。
    pub custom_actions: Vec<CustomAction>,
    /// 初始焦点节点（缺省落在视图层）。
    pub focus_id: Option<NodeId>,
}

/// 一次投影的结果。
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    pub root: NodeId,
    pub focus: NodeId,
    pub nodes: Vec<SemanticNode>,
}

fn node_id(work: Work, view: u8, layer_slot: u8, kind_slot: u8, key: &str) -> NodeId {
    NodeId::new(work, view, layer_slot, kind_slot, key_from_str(key))
        .unwrap_or_else(|| NodeId::root(work))
}

/// 控件节点 id。
///
/// **唯一的构造入口**：投影器与调用方的「节点 id → 既有动作」回传表必须共用
/// 这一套公式，否则读屏回传的 id 会对不上树里的节点。
pub fn control_node_id(
    work: Work,
    view: u8,
    group_key: &str,
    control_key: &str,
    kind_slot: u8,
) -> NodeId {
    node_id(
        work,
        view,
        layer::CONTROL,
        kind_slot,
        &format!("{group_key}/{control_key}"),
    )
}

/// 把一页投影成语义树。
pub fn project_page(input: &PageInput) -> Projection {
    let root = NodeId::root(input.work);
    let container = node_id(input.work, input.view, layer::STRUCTURE, kind::ROOT, "view");
    let mut nodes = Vec::new();
    let mut children = Vec::new();

    if let Some(dialogue) = &input.dialogue {
        // 静态正文：不带 LiveRegion，新节点进入瞬间就是完整正文。
        let id = node_id(
            input.work,
            input.view,
            layer::CONTENT,
            kind::DIALOGUE_STATIC,
            &dialogue.key,
        );
        let mut node = SemanticNode::new(id, Role::Label);
        node.label = dialogue.speaker.clone();
        node.value = dialogue.text.clone();
        node.language = Some(dialogue.language);
        node.live = Live::Off;
        if input.advance {
            // 读屏双击正文即推进：纯文本节点没有别的方式触发 `Action::Advance`。
            node.actions = vec![Action::Click];
        }
        children.push(id);
        nodes.push(node);
    }

    // 门控播报器：只在朗读协调器决定的时刻写入，绝不随台词变化。
    let announcer = node_id(
        input.work,
        input.view,
        layer::LIVE,
        kind::LIVE_ANNOUNCER,
        "announcer",
    );
    let mut node = SemanticNode::new(announcer, Role::Status);
    node.value = input.announcer.clone();
    node.live = Live::Polite;
    children.push(announcer);
    nodes.push(node);

    for group in &input.groups {
        if let Some(window) = &group.window {
            let projected = project_window(input.work, input.view, window);
            children.push(projected.container);
            nodes.extend(projected.nodes);
            continue;
        }
        if let Some(list) = &group.list {
            let projected = project_list(input.work, input.view, list);
            children.push(projected.container);
            nodes.extend(projected.nodes);
            continue;
        }
        let group_id = node_id(
            input.work,
            input.view,
            layer::STRUCTURE,
            kind::LABEL,
            &group.key,
        );
        let mut group_children = Vec::new();
        for control in &group.controls {
            let id = control.id.unwrap_or_else(|| {
                control_node_id(input.work, input.view, &group.key, &control.key, kind::BUTTON)
            });
            let mut node = SemanticNode::new(id, control.role);
            node.position_in_set = control.position_in_set;
            node.size_of_set = control.size_of_set;
            node.label = control.label.clone();
            node.value = control.value.clone();
            node.selected = control.selected;
            node.toggled = control.toggled;
            node.expanded = control.expanded;
            node.disabled = control.disabled;
            node.bounds = control.bounds;
            node.actions = control.actions.clone();
            node.custom_actions = control.custom_actions.clone();
            group_children.push(id);
            nodes.push(node);
        }
        let mut group_node = SemanticNode::new(group_id, group.role);
        group_node.label = group.label.clone();
        group_node.children = group_children;
        children.push(group_id);
        nodes.push(group_node);
    }

    let mut container_node = SemanticNode::new(
        container,
        if input.modal {
            Role::AlertDialog
        } else {
            Role::Group
        },
    );
    container_node.label = input.title.clone();
    container_node.modal = input.modal;
    if input.advance {
        // 初始焦点落在页面根；双击它同样推进，不必先找到正文节点。
        container_node.actions = vec![Action::Click];
    }
    container_node.custom_actions = input.custom_actions.clone();
    container_node.children = children;
    nodes.push(container_node);

    // 模态陷阱：根永远只挂接当前这一层，底层节点在弹窗开启时被整体摘除。
    let mut root_node = SemanticNode::new(root, Role::Window);
    root_node.children = vec![container];
    nodes.push(root_node);

    let focus = input.focus_id.unwrap_or(container);
    let focus = if nodes.iter().any(|node| node.id == focus) {
        focus
    } else {
        container
    };

    Projection { root, focus, nodes }
}

/// 语义树不变量自检：返回全部违规项（空表示通过）。
pub fn invariant_violations(projection: &Projection) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for node in &projection.nodes {
        if !seen.insert(node.id) {
            out.push(format!("重复 NodeId {:?}", node.id));
        }
    }
    if !seen.contains(&projection.root) {
        out.push("缺根节点".to_owned());
    }
    for node in &projection.nodes {
        for child in &node.children {
            if !seen.contains(child) {
                out.push(format!("悬空子节点 {:?}", child));
            }
        }
    }
    if !seen.contains(&projection.focus) {
        out.push("焦点不在树里".to_owned());
    }
    for id in anonymous_interactive_nodes(&projection.nodes) {
        out.push(format!("匿名交互节点 {id:?}"));
    }
    // 模态隔离：根只挂一层，且模态层必须标 modal。
    if let Some(root_node) = projection.nodes.iter().find(|n| n.id == projection.root) {
        if root_node.children.len() != 1 {
            out.push(format!(
                "根节点必须只挂接当前层，实际 {} 个子节点",
                root_node.children.len()
            ));
        }
        if let Some(container) = projection
            .nodes
            .iter()
            .find(|n| n.id == root_node.children[0])
            && container.modal
            && !container.children.is_empty()
            && !container.children.iter().all(|child| seen.contains(child))
        {
            out.push("模态层挂接了树外节点".to_owned());
        }
    }
    // 大列表硬上限：每张列表最多 24 个条目。
    for list in projection.nodes.iter().filter(|n| n.role == Role::List) {
        let items = list
            .children
            .iter()
            .filter(|child| {
                projection
                    .nodes
                    .iter()
                    .any(|node| node.id == **child && node.role == Role::ListItem)
            })
            .count();
        if items > MAX_WINDOW_ITEMS {
            out.push(format!("列表导出 {items} 项，超过 {MAX_WINDOW_ITEMS} 硬上限"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::ids::view;
    use crate::a11y::timeline_list::RowInput;

    fn control(key: &str, label: &str) -> ControlInput {
        ControlInput {
            key: key.to_owned(),
            id: None,
            position_in_set: None,
            size_of_set: None,
            label: label.to_owned(),
            value: String::new(),
            role: Role::Button,
            selected: None,
            toggled: None,
            expanded: None,
            disabled: false,
            bounds: Some([0., 0., 120., 40.]),
            actions: vec![Action::Click],
            custom_actions: Vec::new(),
        }
    }

    fn page(view: u8, modal: bool) -> PageInput {
        PageInput {
            work: Work::Main,
            view,
            title: "测试页".to_owned(),
            modal,
            dialogue: None,
            announcer: String::new(),
            advance: false,
            groups: vec![GroupInput {
                key: "toolbar".to_owned(),
                label: "工具条".to_owned(),
                role: Role::Toolbar,
                controls: vec![control("history", "历史记录"), control("save", "快速存档")],
                list: None,
                window: None,
            }],
            custom_actions: custom_actions(CustomActionMount {
                open_panel: true,
                ..CustomActionMount::default()
            }),
            focus_id: None,
        }
    }

    /// 22 个既有视图 + 无障碍面板 + 启动向导 + 确认弹窗。
    const ALL_VIEW_SLOTS: [u8; 25] = [
        view::TITLE,
        view::PLAY,
        view::PAUSE,
        view::TITLE_CONFIRM,
        view::SAVE,
        view::LOAD,
        view::HISTORY,
        view::SETTINGS,
        view::FONTS,
        view::SCENES,
        view::END,
        view::CREDITS,
        view::EXTRAS,
        view::MUSIC_ROOM,
        view::CG_GALLERY,
        view::ACHIEVEMENTS,
        view::TIMELINE,
        view::BOOK_TIMELINE,
        view::BOOK_GALLERY,
        view::QUIT_CONFIRM,
        view::CONTINUE,
        view::LEGACY_IMPORT,
        view::ACCESSIBILITY,
        view::AUDIO_SETUP,
        view::CONFIRM,
    ];

    #[test]
    fn every_view_slot_projects_a_valid_tree() {
        for slot in ALL_VIEW_SLOTS {
            let projection = project_page(&page(slot, false));
            assert_eq!(
                invariant_violations(&projection),
                Vec::<String>::new(),
                "视图槽位 {slot} 的语义树违反不变量"
            );
            // 每个节点都属于当前作品与当前视图槽位。
            for node in &projection.nodes {
                assert_eq!(node.id.work(), Some(Work::Main));
                assert!(
                    node.id.view() == slot || node.id.view() == view::WINDOW,
                    "节点 {:?} 漂移到别的视图",
                    node.id
                );
            }
        }
    }

    #[test]
    fn the_same_page_projects_identical_ids_every_time() {
        let first = project_page(&page(view::PLAY, false));
        for _ in 0..8 {
            let again = project_page(&page(view::PLAY, false));
            assert_eq!(again, first, "投影必须是确定性的：NodeId 不许漂移");
        }
    }

    #[test]
    fn a_modal_page_traps_focus_and_drops_the_underlying_layer() {
        let mut modal = page(view::PAUSE, true);
        modal.title = "暂停".to_owned();
        let projection = project_page(&modal);
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let root_node = projection
            .nodes
            .iter()
            .find(|node| node.id == projection.root)
            .unwrap();
        assert_eq!(root_node.children.len(), 1, "模态开启时根只挂模态层");
        let container = projection
            .nodes
            .iter()
            .find(|node| node.id == root_node.children[0])
            .unwrap();
        assert!(container.modal);
        assert_eq!(container.role, Role::AlertDialog);
        // 底层页面节点一个都不在树里：非模态页有 4 个节点，模态页同样只有这一层。
        let non_modal = project_page(&page(view::PAUSE, false));
        assert_eq!(projection.nodes.len(), non_modal.nodes.len());
    }

    #[test]
    fn reading_advance_exposes_click_on_dialogue_and_page_root() {
        let mut input = page(view::PLAY, false);
        input.advance = true;
        input.dialogue = Some(DialogueInput {
            key: "chapter1.00700".to_owned(),
            speaker: "古河渚".to_owned(),
            text: "早上好。".to_owned(),
            language: "zh-Hans",
        });
        let projection = project_page(&input);
        let dialogue = projection
            .nodes
            .iter()
            .find(|node| node.id.kind() == kind::DIALOGUE_STATIC)
            .expect("阅读页必须有 DIALOGUE_STATIC");
        let container = projection
            .nodes
            .iter()
            .find(|node| node.id.kind() == kind::ROOT)
            .expect("每页必须有页面根容器");
        assert!(dialogue.actions.contains(&Action::Click), "正文必须可双击推进");
        assert!(container.actions.contains(&Action::Click), "页面根也必须可双击推进");

        // 分支选项或模态层出现时绝不挂点击，避免替玩家做决定。
        input.advance = false;
        let projection = project_page(&input);
        for node in &projection.nodes {
            assert!(
                !node.actions.contains(&Action::Click)
                    || node.id.kind() != kind::DIALOGUE_STATIC && node.id.kind() != kind::ROOT,
                "关闭推进时正文与页面根都不许可点击"
            );
        }
    }

    #[test]
    fn the_dialogue_static_node_never_carries_a_live_region() {
        let mut input = page(view::PLAY, false);
        input.dialogue = Some(DialogueInput {
            key: "chapter1.00700".to_owned(),
            speaker: "古河渚".to_owned(),
            text: "早上好。".to_owned(),
            language: "zh-Hans",
        });
        input.announcer = "早上好。".to_owned();
        let projection = project_page(&input);
        let static_node = projection
            .nodes
            .iter()
            .find(|node| node.id.kind() == kind::DIALOGUE_STATIC)
            .expect("阅读页必须有 DIALOGUE_STATIC");
        assert_eq!(static_node.live, Live::Off, "静态正文不带 LiveRegion");
        assert_eq!(static_node.value, "早上好。");
        assert_eq!(static_node.label, "古河渚");
        let announcer = projection
            .nodes
            .iter()
            .find(|node| node.id.kind() == kind::LIVE_ANNOUNCER)
            .expect("阅读页必须有 LIVE_ANNOUNCER");
        assert_eq!(announcer.live, Live::Polite);
        assert_eq!(announcer.value, "早上好。");
        // 两者层级不同：静态正文在正文层，播报器在门控层。
        assert_eq!(static_node.id.layer(), layer::CONTENT);
        assert_eq!(announcer.id.layer(), layer::LIVE);
    }

    #[test]
    fn custom_actions_follow_the_mounting_rules() {
        let title = custom_actions(CustomActionMount {
            open_panel: true,
            ..CustomActionMount::default()
        });
        assert_eq!(title.len(), 1, "标题页只挂「无障碍快捷设置」");
        assert_eq!(title[0].description, "无障碍快捷设置");

        let reading = custom_actions(CustomActionMount {
            open_panel: true,
            reading: true,
            has_voice: true,
            bilingual: true,
            pause_menu: true,
        });
        let names: Vec<&str> = reading.iter().map(|a| a.description.as_str()).collect();
        assert_eq!(
            names,
            [
                "重听原版配音",
                "重读中文台词",
                "朗读日文原文",
                "播报当前状态（日期/场景/人物）",
                "打开历史记录",
                "快速存档",
                "切换自动播放",
                "暂停菜单",
                "无障碍快捷设置"
            ]
        );
        // 无配音、单语：动态动作不挂。
        let plain = custom_actions(CustomActionMount {
            open_panel: true,
            reading: true,
            ..CustomActionMount::default()
        });
        assert!(!plain.iter().any(|a| a.description == "重听原版配音"));
        assert!(!plain.iter().any(|a| a.description == "朗读日文原文"));
        // id → 语义动作一一对应。
        for action in &reading {
            assert!(a11y_action_for(action.id).is_some(), "{}", action.description);
        }
        assert_eq!(a11y_action_for(9_999), None);
    }

    #[test]
    fn an_anonymous_icon_button_is_reported() {
        let mut input = page(view::PLAY, false);
        input.groups[0].controls.push(ControlInput {
            key: "star".to_owned(),
            label: String::new(),
            ..control("star", "")
        });
        let projection = project_page(&input);
        let violations = invariant_violations(&projection);
        assert!(
            violations.iter().any(|v| v.contains("匿名交互节点")),
            "纯图标按钮必须具名：{violations:?}"
        );
    }

    #[test]
    fn a_6700_node_timeline_page_exports_at_most_32_nodes() {
        let rows: Vec<RowInput> = (0..6_700)
            .map(|index| RowInput {
                key: format!("node-{index}"),
                label: format!("场景 {index}"),
                value: String::new(),
                depth: 2,
                selected: None,
                disabled: false,
                bounds: None,
                actions: vec![Action::Click],
                custom_actions: Vec::new(),
                visible: true,
            })
            .collect();
        let mut input = page(view::TIMELINE, false);
        input.groups = vec![GroupInput {
            key: "scenes".to_owned(),
            label: "场景列表".to_owned(),
            role: Role::List,
            controls: Vec::new(),
            list: Some(ListInput {
                key: "timeline-scenes".to_owned(),
                label: "场景列表".to_owned(),
                rows,
                offset: 0,
                live: Live::Off,
            }),
            window: None,
        }];
        let projection = project_page(&input);
        assert!(
            projection.nodes.len() <= 32,
            "6,700 节点时间线导出 {} 个节点，超过 32",
            projection.nodes.len()
        );
        assert_eq!(invariant_violations(&projection), Vec::<String>::new());
        let items = projection
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .count();
        assert_eq!(items, MAX_WINDOW_ITEMS);
    }
}