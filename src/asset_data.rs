//! Where standard assets live.
//!
//! Desktop builds keep them inside the executable (build.rs), so an asset is a plain
//! `&'static [u8]`. The Nintendo Switch build (`target_os = "horizon"`) embeds nothing large:
//! build.rs turns every asset into a slot in banks written by `switch/scripts/make-romfs.sh`,
//! read on demand from the NSP's RomFS (`romfs:/`) or from the SD card
//! (`sdmc:/switch/clannad-remake/data/`).
//!
//! The approach follows the android_platform branch's packed APK banks; the Switch has no
//! file mmap, so slots are read with ordinary file I/O instead.

/// Large JSON documents: embedded on desktop, read at run time on the Switch.
#[macro_export]
macro_rules! bundled_text {
    ($path:literal) => {{
        #[cfg(target_os = "horizon")]
        {
            $crate::asset_data::read_text($path)
        }
        #[cfg(not(target_os = "horizon"))]
        {
            Ok::<std::borrow::Cow<'static, str>, anyhow::Error>(std::borrow::Cow::Borrowed(
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)),
            ))
        }
    }};
}

#[cfg(not(target_os = "horizon"))]
pub type AssetData = &'static [u8];

#[cfg(not(target_os = "horizon"))]
pub const fn embedded(bytes: &'static [u8]) -> AssetData {
    bytes
}

/// The asset's bytes for the rest of the process.
#[cfg(not(target_os = "horizon"))]
pub fn resolve(data: AssetData) -> &'static [u8] {
    data
}

/// The asset's bytes for one use (decoding a texture); on the Switch the buffer is freed
/// afterwards instead of staying resident.
#[cfg(not(target_os = "horizon"))]
pub fn load(data: AssetData) -> std::borrow::Cow<'static, [u8]> {
    std::borrow::Cow::Borrowed(data)
}

#[cfg(target_os = "horizon")]
pub use horizon::*;

#[cfg(target_os = "horizon")]
mod horizon {
    use anyhow::{Context, Result, ensure};
    use std::{
        borrow::Cow,
        collections::HashMap,
        fs::File,
        io::{Read, Seek, SeekFrom},
        path::{Path, PathBuf},
        sync::{Mutex, OnceLock},
    };

    #[derive(Clone, Copy, Debug)]
    pub enum AssetData {
        Packed(usize),
        Embedded(&'static [u8]),
    }

    pub const fn embedded(bytes: &'static [u8]) -> AssetData {
        AssetData::Embedded(bytes)
    }

    /// Slots build.rs assigned; the index file must describe exactly this many.
    const COUNT: usize = include!(concat!(env!("OUT_DIR"), "/horizon-count.rs"));

    /// Where the data is looked for, in order: the NSP's RomFS, then the SD card.
    const ROOTS: [&str; 2] = ["romfs:/", "sdmc:/switch/clannad-remake/data/"];

    struct Pack {
        root: PathBuf,
        banks: Vec<Mutex<File>>,
        ranges: Vec<(u32, u32, u32)>,
        /// Slots handed out as `&'static` (audio, menu tints). Read once, kept.
        resident: Mutex<HashMap<usize, &'static [u8]>>,
    }

    static PACK: OnceLock<Pack> = OnceLock::new();

    /// The data folder in use (`romfs:/` or the SD card folder), once mounted.
    pub fn data_root() -> Option<&'static Path> {
        PACK.get().map(|p| p.root.as_path())
    }

    /// Opens `standard.idx` and its banks. Call once before the UI starts.
    pub fn mount() -> Result<()> {
        if PACK.get().is_some() {
            return Ok(());
        }
        let mut last = None;
        for root in ROOTS {
            match open(Path::new(root)) {
                Ok(pack) => {
                    let _ = PACK.set(pack);
                    return Ok(());
                }
                Err(error) => last = Some(error),
            }
        }
        Err(last.unwrap().context(
            "找不到游戏数据：请安装包含 RomFS 的 NSP，或把 make-romfs.sh 生成的 data 文件夹复制到 sdmc:/switch/clannad-remake/data/",
        ))
    }

