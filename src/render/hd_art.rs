//! Optional per-image overrides. Geometry and UVs always come from the bundled art.
#[cfg(target_os = "android")]
pub(crate) mod android;
mod downscale;
mod import;
pub(crate) mod patch;
mod webp;
#[cfg(target_os = "android")]
mod zip_reader;
pub(crate) use import::import_zips;

use anyhow::{Context, Result, ensure};
use image::{ImageDecoder, RgbaImage, codecs::webp::WebPDecoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, LazyLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

include!(concat!(env!("OUT_DIR"), "/hd_sources.rs"));

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 8192;
const SCALES: [u32; 2] = [4, 2];

fn after() -> bool {
    clannad_remake::content::active().is_some()
}

// Worker threads have their own active work. Bind it at submission time so a
// switch of title cannot redirect a queued edit, thumbnail or ZIP import.
pub(crate) fn for_current_work<T>(job: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let book = after();
    move || {
        clannad_remake::content::select(book);
        job()
    }
}

fn asset_root() -> &'static str {
    if after() {
        "assets/tomoyo-after"
    } else {
        "assets"
    }
}

#[derive(Deserialize)]
struct Manifest {
    format_version: u32,
    #[serde(default)]
    release_version: Option<String>,
    pack_id: String,
    scale: u32,
    source_map: HashMap<String, String>,
    results: HashMap<String, Entry>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    path: PathBuf,
    status: String,
    lossless_verified: bool,
    bytes: u64,
    input_size: [u32; 2],
    size: [u32; 2],
    input_sha256: String,
    sha256: String,
    #[serde(default)]
    scale: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release_date: Option<u32>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Entry {
    fn usable(&self, pack_scale: u32) -> bool {
        let scale = self.scale.unwrap_or(pack_scale);
        (scale == pack_scale || scale == 1)
            && self.status == "ready"
            && self.lossless_verified
            && (1..=MAX_FILE_BYTES).contains(&self.bytes)
            && valid_hash(&self.input_sha256)
            && valid_hash(&self.sha256)
            && self.path.extension().is_some_and(|ext| ext == "webp")
            && self
                .path
                .components()
                .all(|p| matches!(p, Component::Normal(_)))
            && self
                .input_size
                .iter()
                .zip(self.size)
                .all(|(&input, output)| {
                    (1..=MAX_IMAGE_EDGE).contains(&output)
                        && input.checked_mul(scale) == Some(output)
                })
    }

    fn verify<'a>(&self, bytes: &'a [u8]) -> Result<WebPDecoder<Cursor<&'a [u8]>>> {
        ensure!(
            bytes.len() as u64 == self.bytes && digest(bytes) == self.sha256,
            "图片校验失败"
        );
        let decoder = WebPDecoder::new(Cursor::new(bytes)).context("无法读取 WebP 图片")?;
        ensure!(decoder.dimensions() == self.size.into(), "图片尺寸不匹配");
        Ok(decoder)
    }
}

// One coverage slot per distinct source, regardless of aliases or part boundaries.
#[derive(Default, Clone)]
struct Catalogue {
    patch: Option<Arc<patch::Layer>>,
    paths: BTreeMap<String, usize>,
    images: Vec<(String, [u32; 2])>,
    hashes: HashMap<String, usize>,
}

impl Catalogue {
    fn add(&mut self, path: &str, hash: &str, size: [u32; 2]) {
        let index = *self.hashes.entry(hash.to_owned()).or_insert_with(|| {
            self.images.push((hash.to_owned(), size));
            self.images.len() - 1
        });
        self.paths.insert(path.to_owned(), index);
    }

    fn resolve(&self, source: &str, entry: &Entry) -> Option<usize> {
        let &index = self.paths.get(source)?;
        let (hash, size) = &self.images[index];
        (entry.input_sha256 == *hash && entry.input_size == *size).then_some(index)
    }
}

fn catalogue(patch: Option<Arc<patch::Layer>>) -> Catalogue {
    let mut catalogue = Catalogue::default();
    let work = clannad_remake::content::active_work();
    let mut add = |path: &str, original: &str, size| {
        let overlay_hash = clannad_remake::overlay::standard_art_hash(&work, path);
        let hash = patch
            .as_ref()
            .and_then(|p| p.custom_hash(path))
            .or(overlay_hash.as_deref())
            .or_else(|| patch.as_ref().and_then(|p| p.hash(path)))
            .unwrap_or(original);
        catalogue.add(path, hash, size);
    };
    if let Some(book) = clannad_remake::content::active() {
        for art in &book.art {
            if let Some((hash, input)) = book.art_sources.get(&art.texture) {
                add(art.path, hash, *input);
            }
        }
    } else {
        for &(path, hash, size) in HD_SOURCES {
            add(path, hash, size);
        }
    }
    catalogue.patch = patch;
    catalogue
}

