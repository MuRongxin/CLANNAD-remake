//! 确定性 64-bit `NodeId` 位段编码：`[work:4][view:8][layer:4][kind:8][key:40]`。
//!
//! 节点身份不能依赖运行时状态（内存地址、随机哈希种子、时间），否则读屏缓存、
//! 脏检测与平台适配层会在两次构建之间漂移。这里只用位运算和 FNV-1a，
//! 同一组输入永远得到同一个 id。
//!
//! | 位段 | 宽度 | 含义 |
//! | --- | --- | --- |
//! | `work` | 4 | 作品：本篇与追加篇章的节点永不共用身份 |
//! | `view` | 8 | 视图：`ui::View` 的 22 个页面、无障碍面板与启动向导 |
//! | `layer` | 4 | 层：根、结构、正文、控件、门控播报、模态、翻窗、浮层 |
//! | `kind` | 8 | 种类：静态正文、播报器、按钮、列表项…… |
//! | `key` | 40 | 键：页内稳定键，字符串取 FNV-1a 或直接用序号 |
//!
//! **编号只增不改**：已发布的 `view` / `layer` / `kind` 数值与作品槽位永远不能
//! 重新编号，否则跨版本的读屏缓存与盲文点显器会认错节点。

use accesskit::NodeId as PlatformNodeId;
use std::fmt;

/// 位段宽度（bit）。
pub const WORK_BITS: u32 = 4;
pub const VIEW_BITS: u32 = 8;
pub const LAYER_BITS: u32 = 4;
pub const KIND_BITS: u32 = 8;
pub const KEY_BITS: u32 = 40;

const fn mask(bits: u32) -> u64 {
    (1u64 << bits) - 1
}

pub const WORK_MASK: u64 = mask(WORK_BITS);
pub const VIEW_MASK: u64 = mask(VIEW_BITS);
pub const LAYER_MASK: u64 = mask(LAYER_BITS);
pub const KIND_MASK: u64 = mask(KIND_BITS);
pub const KEY_MASK: u64 = mask(KEY_BITS);

const WORK_SHIFT: u32 = KEY_BITS + KIND_BITS + LAYER_BITS + VIEW_BITS;
const VIEW_SHIFT: u32 = KEY_BITS + KIND_BITS + LAYER_BITS;
const LAYER_SHIFT: u32 = KEY_BITS + KIND_BITS;
const KIND_SHIFT: u32 = KEY_BITS;

// 位段宽度加起来必须正好 64 位，否则高位会溢进相邻位段。
const _: () = assert!(WORK_SHIFT + WORK_BITS == u64::BITS);
const _: () = assert!(VIEW_SHIFT + VIEW_BITS == WORK_SHIFT);
const _: () = assert!(LAYER_SHIFT + LAYER_BITS == VIEW_SHIFT);
const _: () = assert!(KIND_SHIFT + KIND_BITS == LAYER_SHIFT);

/// 作品槽位。追加篇章与本篇的节点 id 天然隔离，切换作品不会串状态。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
#[repr(u8)]
pub enum Work {
    Main = 0,
    TomoyoAfter = 1,
    Hikari = 2,
}

impl Work {
    pub const ALL: [Self; 3] = [Self::Main, Self::TomoyoAfter, Self::Hikari];

    pub const fn slot(self) -> u8 {
        self as u8
    }

    pub fn from_slot(slot: u8) -> Option<Self> {
        match slot {
            0 => Some(Self::Main),
            1 => Some(Self::TomoyoAfter),
            2 => Some(Self::Hikari),
            _ => None,
        }
    }
}

