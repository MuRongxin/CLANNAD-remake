//! Desktop data lives in the executable. Android indexes read-only APK
//! mappings and iOS reads one external pack on demand, both through the same
//! slot API.
#[macro_export]
macro_rules! bundled_text {
    ($path:literal) => {{
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            $crate::asset_data::read_text($path)
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            Ok::<std::borrow::Cow<'static, str>, anyhow::Error>(std::borrow::Cow::Borrowed(
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)),
            ))
        }
    }};
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub type AssetData = &'static [u8];

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub const fn embedded(bytes: &'static [u8]) -> AssetData {
    bytes
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Clone, Copy)]
pub struct AssetSlice {
    data: AssetData,
    offset: usize,
    len: usize,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl AssetSlice {
    pub fn whole(data: AssetData) -> Self {
        Self {
            data,
            offset: 0,
            len: data.len(),
        }
    }

    pub fn new(data: AssetData, offset: usize, len: usize) -> anyhow::Result<Self> {
        anyhow::ensure!(
            offset.checked_add(len).is_some_and(|end| end <= data.len()),
            "资源切片越界"
        );
        Ok(Self { data, offset, len })
    }

    pub fn size(self) -> usize {
        self.len
    }

    pub fn load(self) -> anyhow::Result<std::borrow::Cow<'static, [u8]>> {
        Ok(std::borrow::Cow::Borrowed(
            &self.data[self.offset..self.offset + self.len],
        ))
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn load(data: AssetData) -> anyhow::Result<std::borrow::Cow<'static, [u8]>> {
    AssetSlice::whole(data).load()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn size(data: AssetData) -> usize {
    data.len()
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
    use std::{borrow::Cow, fs::File, os::unix::fs::FileExt, path::PathBuf, sync::OnceLock};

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

    struct Pack {
        file: File,
        length: u64,
    }

    impl Pack {
        /// Read one slice with `pread` instead of mapping the multi-gigabyte pack.
        /// Low-memory iPads reject a single mapping of the whole file with ENOMEM.
        fn read(&self, offset: u64, len: usize) -> Result<Cow<'static, [u8]>> {
            let end = offset.checked_add(len as u64).context("资源切片越界")?;
            ensure!(end <= self.length, "资源切片越界");
            if len == 0 {
                return Ok(Cow::Owned(Vec::new()));
            }
            let mut bytes = vec![0u8; len];
            self.file
                .read_exact_at(&mut bytes, offset)
                .with_context(|| format!("读取资源包失败（偏移 {offset}，长度 {len}）"))?;
            Ok(Cow::Owned(bytes))
        }
    }

    static PACK: OnceLock<Pack> = OnceLock::new();
    const SLOTS: &[(u64, u64)] = include!(concat!(env!("OUT_DIR"), "/ios-offsets.rs"));
    const TEXTS: &[(&str, usize)] = include!(concat!(env!("OUT_DIR"), "/ios-texts.rs"));

    #[derive(Clone, Copy)]
    pub struct AssetSlice {
        data: AssetData,
        offset: usize,
        len: usize,
    }

    impl AssetSlice {
        pub fn whole(data: AssetData) -> Self {
            Self {
                data,
                offset: 0,
                len: size(data),
            }
        }

        pub fn new(data: AssetData, offset: usize, len: usize) -> Result<Self> {
            ensure!(
                offset.checked_add(len).is_some_and(|end| end <= size(data)),
                "资源切片越界"
            );
            Ok(Self { data, offset, len })
        }

        pub fn size(self) -> usize {
            self.len
        }

        pub fn load(self) -> Result<Cow<'static, [u8]>> {
            match self.data {
                AssetData::Embedded(bytes) => {
                    Ok(Cow::Borrowed(&bytes[self.offset..self.offset + self.len]))
                }
                AssetData::Packed(index) => {
                    let (slot_offset, slot_len) =
                        *SLOTS.get(index).context("资源包槽位编号无效")?;
                    ensure!(
                        (self.offset as u64)
                            .checked_add(self.len as u64)
                            .is_some_and(|end| end <= slot_len),
                        "资源切片越界"
                    );
                    let offset = slot_offset
                        .checked_add(self.offset as u64)
                        .context("资源切片越界")?;
                    let pack = PACK.get().expect("资源包必须在界面初始化前挂载");
                    pack.read(offset, self.len)
                }
            }
        }
    }

