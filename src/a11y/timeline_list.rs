//! 大列表窗口虚拟化（≤24 项/窗）与时间线层级投影。
//!
//! `Timeline`（6,700 节点）、`BookTimeline`、`History`、`MusicRoom`、`CgGallery`
//! 任意时刻在无障碍树中**最多暴露 ≤ 24 个可见条目** + 顶/底部翻窗节点，
//! 但集合元信息仍然上报**真实全局** `position_in_set / size_of_set`。
//!
//! 两条硬规则：
//!
//! * **防剧透**：被隐藏的条目既不导出、也不计入集合总数——把它们算进
//!   `size_of_set` 等于告诉玩家「这里还有你没看过的东西」。
//! * **身份不漂移**：条目 id 只由「列表键 + 条目稳定键」决定，与窗口偏移、
//!   滚动位置、屏幕坐标无关，否则读屏缓存会在翻窗时认错节点。
//!
//! 整份模块平台无关：调用方（`src/ui/a11y.rs`）负责把既有防剧透与分页状态
//! 翻译成 [`ListInput`]，这里只负责窗口裁剪、翻窗节点与集合元信息。

use super::diff::SemanticNode;
use super::ids::{key_from_str, kind, layer, NodeId, Work};
use accesskit::{Action, CustomAction, Live, Role};

/// 任意时刻最多暴露的可见条目数（硬上限）。
pub const MAX_WINDOW_ITEMS: usize = 24;

/// 一个窗口列表最多导出的节点数：容器 + ≤24 条目 + 上下两个翻窗节点。
pub const MAX_WINDOW_NODES: usize = MAX_WINDOW_ITEMS + 3;

/// 一条待投影的列表条目。
#[derive(Clone, Debug, PartialEq)]
pub struct RowInput {
    /// 条目稳定键（节点 id、日期、路线名……），与窗口偏移无关。
    pub key: String,
    /// 可访问名称。交互条目必须非空。
    pub label: String,
    /// 取值或摘要（日期、台词摘要、时长……）。
    pub value: String,
    /// 层级：0 路线、1 日期、2 场景。仅用于身份命名空间与朗读前缀。
    pub depth: u8,
    pub selected: Option<bool>,
    pub disabled: bool,
    pub bounds: Option<[f64; 4]>,
    pub actions: Vec<Action>,
    pub custom_actions: Vec<CustomAction>,
    /// 防剧透：`false` 的条目既不导出、也不计入集合总数。
    pub visible: bool,
}

/// 窗口列表的输入。
#[derive(Clone, Debug, PartialEq)]
pub struct ListInput {
    /// 列表稳定键（同一视图里可以有多张列表）。
    pub key: String,
    /// 列表可访问名称。
    pub label: String,
    /// 完整集合（已按防剧透过滤出可见性标记）。
    pub rows: Vec<RowInput>,
    /// 当前窗口首条可见条目的全局序号（0 起）。
    pub offset: usize,
    /// 列表的实时播报级别。分支选项必须是 `Live::Assertive`：玩家正在选分支，
    /// 错过就回不去了；普通大列表保持 `Live::Off`，避免刷屏。
    pub live: Live,
}

/// 窗口投影结果。
#[derive(Clone, Debug, PartialEq)]
pub struct WindowedList {
    pub nodes: Vec<SemanticNode>,
    pub container: NodeId,
    /// 窗口内第一条条目的节点 id（空列表为 `None`）。
    pub first: Option<NodeId>,
    /// 可见条目总数（隐藏条目不计入）。
    pub visible_total: usize,
    /// 本窗实际导出条目数。
    pub window_len: usize,
}

impl WindowedList {
    /// 导出节点数硬上限自检。
    pub fn within_budget(&self) -> bool {
        self.nodes.len() <= MAX_WINDOW_NODES && self.window_len <= MAX_WINDOW_ITEMS
    }
}