/// 视图槽位。数值只增不改。
pub mod view {
    pub const TITLE: u8 = 0;
    pub const PLAY: u8 = 1;
    pub const PAUSE: u8 = 2;
    pub const TITLE_CONFIRM: u8 = 3;
    pub const SAVE: u8 = 4;
    pub const LOAD: u8 = 5;
    pub const HISTORY: u8 = 6;
    pub const SETTINGS: u8 = 7;
    pub const FONTS: u8 = 8;
    pub const SCENES: u8 = 9;
    pub const END: u8 = 10;
    pub const CREDITS: u8 = 11;
    pub const EXTRAS: u8 = 12;
    pub const MUSIC_ROOM: u8 = 13;
    pub const CG_GALLERY: u8 = 14;
    pub const ACHIEVEMENTS: u8 = 15;
    pub const TIMELINE: u8 = 16;
    pub const BOOK_TIMELINE: u8 = 17;
    pub const BOOK_GALLERY: u8 = 18;
    pub const QUIT_CONFIRM: u8 = 19;
    pub const CONTINUE: u8 = 20;
    pub const LEGACY_IMPORT: u8 = 21;
    /// 新增的单层扁平无障碍面板（`View::Accessibility`）。
    pub const ACCESSIBILITY: u8 = 22;
    /// 首次启动的原版目录向导。
    pub const AUDIO_SETUP: u8 = 23;
    /// 确认弹窗层。
    pub const CONFIRM: u8 = 24;
    /// 窗口根：不属于任何视图。
    pub const WINDOW: u8 = 31;
}

/// 层槽位。数值只增不改。
pub mod layer {
    pub const ROOT: u8 = 0;
    pub const STRUCTURE: u8 = 1;
    pub const CONTENT: u8 = 2;
    pub const CONTROL: u8 = 3;
    /// 门控实时播报节点（`LIVE_ANNOUNCER`）。
    pub const LIVE: u8 = 4;
    pub const MODAL: u8 = 5;
    /// 大列表的翻窗动作节点。
    pub const WINDOW: u8 = 6;
    pub const OVERLAY: u8 = 7;
}

/// 节点种类。数值只增不改。
pub mod kind {
    pub const ROOT: u8 = 0;
    /// 静态完整正文：抗打字机抖动，不带 LiveRegion。
    pub const DIALOGUE_STATIC: u8 = 1;
    /// 门控播报器：只在 `NarrationCoordinator` 决定的时刻写入。
    pub const LIVE_ANNOUNCER: u8 = 2;
    pub const LABEL: u8 = 3;
    pub const BUTTON: u8 = 4;
    pub const LIST: u8 = 5;
    pub const LIST_ITEM: u8 = 6;
    pub const CHOICE: u8 = 7;
    pub const SLIDER: u8 = 8;
    pub const SWITCH: u8 = 9;
    pub const TAB: u8 = 10;
    pub const DIALOG: u8 = 11;
    pub const STATUS: u8 = 12;
    /// 大列表的翻窗动作（「上一窗 / 下一窗」）。
    pub const WINDOW_MORE: u8 = 13;
    pub const IMAGE: u8 = 14;
    pub const PROGRESS: u8 = 15;
    pub const PANEL_ROW: u8 = 16;
}

pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
pub const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// 增量 FNV-1a：脏检测与节点键共用同一套确定性哈希。
#[derive(Clone, Copy)]
pub struct Fnv(u64);

impl Fnv {
    pub const fn new() -> Self {
        Self(FNV_OFFSET)
    }

    pub fn bytes(mut self, bytes: &[u8]) -> Self {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(FNV_PRIME);
        }
        self
    }

    pub fn u64(self, value: u64) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    pub fn f64(self, value: f64) -> Self {
        self.bytes(&value.to_bits().to_le_bytes())
    }

    /// 先写长度再写内容，避免 `("ab","c")` 与 `("a","bc")` 撞成同一个指纹。
    pub fn str(self, value: &str) -> Self {
        self.u64(value.len() as u64).bytes(value.as_bytes())
    }

    pub const fn finish(self) -> u64 {
        self.0
    }
}

impl Default for Fnv {
    fn default() -> Self {
        Self::new()
    }
}

pub fn fnv1a64(bytes: &[u8]) -> u64 {
    Fnv::new().bytes(bytes).finish()
}

/// 字符串键：FNV-1a 截断到 40 位。
pub fn key_from_str(text: &str) -> u64 {
    fnv1a64(text.as_bytes()) & KEY_MASK
}

/// 序号键。超过 40 位时返回 `None`，绝不静默截断。
pub fn key_from_index(index: u64) -> Option<u64> {
    (index <= KEY_MASK).then_some(index)
}

/// 语义树里的稳定节点身份。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(u64);