    pub fn load(data: AssetData) -> Result<Cow<'static, [u8]>> {
        AssetSlice::whole(data).load()
    }

    pub fn size(data: AssetData) -> usize {
        match data {
            AssetData::Embedded(bytes) => bytes.len(),
            AssetData::Packed(index) => SLOTS[index].1 as usize,
        }
    }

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
        concat!(env!("CLANNAD_IOS_PACK_SHA256"), "\0")
            .as_ptr()
            .cast()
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
        let length = verify_pack(&file)?;
        let _ = PACK.set(Pack { file, length });
        Ok(())
    }

    fn verify_pack(file: &File) -> Result<u64> {
        let length = file.metadata().context("无法读取资源包信息")?.len();
        ensure!(length >= HEADER, "资源包不完整");
        let mut header = [0u8; HEADER as usize];
        file.read_exact_at(&mut header, 0)
            .context("读取资源包头失败")?;
        ensure!(&header[..8] == MAGIC, "这不是 CLANNAD 资源包");
        let word =
            |range: std::ops::Range<usize>| u64::from_le_bytes(header[range].try_into().unwrap());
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
            ensure!(
                *offset >= HEADER && offset.checked_add(*size).is_some_and(|end| end <= length),
                "资源包槽位越界"
            );
        }
        Ok(length)
    }

    /// The setup wizard asks before the runtime exists. Nothing is kept between
    /// calls, so a pack replaced by the wizard is judged on its own bytes
    /// rather than on the file opened for the one it replaced.
    #[unsafe(no_mangle)]
    pub extern "C" fn clannad_ios_pack_check() -> *const std::ffi::c_char {
        use std::{ffi::CString, sync::OnceLock};
        static MESSAGE: OnceLock<CString> = OnceLock::new();
        let outcome = (|| -> Result<()> {
            let path = pack_path()?;
            let file = File::open(&path)
                .with_context(|| format!("没有找到 {}。请选择 standard.pak", path.display()))?;
            verify_pack(&file).map(|_| ())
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

    pub fn read_text(path: &str) -> Result<Cow<'static, str>> {
        let index = TEXTS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, index)| *index)
            .with_context(|| format!("资源包缺少文本 {path}"))?;
        match load(AssetData::Packed(index))? {
            Cow::Borrowed(bytes) => Ok(Cow::Borrowed(
                std::str::from_utf8(bytes).context("资源包文本编码异常")?,
            )),
            Cow::Owned(bytes) => Ok(Cow::Owned(
                String::from_utf8(bytes).context("资源包文本编码异常")?,
            )),
        }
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
    const ART_HASHES: &[(&str, &str)] =
        include!(concat!(env!("OUT_DIR"), "/android-art-hashes.rs"));

    pub fn original_art_sha256(path: &str) -> Option<&'static str> {
        ART_HASHES
            .iter()
            .find(|(source, _)| *source == path)
            .map(|(_, hash)| *hash)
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
        let name = CString::new(
            path.strip_prefix("assets/")
                .context("Invalid bundled text path")?,
        )?;
        let manager = APK_APP
            .get()
            .context("APK mounted before reading text")?
            .asset_manager();
        let mut asset = manager
            .open(&name)
            .with_context(|| format!("Missing APK text {path}"))?;
        let mut text = String::new();
        asset
            .read_to_string(&mut text)
            .with_context(|| format!("Read APK text {path}"))?;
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

    #[derive(Clone, Copy)]
    pub struct AssetSlice {
        data: AssetData,
        offset: usize,
        len: usize,
    }

    impl AssetSlice {
        pub fn whole(data: AssetData) -> Self {
            Self {
                data,
                offset: 0,
                len: resolve(data).len(),
            }
        }

        pub fn new(data: AssetData, offset: usize, len: usize) -> Result<Self> {
            ensure!(
                offset
                    .checked_add(len)
                    .is_some_and(|end| end <= resolve(data).len()),
                "资源切片越界"
            );
            Ok(Self { data, offset, len })
        }

        pub fn size(self) -> usize {
            self.len
        }

        pub fn load(self) -> Result<Cow<'static, [u8]>> {
            Ok(Cow::Borrowed(
                &resolve(self.data)[self.offset..self.offset + self.len],
            ))
        }
    }

    pub fn load(data: AssetData) -> Result<Cow<'static, [u8]>> {
        Ok(Cow::Borrowed(resolve(data)))
    }

    pub fn size(data: AssetData) -> usize {
        resolve(data).len()
    }
}
