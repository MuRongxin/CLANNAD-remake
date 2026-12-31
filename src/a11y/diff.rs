//! 语义脏检测与抗打字机抖动。
//!
//! 投影器每帧产出一组 [`SemanticNode`]，这里负责三件事：
//!
//! * 计算确定性指纹，只把真正变化的节点放进增量 [`TreeUpdate`]；
//! * 把「正在逐字显示」的正文收敛成完整正文，同一节点的同一份正文只产生一次变化；
//! * 绝不发出平台适配层无法应用的更新（缺根节点、悬空节点时宁可静默跳过）。
//!
//! 整份模块只在无障碍激活时才会被调用，休眠态下不构造任何节点。

use super::ids::{Fnv, NodeId};
use accesskit::{Action, CustomAction, Live, Node, Rect, Role, TreeId, TreeInfo, TreeUpdate};

/// 一个待投影的语义节点。
///
/// 字段顺序固定：指纹按同一顺序求值，[`SemanticNode::to_accesskit`] 按同一顺序落属性。
#[derive(Clone, Debug, PartialEq)]
pub struct SemanticNode {
    pub id: NodeId,
    pub role: Role,
    /// 可访问名称。交互节点必须非空，见 [`anonymous_interactive_nodes`]。
    pub label: String,
    /// 文本内容（正文、当前值、进度文字）。
    pub value: String,
    pub description: String,
    /// BCP-47 语言标注；只在与父节点不同时才需要。
    pub language: Option<&'static str>,
    pub live: Live,
    /// AccessKit 约定从 0 开始计；面向玩家的「第 X/Y 项」由调用方换算成 1 起。
    pub position_in_set: Option<usize>,
    pub size_of_set: Option<usize>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub disabled: bool,
    pub hidden: bool,
    pub modal: bool,
    /// `[x0, y0, x1, y1]`，**逻辑 1280×720 坐标**（与 `Ui::buttons`、`Frame::text`
    /// 同一套坐标，与窗口大小、缩放无关）。
    ///
    /// 平台适配层必须先用 [`physical_bounds`] 换算成物理像素再交给系统：
    /// Android 的 `AccessibilityNodeInfo.setBoundsInScreen` 与 Windows 的
    /// `Rect` 都只认物理像素，直接透传逻辑坐标会让读屏的触摸探索点错位置。
    pub bounds: Option<[f64; 4]>,
    pub children: Vec<NodeId>,
    pub actions: Vec<Action>,
    pub custom_actions: Vec<CustomAction>,
}

impl Default for SemanticNode {
    fn default() -> Self {
        Self {
            id: NodeId::from_raw(0),
            role: Role::Unknown,
            label: String::new(),
            value: String::new(),
            description: String::new(),
            language: None,
            live: Live::Off,
            position_in_set: None,
            size_of_set: None,
            expanded: None,
            selected: None,
            toggled: None,
            disabled: false,
            hidden: false,
            modal: false,
            bounds: None,
            children: Vec::new(),
            actions: Vec::new(),
            custom_actions: Vec::new(),
        }
    }
}

/// 逻辑坐标 → 物理像素。
///
/// [`SemanticNode::bounds`] 一律是逻辑 1280×720 坐标；`scale` 是窗口的
/// 「物理像素 / 逻辑像素」比，`origin` 是画布左上角在屏幕上的物理偏移。
pub fn physical_bounds(bounds: [f64; 4], scale: f64, origin: [f64; 2]) -> [f64; 4] {
    [
        origin[0] + bounds[0] * scale,
        origin[1] + bounds[1] * scale,
        origin[0] + bounds[2] * scale,
        origin[1] + bounds[3] * scale,
    ]
}

impl SemanticNode {
    pub fn new(id: NodeId, role: Role) -> Self {
        Self {
            id,
            role,
            ..Self::default()
        }
    }

    /// 交互节点：带动作，或本身是控件角色。
    pub fn is_interactive(&self) -> bool {
        !self.actions.is_empty()
            || !self.custom_actions.is_empty()
            || matches!(
                self.role,
                Role::Button
                    | Role::CheckBox
                    | Role::Switch
                    | Role::Slider
                    | Role::RadioButton
                    | Role::ListItem
                    | Role::ListBoxOption
                    | Role::MenuItem
                    | Role::Tab
                    | Role::TextInput
                    | Role::MultilineTextInput
                    | Role::SearchInput
            )
    }