impl Manifest {
    fn read(reader: impl Read, scale: u32) -> Result<Self> {
        let mut bytes = Vec::new();
        reader.take(MAX_MANIFEST + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_MANIFEST, "高清清单过大");
        let manifest: Self = serde_json::from_slice(&bytes).context("高清清单格式不正确")?;
        ensure!(
            manifest.format_version == 1
                && manifest.scale == scale
                && (manifest.pack_id == format!("clannad-art-animesharp-{scale}x")
                    || (after()
                        && manifest.pack_id == format!("tomoyo-after-art-animesharp-{scale}x"))),
            "高清包版本或倍率不匹配"
        );
        Ok(manifest)
    }
}

struct Layer {
    /// 只有 Android 的 APK 流式层带代际；桌面端的层永远来自本地文件。
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    generation: Option<(i64, u32)>,
    path: PathBuf,
    entry: Entry,
    failed: AtomicBool,
}

impl Layer {
    fn bytes(&self) -> Result<Vec<u8>> {
        let file = fs::File::open(&self.path)?;
        ensure!(file.metadata()?.len() == self.entry.bytes, "图片大小不匹配");
        let mut bytes = Vec::new();
        file.take(self.entry.bytes + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn decode(&self, edge: u32, cancelled: &impl Fn() -> bool) -> Result<Option<RgbaImage>> {
        let entry = &self.entry;
        #[cfg(target_os = "android")]
        let bytes = if let Some((generation, zip_scale)) = self.generation {
            let path = self.path.to_str().context("无效路径")?;
            let Some(data) = android::read(generation, zip_scale, path, entry.bytes, cancelled)?
            else {
                return Ok(None);
            };
            data
        } else {
            self.bytes()?
        };
        #[cfg(not(target_os = "android"))]
        let bytes = self.bytes()?;
        if cancelled() {
            return Ok(None);
        }
        ensure!(
            entry.bytes == bytes.len() as u64 && digest(&bytes) == entry.sha256,
            "图片校验失败"
        );
        super::textures::background_decode(|| webp::decode(bytes, entry.size, edge, cancelled))
    }
}

pub(crate) struct Pack {
    catalogue: Catalogue,
    slots: Vec<Vec<Layer>>,
    releases: [Installed; 2],
    outdated_slots: std::collections::HashSet<usize>,
}

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Installed {
    #[default]
    Missing,
    Undated,
    Dated(u32),
}

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) struct Coverage {
    pub total: usize,
    pub double: usize,
    pub quad: usize,
    pub outdated: usize,
}

impl Coverage {
    pub fn installed(self) -> usize {
        self.double + self.quad
    }
    pub fn missing(self) -> usize {
        self.total.saturating_sub(self.installed())
    }
    pub fn truly_missing(self) -> usize {
        self.missing().saturating_sub(self.outdated)
    }
}

fn managed_root() -> Result<PathBuf> {
    Ok(crate::updates::data_local_dir()?
        .join(asset_root())
        .join("art-upscaled/imported"))
}

static LINKED: RwLock<Option<(i64, Manifest)>> = RwLock::new(None);
pub(crate) fn installed_scale() -> Option<u32> {
    let counts = installed().coverage();
    if counts.quad > 0 {
        Some(4)
    } else if counts.double > 0 {
        Some(2)
    } else {
        None
    }
}
pub(crate) fn available() -> bool {
    installed_scale().is_some()
}
pub(crate) fn needs_supplement() -> bool {
    installed().coverage().missing() > 0
}

impl Pack {
    fn load(catalogue: &Catalogue, managed: &[Entry], root: &Path, manual: &[PathBuf]) -> Self {
        let mut pack = Self {
            catalogue: catalogue.clone(),
            slots: (0..catalogue.images.len()).map(|_| Vec::new()).collect(),
            releases: [Installed::Missing; 2],
            outdated_slots: std::collections::HashSet::new(),
        };
        let mut stale_managed_count = 0usize;
        for entry in managed {
            if let Some(index) = catalogue.hashes.get(&entry.input_sha256)
                && catalogue.images[*index].1 == entry.input_size
                && entry.path == Path::new(&format!("{}.webp", entry.sha256))
                && let Some(scale @ (1 | 2 | 4)) = entry.scale
                && entry.usable(scale)
            {
                pack.add(*index, root, entry.clone());
            } else if root.join(&entry.path).is_file() {
                stale_managed_count += 1;
            }
        }
        for root in manual {
            for scale in SCALES {
                let dir = root.join(format!("{scale}x"));
                let Ok(dir) = dir.canonicalize() else {
                    continue;
                };
                let Ok(file) = fs::File::open(dir.join("manifest.json")) else {
                    continue;
                };
                let Ok(manifest) = Manifest::read(file, scale) else {
                    continue;
                };
                let date = manifest
                    .release_version
                    .as_deref()
                    .and_then(crate::updates::date_number);
                for (source, id) in manifest.source_map {
                    if let Some(entry) = manifest.results.get(&id)
                        && entry.usable(scale)
                    {
                        if let Some(index) = catalogue.resolve(&source, entry) {
                            let mut layer = entry.clone();
                            layer.scale.get_or_insert(scale);
                            layer.release_date = date;
                            pack.add(index, &dir, layer);
                        } else if let Some(&index) = catalogue.paths.get(&source)
                            && dir.join(&entry.path).is_file()
                        {
                            pack.outdated_slots.insert(index);
                        }
                    }
                }
            }
        }
        if !after()
            && let Some((generation, m)) = &*LINKED.read().unwrap()
        {
            let date = m
                .release_version
                .as_deref()
                .and_then(crate::updates::date_number);
            for (source, id) in &m.source_map {
                if let Some(entry) = m.results.get(id)
                    && entry.usable(m.scale)
                {
                    if let Some(i) = catalogue.resolve(source, entry) {
                        let mut entry = entry.clone();
                        entry.scale.get_or_insert(m.scale);
                        entry.release_date = date;
                        pack.slots[i].push(Layer {
                            path: entry.path.clone(),
                            entry,
                            generation: Some((*generation, m.scale)),
                            failed: AtomicBool::new(false),
                        });
                    } else if let Some(&i) = catalogue.paths.get(source) {
                        pack.outdated_slots.insert(i);
                    }
                }
            }
        }
        // Only count an outdated slot if no valid layer currently covers it.
        pack.outdated_slots.retain(|&i| pack.slots[i].is_empty());
        // Account for stale managed entries whose original source image was updated via patch/overlay.
        if stale_managed_count > 0 {
            let empty_indices: Vec<usize> = (0..pack.slots.len())
                .filter(|&i| pack.slots[i].is_empty() && !pack.outdated_slots.contains(&i))
                .take(stale_managed_count)
                .collect();
            for i in empty_indices {
                pack.outdated_slots.insert(i);
            }
        }
        for slot in &mut pack.slots {
            slot.sort_by_key(|layer| std::cmp::Reverse(layer.entry.scale));
            // Only the effective layer counts. A 4× replacement supersedes a 2× copy.
            let Some(layer) = slot.first() else { continue };
            let index = match layer.entry.scale {
                Some(2) => 0,
                Some(4) => 1,
                _ => continue,
            };
            let installed = &mut pack.releases[index];
            *installed = match (*installed, layer.entry.release_date) {
                (Installed::Missing, Some(day)) => Installed::Dated(day),
                (Installed::Dated(old), Some(day)) => Installed::Dated(old.min(day)),
                _ => Installed::Undated,
            };
        }
        pack
    }