impl NodeId {
    /// 任一位段越界都返回 `None`：静默截断会让两个不同节点共用身份，
    /// 读屏会把它们当成同一个控件。
    pub fn new(work: Work, view: u8, layer: u8, kind: u8, key: u64) -> Option<Self> {
        if u64::from(view) > VIEW_MASK
            || u64::from(layer) > LAYER_MASK
            || u64::from(kind) > KIND_MASK
            || key > KEY_MASK
        {
            return None;
        }
        Some(Self(
            (u64::from(work.slot()) << WORK_SHIFT)
                | (u64::from(view) << VIEW_SHIFT)
                | (u64::from(layer) << LAYER_SHIFT)
                | (u64::from(kind) << KIND_SHIFT)
                | key,
        ))
    }

    /// 窗口根节点：窗口视图、根层、根种类、无键。
    pub const fn root(work: Work) -> Self {
        Self((work.slot() as u64) << WORK_SHIFT | (view::WINDOW as u64) << VIEW_SHIFT)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }

    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// 未知槽位（例如来自其他实现的 id）解码为 `None`。
    pub fn work(self) -> Option<Work> {
        Work::from_slot(((self.0 >> WORK_SHIFT) & WORK_MASK) as u8)
    }

    pub const fn view(self) -> u8 {
        ((self.0 >> VIEW_SHIFT) & VIEW_MASK) as u8
    }

    pub const fn layer(self) -> u8 {
        ((self.0 >> LAYER_SHIFT) & LAYER_MASK) as u8
    }

    pub const fn kind(self) -> u8 {
        ((self.0 >> KIND_SHIFT) & KIND_MASK) as u8
    }

    pub const fn key(self) -> u64 {
        self.0 & KEY_MASK
    }

    pub const fn platform(self) -> PlatformNodeId {
        PlatformNodeId(self.0)
    }

    pub const fn from_platform(id: PlatformNodeId) -> Self {
        Self(id.0)
    }
}

impl From<NodeId> for PlatformNodeId {
    fn from(id: NodeId) -> Self {
        id.platform()
    }
}

impl From<PlatformNodeId> for NodeId {
    fn from(id: PlatformNodeId) -> Self {
        Self::from_platform(id)
    }
}