    /// 节点名与文本都为空。
    pub fn is_anonymous(&self) -> bool {
        self.label.trim().is_empty()
            && self.value.trim().is_empty()
            && self.description.trim().is_empty()
    }

    /// 确定性指纹：任何会写进平台节点的属性都参与。
    pub fn fingerprint(&self) -> u64 {
        let tri = |value: Option<bool>, shift: u32| {
            value.map_or(0b10u64, u64::from) << shift
        };
        let flags = tri(self.expanded, 0)
            | tri(self.selected, 2)
            | tri(self.toggled, 4)
            | u64::from(self.disabled) << 6
            | u64::from(self.hidden) << 7
            | u64::from(self.modal) << 8;
        let mut hash = Fnv::new()
            .u64(self.id.raw())
            .u64(self.role as u64)
            .str(&self.label)
            .str(&self.value)
            .str(&self.description)
            .str(self.language.unwrap_or(""))
            .u64(self.live as u64)
            .u64(self.position_in_set.map_or(u64::MAX, |value| value as u64))
            .u64(self.size_of_set.map_or(u64::MAX, |value| value as u64))
            .u64(flags)
            .u64(u64::from(self.bounds.is_some()))
            .u64(self.children.len() as u64)
            .u64(self.actions.len() as u64)
            .u64(self.custom_actions.len() as u64);
        if let Some([x0, y0, x1, y1]) = self.bounds {
            hash = hash.f64(x0).f64(y0).f64(x1).f64(y1);
        }
        for child in &self.children {
            hash = hash.u64(child.raw());
        }
        for action in &self.actions {
            hash = hash.u64(*action as u64);
        }
        for custom in &self.custom_actions {
            hash = hash.u64(u64::from(custom.id as u32)).str(&custom.description);
        }
        hash.finish()
    }

    /// 落成 AccessKit 节点。未设置的属性一律不写，交给平台默认值。
    pub fn to_accesskit(&self) -> Node {
        let mut node = Node::new(self.role);
        if !self.label.is_empty() {
            node.set_label(self.label.as_str());
        }
        if !self.value.is_empty() {
            node.set_value(self.value.as_str());
        }
        if !self.description.is_empty() {
            node.set_description(self.description.as_str());
        }
        if let Some(language) = self.language {
            node.set_language(language);
        }
        if self.live != Live::Off {
            node.set_live(self.live);
        }
        if let Some(position) = self.position_in_set {
            node.set_position_in_set(position);
        }
        if let Some(size) = self.size_of_set {
            node.set_size_of_set(size);
        }
        if let Some(expanded) = self.expanded {
            node.set_expanded(expanded);
        }
        if let Some(selected) = self.selected {
            node.set_selected(selected);
        }
        if let Some(toggled) = self.toggled {
            node.set_toggled(toggled.into());
        }
        if self.disabled {
            node.set_disabled();
        }
        if self.hidden {
            node.set_hidden();
        }
        if self.modal {
            node.set_modal();
        }
        if let Some([x0, y0, x1, y1]) = self.bounds {
            node.set_bounds(Rect { x0, y0, x1, y1 });
        }
        for action in &self.actions {
            node.add_action(*action);
        }
        for custom in &self.custom_actions {
            node.push_custom_action(custom.clone());
        }
        node.set_children(
            self.children
                .iter()
                .map(|child| child.platform())
                .collect::<Vec<_>>(),
        );
        node
    }
}

/// 抗打字机抖动：同一节点的同一份完整正文只算一次变化。
///
/// 投影器必须传入**完整**正文（见 [`dialogue_static`]），打字机逐字推进时
/// 指纹不变，因此不会刷屏。
#[derive(Default)]
pub struct TypewriterFilter {
    last: Option<(NodeId, u64)>,
}

impl TypewriterFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回 `true` 表示这次输入应该产生一次语义变化。
    pub fn changed(&mut self, id: NodeId, full_text: &str) -> bool {
        let fingerprint = Fnv::new().str(full_text).finish();
        let changed = self.last != Some((id, fingerprint));
        if changed {
            self.last = Some((id, fingerprint));
        }
        changed
    }

    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// 零宽与格式控制符：`char::is_control` 只认 Cc，读屏会把这些念成杂音或直接卡住。