fn node_id(work: Work, view: u8, layer_slot: u8, kind_slot: u8, key: &str) -> NodeId {
    NodeId::new(work, view, layer_slot, kind_slot, key_from_str(key))
        .unwrap_or_else(|| NodeId::root(work))
}

/// 列表条目节点 id。
///
/// **唯一的构造入口**：`project_window` 与调用方的「节点 id → 既有动作」回传表
/// 必须共用这一套公式，否则读屏回传的 id 会对不上树里的节点。
/// 身份只由「列表键 + 层级 + 条目键」决定：翻窗、滚动、改窗口大小都不会漂移。
pub fn row_node_id(work: Work, view: u8, list_key: &str, depth: u8, row_key: &str) -> NodeId {
    node_id(
        work,
        view,
        layer::CONTENT,
        kind::LIST_ITEM,
        &format!("{list_key}/{depth}/{row_key}"),
    )
}

/// 翻窗节点 id。`forward == false` 是「上一窗」。
pub fn paging_node_id(work: Work, view: u8, list_key: &str, forward: bool) -> NodeId {
    node_id(
        work,
        view,
        layer::WINDOW,
        kind::WINDOW_MORE,
        &format!(
            "{list_key}/{}",
            if forward {
                "window-next"
            } else {
                "window-previous"
            }
        ),
    )
}

/// 窗口列表的**惰性**输入：只有窗口内的条目携带字符串。
///
/// 时间线有 6,700 个剧情节点。每帧投影都把全部条目的可访问名称克隆一遍，
/// 等于给一般玩家之外的无障碍模式白加一份与列表长度成正比的堆开销；
/// 这里只接收窗口内的 ≤24 条，可见性与真实总数由调用方从既有状态直接给出。
#[derive(Clone, Debug, PartialEq)]
pub struct WindowInput {
    /// 列表稳定键（同一视图里可以有多张列表）。
    pub key: String,
    /// 列表可访问名称。
    pub label: String,
    /// 可见条目总数（防剧透隐藏的不计入）。
    pub total: usize,
    /// `rows[0]` 在全局可见集合里的序号（0 起）。
    pub offset: usize,
    /// 窗口内条目，至多 [`MAX_WINDOW_ITEMS`] 条；超出部分被截断。
    pub rows: Vec<RowInput>,
    /// 列表的实时播报级别，语义同 [`ListInput::live`]。
    pub live: Live,
}

/// 把一个已经裁好的窗口投影成语义节点，并补上翻窗节点。
///
/// 集合元信息按**全局可见集合**上报：窗口内第 0 条的 `position_in_set`
/// 等于它在整张列表里的序号，`size_of_set` 等于可见总数。
pub fn project_window(work: Work, view: u8, input: &WindowInput) -> WindowedList {
    let total = input.total;
    let rows: &[RowInput] = if total == 0 {
        &[]
    } else {
        &input.rows[..input.rows.len().min(MAX_WINDOW_ITEMS)]
    };
    let offset = input.offset.min(total.saturating_sub(1));
    let end = offset.saturating_add(rows.len());

    let container = node_id(work, view, layer::STRUCTURE, kind::LIST, &input.key);
    let mut children = Vec::new();
    let mut nodes = Vec::new();

    let push_paging = |nodes: &mut Vec<SemanticNode>,
                           children: &mut Vec<NodeId>,
                           forward: bool,
                           enabled: bool| {
        if !enabled {
            return;
        }
        let id = paging_node_id(work, view, &input.key, forward);
        let mut node = SemanticNode::new(id, Role::Button);
        node.label = if forward { "下一窗" } else { "上一窗" }.to_owned();
        node.actions = vec![if forward {
            Action::ScrollDown
        } else {
            Action::ScrollUp
        }];
        children.push(id);
        nodes.push(node);
    };
    push_paging(&mut nodes, &mut children, false, offset > 0);

    let mut first = None;
    for (index, row) in rows.iter().enumerate() {
        let global = offset + index;
        let id = row_node_id(work, view, &input.key, row.depth, &row.key);
        let mut node = SemanticNode::new(id, Role::ListItem);
        node.label = row.label.clone();
        node.value = row.value.clone();
        node.selected = row.selected;
        node.disabled = row.disabled;
        node.bounds = row.bounds;
        node.actions = row.actions.clone();
        node.custom_actions = row.custom_actions.clone();
        node.position_in_set = Some(global);
        node.size_of_set = Some(total);
        if first.is_none() {
            first = Some(id);
        }
        children.push(id);
        nodes.push(node);
    }

    push_paging(&mut nodes, &mut children, true, end < total);

    let mut container_node = SemanticNode::new(container, Role::List);
    container_node.label = input.label.clone();
    container_node.live = input.live;
    container_node.children = children;
    container_node.size_of_set = Some(total);
    nodes.insert(0, container_node);

    WindowedList {
        nodes,
        container,
        first,
        visible_total: total,
        window_len: rows.len(),
    }
}

