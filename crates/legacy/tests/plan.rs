//! Plan-level tests: selection parsing, conflicts and skip reasons.
//!
//! These use synthetic snapshots so they never need an installation.

use clannad_legacy::plan::{self, Conflict, Selection};
use clannad_legacy::slot::Slot;
use clannad_legacy::{Source, Snapshot};
use std::collections::BTreeSet;

fn slot(scene: &str, line: u32) -> Slot {
    let mut local = vec![0i32; 2000];
    local[1109] = 4; // April
    local[1110] = 15;
    local[1111] = 2;
    Slot {
        scene: scene.to_string(),
        line,
        local,
    }
}

fn snapshot(slots: Vec<(u32, Slot)>) -> Snapshot {
    Snapshot {
        source: Source {
            root: Default::default(),
            save_dir: Default::default(),
            mask: [0u8; 256],
        },
        // A real global carries 2000 flags, 1000 CG and 51 BGM entries.
        global: clannad_legacy::global::Global {
            g: vec![0; 2000],
            cg: vec![0; 1000],
            bgm: vec![0; 51],
            names: Vec::new(),
        },
        slots,
        unreadable_slots: Vec::new(),
        read_flags: None,
        cg_entries: Vec::new(),
        steam: None,
    }
}

#[test]
fn legacy20_selection_parses_all_single_and_range() {
    assert!(matches!(Selection::parse("").unwrap(), Selection::All));
    assert!(matches!(Selection::parse("all").unwrap(), Selection::All));
    assert!(matches!(Selection::parse("7").unwrap(), Selection::One(7)));
    assert!(matches!(
        Selection::parse("3-17").unwrap(),
        Selection::Range(3, 17)
    ));
    assert!(Selection::parse("9-3").is_err());
    assert!(Selection::parse("abc").is_err());

    let range = Selection::Range(3, 17);
    assert!(!range.includes(2));
    assert!(range.includes(3));
    assert!(range.includes(17));
    assert!(!range.includes(18));
    assert!(Selection::All.includes(9_999));
}

#[test]
fn legacy21_plan_maps_slots_and_marks_line_adjusted_bookmarks() {
    let snap = snapshot(vec![(0, slot("seen3415", 130)), (1, slot("seen3415", 320))]);
    let plan = plan::build(&snap, &Selection::All, Conflict::Skip, &BTreeSet::new()).unwrap();
    assert_eq!(plan.slots.len(), 2);

    let exact = &plan.slots[0];
    assert_eq!(exact.node_id.as_deref(), Some("chapter2.ryou.02002430"));
    assert!(!exact.line_adjusted);
    assert_eq!(exact.target_slot, 1);
    assert_eq!(exact.day, Some(415));

    let shifted = &plan.slots[1];
    assert!(shifted.line_adjusted, "line 320 must fall forward");
    assert_eq!(shifted.node_id.as_deref(), Some("chapter2.ryou.02003070"));
    assert_eq!(shifted.target_slot, 2);
}

#[test]
fn legacy22_selection_limits_which_slots_are_planned() {
    let snap = snapshot(vec![
        (0, slot("seen3415", 130)),
        (1, slot("seen3415", 320)),
        (2, slot("seen3415", 130)),
    ]);
    let only = plan::build(
        &snap,
        &Selection::One(1),
        Conflict::Skip,
        &BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(only.slots.len(), 1);
    assert_eq!(only.slots[0].source_index, 1);

    let range = plan::build(
        &snap,
        &Selection::Range(0, 1),
        Conflict::Skip,
        &BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(
        range
            .slots
            .iter()
            .map(|slot| slot.source_index)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
}

#[test]
fn legacy23_conflict_policies_skip_and_append() {
    let snap = snapshot(vec![(0, slot("seen3415", 130)), (1, slot("seen3415", 320))]);
    let occupied: BTreeSet<usize> = [1usize].into_iter().collect();

    let skip = plan::build(&snap, &Selection::All, Conflict::Skip, &occupied).unwrap();
    assert!(!skip.slots[0].importable());
    assert!(skip.slots[1].importable());
    assert_eq!(skip.slots[1].target_slot, 2);

    let append = plan::build(&snap, &Selection::All, Conflict::Append, &occupied).unwrap();
    assert_eq!(append.slots[0].target_slot, 3, "preserve other bookmarks’ original positions");
    assert_eq!(append.slots[1].target_slot, 2);
}

#[test]
fn legacy24_append_reports_exhaustion_instead_of_overwriting() {
    let snap = snapshot(vec![(0, slot("seen3415", 130))]);
    let occupied: BTreeSet<usize> = (1..=plan::MAX_MANUAL_SLOT).collect();
    let plan = plan::build(&snap, &Selection::All, Conflict::Append, &occupied).unwrap();
    assert!(!plan.slots[0].importable());
    assert!(plan.slots[0].blocked.as_deref().unwrap().contains("已满"));
}

#[test]
fn legacy25_unknown_bookmark_is_blocked_with_a_reason() {
    let mut snap = snapshot(vec![
        (0, slot("seen0000", 5)),
        (1, slot("seen3415", 319)),
        (3, slot("seen3415", 320)),
    ]);
    snap.unreadable_slots.push((2, "存档文件不完整".into()));
    let plan = plan::build(&snap, &Selection::All, Conflict::Append, &BTreeSet::new()).unwrap();
    for slot in &plan.slots[..3] {
        assert!(!slot.importable());
        assert!(slot.blocked.is_some());
        assert!(slot.node_id.is_none());
    }
    assert_eq!(plan.slots[2].blocked.as_deref(), Some("存档文件不完整"));
    assert_eq!(plan.slots[3].target_slot, 4);

    let only = Selection::Slots(BTreeSet::from([2, 3]));
    let plan = plan::build(&snap, &only, Conflict::Append, &BTreeSet::new()).unwrap();
    assert_eq!(plan.slots.iter().map(|slot| slot.source_index).collect::<Vec<_>>(), [2, 3]);
}

#[test]
fn legacy26_achievements_keep_original_time_or_stay_none() {
    let mut snap = snapshot(Vec::new());
    snap.global.g = vec![0; 2000];
    snap.global.g[101] = 1; // id 1
    snap.global.g[103] = 1; // id 3

    let plan = plan::build(&snap, &Selection::All, Conflict::Skip, &BTreeSet::new()).unwrap();
    assert!(plan.achievements_without_time);
    assert_eq!(plan.progress.achievements.get(&1), Some(&None));
    assert_eq!(plan.progress.achievements.get(&3), Some(&None));
    assert!(!plan.progress.achievements.contains_key(&2));
}

#[test]
fn legacy27_plan_is_pure_and_reports_unresolved_variables() {
    let snap = snapshot(vec![(0, slot("seen3415", 130))]);
    let plan = plan::build(&snap, &Selection::All, Conflict::Skip, &BTreeSet::new()).unwrap();
    assert!(plan
        .unresolved_variables
        .iter()
        .any(|name| name == "@智代コンボ高さ限界"));
    // Building twice yields the same answer: no hidden state.
    let again = plan::build(&snap, &Selection::All, Conflict::Skip, &BTreeSet::new()).unwrap();
    assert_eq!(
        plan.slots.iter().map(|slot| slot.target_slot).collect::<Vec<_>>(),
        again.slots.iter().map(|slot| slot.target_slot).collect::<Vec<_>>()
    );
}