fn is_invisible(ch: char) -> bool {
    matches!(
        ch as u32,
        0x00AD | 0x200B..=0x200F | 0x2028..=0x202F | 0x2060..=0x206F | 0xFEFF
    )
}

/// 规范化正文：去掉控制与零宽字符、把连续空白折成一个空格、去掉首尾空白。
pub fn normalize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            space = !out.is_empty();
        } else if ch.is_control() || is_invisible(ch) {
            // 控制符与零宽字符不进朗读文本。
            continue;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// 静态正文节点：始终填入完整规范化正文，且**不带** LiveRegion。
///
/// 新节点进入瞬间就是全文，触摸浏览 0 延迟可读；实时播报由门控的
/// `LIVE_ANNOUNCER` 节点负责，因此不会盖住刚起播的日语配音。
pub fn dialogue_static(id: NodeId, full_text: &str) -> SemanticNode {
    let mut node = SemanticNode::new(id, Role::Paragraph);
    node.value = normalize_text(full_text);
    node
}

/// 匿名交互节点：读屏会把它念成「按钮」而没有任何含义。
///
/// 单测用它拦截纯图标按钮漏绑可访问名称的回归。
pub fn anonymous_interactive_nodes(nodes: &[SemanticNode]) -> Vec<NodeId> {
    nodes
        .iter()
        .filter(|node| node.is_interactive() && node.is_anonymous())
        .map(|node| node.id)
        .collect()
}

/// 增量脏检测：只在节点真正变化时产出 [`TreeUpdate`]。
#[derive(Default)]
pub struct TreeDiff {
    known: Vec<(NodeId, u64)>,
    root: Option<NodeId>,
    focus: Option<NodeId>,
}

impl TreeDiff {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.known.is_empty() && self.root.is_none() && self.focus.is_none()
    }

    pub fn reset(&mut self) {
        self.known.clear();
        self.root = None;
        self.focus = None;
    }

    /// 比对这一帧的节点，只把新增或变化的节点放进更新里。
    ///
    /// 没有任何变化时返回 `None`；根节点缺失或更新无法安全应用时同样返回
    /// `None`（故障彻底隔离：宁可不更新，也不让平台适配层崩）。
    pub fn update(
        &mut self,
        root: NodeId,
        focus: NodeId,
        nodes: &[SemanticNode],
    ) -> Option<TreeUpdate> {
        let mut sorted: Vec<(NodeId, usize)> = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();
        sorted.sort_by_key(|(id, _)| id.raw());
        // 重复 id 只认第一个定义。
        sorted.dedup_by_key(|(id, _)| *id);
        let position = |id: NodeId| {
            sorted
                .binary_search_by_key(&id.raw(), |(candidate, _)| candidate.raw())
                .ok()
        };
        let root_index = position(root)?;
        // 只保留从根可达的节点：悬空节点会让增量更新无法应用。
        let mut reachable = vec![false; sorted.len()];
        let mut stack = vec![root_index];
        reachable[root_index] = true;
        while let Some(current) = stack.pop() {
            for child in &nodes[sorted[current].1].children {
                if let Some(index) = position(*child) {
                    if !reachable[index] {
                        reachable[index] = true;
                        stack.push(index);
                    }
                }
            }
        }

        // 焦点必须落在本帧可达的节点上：悬空焦点会让 AccessKit 消费端直接 panic。
        // 拿不到就安全回退到根节点。
        let focus = match position(focus) {
            Some(index) if reachable[index] => focus,
            _ => root,
        };

        let mut next = Vec::with_capacity(sorted.len());
        let mut changed = Vec::new();
        let mut any_change = false;
        {
            let mut previous = self.known.iter().peekable();
            for (slot, (id, index)) in sorted.iter().enumerate() {
                if !reachable[slot] {
                    continue;
                }
                let node = &nodes[*index];
                let fingerprint = node.fingerprint();
                while let Some((old_id, _)) = previous.peek() {
                    if old_id.raw() < id.raw() {
                        previous.next();
                    } else {
                        break;
                    }
                }
                let unchanged = previous
                    .peek()
                    .is_some_and(|(old_id, old_fingerprint)| old_id == id && *old_fingerprint == fingerprint);
                if !unchanged {
                    any_change = true;
                    changed.push((id.platform(), node.to_accesskit()));
                }
                next.push((*id, fingerprint));
            }
        }

        let structure_changed = self.root != Some(root) || self.focus != Some(focus);
        if !any_change && !structure_changed {
            return None;
        }
        let tree = (self.root != Some(root)).then(|| TreeInfo::new(root.platform()));
        self.known = next;
        self.root = Some(root);
        self.focus = Some(focus);
        Some(TreeUpdate {
            nodes: changed,
            tree,
            tree_id: TreeId::ROOT,
            focus: focus.platform(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::ids::{kind, layer, view, Work};

    fn id(view: u8, layer: u8, kind: u8, key: u64) -> NodeId {
        NodeId::new(Work::Main, view, layer, kind, key).unwrap()
    }

    fn root_node(root: NodeId, children: Vec<NodeId>) -> SemanticNode {
        let mut node = SemanticNode::new(root, Role::Window);
        node.children = children;
        node
    }

    #[test]
    fn the_first_update_carries_tree_info_and_every_update_carries_focus() {
        let root = NodeId::root(Work::Main);
        let line = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 1);
        let nodes = vec![root_node(root, vec![line]), dialogue_static(line, "早上好。")];
        let mut diff = TreeDiff::new();
        let update = diff.update(root, root, &nodes).unwrap();
        assert_eq!(update.tree.as_ref().map(|tree| tree.root), Some(root.platform()));
        assert_eq!(update.focus, root.platform());
        assert_eq!(update.tree_id, TreeId::ROOT);
        assert_eq!(update.nodes.len(), 2, "首帧必须带上根节点与全部子节点");
        // 焦点变化即使没有节点变化也要发更新：平台要求每份更新都带最新焦点。
        let update = diff.update(root, line, &nodes).unwrap();
        assert!(update.nodes.is_empty());
        assert!(update.tree.is_none());
        assert_eq!(update.focus, line.platform());
    }

    #[test]
    fn a_fully_revealed_line_is_published_once_and_never_again() {
        let root = NodeId::root(Work::Main);
        let line = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 1);
        let text = "樱花坡道上的相遇，从这里开始。";
        let mut diff = TreeDiff::new();
        let mut filter = TypewriterFilter::new();
        let mut published = 0;
        let mut dirty = 0;
        // 打字机逐字推进 24 帧：投影器始终填完整正文，因此只有第一帧算变化。
        for revealed in 1..=text.chars().count() {
            let nodes = vec![root_node(root, vec![line]), dialogue_static(line, text)];
            let changed = filter.changed(line, text);
            assert_eq!(changed, revealed == 1, "同一节点的同一份正文只算一次变化");
            if changed {
                dirty += 1;
            }
            if diff.update(root, root, &nodes).is_some() {
                published += 1;
            }
        }
        assert_eq!(dirty, 1, "同一节点的同一份正文只应产生一次脏标记");
        assert_eq!(published, 1, "打字机推进不应刷屏");
        // 完整正文必须原样进入节点，而不是已显示的前缀。
        let node = dialogue_static(line, text);
        assert_eq!(node.value, text);
        assert_eq!(node.live, Live::Off, "静态正文节点不带 LiveRegion");
    }

    #[test]
    fn a_new_line_replaces_the_static_node_and_the_announcer_stays_quiet() {
        let root = NodeId::root(Work::Main);
        let first = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 1);
        let second = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 2);
        let announcer = id(view::PLAY, layer::LIVE, kind::LIVE_ANNOUNCER, 0);
        let mut announcer_node = SemanticNode::new(announcer, Role::Status);
        announcer_node.live = Live::Polite;
        let mut diff = TreeDiff::new();
        let mut frame = vec![
            root_node(root, vec![first, announcer]),
            dialogue_static(first, "第一句。"),
            announcer_node.clone(),
        ];
        assert!(diff.update(root, root, &frame).is_some());
        frame[0] = root_node(root, vec![second, announcer]);
        frame[1] = dialogue_static(second, "第二句。");
        let update = diff.update(root, root, &frame).unwrap();
        let touched: Vec<u64> = update.nodes.iter().map(|(id, _)| id.0).collect();
        assert!(touched.contains(&root.raw()), "父节点的子列表变了，必须一起更新");
        assert!(touched.contains(&second.raw()));
        assert!(!touched.contains(&first.raw()), "被替换掉的节点不得出现在更新里");
        assert!(!touched.contains(&announcer.raw()), "门控播报器不随台词变化");
        // 播报器只在协调器决定的时刻变化。
        announcer_node.value = "第二句。".into();
        frame[2] = announcer_node;
        let update = diff.update(root, root, &frame).unwrap();
        assert_eq!(update.nodes.len(), 1);
        assert_eq!(update.nodes[0].0, announcer.platform());
    }

    #[test]
    fn only_the_changed_node_is_resent() {
        let root = NodeId::root(Work::Main);
        let left = id(view::PLAY, layer::CONTROL, kind::BUTTON, 1);
        let right = id(view::PLAY, layer::CONTROL, kind::BUTTON, 2);
        let mut left_node = SemanticNode::new(left, Role::Button);
        left_node.label = "历史".into();
        left_node.actions = vec![Action::Click];
        let mut right_node = SemanticNode::new(right, Role::Button);
        right_node.label = "存档".into();
        right_node.actions = vec![Action::Click];
        let nodes = vec![root_node(root, vec![left, right]), left_node.clone(), right_node];
        let mut diff = TreeDiff::new();
        assert!(diff.update(root, root, &nodes).is_some());
        left_node.toggled = Some(true);
        let mut next = nodes.clone();
        next[1] = left_node;
        let update = diff.update(root, root, &next).unwrap();
        assert_eq!(update.nodes.len(), 1);
        assert_eq!(update.nodes[0].0, left.platform());
    }

    #[test]
    fn a_removed_child_updates_the_parent_and_never_resends_the_child() {
        let root = NodeId::root(Work::Main);
        let item = id(view::HISTORY, layer::CONTENT, kind::LIST_ITEM, 7);
        let mut diff = TreeDiff::new();
        let mut nodes = vec![root_node(root, vec![item]), dialogue_static(item, "旧的一句。")];
        assert!(diff.update(root, root, &nodes).is_some());
        nodes[0] = root_node(root, Vec::new());
        nodes.truncate(1);
        let update = diff.update(root, root, &nodes).unwrap();
        let touched: Vec<u64> = update.nodes.iter().map(|(id, _)| id.0).collect();
        assert_eq!(touched, vec![root.raw()], "只更新父节点，被摘掉的子节点不再出现");
        assert!(diff.update(root, root, &nodes).is_none());
    }

    #[test]
    fn a_missing_root_or_an_orphan_never_produces_an_invalid_update() {
        let root = NodeId::root(Work::Main);
        let orphan = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 9);
        let mut diff = TreeDiff::new();
        // 缺根节点：静默跳过。
        assert!(diff.update(root, root, &[dialogue_static(orphan, "悬空。")]).is_none());
        // 悬空节点：从根不可达，不进树也不进指纹表。
        let nodes = vec![root_node(root, Vec::new()), dialogue_static(orphan, "悬空。")];
        let update = diff.update(root, root, &nodes).unwrap();
        let touched: Vec<u64> = update.nodes.iter().map(|(id, _)| id.0).collect();
        assert_eq!(touched, vec![root.raw()]);
        // 之后把悬空节点接到根上，它才算新增。
        let nodes = vec![root_node(root, vec![orphan]), dialogue_static(orphan, "悬空。")];
        let update = diff.update(root, root, &nodes).unwrap();
        let touched: Vec<u64> = update.nodes.iter().map(|(id, _)| id.0).collect();
        assert!(touched.contains(&orphan.raw()));
    }

    #[test]
    fn duplicate_ids_keep_the_first_definition() {
        let root = NodeId::root(Work::Main);
        let line = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 1);
        let nodes = vec![
            root_node(root, vec![line]),
            dialogue_static(line, "先出现的定义。"),
            dialogue_static(line, "后出现的定义。"),
        ];
        let mut diff = TreeDiff::new();
        let update = diff.update(root, root, &nodes).unwrap();
        let line_node = update
            .nodes
            .iter()
            .find(|(id, _)| *id == line.platform())
            .map(|(_, node)| node)
            .unwrap();
        assert_eq!(line_node.value(), Some("先出现的定义。"));
    }

    #[test]
    fn fingerprints_separate_states_that_look_alike() {
        let node_id = id(view::PLAY, layer::CONTROL, kind::SLIDER, 1);
        let base = SemanticNode::new(node_id, Role::Slider);
        let mut variants = Vec::new();
        let mut toggled = base.clone();
        toggled.toggled = Some(true);
        variants.push(toggled);
        let mut positioned = base.clone();
        positioned.position_in_set = Some(3);
        variants.push(positioned);
        let mut sized = base.clone();
        sized.size_of_set = Some(9);
        variants.push(sized);
        let mut bounded = base.clone();
        bounded.bounds = Some([0., 0., 10., 10.]);
        variants.push(bounded);
        let mut acted = base.clone();
        acted.actions = vec![Action::Click];
        variants.push(acted);
        let mut custom = base.clone();
        custom.custom_actions = vec![CustomAction {
            id: 1,
            description: "重听原版配音".into(),
        }];
        variants.push(custom);
        let mut labeled = base.clone();
        labeled.label = "语速".into();
        variants.push(labeled);
        let mut hidden = base.clone();
        hidden.hidden = true;
        variants.push(hidden);
        for variant in &variants {
            assert_ne!(variant.fingerprint(), base.fingerprint());
        }
        // 同样的内容再算一次必须一致。
        assert_eq!(base.fingerprint(), base.clone().fingerprint());
    }

    #[test]
    fn normalization_collapses_whitespace_and_drops_control_characters() {
        assert_eq!(normalize_text("  你好　世界\n"), "你好 世界");
        assert_eq!(normalize_text("第一行\n第二行"), "第一行 第二行");
        assert_eq!(normalize_text("中间\u{200b}零宽"), "中间零宽");
        assert_eq!(normalize_text("\u{feff}开头\u{00ad}软连字符"), "开头软连字符");
        assert_eq!(normalize_text("\t　 \n"), "");
    }

    #[test]
    fn unnamed_interactive_nodes_are_reported() {
        let named = id(view::PLAY, layer::CONTROL, kind::BUTTON, 1);
        let unnamed = id(view::PLAY, layer::CONTROL, kind::BUTTON, 2);
        let text = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 3);
        let mut named_node = SemanticNode::new(named, Role::Button);
        named_node.label = "历史".into();
        named_node.actions = vec![Action::Click];
        let mut unnamed_node = SemanticNode::new(unnamed, Role::Button);
        unnamed_node.actions = vec![Action::Click];
        let nodes = vec![named_node, unnamed_node, dialogue_static(text, "正文。")];
        assert_eq!(anonymous_interactive_nodes(&nodes), vec![unnamed]);
    }

    #[test]
    fn resetting_the_diff_forgets_everything() {
        let root = NodeId::root(Work::Main);
        let line = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 1);
        let nodes = vec![root_node(root, vec![line]), dialogue_static(line, "一句。")];
        let mut diff = TreeDiff::new();
        assert!(diff.is_empty());
        assert!(diff.update(root, root, &nodes).is_some());
        assert!(!diff.is_empty());
        assert!(diff.update(root, root, &nodes).is_none());
        diff.reset();
        assert!(diff.is_empty());
        assert!(diff.update(root, root, &nodes).is_some(), "重置后必须重新发布整棵树");
    }

    #[test]
    fn a_focus_outside_the_reachable_tree_falls_back_to_the_root() {
        let root = NodeId::root(Work::Main);
        let line = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 1);
        let orphan = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 9);
        let absent = id(view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, 42);
        let nodes = vec![
            root_node(root, vec![line]),
            dialogue_static(line, "早上好。"),
            dialogue_static(orphan, "悬空。"),
        ];
        let mut diff = TreeDiff::new();
        // 焦点存在但从根不可达：回退到根，绝不把悬空 id 交给平台。
        let update = diff.update(root, orphan, &nodes).unwrap();
        assert_eq!(update.focus, root.platform());

        // 焦点根本不在这一帧里：同样回退到根。
        let mut second = nodes.clone();
        second[1] = dialogue_static(line, "第二句。");
        let update = diff.update(root, absent, &second).unwrap();
        assert_eq!(update.focus, root.platform());
        // 回退是稳定的：同一帧再问一次不会来回抖动。
        assert!(diff.update(root, absent, &second).is_none());

        // 可达焦点原样保留。
        let mut third = second.clone();
        third[1] = dialogue_static(line, "第三句。");
        let update = diff.update(root, line, &third).unwrap();
        assert_eq!(update.focus, line.platform());
    }
}
