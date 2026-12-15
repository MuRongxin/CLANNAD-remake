//! A fast launch reopens the player's text tables, but never stores their contents.
//! The receipt lives in the same atomic file as the verified audio bindings.
use super::{INDEX_FILE, Index, Stamp, import};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

#[derive(PartialEq, Serialize, Deserialize)]
pub(super) struct Receipt {
    revision: String,
    tools: Vec<(PathBuf, Stamp)>,
    local_audio: Vec<(PathBuf, Option<SystemTime>)>,
    media: Vec<Stamp>,
    audio_count: usize,
    tree_stamp: Option<String>,
}

fn tools() -> io::Result<Vec<(PathBuf, Stamp)>> {
    #[cfg(target_os = "android")]
    let tool = crate::audio::documents::helper()?.to_owned();
    #[cfg(not(target_os = "android"))]
    let tool = std::env::current_exe()?;
    let files = vec![(tool.clone(), Stamp::read(&tool)?)];
    Ok(files)
}

pub(super) fn capture(
    root: &Path,
    roots: &[PathBuf],
    files: &crate::movie_stream::Files,
) -> Option<Receipt> {
    let mut local_audio = Vec::new();
    for dir in roots {
        let path = dir.join("assets/audio");
        let modified = match fs::metadata(&path) {
            Ok(m) => Some(m.modified().ok()?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return None,
        };
        local_audio.push((path, modified));
    }
    let mut media = Vec::new();
    if files.tree_stamp.is_none() {
        let tables =
            clannad_remake::legacy::local_text::FILES.map(|i| format!("dat/text{i:02}.dbs"));
        let pictures = crate::render::original_art::required::paths().map(str::to_owned);
        for name in tables
            .chain(pictures)
            .chain(["mov/OP00_HIGH.wmv".into(), "mov/SZZC.omv".into()])
        {
            media.push(Stamp::read(&files.file(root, &name).ok()?).ok()?);
        }
    }
    Some(Receipt {
        revision: concat!("1/", env!("CARGO_PKG_VERSION")).to_owned(),
        tools: tools().ok()?,
        local_audio,
        media,
        audio_count: 0,
        tree_stamp: files.tree_stamp.clone(),
    })
}

impl Index {
    pub(super) fn seal_current(&mut self) {
        let receipt = self.startup.take();
        self.seal(receipt);
    }

    pub(super) fn seal(&mut self, mut receipt: Option<Receipt>) {
        if let Some(ref mut r) = receipt {
            r.audio_count = self.local.len() + self.original.len();
        }
        self.startup = receipt;
    }

    fn unchanged(&self, current: &mut Receipt, cancel: &AtomicBool) -> bool {
        current.audio_count = self.local.len() + self.original.len();
        if current.audio_count == 0 || self.startup.as_ref() != Some(current) {
            return false;
        }
        // Only compare file metadata. Never follow cached paths to load game data.
        let matches = |path: &Path, stamp: &Stamp| {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            #[cfg(target_os = "android")]
            if current.tree_stamp.is_some() && crate::audio::documents::is_uri(path) {
                // Covered by the fresh, permission-checked SAF listing.
                return true;
            }
            stamp.ensure_same(path).is_ok()
        };
        self.original
            .iter()
            .all(|(p, (stamp, _))| matches(p, stamp))
            && self.local.iter().all(|(p, stamp)| matches(p, stamp))
    }
}

#[derive(Default)]
pub(super) struct Validation<'a> {
    pub path: Option<&'a Path>,
    pub prior: Index,
    pub next: Index,
    pub provider: Option<io::Result<super::OriginalAudio>>,
}

impl<'a> Validation<'a> {
    pub fn new(
        path: Option<&'a Path>,
        root: &Path,
        automatic: bool,
        receipt: Option<Receipt>,
    ) -> Self {
        let mut prior = Index::default();
        if automatic && let Some(path) = path {
            prior = Index::load(path);
            if prior.source.as_deref() != Some(root)
                && root.ends_with(Path::new(import::FOLDER).join("current"))
            {
                prior = Index::load(&root.join(INDEX_FILE));
            }
            if prior.source.as_deref() != Some(root) || prior.startup.is_none() {
                prior = Index::default();
            }
        }
        let next = Index {
            source: Some(root.to_owned()),
            startup: receipt,
            ..Default::default()
        };
        Self {
            path,
            prior,
            next,
            provider: None,
        }
    }

    pub fn hit(&mut self, cancel: &AtomicBool) -> bool {
        let Some(current) = self.next.startup.as_mut() else {
            return false;
        };
        self.prior.unchanged(current, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(media: &Path) -> Receipt {
        Receipt {
            revision: "test".into(),
            tools: Vec::new(),
            local_audio: Vec::new(),
            media: vec![Stamp::read(media).unwrap()],
            audio_count: 0,
            tree_stamp: None,
        }
    }

    #[test]
    fn fast_launch_requires_the_same_directory_and_unchanged_resources() {
        let root = std::env::temp_dir().join(format!("clannad-startup-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let log = root.join(INDEX_FILE);
        let audio = root.join("voice.ogg");
        let movie = root.join("OP00_HIGH.wmv");
        let bank = root.join("z0001.ovk");
        for file in [&audio, &movie, &bank] {
            fs::write(file, "verified").unwrap();
        }
        let mut index = Index {
            source: Some(root.clone()),
            ..Index::default()
        };
        index
            .local
            .insert(audio.clone(), Stamp::read(&audio).unwrap());
        index
            .original
            .insert(bank.clone(), (Stamp::read(&bank).unwrap(), "group".into()));
        let cancel = AtomicBool::new(false);
        let hit = |path: &Path, auto| {
            Validation::new(Some(&log), path, auto, Some(snapshot(&movie))).hit(&cancel)
        };
        assert!(!hit(&root, true));
        index.save(&log).unwrap();
        assert!(!hit(&root, true), "old audio-only cache");
        index.seal(Some(snapshot(&movie)));
        index.save(&log).unwrap();
        assert!(hit(&root, true));
        super::super::invalidate(&root.join("config.json"), &root);
        assert!(!hit(&root, true), "read errors revoke a previous success");
        index.save(&log).unwrap();
        assert!(
            !hit(&root, false),
            "manual verification must bypass the cache"
        );
        assert!(!hit(&root.join("elsewhere"), true));
        cancel.store(true, Ordering::Relaxed);
        assert!(!hit(&root, true));
        cancel.store(false, Ordering::Relaxed);
        fs::write(&movie, "different").unwrap();
        assert!(!hit(&root, true));
        index.seal(Some(snapshot(&movie)));
        index.save(&log).unwrap();
        fs::write(&audio, "edited").unwrap();
        assert!(!hit(&root, true));
        index
            .local
            .insert(audio.clone(), Stamp::read(&audio).unwrap());
        index.save(&log).unwrap();
        assert!(hit(&root, true));
        fs::remove_file(&bank).unwrap();
        assert!(!hit(&root, true));
        index.original.clear();
        index.save(&log).unwrap();
        assert!(!hit(&root, true), "incomplete cache");
        fs::write(&log, "{").unwrap();
        assert!(!hit(&root, true));
        fs::remove_dir_all(&root).unwrap();
    }
}