    pub(crate) fn releases(&self) -> [Installed; 2] {
        self.releases
    }

    fn add(&mut self, index: usize, root: &Path, entry: Entry) {
        let Ok(path) = root.join(&entry.path).canonicalize() else {
            return;
        };
        if path.starts_with(root)
            && path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == entry.bytes)
            && !self.slots[index].iter().any(|l| l.path == path)
        {
            self.slots[index].push(Layer {
                generation: None,
                path,
                entry,
                failed: AtomicBool::new(false),
            });
        }
    }

    pub(super) fn entry(&self, source: &str) -> Option<usize> {
        self.catalogue
            .paths
            .get(source)
            .copied()
            .filter(|&i| !self.slots[i].is_empty())
    }

    pub(super) fn path(&self, index: usize) -> &Path {
        let slot = &self.slots[index];
        &slot
            .iter()
            .find(|l| !l.failed.load(Ordering::Relaxed))
            .unwrap_or(&slot[0])
            .path
    }

    pub(super) fn scale(&self, index: usize) -> u32 {
        self.slots[index]
            .iter()
            .find(|l| !l.failed.load(Ordering::Relaxed))
            .and_then(|l| l.entry.scale)
            .unwrap_or(0)
    }

    pub(crate) fn coverage(&self) -> Coverage {
        let mut status = Coverage {
            total: self.slots.len(),
            outdated: self.outdated_slots.len(),
            ..Default::default()
        };
        for i in 0..status.total {
            match self.scale(i) {
                4 => status.quad += 1,
                2 => status.double += 1,
                _ => {}
            }
        }
        status
    }

