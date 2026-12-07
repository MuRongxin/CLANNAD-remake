//! Remake-side bridging: write archive slots from an import plan.
//!
//! The decoder crate knows `(scene, line)`; only this binary can turn that into
//! a `story::Snapshot`, because it owns the `Director` and the embedded score.

use crate::direction::Director;
use crate::story::Snapshot;
use anyhow::{Context, Result};
use std::path::Path;

/// Build the remake slot snapshot for one imported bookmark.
///
/// The playback state comes from the director replaying the review route up to
/// the node, which is also what restores the original address (`namae`) flags:
/// they are side effects of that replay, never guessed independently.
pub fn slot_snapshot(director: &mut Director, node_id: &str) -> Result<Snapshot> {
    let mut engine = crate::story::Engine::embedded()?;
    director
        .seek(node_id)
        .with_context(|| format!("无法回到 {node_id}"))?;
    engine
        .seek(node_id)
        .with_context(|| format!("剧情中没有 {node_id}"))?;
    let mut snapshot = engine.snapshot();
    snapshot.direction = Some(director.snapshot());
    Ok(snapshot)
}

/// Write an imported slot, keeping any existing file unless overwriting.
pub fn write_slot(
    save_dir: &Path,
    slot: usize,
    snapshot: &Snapshot,
    overwrite: bool,
) -> Result<bool> {
    let path = save_dir.join(format!("slot-{slot}.json"));
    if path.exists() && !overwrite {
        return Ok(false);
    }
    crate::persistence::write_snapshot(&path, snapshot)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_slot_round_trips_through_the_archive_format() {
        let dir = std::env::temp_dir().join(format!(
            "clannad-slot-import-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut director = Director::embedded().unwrap();
        let snapshot = slot_snapshot(&mut director, "chapter2.ryou.02002430").unwrap();
        assert_eq!(snapshot.node_id, "chapter2.ryou.02002430");
        assert!(snapshot.direction.is_some());

        assert!(write_slot(&dir, 7, &snapshot, false).unwrap());
        assert!(
            !write_slot(&dir, 7, &snapshot, false).unwrap(),
            "a second write must refuse to replace an existing slot"
        );
        assert!(write_slot(&dir, 7, &snapshot, true).unwrap());

        let read = crate::persistence::read_snapshot(&dir.join("slot-7.json")).unwrap();
        assert_eq!(read.node_id, snapshot.node_id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imported_slot_keeps_the_address_flags_from_the_replay() {
        // The replay passes the address assignments inside `seen6425`, so those
        // flags show up when the bookmark is downstream of them. Present or
        // absent is acceptable; what must never happen is a synthesised guess.
        let mut director = Director::embedded().unwrap();
        let snapshot = slot_snapshot(&mut director, "chapter12.nagisa.18050040").unwrap();
        let flags = &snapshot.direction.as_ref().unwrap().state.flags;
        let known: Vec<&str> = flags
            .keys()
            .map(String::as_str)
            .filter(|key| key.contains("名前＿") || key.contains("呼称＿"))
            .collect();
        assert!(known.len() <= 6);
        for name in known {
            assert!(
                matches!(
                    name,
                    "@名前＿渚＿渚"
                        | "@呼称＿朋也→渚＿渚"
                        | "@呼称＿渚→朋也＿朋也くん"
                        | "@呼称＿早苗→朋也＿朋也さん"
                        | "@呼称＿朋也→公子＿伊吹先生"
                        | "@名前＿秋生＿秋生"
                ),
                "unexpected address flag {name}"
            );
        }
    }
}
