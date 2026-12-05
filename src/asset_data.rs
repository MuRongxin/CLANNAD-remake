//! Desktop data lives in the executable. Android indexes read-only APK
//! mappings and iOS maps one external pack, both through the same slot API.
#[macro_export]
macro_rules! bundled_text {
    ($path:literal) => {{
        #[cfg(any(target_os = "android", target_os = "ios"))]
        { $crate::asset_data::read_text($path) }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        { Ok::<std::borrow::Cow<'static, str>, anyhow::Error>(
            std::borrow::Cow::Borrowed(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)))
        ) }
    }};
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub type AssetData = &'static [u8];

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub const fn embedded(bytes: &'static [u8]) -> AssetData {
    bytes
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn resolve(data: AssetData) -> &'static [u8] {
    data
}

#[cfg(target_os = "android")]
pub use android::*;

#[cfg(target_os = "ios")]
pub use ios::*;

#[cfg(target_os = "ios")]
mod ios {
    use anyhow::{Context, Result, ensure};
    use memmap2::{Mmap, MmapOptions};
    use std::{
        borrow::Cow,
        fs::File,
        path::PathBuf,
        sync::OnceLock,
    };

    #[derive(Clone, Copy)]
    pub enum AssetData {
        Packed(usize),
        Embedded(&'static [u8]),
    }

    pub const fn embedded(bytes: &'static [u8]) -> AssetData {
        AssetData::Embedded(bytes)
    }

    /// `standard.pak` header: magic, payload length, slot count, then padding up
    /// to the frozen payload start. The offsets below already include the header.
    const MAGIC: &[u8; 8] = b"CLNPKR1\n";
    const HEADER: u64 = 64;

    static PACK: OnceLock<Mmap> = OnceLock::new();
    const SLOTS: &[(u64, u64)] = include!(concat!(env!("OUT_DIR"), "/ios-offsets.rs"));
    const TEXTS: &[(&str, usize)] = include!(concat!(env!("OUT_DIR"), "/ios-texts.rs"));

    /// The container's Documents folder, visible in the Files app so the pack and
    /// the saves can be copied in or out without a Mac.
    pub fn documents() -> Result<PathBuf> {
        let home = std::env::var_os("HOME").context("无法定位应用容器")?;
        Ok(PathBuf::from(home).join("Documents"))
    }

    pub fn pack_path() -> Result<PathBuf> {
        Ok(documents()?.join("standard.pak"))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn clannad_ios_pack_sha256() -> *const std::ffi::c_char {
        concat!(env!("CLANNAD_IOS_PACK_SHA256"), "\0").as_ptr().cast()
    }

    pub fn mount() -> Result<()> {
        if PACK.get().is_some() {
            return Ok(());
        }
        let path = pack_path()?;
        let file = File::open(&path).with_context(|| {
            format!(
                "缺少资源包 {}。请在设备上用「文件」App 把 standard.pak 拷进 CLANNAD 文件夹",
                path.display()
            )
        })?;
        // The pack lives outside the bundle and never changes while running.
        let map = unsafe { MmapOptions::new().map(&file).context("映射资源包失败")? };
        verify(&map)?;
        let _ = PACK.set(map);
        Ok(())
    }

    fn verify(map: &[u8]) -> Result<()> {
        let length = map.len() as u64;
        ensure!(length >= HEADER, "资源包不完整");
        ensure!(&map[..8] == MAGIC, "这不是 CLANNAD 资源包");
        let word = |range: std::ops::Range<usize>| u64::from_le_bytes(map[range].try_into().unwrap());
        let payload = word(8..16);
        let count = word(16..24);
        ensure!(
            count as usize == SLOTS.len(),
            "资源包与程序版本不一致：{count} 个槽位，本程序需要 {}",
            SLOTS.len()
        );
        ensure!(
            payload == length - HEADER,
            "资源包大小不符：{length} 字节，应为 {}",
            payload.saturating_add(HEADER)
        );
        for (offset, size) in SLOTS {
            ensure!(*offset >= HEADER && offset + size <= length, "资源包槽位越界");
        }
        Ok(())
    }

    /// The setup wizard asks before the runtime exists. Nothing is kept between
    /// calls, so a pack replaced by the wizard is judged on its own bytes
    /// rather than on the mapping of the one it replaced.
    #[unsafe(no_mangle)]
    pub extern "C" fn clannad_ios_pack_check() -> *const std::ffi::c_char {
        use std::{ffi::CString, sync::OnceLock};
        static MESSAGE: OnceLock<CString> = OnceLock::new();
        let outcome = (|| -> Result<()> {
            let path = pack_path()?;
            let file = File::open(&path)
                .with_context(|| format!("没有找到 {}。请选择 standard.pak", path.display()))?;
            let map = unsafe { MmapOptions::new().map(&file).context("映射资源包失败")? };
            verify(&map)
        })();
        match outcome {
            Ok(()) => std::ptr::null(),
            Err(error) => MESSAGE
                .get_or_init(|| {
                    CString::new(format!("{error:#}").replace('\0', "")).expect("no NUL")
                })
                .as_ptr(),
        }
    }

    pub fn resolve(data: AssetData) -> &'static [u8] {
        match data {
            AssetData::Embedded(bytes) => bytes,
            AssetData::Packed(index) => {
                let pack = PACK.get().expect("资源包必须在界面初始化前挂载");
                let (offset, length) = SLOTS[index];
                &pack[offset as usize..(offset + length) as usize]
            }
        }
    }

    pub fn read_text(path: &str) -> Result<Cow<'static, str>> {
        let index = TEXTS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, index)| *index)
            .with_context(|| format!("资源包缺少文本 {path}"))?;
        let bytes = resolve(AssetData::Packed(index));
        Ok(Cow::Borrowed(std::str::from_utf8(bytes).context("资源包文本编码异常")?))
    }
}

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
