//! Small, disposable validation records. The actual audio files must still exist.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    pub bytes: u64,
    modified: SystemTime,
}
impl Stamp {
    pub fn read(path: &Path) -> io::Result<Self> {
        #[cfg(target_os = "android")]
        let m = if super::super::documents::is_uri(path) {
            super::super::documents::open(path)?.metadata()?
        } else {
            fs::metadata(path)?
        };
        #[cfg(not(target_os = "android"))]
        let m = fs::metadata(path)?;
        Self::from_metadata(&m)
    }
    fn from_metadata(m: &fs::Metadata) -> io::Result<Self> {
        if !m.is_file() {
            return Err(io::Error::other("资源不是普通文件"));
        }
        Ok(Self {
            bytes: m.len(),
            modified: m.modified()?,
        })
    }
    pub fn ensure_same(&self, path: &Path) -> io::Result<()> {
        self.ensure_unchanged(Self::read(path)?)
    }
    fn ensure_unchanged(&self, current: Self) -> io::Result<()> {
        if *self == current {
            Ok(())
        } else {
            Err(io::Error::other("核验期间资源有变动，请重试"))
        }
    }
}

/// Keep the SAF descriptor open across validation. The extra change indicators
/// are local to this read and must not change the on-disk cache format.
pub(super) struct OpenDocument {
    pub file: File,
    before: fs::Metadata,
}

impl OpenDocument {
    #[cfg(any(target_os = "android", test))]
    pub fn new(file: File) -> io::Result<Self> {
        let before = file.metadata()?;
        Ok(Self { file, before })
    }

    pub fn stamp(&self) -> io::Result<Stamp> {
        Stamp::from_metadata(&self.before)
    }

    pub fn ensure_same(&self, stamp: &Stamp) -> io::Result<()> {
        let after = self.file.metadata()?;
        #[cfg(unix)]
        {
            // A rename/unlink can leave the old descriptor readable with its
            // size and mtime intact. Check its link count and status change time.
            use std::os::unix::fs::MetadataExt;
            let change = |m: &fs::Metadata| (m.nlink(), m.ctime(), m.ctime_nsec());
            if change(&self.before) != change(&after) {
                return Err(io::Error::other("核验期间资源有变动，请重试"));
            }
        }
        stamp.ensure_unchanged(Stamp::from_metadata(&after)?)
    }
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Index {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<super::startup::Receipt>,
    pub source: Option<PathBuf>,
    pub local: BTreeMap<PathBuf, Stamp>,
    pub original: BTreeMap<PathBuf, (Stamp, String)>,
}
impl Index {
    pub fn load(path: &Path) -> Self {
        File::open(path)
            .ok()
            .filter(|f| f.metadata().is_ok_and(|m| m.len() < 32 * 1024 * 1024))
            .and_then(|f| serde_json::from_reader(io::BufReader::new(f)).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_atomic(path, self)
    }
}
pub(super) fn write_atomic(path: &Path, value: &impl Serialize) -> io::Result<()> {
    use std::{
        io::Write,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (tmp, file) = loop {
        let tmp = path.with_extension(format!(
            "{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().create_new(true).write(true).open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        let mut output = io::BufWriter::new(file);
        serde_json::to_writer(&mut output, value)?;
        output.flush()?;
        output.get_ref().sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(all(test, unix))]
#[test]
fn open_document_detects_change_and_replacement_without_reopening() {
    let dir = std::env::temp_dir().join(format!("clannad-saf-check-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("test.nwa");
    fs::write(&path, b"header").unwrap();
    let probe = || OpenDocument::new(File::open(&path).unwrap()).unwrap();
    let doc = probe();
    let stamp = doc.stamp().unwrap();
    doc.ensure_same(&stamp).unwrap();
    fs::write(&path, b"changed").unwrap();
    assert!(doc.ensure_same(&stamp).is_err());

    let doc = probe();
    let stamp = doc.stamp().unwrap();
    let replacement = dir.join("new.nwa");
    fs::write(&replacement, b"changed").unwrap();
    fs::rename(replacement, &path).unwrap();
    assert!(doc.ensure_same(&stamp).is_err());
    fs::remove_dir_all(dir).unwrap();
}