    fn open(root: &Path) -> Result<Pack> {
        let mut index = Vec::new();
        File::open(root.join("standard.idx"))
            .with_context(|| format!("{}standard.idx", root.display()))?
            .read_to_end(&mut index)?;
        ensure!(
            index.len() == 8 + COUNT * 12 && &index[..4] == b"CLN1",
            "standard.idx 与本程序不匹配（需要 {COUNT} 个资源）：请用同一版本重新运行 make-romfs.sh"
        );
        let word = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
        let count = word(&index[4..8]) as usize;
        ensure!((1..=64).contains(&count), "Invalid asset bank count");
        let mut banks = Vec::with_capacity(count);
        let mut lengths = Vec::with_capacity(count);
        for i in 0..count {
            let path = root.join(format!("standard-{i}.bin"));
            let file = File::open(&path).with_context(|| format!("{}", path.display()))?;
            lengths.push(file.metadata()?.len());
            banks.push(Mutex::new(file));
        }
        let mut ranges = Vec::with_capacity(COUNT);
        for row in index[8..].chunks_exact(12) {
            let (bank, start, length) = (word(&row[..4]), word(&row[4..8]), word(&row[8..]));
            ensure!(
                lengths
                    .get(bank as usize)
                    .is_some_and(|&len| u64::from(start) + u64::from(length) <= len),
                "Asset outside bank"
            );
            ranges.push((bank, start, length));
        }
        Ok(Pack {
            root: root.to_path_buf(),
            banks,
            ranges,
            resident: Mutex::new(HashMap::new()),
        })
    }

    fn read_slot(index: usize) -> Vec<u8> {
        let pack = PACK.get().expect("Switch asset banks mounted before use");
        let (bank, start, length) = pack.ranges[index];
        let mut file = pack.banks[bank as usize].lock().unwrap();
        let mut bytes = vec![0; length as usize];
        file.seek(SeekFrom::Start(u64::from(start)))
            .and_then(|_| file.read_exact(&mut bytes))
            .unwrap_or_else(|error| panic!("read asset slot {index}: {error}"));
        bytes
    }

    /// Bytes kept for the rest of the process. Used for audio and small lookups; textures go
    /// through [`load`] so their compressed bytes are not kept.
    pub fn resolve(data: AssetData) -> &'static [u8] {
        match data {
            AssetData::Embedded(bytes) => bytes,
            AssetData::Packed(index) => {
                let pack = PACK.get().expect("Switch asset banks mounted before use");
                if let Some(bytes) = pack.resident.lock().unwrap().get(&index) {
                    return bytes;
                }
                let bytes: &'static [u8] = Vec::leak(read_slot(index));
                *pack.resident.lock().unwrap().entry(index).or_insert(bytes)
            }
        }
    }

    /// Bytes for one use: a texture upload reads its PNG/JPEG and drops it after decoding.
    pub fn load(data: AssetData) -> Cow<'static, [u8]> {
        match data {
            AssetData::Embedded(bytes) => Cow::Borrowed(bytes),
            AssetData::Packed(index) => {
                let pack = PACK.get().expect("Switch asset banks mounted before use");
                if let Some(bytes) = pack.resident.lock().unwrap().get(&index) {
                    return Cow::Borrowed(bytes);
                }
                Cow::Owned(read_slot(index))
            }
        }
    }

    /// Large JSON copied by make-romfs.sh under `text/`, parsed then dropped by the caller.
    pub fn read_text(path: &str) -> Result<Cow<'static, str>> {
        mount()?;
        let root = data_root().context("Switch data not mounted")?;
        let file = root.join("text").join(path);
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("读取 {}", file.display()))?;
        Ok(Cow::Owned(text))
    }
}