/// 把一张（可能上万条）的完整列表裁成 ≤24 项的窗口并补上翻窗节点。
///
/// 完整集合版本：调用方已经持有全部 [`RowInput`] 时用这个；UI 适配层每帧投影
/// 走 [`project_window`]，只为窗口内的条目构造字符串。
pub fn project_list(work: Work, view: u8, input: &ListInput) -> WindowedList {
    // 防剧透：隐藏条目既不导出也不计数。
    let visible: Vec<&RowInput> = input.rows.iter().filter(|row| row.visible).collect();
    let total = visible.len();
    let offset = if total == 0 { 0 } else { input.offset.min(total - 1) };
    let end = offset.saturating_add(MAX_WINDOW_ITEMS).min(total);
    project_window(
        work,
        view,
        &WindowInput {
            key: input.key.clone(),
            label: input.label.clone(),
            total,
            offset,
            rows: visible[offset..end]
                .iter()
                .map(|row| (*row).clone())
                .collect(),
            live: input.live,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::ids::view;

    fn rows(count: usize) -> Vec<RowInput> {
        (0..count)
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
            .collect()
    }

    fn list(rows: Vec<RowInput>, offset: usize) -> ListInput {
        ListInput {
            key: "timeline-scenes".into(),
            label: "场景列表".into(),
            rows,
            offset,
            live: Live::Off,
        }
    }

    #[test]
    fn a_6700_node_timeline_never_exports_more_than_a_window() {
        let projected = project_list(Work::Main, view::TIMELINE, &list(rows(6_700), 0));
        assert_eq!(projected.visible_total, 6_700);
        assert_eq!(projected.window_len, MAX_WINDOW_ITEMS);
        assert!(projected.within_budget(), "导出节点数超预算");
        // 容器 + 24 条目 + 底部翻窗（顶部没有上一窗）。
        assert_eq!(projected.nodes.len(), 1 + MAX_WINDOW_ITEMS + 1);
        let items = projected
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .count();
        assert_eq!(items, MAX_WINDOW_ITEMS);
    }

    #[test]
    fn positions_are_global_even_inside_a_scrolled_window() {
        let projected = project_list(Work::Main, view::TIMELINE, &list(rows(6_700), 5_000));
        let items: Vec<&SemanticNode> = projected
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .collect();
        assert_eq!(items.len(), MAX_WINDOW_ITEMS);
        assert_eq!(items[0].position_in_set, Some(5_000), "窗口内第 0 条是全局第 5000 条");
        assert_eq!(items[0].size_of_set, Some(6_700), "集合总数是真实总数");
        assert_eq!(items[MAX_WINDOW_ITEMS - 1].position_in_set, Some(5_023));
        // 顶/底都有翻窗节点。
        let paging = projected
            .nodes
            .iter()
            .filter(|node| node.id.layer() == layer::WINDOW)
            .count();
        assert_eq!(paging, 2);
    }

    #[test]
    fn hidden_rows_are_neither_exported_nor_counted() {
        let mut all = rows(100);
        for row in all.iter_mut().take(40) {
            row.visible = false;
        }
        let projected = project_list(Work::Main, view::TIMELINE, &list(all, 0));
        assert_eq!(projected.visible_total, 60, "防剧透隐藏的条目不计入集合总数");
        let items: Vec<&SemanticNode> = projected
            .nodes
            .iter()
            .filter(|node| node.role == Role::ListItem)
            .collect();
        // 窗口从第一条可见条目开始：前 40 条被防剧透隐藏，一条都不能出现。
        assert_eq!(items[0].label, "场景 40");
        for node in &items {
            let index: usize = node.label.trim_start_matches("场景 ").parse().unwrap();
            assert!(index >= 40, "隐藏条目不得出现在语义树里：{}", node.label);
        }
        assert_eq!(items[0].position_in_set, Some(0));
        assert_eq!(items[0].size_of_set, Some(60));
    }

    #[test]
    fn paging_nodes_only_appear_when_there_is_more_to_reach() {
        let head = project_list(Work::Main, view::HISTORY, &list(rows(10), 0));
        assert_eq!(
            head.nodes
                .iter()
                .filter(|node| node.id.layer() == layer::WINDOW)
                .count(),
            0,
            "整张列表都在窗口里：不该出现翻窗节点"
        );
        let middle = project_list(Work::Main, view::HISTORY, &list(rows(100), 24));
        let paging: Vec<&SemanticNode> = middle
            .nodes
            .iter()
            .filter(|node| node.id.layer() == layer::WINDOW)
            .collect();
        assert_eq!(paging.len(), 2);
        assert_eq!(paging[0].label, "上一窗");
        assert_eq!(paging[0].actions, vec![Action::ScrollUp]);
        assert_eq!(paging[1].label, "下一窗");
        assert_eq!(paging[1].actions, vec![Action::ScrollDown]);
    }

    #[test]
    fn an_out_of_range_offset_clamps_instead_of_panicking() {
        let projected = project_list(Work::Main, view::MUSIC_ROOM, &list(rows(30), 9_999));
        assert_eq!(projected.window_len, 1, "偏移越界时停在最后一条");
        let empty = project_list(Work::Main, view::MUSIC_ROOM, &list(Vec::new(), 5));
        assert_eq!(empty.visible_total, 0);
        assert_eq!(empty.window_len, 0);
        assert!(empty.first.is_none());
        assert_eq!(empty.nodes.len(), 1, "空列表只剩容器节点");
    }

    #[test]
    fn ids_never_drift_when_the_window_scrolls() {
        let all = rows(200);
        let first = project_list(Work::Main, view::TIMELINE, &list(all.clone(), 0));
        let later = project_list(Work::Main, view::TIMELINE, &list(all, 100));
        let ids = |projected: &WindowedList| -> Vec<NodeId> {
            projected
                .nodes
                .iter()
                .filter(|node| node.role == Role::ListItem)
                .map(|node| node.id)
                .collect()
        };
        let before = ids(&first);
        let after = ids(&later);
        assert_eq!(before.len(), MAX_WINDOW_ITEMS);
        assert_eq!(after.len(), MAX_WINDOW_ITEMS);
        // 窗口整体右移 100 条，前后窗口没有交集，但同一条目在任何偏移下 id 恒定：
        // 这里验证的是「同一偏移下重复投影 id 不变」与「窗口之间 id 不冲突」。
        for id in &before {
            assert!(!after.contains(id), "不同条目不得共用 id");
        }
        let again = project_list(Work::Main, view::TIMELINE, &list(rows(200), 100));
        assert_eq!(ids(&again), after, "同一状态重复投影必须得到同一批 id");
    }

    #[test]
    fn a_different_work_never_shares_row_ids() {
        let main = project_list(Work::Main, view::TIMELINE, &list(rows(5), 0));
        let tomoyo = project_list(Work::TomoyoAfter, view::TIMELINE, &list(rows(5), 0));
        for node in &main.nodes {
            assert!(
                !tomoyo.nodes.iter().any(|other| other.id == node.id),
                "追加篇章必须与本篇天然隔离"
            );
        }
    }
}