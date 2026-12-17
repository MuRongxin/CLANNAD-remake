use crate::story::Snapshot;
use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Full stage snapshots and rollback history span both completed days.
pub const MAX_SAVE_BYTES: u64 = 16 * 1024 * 1024;

/// The Switch keeps saves in the console's save data when installed as a title (NSP), or on
/// the SD card for the .nro (src/switch.rs).
#[cfg(target_os = "horizon")]
pub fn save_directory() -> Result<PathBuf> {
    Ok(crate::switch::save_root())
}

#[cfg(not(target_os = "horizon"))]
pub fn save_directory() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("org", "springhill", "clannad-remake")
        .context("无法定位用户存档目录")?;
    Ok(dirs.data_local_dir().join("saves"))
}

/// Wall-clock POSIX seconds stamped into a new save. The console's save-data filesystem gives
/// files no timestamps (libnx leaves st_mtime at 0 when the filesystem reports none), so a save
/// carries its own time instead of relying on the filesystem.
#[cfg(target_os = "horizon")]
fn save_clock() -> Option<u64> {
    crate::switch::wall_clock_secs()
}

#[cfg(not(target_os = "horizon"))]
fn save_clock() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

pub(crate) fn snapshot_bytes(snapshot: &Snapshot) -> Result<Vec<u8>> {
    let mut record = snapshot.clone();
    // Keep a caller-supplied time; otherwise stamp this save with the current clock.
    if record.saved_at.is_none() {
        record.saved_at = save_clock();
    }
    let bytes = serde_json::to_vec_pretty(&record)?;
    ensure!(bytes.len() as u64 <= MAX_SAVE_BYTES, "存档内容超出容量上限");
    Ok(bytes)
}

pub fn write_snapshot(path: &Path, snapshot: &Snapshot) -> Result<()> {
    let parent = path.parent().context("存档路径无效")?;
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("tmp");
    let bytes = snapshot_bytes(snapshot)?;
    let mut file = File::create(&temporary).context("无法创建存档")?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path).context("无法完成存档写入")?;
    #[cfg(target_os = "horizon")]
    crate::switch::commit_saves()?;
    Ok(())
}

/// Archive cards only need the current scene. Skip building the rollback history.
#[derive(serde::Deserialize)]
pub struct SavePreview {
    #[serde(default)]
    pub saved_at: Option<u64>,
    pub version: u32,
    pub story_id: String,
    pub node_id: String,
    #[serde(rename = "history")]
    _history: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    pub review: bool,
    #[serde(default)]
    pub direction: Option<crate::direction::PlaybackSnapshot>,
}

pub fn read_preview(path: &Path) -> Result<SavePreview> {
    read_json(path)
}

pub fn read_snapshot(path: &Path) -> Result<Snapshot> {
    read_json(path)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let meta = fs::metadata(path).context("这里还没有存档")?;
    if meta.len() > MAX_SAVE_BYTES {
        bail!("存档文件大小异常");
    }
    serde_json::from_slice(&fs::read(path)?).context("存档损坏，无法读取")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::story::Engine;
    #[test]
    fn atomic_write_can_replace_an_existing_save_and_round_trip() {
        let directory = std::env::temp_dir().join(format!(
            "springhill-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = directory.join("slot.json");
        let mut engine = Engine::parse(include_str!("../assets/story/opening.json")).unwrap();
        write_snapshot(&path, &engine.snapshot()).unwrap();
        engine.advance();
        write_snapshot(&path, &engine.snapshot()).unwrap();
        let mut round_trip = read_snapshot(&path).unwrap();
        // The stamp is the wall clock, not story state, so it is not part of the round trip.
        round_trip.saved_at = None;
        assert_eq!(round_trip, engine.snapshot());
        fs::write(&path, "broken JSON").unwrap();
        assert!(read_snapshot(&path).is_err());
        fs::remove_dir_all(directory).unwrap();
    }
}
