//! Desktop data lives in the executable. Android indexes read-only APK mappings.
#[macro_export]
macro_rules! bundled_text {
    ($path:literal) => {{
        #[cfg(target_os = "android")]
        { $crate::asset_data::read_text($path) }
        #[cfg(not(target_os = "android"))]
        { Ok::<std::borrow::Cow<'static, str>, anyhow::Error>(
            std::borrow::Cow::Borrowed(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)))
        ) }
    }};
}

#[cfg(not(target_os = "android"))]
pub type AssetData = &'static [u8];

#[cfg(not(target_os = "android"))]
pub const fn embedded(bytes: &'static [u8]) -> AssetData {
    bytes
}

#[cfg(not(target_os = "android"))]
pub fn resolve(data: AssetData) -> &'static [u8] {
    data
}

#[cfg(target_os = "android")]
pub use android::*;

#[cfg(target_os = "android")]
mod android {
    use android_activity::AndroidApp;
    use anyhow::{Context, Result, ensure};
    use memmap2::{Mmap, MmapOptions};
    use std::{borrow::Cow, ffi::CString, fs::File, io::Read, sync::OnceLock};

    #[derive(Clone, Copy)]
    pub enum AssetData {
        Packed(usize),
        Embedded(&'static [u8]),
    }

    pub const fn embedded(bytes: &'static [u8]) -> AssetData {
        AssetData::Embedded(bytes)
    }

    struct Pack {
        banks: Vec<Mmap>,
        ranges: Vec<(usize, usize, usize)>,
    }

    static PACK: OnceLock<Pack> = OnceLock::new();
    static APK_APP: OnceLock<AndroidApp> = OnceLock::new();
    const COUNT: usize = include!(concat!(env!("OUT_DIR"), "/android-count.rs"));
    const ART_HASHES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/android-art-hashes.rs"));

    pub fn original_art_sha256(path: &str) -> Option<&'static str> {
        ART_HASHES.iter().find(|(source, _)| *source == path).map(|(_, hash)| *hash)
    }

    pub fn mount(app: &AndroidApp) -> Result<()> {
        let _ = APK_APP.set(app.clone());
        if PACK.get().is_some() {
            return Ok(());
        }
        let manager = app.asset_manager();
        let map = |name: &str| -> Result<Mmap> {
            let name = CString::new(name)?;
            let asset = manager
                .open(&name)
                .with_context(|| format!("Missing APK asset {name:?}"))?;
            let fd = asset
                .open_file_descriptor()
                .context("APK asset must be stored uncompressed")?;
            // The installed APK is immutable for the lifetime of the process.
            Ok(unsafe {
                MmapOptions::new()
                    .offset(fd.offset as u64)
                    .len(fd.size)
                    .map(&File::from(fd.fd))?
            })
        };
        let index = map("standard.idx")?;
        ensure!(
            index.len() == 8 + COUNT * 12 && &index[..4] == b"CLN1",
            "Invalid asset index"
        );
        let word = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap()) as usize;
        let count = word(&index[4..8]);
        ensure!((1..=64).contains(&count), "Invalid asset bank count");
        let banks = (0..count)
            .map(|i| map(&format!("standard-{i}.bin")))
            .collect::<Result<Vec<_>>>()?;
        let mut ranges = Vec::with_capacity(COUNT);
        for row in index[8..].chunks_exact(12) {
            let (bank, start, length) = (word(&row[..4]), word(&row[4..8]), word(&row[8..]));
            let end = start.checked_add(length).context("Invalid asset length")?;
            ensure!(
                banks.get(bank).is_some_and(|b| end <= b.len()),
                "Asset outside bank"
            );
            ranges.push((bank, start, end));
        }
        let _ = PACK.set(Pack { banks, ranges });
        Ok(())
    }

    /// Parse large text directly from the APK rather than extracting a second
    /// copy inside the native library. The caller drops this buffer after parsing.
    pub fn read_text(path: &str) -> Result<Cow<'static, str>> {
        let name = CString::new(path.strip_prefix("assets/").context("Invalid bundled text path")?)?;
        let manager = APK_APP.get().context("APK mounted before reading text")?.asset_manager();
        let mut asset = manager.open(&name).with_context(|| format!("Missing APK text {path}"))?;
        let mut text = String::new();
        asset.read_to_string(&mut text).with_context(|| format!("Read APK text {path}"))?;
        Ok(Cow::Owned(text))
    }

    pub fn open_range(data: AssetData) -> Result<(File, u64, u64)> {
        let AssetData::Packed(i) = data else {
            anyhow::bail!("APK 资源未打包在资源库中");
        };
        let pack = PACK
            .get()
            .context("APK assets mounted before opening media")?;
        let (bank, start, end) = pack.ranges[i];
        let name = CString::new(format!("standard-{bank}.bin"))?;
        let manager = APK_APP
            .get()
            .context("APK mounted before opening media")?
            .asset_manager();
        let asset = manager
            .open(&name)
            .with_context(|| format!("Missing APK asset {name:?}"))?;
        let fd = asset
            .open_file_descriptor()
            .context("APK asset must be stored uncompressed")?;
        ensure!(end <= fd.size, "APK asset range exceeds bank");
        let base = u64::try_from(fd.offset).context("Invalid APK asset offset")?;
        let abs_start = base
            .checked_add(start as u64)
            .context("APK asset range start overflow")?;
        let abs_end = base
            .checked_add(end as u64)
            .context("APK asset range end overflow")?;
        Ok((File::from(fd.fd), abs_start, abs_end))
    }

    pub fn resolve(data: AssetData) -> &'static [u8] {
        match data {
            AssetData::Embedded(bytes) => bytes,
            AssetData::Packed(i) => {
                let pack = PACK
                    .get()
                    .expect("APK assets mounted before UI initialization");
                let (bank, start, end) = pack.ranges[i];
                &pack.banks[bank][start..end]
            }
        }
    }
}
