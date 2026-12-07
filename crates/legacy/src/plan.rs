//! Turn a decoded [`crate::Snapshot`] into a side-effect-free import plan.
//!
//! Nothing here touches the filesystem; the caller prints the plan or applies it.

use crate::{Snapshot, slot::Slot};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

/// What to do when a target slot is already occupied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Conflict {
    /// Replace, after backing the old file up.
    #[default]
    Overwrite,
    /// Keep the existing save and place the import in the next free slot.
    Append,
    /// Keep the existing save and drop this import.
    Skip,
}

/// Which original slots the user asked for.
#[derive(Debug, Clone, Default)]
pub enum Selection {
    /// Every slot the original provides.
    #[default]
    All,
    /// A single original slot number (`0000.sav` → `0`).
    One(u32),
    /// An inclusive range of original slot numbers.
    Range(u32, u32),
}

impl Selection {
    pub fn includes(&self, index: u32) -> bool {
        match self {
            Self::All => true,
            Self::One(only) => *only == index,
            Self::Range(start, end) => (*start..=*end).contains(&index),
        }
    }

    /// Parse `"3"`, `"3-17"` or an empty string (meaning everything).
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() || text.eq_ignore_ascii_case("all") {
            return Ok(Self::All);
        }
        if let Some((start, end)) = text.split_once('-') {
            let start: u32 = start.trim().parse()?;
            let end: u32 = end.trim().parse()?;
            anyhow::ensure!(start <= end, "存档区间起点必须不大于终点");
            return Ok(Self::Range(start, end));
        }
        Ok(Self::One(text.parse()?))
    }
}

/// One original slot considered for import.
#[derive(Debug, Clone)]
pub struct PlanSlot {
    /// Original file number (`0000.sav` → 0).
    pub source_index: u32,
    pub scene: String,
    pub line: u32,
    /// Remake node the bookmark resolves to.
    pub node_id: Option<String>,
    /// True when the bookmark stops one line short of the speaking node.
    pub line_adjusted: bool,
    pub day: Option<i32>,
    /// Slot the remake will receive, once conflicts are resolved.
    pub target_slot: usize,
    /// Set when the slot cannot be imported.
    pub blocked: Option<String>,
}

impl PlanSlot {
    pub fn importable(&self) -> bool {
        self.blocked.is_none()
    }
}

/// Account-wide progress the original carries.
#[derive(Debug, Clone, Default)]
pub struct PlanProgress {
    pub flags: BTreeMap<String, i32>,
    pub achievements: BTreeMap<u8, Option<i64>>,
    pub cg: Vec<String>,
    pub music: Vec<String>,
    pub read_nodes: BTreeSet<String>,
    /// Counters shown in the dry-run report.
    pub read_bits: usize,
    pub read_scenes: usize,
}

/// Everything one import would do.
#[derive(Debug, Clone, Default)]
pub struct ImportPlan {
    pub slots: Vec<PlanSlot>,
    pub progress: PlanProgress,
    /// Slots beyond the remake's manual capacity.
    pub rejected: Vec<(u32, String)>,
    /// Variables the mapping table knows but cannot place.
    pub unresolved_variables: Vec<String>,
    /// Present when the original supplied no Steam statistics.
    pub achievements_without_time: bool,
}

impl ImportPlan {
    pub fn importable_slots(&self) -> impl Iterator<Item = &PlanSlot> {
        self.slots.iter().filter(|slot| slot.importable())
    }
}

/// Highest remake manual slot number available for imports.
pub const MAX_MANUAL_SLOT: usize = 120;