    /// Selects ONLY the parts from an online HD release that contain missing,
    /// outdated, or lower-resolution images for the requested target `scale`.
    pub(crate) fn select_needed_parts(
        &self,
        release: &clannad_update::manifest::HdPackRelease,
    ) -> Vec<clannad_update::manifest::HdPartEntry> {
        let target_scale = release.scale;
        let needed_hashes: std::collections::HashSet<&str> = self
            .catalogue
            .images
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let current = self.scale(*i);
                current < target_scale
                    || (current == target_scale
                        && self.slots[*i]
                            .iter()
                            .find(|l| !l.failed.load(Ordering::Relaxed))
                            .and_then(|l| l.entry.release_date)
                            .zip(release.pack_date())
                            .is_some_and(|(installed, latest)| installed < latest))
            })
            .map(|(_, (h, _))| h.as_str())
            .collect();
        if needed_hashes.is_empty() {
            return Vec::new();
        }
        release
            .parts
            .iter()
            .filter(|part| {
                part.source_hashes.is_empty()
                    || part
                        .source_hashes
                        .iter()
                        .any(|h| needed_hashes.contains(h.as_str()))
            })
            .cloned()
            .collect()
    }

    pub(crate) fn missing_paths(&self) -> impl Iterator<Item = &str> {
        self.catalogue
            .paths
            .iter()
            .filter_map(|(path, &i)| (self.scale(i) < 2).then_some(path.as_str()))
    }

    pub(super) fn decode_bytes(&self, index: usize) -> u64 {
        self.slots[index]
            .iter()
            .map(|l| {
                let [w, h] = l.entry.size;
                u64::from(w) * u64::from(h) * 12 + l.entry.bytes * 3
            })
            .max()
            .unwrap_or(0)
    }
    pub(super) fn texture_bytes(&self, index: usize, edge: u32) -> u64 {
        self.slots[index]
            .iter()
            .map(|l| {
                let (w, h) = webp::dimensions(l.entry.size, edge);
                u64::from(w) * u64::from(h) * 4
            })
            .max()
            .unwrap_or(0)
    }
    pub(super) fn decode(
        &self,
        index: usize,
        _standard: &[u8],
        _source: Option<&str>,
        edge: u32,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<RgbaImage>> {
        for layer in &self.slots[index] {
            if cancelled() {
                return Ok(None);
            }
            if layer.failed.load(Ordering::Relaxed) {
                continue;
            }
            match layer.decode(edge, &cancelled) {
                Ok(rgba) => return Ok(rgba),
                Err(_) if cancelled() => return Ok(None),
                Err(error) => {
                    eprintln!("HD fallback: {}: {error}", layer.path.display());
                    layer.failed.store(true, Ordering::Relaxed);
                }
            }
        }
        anyhow::bail!("没有可用的高清图")
    }
}

// Publishing a new immutable snapshot invalidates the GPU cache on its next frame.
// In-flight requests keep their old snapshot and cannot overwrite the new one.
static INSTALL: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn library() -> &'static RwLock<Arc<Pack>> {
    static MAIN: LazyLock<RwLock<Arc<Pack>>> = LazyLock::new(open_library);
    static AFTER: LazyLock<RwLock<Arc<Pack>>> = LazyLock::new(open_library);
    if after() { &AFTER } else { &MAIN }
}

fn open_library() -> RwLock<Arc<Pack>> {
    RwLock::new(load_layers(patch::restore()))
}

fn load_layers(patch: Option<Arc<patch::Layer>>) -> Arc<Pack> {
    let root = managed_root().ok().and_then(|p| p.canonicalize().ok());
    let entries = root
        .as_deref()
        .and_then(|d| import::read_index(d).ok())
        .unwrap_or_default();
    let pack = Pack::load(
        &catalogue(patch),
        &entries,
        root.as_deref().unwrap_or(Path::new("")),
        &[],
    );
    Arc::new(pack)
}

pub(crate) fn installed() -> Arc<Pack> {
    library().read().unwrap().clone()
}

/// Rebuilds the active HD pack catalogue after a v2 content overlay updates standard artwork,
/// re-matching every HD image against the updated standard source hashes.
pub(crate) fn reload_after_overlay() {
    let _guard = INSTALL.lock().unwrap();
    let patch = patch::restore();
    let next = load_layers(patch);
    *library().write().unwrap() = next;
}
