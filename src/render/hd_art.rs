//! Optional per-image overrides. Geometry and UVs always come from the bundled art.
mod direct;
#[cfg(target_os = "macos")]
pub(crate) use direct::{remove_zips, select_zips, start_restore};
pub(crate) use direct::{restoring, zip_status};
mod import;
pub(crate) mod patch;
pub(crate) use import::{Progress, import_zips};

use anyhow::{Context, Result, ensure};
use image::{ImageDecoder, RgbaImage, codecs::webp::WebPDecoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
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
    if after() { "assets/tomoyo-after" } else { "assets" }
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
            && self.path.to_str().is_some_and(|path| {
                !path.contains(['\\', '\0'])
                    && path
                        .split('/')
                        .all(|part| !part.is_empty() && part != "." && part != "..")
            })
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
                    || (after() && manifest.pack_id == format!("tomoyo-after-art-animesharp-{scale}x"))),
            "高清包版本或倍率不匹配"
        );
        Ok(manifest)
    }
}

struct Layer {
    path: PathBuf,
    entry: Entry,
    failed: AtomicBool,
    archive: Option<Arc<direct::Pack>>,
}

impl Layer {
    fn bytes(&self) -> Result<Vec<u8>> {
        if let Some(pack) = &self.archive {
            return pack.read_member(&self.entry);
        }
        let file = fs::File::open(&self.path)?;
        ensure!(file.metadata()?.len() == self.entry.bytes, "图片大小不匹配");
        let mut bytes = Vec::new();
        file.take(self.entry.bytes + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn decode(&self, edge: u32) -> Result<RgbaImage> {
        let bytes = self.bytes()?;
        let decoder = self.entry.verify(&bytes)?;
        let (width, height) = decoder.dimensions();
        let rgba = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
        let largest = width.max(height);
        if largest <= edge {
            return Ok(rgba);
        }
        let scaled =
            |length| ((u64::from(length) * u64::from(edge) / u64::from(largest)) as u32).max(1);
        Ok(image::imageops::resize(
            &rgba,
            scaled(width),
            scaled(height),
            image::imageops::FilterType::Triangle,
        ))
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
    let dirs = directories::ProjectDirs::from("org", "springhill", "clannad-remake")
        .context("无法定位用户数据目录")?;
    Ok(dirs.data_local_dir().join(asset_root()).join("art-upscaled/imported"))
}

fn manual_roots() -> Vec<PathBuf> {
    let Ok(exe) = env::current_exe() else {
        return vec![];
    };
    let Some(dir) = exe.parent() else {
        return vec![];
    };
    let mut roots = vec![dir.join(asset_root()).join("art-upscaled")];
    if let Some(target) = dir.parent()
        && target.file_name().is_some_and(|name| name == "target")
        && let Some(project) = target.parent()
    {
        roots.push(project.join(asset_root()).join("art-upscaled"));
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(saves) = clannad_remake::persistence::save_directory()
            && let Some(user) = saves.parent()
        {
            roots.insert(0, user.join("assets/art-upscaled"));
        }
        if let Some(selected) = clannad_remake::asset_data::selected_root() {
            roots.insert(0, selected.join("assets/art-upscaled"));
        }
    }
    roots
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
        // The legacy 4× mount may be a direct ZIP selection or an unpacked
        // directory. A selected ZIP also participates in the no-downgrade check.
        let mut found = std::collections::HashSet::new();
        if !after()
            && let Some(direct) = direct::selected()
            && direct.attach(&mut pack, catalogue)
        {
            found.insert(4);
        }
        for root in manual {
            for scale in SCALES {
                // Respect the first valid external root for each scale.
                if found.contains(&scale) {
                    continue;
                }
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
                let date = manifest.release_version.as_deref().and_then(crate::updates::date_number);
                for (source, id) in manifest.source_map {
                    if let Some(entry) = manifest.results.get(&id)
                        && entry.usable(scale)
                    {
                        if let Some(index) = catalogue.resolve(&source, entry) {
                            let mut layer = entry.clone();
                            layer.scale.get_or_insert(scale);
                            layer.release_date = date;
                            if pack.add(index, &dir, layer) {
                                found.insert(scale);
                            }
                        } else if let Some(&index) = catalogue.paths.get(&source)
                            && dir.join(&entry.path).is_file()
                        {
                            pack.outdated_slots.insert(index);
                        }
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

    fn add(&mut self, index: usize, root: &Path, entry: Entry) -> bool {
        let Ok(path) = root.join(&entry.path).canonicalize() else {
            return false;
        };
        if path.starts_with(root)
            && path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == entry.bytes)
        {
            if self.slots[index].iter().any(|l| l.path == path) {
                return true;
            }
            self.slots[index].push(Layer {
                path,
                entry,
                failed: AtomicBool::new(false),
                archive: None,
            });
            return true;
        }
        false
    }

    pub(super) fn entry(&self, source: &str) -> Option<usize> {
        self.catalogue
            .paths
            .get(source)
            .copied()
            .filter(|&i| !self.slots[i].is_empty())
    }

    #[cfg(debug_assertions)]
    pub(super) fn path(&self, index: usize) -> &Path {
        let slot = &self.slots[index];
        &slot
            .iter()
            .find(|l| !l.failed.load(Ordering::Relaxed))
            .unwrap_or(&slot[0])
            .path
    }

    fn scale(&self, index: usize) -> u32 {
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
                current < target_scale || (current == target_scale &&
                    self.slots[*i].iter().find(|l| !l.failed.load(Ordering::Relaxed))
                        .and_then(|l| l.entry.release_date).zip(release.pack_date())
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

    // The installed macOS standard payloads are external. Confirm the actual
    // selected source as well as the build descriptor before using an override.
    pub(super) fn decode_checked(
        &self,
        index: usize,
        texture: usize,
        standard: &[u8],
        edge: u32,
    ) -> Result<(RgbaImage, u32)> {
        let replacement = self.catalogue.patch.as_ref().and_then(|p| p.texture_hash(texture));
        let expected = &self.catalogue.images[index].0;
        if !replacement.map_or_else(|| digest(standard) == *expected, |hash| hash == expected) {
            for layer in &self.slots[index] {
                layer.failed.store(true, Ordering::Relaxed);
            }
            anyhow::bail!("高清素材与当前外部原图不匹配");
        }
        self.decode(index, edge)
    }

    pub(super) fn decode(&self, index: usize, edge: u32) -> Result<(RgbaImage, u32)> {
        for layer in &self.slots[index] {
            if layer.failed.load(Ordering::Relaxed) {
                continue;
            }
            match layer.decode(edge) {
                Ok(rgba) => return Ok((rgba, layer.entry.scale.unwrap())),
                Err(error) => {
                    eprintln!("HD fallback: {}: {error}", layer.path.display());
                    if let Some(pack) = &layer.archive {
                        pack.mark_incomplete();
                    }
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
    static MAIN: LazyLock<RwLock<Arc<Pack>>> = LazyLock::new(|| open_library(false));
    static AFTER: LazyLock<RwLock<Arc<Pack>>> = LazyLock::new(|| open_library(true));
    if after() { &AFTER } else { &MAIN }
}

fn open_library(after: bool) -> RwLock<Arc<Pack>> {
    #[cfg(target_os = "macos")]
    if !after {
        // macOS 的外部资源根与直读 ZIP 需要后台恢复；先提供空快照，恢复完成后再 reload()。
        let catalogue = catalogue(patch::restore());
        return RwLock::new(Arc::new(Pack {
            slots: (0..catalogue.images.len()).map(|_| Vec::new()).collect(),
            catalogue,
            releases: [Installed::Missing; 2],
            outdated_slots: Default::default(),
        }));
    }
    let _ = after;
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
        &manual_roots(),
    );
    Arc::new(pack)
}

/// macOS 启动恢复或直读 ZIP 选择改变后重建当前作品的高清素材快照。
pub(crate) fn reload() {
    let next = load_layers(patch::active());
    *library().write().unwrap() = next;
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

pub(crate) fn available() -> bool {
    installed().coverage().installed() != 0
}
