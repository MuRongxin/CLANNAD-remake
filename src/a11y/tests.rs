//! 跨模块集成测试与「休眠态零分配」断言。
//!
//! 零分配用线程内的计数分配器实测：只有本线程在闭包执行期间触发的堆分配才计数，
//! 因此 `cargo test` 并行跑其他用例不会干扰结果。

use super::*;
use crate::settings::AccessibilitySettings;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct CountingAllocator;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

fn note_allocation() {
    // const 初始化的 thread_local 不分配、不注册析构，因此在分配器内部访问是安全的。
    let _ = ARMED.try_with(|armed| {
        if armed.get() {
            let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
        }
    });
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_allocation();
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

struct Disarm;

impl Drop for Disarm {
    fn drop(&mut self) {
        let _ = ARMED.try_with(|armed| armed.set(false));
    }
}

/// 统计闭包执行期间**本线程**的堆分配次数。
pub(crate) fn allocations_during<R>(f: impl FnOnce() -> R) -> (usize, R) {
    let _ = ALLOCATIONS.try_with(|count| count.set(0));
    let _ = ARMED.try_with(|armed| armed.set(true));
    let _disarm = Disarm;
    let result = f();
    let count = ALLOCATIONS.try_with(Cell::get).unwrap_or(usize::MAX);
    (count, result)
}

fn line_node(key: u64) -> NodeId {
    NodeId::new(
        Work::Main,
        ids::view::PLAY,
        ids::layer::CONTENT,
        ids::kind::DIALOGUE_STATIC,
        key,
    )
    .unwrap()
}

#[test]
fn a_dormant_runtime_never_allocates_and_never_reacts() {
    let settings = AccessibilitySettings::default();
    let (count, mut runtime) = allocations_during(|| A11yRuntime::new(settings));
    assert_eq!(count, 0, "构造休眠态运行时不应分配堆内存");

    let node = line_node(1);
    let root = NodeId::root(Work::Main);
    let (count, ()) = allocations_during(|| {
        assert!(!runtime.a11y_active());
        assert!(runtime.is_inert());
        assert_eq!(runtime.update_if_active(|_| ()), None);
        assert!(runtime.narration_mut().is_none());
        assert!(runtime.panel_mut().is_none());
        runtime.push_action(A11yAction::StatusReport);
        assert!(runtime.take_actions().is_empty());
        for key in [
            ShortcutKey::R,
            ShortcutKey::V,
            ShortcutKey::I,
            ShortcutKey::B,
            ShortcutKey::A,
            ShortcutKey::ShiftV,
            ShortcutKey::ShiftS,
        ] {
            assert_eq!(
                runtime.shortcut(
                    key,
                    KeyContext {
                        reading: true,
                        ..KeyContext::default()
                    }
                ),
                None,
                "休眠态下 {key:?} 必须毫无反应"
            );
        }
        // 休眠态只保留极低误触率的组合键：一步直开面板。
        assert_eq!(
            runtime.shortcut(ShortcutKey::ShiftA, KeyContext::default()),
            Some(A11yAction::OpenPanel)
        );
        assert!(runtime.enter_line(0, LineInput::unvoiced(node, "", "")).is_empty());
        assert!(runtime.tick(1_000).is_empty());
        runtime.voice_started();
        assert!(runtime.voice_finished(2_000).is_empty());
        assert!(runtime.speak_now(3_000).is_empty());
        assert!(runtime.finished(4_000, 1).is_empty());
        runtime.cancel();
        assert_eq!(runtime.request_earcon(Earcon::Focus, 0), None);
        assert!(!runtime.line_changed(node, ""));
        assert!(runtime.project(root, root, &[]).is_none());
        assert_eq!(runtime.narration_flag(), (0, false));
        runtime.sync_settings(settings);
        runtime.set_work(Work::TomoyoAfter);
        runtime.deactivate();
        assert!(runtime.is_inert());
    });
    assert_eq!(count, 0, "休眠态下整条链路都不应分配堆内存");
}

#[test]
fn the_first_activation_hint_is_spoken_once() {
    let mut runtime = A11yRuntime::new(AccessibilitySettings::default());
    let hint = runtime.activate(0, Activation::ScreenReaderDetected);
    assert_eq!(
        hint.as_ref().map(|announcement| announcement.kind),
        Some(AnnouncementKind::Guidance)
    );
    assert_eq!(
        hint.as_ref().map(|announcement| announcement.text.as_str()),
        Some(FIRST_ACTIVATION_HINT)
    );
    assert!(runtime.a11y_active());
    assert!(runtime.narration_mut().is_some());
    // 同一进程内不再重复。
    assert!(runtime.activate(10, Activation::ScreenReaderDetected).is_none());
    // 播报状态随配置落盘：下一次启动用同一份配置新建运行时，不再重复。
    assert!(runtime.hint_spoken());
    assert!(runtime.settings().hint_spoken);
    let mut next_launch = A11yRuntime::new(runtime.settings());
    assert!(next_launch.activate(0, Activation::ScreenReaderDetected).is_none());
    // 一份旧配置也不能把已经播过的指引重新打开。
    let mut runtime = A11yRuntime::new(AccessibilitySettings::default());
    assert!(runtime.activate(0, Activation::ScreenReaderDetected).is_some());
    runtime.sync_settings(AccessibilitySettings::default());
    assert!(runtime.hint_spoken());
    assert!(runtime.activate(10, Activation::ScreenReaderDetected).is_none());
    // 手动开启内置自发声不播指引。
    let mut runtime = A11yRuntime::new(AccessibilitySettings::default());
    assert!(runtime.activate(0, Activation::SelfVoicing).is_none());
    assert!(runtime.a11y_active());
}

#[test]
fn queued_actions_are_bounded_deduplicated_and_dropped_on_deactivate() {
    let mut runtime = A11yRuntime::new(AccessibilitySettings::default());
    runtime.push_action(A11yAction::QuickSave);
    assert!(runtime.take_actions().is_empty(), "休眠态不回传动作");
    runtime.activate(0, Activation::SelfVoicing);
    for _ in 0..4 {
        runtime.push_action(A11yAction::QuickSave);
    }
    assert_eq!(runtime.take_actions(), vec![A11yAction::QuickSave], "连点去重");
    for index in 0..(MAX_PENDING_ACTIONS + 4) {
        runtime.push_action(if index % 2 == 0 {
            A11yAction::StatusReport
        } else {
            A11yAction::OpenHistory
        });
    }
    assert_eq!(runtime.take_actions().len(), MAX_PENDING_ACTIONS, "队列有上限");
    runtime.push_action(A11yAction::ToggleAuto);
    runtime.deactivate();
    assert!(runtime.take_actions().is_empty());
    assert!(runtime.is_inert());
}

#[test]
fn shortcuts_only_leak_after_activation() {
    let mut runtime = A11yRuntime::new(AccessibilitySettings::default());
    let reading = KeyContext {
        reading: true,
        ..KeyContext::default()
    };
    assert_eq!(runtime.shortcut(ShortcutKey::R, reading), None);
    runtime.activate(0, Activation::SelfVoicing);
    assert_eq!(
        runtime.shortcut(ShortcutKey::R, reading),
        Some(A11yAction::SpeakTranslation)
    );
    assert_eq!(
        runtime.shortcut(ShortcutKey::V, reading),
        Some(A11yAction::ReplayVoice)
    );
    assert_eq!(
        runtime.shortcut(ShortcutKey::I, reading),
        Some(A11yAction::StatusReport)
    );
    assert_eq!(
        runtime.shortcut(ShortcutKey::B, reading),
        Some(A11yAction::OpenHistory)
    );
    assert_eq!(
        runtime.shortcut(ShortcutKey::A, reading),
        Some(A11yAction::ToggleAuto)
    );
    assert_eq!(
        runtime.shortcut(ShortcutKey::ShiftV, reading),
        Some(A11yAction::CycleOutputMode)
    );
    assert_eq!(
        runtime.shortcut(ShortcutKey::ShiftS, reading),
        Some(A11yAction::CycleSpeechPolicy)
    );
    // 面板内 R 是防锁死重置，其余单字母不与面板行抢键。
    let in_panel = KeyContext {
        in_panel: true,
        ..KeyContext::default()
    };
    assert_eq!(
        runtime.shortcut(ShortcutKey::R, in_panel),
        Some(A11yAction::ResetPanelDefaults)
    );
    assert_eq!(runtime.shortcut(ShortcutKey::V, in_panel), None);
    // 文本输入态一律让路。
    let typing = KeyContext {
        text_input: true,
        reading: true,
        ..KeyContext::default()
    };
    assert_eq!(runtime.shortcut(ShortcutKey::ShiftA, typing), None);
    assert_eq!(runtime.shortcut(ShortcutKey::R, typing), None);
    // 回到休眠态后单字母再次失效。
    runtime.deactivate();
    assert_eq!(runtime.shortcut(ShortcutKey::R, reading), None);
    assert_eq!(
        runtime.shortcut(ShortcutKey::ShiftA, reading),
        Some(A11yAction::OpenPanel)
    );
}

#[test]
fn an_active_runtime_publishes_a_line_once_and_holds_the_narration_flag() {
    let mut runtime = A11yRuntime::new(AccessibilitySettings::default());
    assert!(runtime.activate(0, Activation::SelfVoicing).is_none());
    let root = NodeId::root(Work::Main);
    let line = line_node(1);
    let announcer = NodeId::new(
        Work::Main,
        ids::view::PLAY,
        ids::layer::LIVE,
        ids::kind::LIVE_ANNOUNCER,
        0,
    )
    .unwrap();
    let mut root_node = SemanticNode::new(root, accesskit::Role::Window);
    root_node.children = vec![line, announcer];
    let mut announcer_node = SemanticNode::new(announcer, accesskit::Role::Status);
    announcer_node.live = accesskit::Live::Polite;
    let text = "樱花坡道上的相遇。";
    let nodes = vec![root_node, dialogue_static(line, text), announcer_node];
    assert!(runtime.project(root, root, &nodes).is_some());
    assert!(runtime.project(root, root, &nodes).is_none(), "打字机推进不刷屏");
    assert!(runtime.line_changed(line, text));
    assert!(!runtime.line_changed(line, text), "同一节点的同一份正文只算一次");

    // 朗读：占用标志全程为真，旧代际回调不得清掉它。
    let out = runtime.enter_line(0, LineInput::unvoiced(line, "冈崎朋也", text));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "冈崎朋也：樱花坡道上的相遇。");
    let (generation, narrating) = runtime.narration_flag();
    assert_eq!(generation, out[0].generation);
    assert!(narrating);
    assert!(runtime.finished(10, generation - 1).is_empty(), "旧代际回调被丢弃");
    assert!(runtime.narration_flag().1, "旧回调不能清掉当前占用");
    assert!(runtime.finished(20, generation).is_empty());
    assert!(!runtime.narration_flag().1);
}

#[test]
fn deactivating_returns_the_runtime_to_a_dormant_state() {
    let mut runtime = A11yRuntime::new(AccessibilitySettings::default());
    runtime.activate(0, Activation::SelfVoicing);
    runtime.push_action(A11yAction::QuickSave);
    runtime.enter_line(0, LineInput::unvoiced(NodeId::root(Work::Main), "", "一句。"));
    assert!(!runtime.is_inert());
    runtime.deactivate();
    assert!(runtime.is_inert());
    assert!(runtime.take_actions().is_empty());
    assert!(!runtime.narration_flag().1);
    assert!(runtime.narration_mut().is_none());
}