impl fmt::Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NodeId")
            .field("raw", &self.0)
            .field("work", &self.work())
            .field("view", &self.view())
            .field("layer", &self.layer())
            .field("kind", &self.kind())
            .field("key", &self.key())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_keys_match_the_published_fnv1a_values() {
        assert_eq!(fnv1a64(b"save-slot-3"), 14_166_788_609_419_108_171);
        assert_eq!(key_from_str("dialogue"), 351_183_946_899);
        assert_eq!(key_from_str("CLANNAD"), 842_095_684_404);
        assert_eq!(key_from_str(""), 981_469_373_221);
    }

    #[test]
    fn encoded_ids_match_the_published_values_and_survive_a_round_trip() {
        let node = NodeId::new(
            Work::Main,
            view::PLAY,
            layer::CONTENT,
            kind::DIALOGUE_STATIC,
            key_from_str("dialogue"),
        )
        .unwrap();
        assert_eq!(node.raw(), 5_068_000_276_366_483);
        assert_eq!(node.work(), Some(Work::Main));
        assert_eq!(node.view(), view::PLAY);
        assert_eq!(node.layer(), layer::CONTENT);
        assert_eq!(node.kind(), kind::DIALOGUE_STATIC);
        assert_eq!(node.key(), 351_183_946_899);
        assert_eq!(NodeId::from_platform(node.platform()), node);
        assert_eq!(PlatformNodeId::from(node).0, node.raw());
    }

    #[test]
    fn the_same_node_in_another_work_never_shares_an_id() {
        let key = key_from_str("dialogue");
        let main = NodeId::new(Work::Main, view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, key)
            .unwrap();
        let tomoyo =
            NodeId::new(Work::TomoyoAfter, view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, key)
                .unwrap();
        assert_eq!(tomoyo.raw(), 1_157_989_504_883_213_459);
        assert_ne!(main, tomoyo);
        assert_eq!(main.work(), Some(Work::Main));
        assert_eq!(tomoyo.work(), Some(Work::TomoyoAfter));
        // 第三个作品槽位同理：位段只在最高 4 位上变化。
        let hikari =
            NodeId::new(Work::Hikari, view::PLAY, layer::CONTENT, kind::DIALOGUE_STATIC, key)
                .unwrap();
        assert_eq!(hikari.raw(), 2_310_911_009_490_060_435);
        assert_ne!(hikari, main);
        assert_ne!(hikari, tomoyo);
        // 作品位段之外的一切都保持一致，隔离只发生在作品维度。
        assert_eq!(
            (tomoyo.view(), tomoyo.layer(), tomoyo.kind(), tomoyo.key()),
            (main.view(), main.layer(), main.kind(), main.key())
        );
    }

    #[test]
    fn ids_are_deterministic_and_independent_of_call_order() {
        let build = || {
            NodeId::new(
                Work::Hikari,
                view::ACCESSIBILITY,
                layer::CONTROL,
                kind::PANEL_ROW,
                key_from_index(3).unwrap(),
            )
            .unwrap()
        };
        let first = build();
        for _ in 0..64 {
            assert_eq!(build(), first);
        }
        assert_eq!(first.raw(), 99_941_208_918_327_299 + (2u64 << WORK_SHIFT));
        // 先算别的节点再算回来，身份不变。
        let _ = NodeId::new(Work::Main, view::TITLE, layer::ROOT, kind::ROOT, 0).unwrap();
        assert_eq!(build(), first);
    }

    #[test]
    fn out_of_range_segments_are_rejected_instead_of_truncated() {
        assert!(
            NodeId::new(Work::Main, view::PLAY, LAYER_MASK as u8 + 1, kind::LABEL, 0)
                .is_none()
        );
        assert!(
            NodeId::new(Work::Main, view::PLAY, layer::CONTENT, kind::LABEL, KEY_MASK + 1).is_none()
        );
        assert!(key_from_index(KEY_MASK + 1).is_none());
        assert_eq!(key_from_index(KEY_MASK), Some(KEY_MASK));
        assert_eq!(key_from_index(0), Some(0));
    }

    #[test]
    fn segment_masks_and_numbering_never_drift() {
        assert_eq!(WORK_MASK, 0xF);
        assert_eq!(VIEW_MASK, 0xFF);
        assert_eq!(LAYER_MASK, 0xF);
        assert_eq!(KIND_MASK, 0xFF);
        assert_eq!(KEY_MASK, 0xFF_FFFF_FFFF);
        // 编号只增不改：重新编号会让跨版本读屏缓存认错节点。
        assert_eq!(
            [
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
            ],
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24]
        );
        assert_eq!(view::WINDOW, 31);
        assert_eq!(
            [
                layer::ROOT,
                layer::STRUCTURE,
                layer::CONTENT,
                layer::CONTROL,
                layer::LIVE,
                layer::MODAL,
                layer::WINDOW,
                layer::OVERLAY
            ],
            [0, 1, 2, 3, 4, 5, 6, 7]
        );
        assert_eq!(kind::DIALOGUE_STATIC, 1);
        assert_eq!(kind::LIVE_ANNOUNCER, 2);
        assert_eq!(kind::WINDOW_MORE, 13);
        assert_eq!(kind::PANEL_ROW, 16);
    }

    #[test]
    fn unknown_work_slots_decode_to_none() {
        assert_eq!(Work::from_slot(3), None);
        assert_eq!(Work::from_slot(15), None);
        assert_eq!(Work::from_slot(2), Some(Work::Hikari));
        let forged = NodeId::from_raw(3u64 << WORK_SHIFT);
        assert_eq!(forged.work(), None);
        assert_eq!(forged.view(), 0);
    }

    #[test]
    fn the_root_node_carries_the_window_view_and_no_key() {
        let root = NodeId::root(Work::Main);
        assert_eq!(root.work(), Some(Work::Main));
        assert_eq!(root.view(), view::WINDOW);
        assert_eq!(root.layer(), layer::ROOT);
        assert_eq!(root.kind(), kind::ROOT);
        assert_eq!(root.key(), 0);
        assert_ne!(root, NodeId::root(Work::TomoyoAfter));
        assert_eq!(
            NodeId::new(Work::Main, view::WINDOW, layer::ROOT, kind::ROOT, 0),
            Some(root)
        );
    }

    #[test]
    fn incremental_fingerprints_separate_adjacent_strings() {
        let left = Fnv::new().str("ab").str("c").finish();
        let right = Fnv::new().str("a").str("bc").finish();
        assert_ne!(left, right);
        assert_eq!(Fnv::new().str("ab").str("c").finish(), left);
    }
}