/// Build a plan from a decoded snapshot.
///
/// `occupied` is the set of remake slots that already hold a save.
pub fn build(
    snapshot: &Snapshot,
    selection: &Selection,
    conflict: Conflict,
    occupied: &BTreeSet<usize>,
) -> Result<ImportPlan> {
    let mut plan = ImportPlan {
        unresolved_variables: crate::tables::unresolved_variables()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        achievements_without_time: snapshot.steam.is_none(),
        ..Default::default()
    };

    plan.progress.flags = snapshot.story_flags()?;
    plan.progress.cg = snapshot.unlocked_cg();
    plan.progress.music = snapshot.heard_themes();
    if let Some(read) = &snapshot.read_flags {
        plan.progress.read_scenes = read.scene_count();
        plan.progress.read_bits = read.read_bit_count();
    }

    // Achievements: the original `g[]` bits decide what is unlocked; Steam
    // supplies the moment. Absent statistics stay `None` rather than "now".
    let (bits, _) = crate::global::achievement_bits(&snapshot.global)?;
    for id in bits {
        let time = snapshot.steam.as_ref().and_then(|stats| stats.millis(id));
        plan.progress.achievements.insert(id, time);
    }

    // Read flags: expand each set bit into the node it belongs to.
    if let Some(read) = &snapshot.read_flags {
        for (scene, bits) in &read.scenes {
            for (byte_index, byte) in bits.iter().enumerate() {
                for bit in 0..8 {
                    if byte >> bit & 1 == 0 {
                        continue;
                    }
                    let line = (byte_index * 8 + bit) as u32;
                    if let Some(node) = crate::tables::node_id(scene, line) {
                        plan.progress.read_nodes.insert(node.to_string());
                    }
                }
            }
        }
    }

    let mut taken: BTreeSet<usize> = occupied.clone();
    for (index, decoded) in &snapshot.slots {
        if !selection.includes(*index) {
            continue;
        }
        let slot = plan_slot(*index, decoded, conflict, &mut taken, &mut plan.rejected);
        plan.slots.push(slot);
    }
    plan.slots.sort_by_key(|slot| slot.source_index);
    Ok(plan)
}

fn plan_slot(
    index: u32,
    decoded: &Slot,
    conflict: Conflict,
    taken: &mut BTreeSet<usize>,
    rejected: &mut Vec<(u32, String)>,
) -> PlanSlot {
    let mut slot = PlanSlot {
        source_index: index,
        scene: decoded.scene.clone(),
        line: decoded.line,
        node_id: None,
        line_adjusted: false,
        day: decoded.day(),
        target_slot: 0,
        blocked: None,
    };

    match crate::tables::node_id(&decoded.scene, decoded.line) {
        Some(node) => slot.node_id = Some(node.to_string()),
        None => match crate::tables::node_id_at_or_after(&decoded.scene, decoded.line) {
            Some(node) => {
                slot.node_id = Some(node.to_string());
                slot.line_adjusted = true;
            }
            None => {
                slot.blocked = Some(format!(
                    "{}:{} 在原版演出数据中找不到对应节点",
                    decoded.scene, decoded.line
                ));
                return slot;
            }
        },
    }

    // The original stops one line before the speaking node; the remake resumes
    // on the node itself, so the adjusted case is a normal import.
    let preferred = index as usize + 1;
    if preferred <= MAX_MANUAL_SLOT {
        slot.target_slot = preferred;
    }
    if slot.target_slot != 0 && taken.contains(&slot.target_slot) {
        match conflict {
            Conflict::Overwrite => {}
            Conflict::Skip => {
                slot.blocked = Some(format!(
                    "重制版存档位 {} 已有存档，按“跳过”处理",
                    slot.target_slot
                ));
                return slot;
            }
            Conflict::Append => {
                let free = (1..=MAX_MANUAL_SLOT).find(|candidate| !taken.contains(candidate));
                match free {
                    Some(candidate) => slot.target_slot = candidate,
                    None => {
                        slot.blocked = Some("重制版 120 个存档位已满".to_string());
                        return slot;
                    }
                }
            }
        }
    }
    if slot.target_slot == 0 {
        let free = (1..=MAX_MANUAL_SLOT).find(|candidate| !taken.contains(candidate));
        match free {
            Some(candidate) => slot.target_slot = candidate,
            None => {
                slot.blocked = Some("重制版 120 个存档位已满".to_string());
                return slot;
            }
        }
    }
    if slot.target_slot > MAX_MANUAL_SLOT {
        let reason = format!(
            "重制版只有 {MAX_MANUAL_SLOT} 个存档位，{:04} 无法落位",
            index
        );
        rejected.push((index, reason.clone()));
        slot.blocked = Some(reason);
        return slot;
    }
    taken.insert(slot.target_slot);
    slot
}
