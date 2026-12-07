//! Read-only decoder for a SiglusEngine-era CLANNAD installation.
//!
//! The crate never writes anywhere. It exposes:
//!
//! * [`locate`] — find and validate the 256-byte mask inside the user's own
//!   engine executable instead of trusting a hard-coded offset.
//! * [`global`] / [`slot`] / [`read_flags`] / [`cg`] / [`steam`] — decode the
//!   original containers.
//! * [`tables`] — mapping tables derived from the original scripts, compiled
//!   into the binary as index-only JSON.
//!
//! Everything here is pure and testable without the remake's embedded assets,
//! which is why it lives in its own crate: the main application embeds roughly
//! three gigabytes of art and cannot link a test binary on Windows.

pub mod apply;
pub mod cg;
pub mod global;
pub mod locate;
pub mod lzss;
pub mod manifest;
pub mod plan;
pub mod read_flags;
pub mod slot;
pub mod steam;
pub mod tables;

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// The executable that carries the mask table.
pub const ENGINE_EXE: &str = "SiglusEngine_Steam.exe";

/// Save directories, in the order the Steam release uses them.
pub const SAVE_DIRS: [&str; 2] = ["savedata_zh", "SAVEDATA"];

/// A located, read-only view of one original installation.
#[derive(Debug, Clone)]
pub struct Source {
    pub root: PathBuf,
    pub save_dir: PathBuf,
    pub mask: [u8; 256],
}

impl Source {
    /// Open an installation for reading. `root` holds `SiglusEngine_Steam.exe`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let exe = root.join(ENGINE_EXE);
        if !exe.is_file() {
            bail!("找不到 {}，请选择《CLANNAD》原版安装目录", exe.display());
        }
        let save_dir = SAVE_DIRS
            .iter()
            .map(|name| root.join(name))
            .find(|dir| dir.join("global.sav").is_file())
            .with_context(|| {
                format!(
                    "{} 下没有找到 global.sav（savedata_zh / SAVEDATA）",
                    root.display()
                )
            })?;
        let mask = locate::mask(&exe)?;
        Ok(Self {
            root,
            save_dir,
            mask,
        })
    }

    pub fn global_sav(&self) -> PathBuf {
        self.save_dir.join("global.sav")
    }

    pub fn read_sav(&self) -> PathBuf {
        self.save_dir.join("read.sav")
    }

    pub fn cg_table(&self) -> PathBuf {
        self.root.join("dat").join("mode.cgm")
    }

    /// Original `NNNN.sav` slot files, ascending by number.
    pub fn slot_files(&self) -> Vec<(u32, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(&self.save_dir) else {
            return Vec::new();
        };
        let mut slots: Vec<(u32, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.file_name()?.to_str()?;
                let stem = name.strip_suffix(".sav")?;
                if stem.len() != 4 || !stem.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                Some((stem.parse().ok()?, path))
            })
            .collect();
        slots.sort();
        slots
    }
}

/// Load every decoded piece of one installation.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub source: Source,
    pub global: global::Global,
    pub slots: Vec<(u32, slot::Slot)>,
    pub read_flags: Option<read_flags::ReadFlags>,
    pub cg_entries: Vec<cg::Entry>,
    pub steam: Option<steam::Stats>,
}

impl Snapshot {
    /// Decode an installation. `steam_stats` is the optional binary VDF path.
    pub fn read(root: impl AsRef<Path>, steam_stats: Option<PathBuf>) -> Result<Self> {
        let source = Source::open(root)?;
        let global = global::Global::read(&source.global_sav(), &source.mask)?;
        let slots = source
            .slot_files()
            .into_iter()
            .filter_map(|(index, path)| match slot::Slot::read(&path, &source.mask) {
                Ok(slot) => Some((index, slot)),
                Err(error) => {
                    eprintln!("跳过 {}：{error}", path.display());
                    None
                }
            })
            .collect();
        let read_flags = source
            .read_sav()
            .exists()
            .then(|| read_flags::ReadFlags::read(&source.read_sav(), &source.mask))
            .transpose()?;
        let cg_path = source.cg_table();
        let cg_entries = if cg_path.is_file() {
            cg::read(&cg_path, &source.mask)?
        } else {
            Vec::new()
        };
        let steam = steam_stats
            .map(|path| steam::Stats::read(&path))
            .transpose()?;
        Ok(Self {
            source,
            global,
            slots,
            read_flags,
            cg_entries,
            steam,
        })
    }

    /// Permanent story flags the remake understands, from `g[]`.
    pub fn story_flags(&self) -> Result<std::collections::BTreeMap<String, i32>> {
        Ok(self.global.flags(&tables::global_slots()?))
    }

    /// Remake node id for a decoded slot bookmark.
    pub fn node_id(&self, slot: &slot::Slot) -> Option<&'static str> {
        tables::node_id(&slot.scene, slot.line)
    }

    /// CG resource names the original had unlocked.
    pub fn unlocked_cg(&self) -> Vec<String> {
        cg::unlocked_names(&self.cg_entries, &self.global.cg)
    }

    /// Music-room themes the original could already play.
    pub fn heard_themes(&self) -> Vec<String> {
        tables::heard_themes(&self.global.bgm)
    }
}
