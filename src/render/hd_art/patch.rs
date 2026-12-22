//! Version-specific standard art. ZIP releases and individual image corrections
//! have separate atomic commits. Neither source can choose a destination path.
mod download;
mod images;
#[cfg(target_os = "android")]
mod picker;
use super::MAX_FILE_BYTES;
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use image::{ImageDecoder, codecs::webp::WebPDecoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};
include!(concat!(env!("OUT_DIR"), "/hd_sources.rs"));
static INSTALL: Mutex<()> = Mutex::new(());
static ACTIVE: LazyLock<RwLock<Option<Arc<Layer>>>> = LazyLock::new(|| RwLock::new(restore()));
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

use crate::updates::{PATCH_LIMIT, REPO, VERSION};
use clannad_remake::assets::Art;
pub(crate) use download::DownloadFailed;
use image::{DynamicImage, codecs::png::PngDecoder};
pub(crate) use images::custom;
use std::{
    fs::File,
    io::Write,
    sync::{Mutex, atomic::AtomicUsize},
};
use zip::ZipArchive;

const MAX_COUNT: usize = 1024;
const INDEX: &str = "patch.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u8,
    game: String,
    revision: u32,
    images: Vec<Picture>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Picture {
    path: String,
    base_sha256: String,
    sha256: String,
}

struct Entry {
    path: String,
    sha256: String,
    size: [u32; 2],
}

#[derive(Default)]
pub(crate) struct Layer {
    pub revision: u32,
    file: Option<Mutex<ZipArchive<File>>>,
    entries: HashMap<usize, Entry>,
    paths: HashMap<String, usize>,
    images: images::Images,
}

pub(crate) enum Source {
    #[cfg(target_os = "android")]
    Picker,
    Local(PathBuf),
    Images(Vec<PathBuf>),
    Custom(custom::Edit),
    Online {
        revision: u32,
        bytes: u64,
        sha256: String,
    },
}

impl Source {
    pub fn selected(mut paths: Vec<PathBuf>) -> Self {
        if paths.len() == 1
            && paths[0]
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            Self::Local(paths.pop().unwrap())
        } else {
            Self::Images(paths)
        }
    }
}

fn png_dimensions(bytes: &[u8]) -> [u32; 2] {
    let dim = |start| u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap());
    [dim(16), dim(20)]
}

// Only the explicit, bundled opening bindings missing from the main catalogue.
// Never enumerate the rest of the base textures (title art, UI or movies).
static OPENING: LazyLock<Vec<(Art, String)>> = LazyLock::new(|| {
    let textures = crate::render::base_textures();
    crate::render::OPENING_ART
        .iter()
        .filter_map(|&(resource, scene)| {
            if clannad_remake::assets::art(resource).is_some() {
                return None;
            }
            let texture = crate::render::scene_texture(scene);
            let (Some(bytes), Some(path)) = textures[texture] else {
                return None;
            };
            let size = png_dimensions(bytes);
            Some((
                Art {
                    resource,
                    texture,
                    path,
                    bytes: Some(clannad_remake::asset_data::embedded(bytes)),
                    size: size.map(|v| v as f32),
                    sprite_rect: [0., 0., 1280., 720.],
                },
                digest(bytes),
            ))
        })
        .collect()
});

// Both file pickers and ZIP manifests resolve against the exact same set of
// assets from this build. Keep the canonical path even for case-insensitive IDs.
struct Target {
    art: &'static Art,
    base: &'static str,
    size: [u32; 2],
}
static TARGETS: LazyLock<HashMap<String, Target>> = LazyLock::new(|| {
    let textures: HashMap<_, _> = clannad_remake::assets::CHAPTER_ART
        .iter()
        .map(|art| (art.path.replace('\\', "/"), art))
        .collect();
    HD_SOURCES
        .iter()
        .filter_map(|&(path, base, size)| {
            let path = path.replace('\\', "/");
            let name = path.rsplit('/').next()?;
            if !path.starts_with("assets/art/")
                || !path.ends_with(".png")
                || !["CG", "FG", "BG"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
            {
                return None;
            }
            let art = *textures.get(&path)?;
            art.bytes?;
            Some((path, Target { art, base, size }))
        })
        .chain(OPENING.iter().map(|(art, base)| {
            (
                art.path.to_owned(),
                Target {
                    art,
                    base,
                    size: art.size.map(|v| v as u32),
                },
            )
        }))
        .collect()
});

#[derive(Default)]
pub(crate) struct Progress {
    pub percent: AtomicUsize,
    pub direct: AtomicBool,
    pub validating: AtomicBool,
    pub cancel: AtomicBool,
}
impl Progress {
    fn advance(&self, done: u64, total: u64) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Relaxed), "已取消美术更新");
        self.percent
            .store((100 * done / total.max(1)) as usize, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(target_os = "android")]
static APP_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub(crate) fn set_app_dir(path: PathBuf) {
    let _ = APP_DIR.set(path);
}
#[cfg(target_os = "android")]
fn location() -> Result<PathBuf> {
    Ok(APP_DIR
        .get()
        .context("无法定位应用目录")?
        .join("art-patches")
        .join(VERSION))
}

#[cfg(not(target_os = "android"))]
fn location() -> Result<PathBuf> {
    Ok(clannad_remake::persistence::save_directory()?
        .with_file_name("art-patches")
        .join(VERSION))
}

fn read(zip: &mut ZipArchive<File>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let member = zip.by_name(name).context("美术包缺少图片或清单")?;
    let size = member.size();
    ensure!(
        size > 0
            && size <= limit
            && member.is_file()
            && !member.is_symlink()
            && !member.encrypted()
            && member.name_raw() == name.as_bytes(),
        "美术包文件无效"
    );
    let mut bytes = Vec::new();
    member.take(size + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == size, "美术包内容不完整");
    Ok(bytes)
}

impl Layer {
    fn open(file: File) -> Result<Self> {
        ensure!(file.metadata()?.len() <= PATCH_LIMIT, "美术包超过 512 MiB");
        let mut zip = ZipArchive::new(file).context("无法读取美术 ZIP，请重新下载")?;
        ensure!(
            (2..=MAX_COUNT + 1).contains(&zip.len()),
            "美术包文件数量异常"
        );
        let manifest: Manifest = serde_json::from_slice(&read(&mut zip, INDEX, 1 << 20)?)
            .context("请选择美术更新 ZIP")?;
        ensure!(
            manifest.schema == 1 && manifest.revision > 0 && manifest.images.len() + 1 == zip.len(),
            "美术包清单无效"
        );
        ensure!(
            manifest.game == VERSION,
            "请选择适用于 v{VERSION} 的美术更新包"
        );
        let mut entries = HashMap::new();
        let mut paths = HashMap::new();
        let mut total = 0u64;
        for pic in manifest.images {
            let path = pic.path;
            let &Target { art, base, size } =
                TARGETS.get(&path).context("美术包包含不支持的图片")?;
            let texture = art.texture;
            ensure!(base == pic.base_sha256, "美术包与当前游戏素材版本不符");
            ensure!(
                valid_hash(&pic.sha256) && !entries.contains_key(&texture),
                "美术包图片记录无效"
            );
            let member = zip.by_name(&path).context("美术包缺少指定图片")?;
            ensure!(member.size() <= MAX_FILE_BYTES, "单张图片过大");
            total += member.size();
            ensure!(total <= PATCH_LIMIT, "美术包解压后超过 512 MiB");
            paths.insert(path.clone(), texture);
            entries.insert(
                texture,
                Entry {
                    path,
                    sha256: pic.sha256,
                    size,
                },
            );
        }
        Ok(Self {
            revision: manifest.revision,
            file: Some(Mutex::new(zip)),
            entries,
            paths,
            images: images::Images::default(),
        })
    }

    pub(super) fn hash(&self, path: &str) -> Option<&str> {
        let path = path.replace('\\', "/");
        self.images.hash(&path).or_else(|| self.package_hash(&path))
    }

    pub(super) fn compatible(&self, source: &str, hd_input: &str) -> bool {
        self.hash(source).is_none_or(|hash| hash == hd_input)
    }

    fn package_hash(&self, path: &str) -> Option<&str> {
        self.paths
            .get(path)
            .map(|i| self.entries[i].sha256.as_str())
    }

    fn decode(&self, entry: &Entry) -> Result<DynamicImage> {
        let file = self.file.as_ref().context("缺少美术更新包")?;
        let bytes = read(&mut *file.lock().unwrap(), &entry.path, MAX_FILE_BYTES)?;
        ensure!(digest(&bytes) == entry.sha256, "美术图片校验失败");
        let decoder = PngDecoder::new(Cursor::new(bytes)).context("图片格式不正确")?;
        ensure!(
            decoder.dimensions() == entry.size.into(),
            "替换图片的尺寸与游戏不符"
        );
        DynamicImage::from_decoder(decoder).context("美术图片无法解码")
    }

    fn validate(&self, progress: &Progress) -> Result<()> {
        progress.percent.store(0, Ordering::Relaxed);
        progress.validating.store(true, Ordering::Relaxed);
        for (i, entry) in self.entries.values().enumerate() {
            progress.advance(i as u64, self.entries.len() as u64)?;
            self.decode(entry)?;
        }
        progress.advance(1, 1)
    }
}

fn package_at(root: &Path) -> Result<Layer> {
    match File::open(root.join("active.zip")) {
        Ok(file) => Layer::open(file),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Layer::default()),
        Err(e) => Err(e.into()),
    }
}

fn restore_at(root: &Path) -> Option<Arc<Layer>> {
    let mut layer = package_at(root).unwrap_or_else(|err| {
        eprintln!("美术更新包不可用：{err}");
        Layer::default()
    });
    layer.images = images::load(root, &layer).unwrap_or_else(|err| {
        eprintln!("本地图片索引不可用：{err}");
        images::Images::default()
    });
    (layer.revision > 0 || layer.images.len() > 0).then(|| Arc::new(layer))
}

pub(super) fn restore() -> Option<Arc<Layer>> {
    restore_at(&location().ok()?)
}

pub(crate) fn active() -> Option<Arc<Layer>> {
    ACTIVE.read().unwrap().clone()
}

pub(crate) fn revision() -> u32 {
    active().map_or(0, |layer| layer.revision)
}

pub(crate) fn image_count() -> usize {
    active().map_or(0, |layer| layer.images.len())
}

pub(crate) fn image(index: usize) -> Option<DynamicImage> {
    let layer = active()?;
    if let Some(image) = layer.images.decode(index) {
        return Some(image);
    }
    let entry = layer.entries.get(&index)?;
    layer
        .decode(entry)
        .inspect_err(|err| eprintln!("美术包图片读取失败，已回退 {}：{err}", entry.path))
        .ok()
}

pub(crate) fn contains(index: usize) -> bool {
    active().is_some_and(|layer| layer.images.contains(index) || layer.entries.contains_key(&index))
}

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn copy(
    mut reader: impl Read,
    output: &mut File,
    size: u64,
    progress: &Progress,
) -> Result<String> {
    ensure!((1..=PATCH_LIMIT).contains(&size), "美术包大小不符合要求");
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0;
    loop {
        progress.advance(done, size)?;
        let n = reader.read(&mut buf).context("读取中断，请重试")?;
        if n == 0 {
            break;
        }
        done += n as u64;
        ensure!(done <= size, "美术包大小不符");
        output.write_all(&buf[..n]).context(download::WriteFailed)?;
        hash.update(&buf[..n]);
    }
    ensure!(done == size, "美术包不完整，请重新下载");
    output.sync_all().context(download::WriteFailed)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn stage(source: Source, output: &mut File, progress: &Progress) -> Result<Option<u32>> {
    match source {
        #[cfg(target_os = "android")]
        Source::Picker => anyhow::bail!("未选择美术资源"),
        Source::Images(_) | Source::Custom(_) => anyhow::bail!("请选择一个 ZIP 或一组图片"),
        Source::Local(path) => {
            let input = File::open(path).context("无法打开所选 ZIP")?;
            ensure!(input.metadata()?.is_file(), "请选择一个 ZIP 文件");
            let size = input.metadata()?.len();
            copy(input, output, size, progress)?;
            Ok(None)
        }
        Source::Online {
            revision,
            bytes,
            sha256,
        } => {
            download::fetch(
                output,
                progress,
                revision,
                bytes,
                &sha256,
                download::request,
            )?;
            Ok(Some(revision))
        }
    }
}

// Keep the old file handle alive for background jobs while swapping the disk
// entry. The next frame drops the old queues and their outstanding results.
fn install_at(root: &Path, source: Source, progress: &Progress) -> Result<Arc<Layer>> {
    fs::create_dir_all(root).context("无法创建美术更新目录")?;
    let lock = File::open(root)?;
    crate::file_lock::try_exclusive(&lock, "另一个游戏正在更新美术")?;
    let batch = match &source {
        Source::Images(paths) => Some(images::Batch::Files(paths)),
        Source::Custom(edit) => Some(images::Batch::Reviewed(edit)),
        _ => None,
    };
    if let Some(batch) = batch {
        let mut layer = package_at(root)?;
        layer.images = images::import(root, &layer, batch, progress)?;
        let _ = lock.sync_all();
        return Ok(Arc::new(layer));
    }
    let active = root.join("active.zip");
    let temp = root.join("incoming.tmp");
    if temp.exists() {
        fs::remove_file(&temp)?;
    }
    let mut file = File::create_new(&temp)?;
    let temp = Temporary(temp);
    let expected = stage(source, &mut file, progress)?;
    drop(file);
    let mut layer = Layer::open(File::open(&temp.0)?)?;
    ensure!(
        expected.is_none_or(|v| v == layer.revision),
        "下载包的版本与发布清单不符"
    );
    if let Ok(previous) =
        File::open(&active).and_then(|file| Layer::open(file).map_err(std::io::Error::other))
    {
        ensure!(
            previous.revision <= layer.revision,
            "已安装更高版本的美术包"
        );
    }
    layer.validate(progress)?;
    layer.images = images::load(root, &layer)?;
    progress.advance(1, 1)?;
    fs::rename(&temp.0, active).context("无法保存美术更新")?;
    layer.images.prune_stale(root);
    let _ = lock.sync_all();
    Ok(Arc::new(layer))
}

pub(crate) fn install(source: Source, progress: &Progress) -> Result<usize> {
    let _guard = INSTALL
        .try_lock()
        .map_err(|_| anyhow::anyhow!("正在更新美术，请稍后重试"))?;
    #[cfg(target_os = "android")]
    let selection;
    #[cfg(target_os = "android")]
    let source = if matches!(source, Source::Picker) {
        selection = picker::pick(progress)?;
        Source::selected(selection.paths.clone())
    } else {
        source
    };
    let _ = active();
    let selected = match &source {
        Source::Images(paths) => Some(paths.len()),
        Source::Custom(edit) => Some(edit.len()),
        _ => None,
    };
    let layer = install_at(&location()?, source, progress)?;
    let count = selected.unwrap_or(layer.entries.len());
    *ACTIVE.write().unwrap() = Some(layer);
    Ok(count)
}

#[cfg(target_os = "android")]
pub(crate) fn pick_custom(many: bool, global: bool) -> Result<custom::Review> {
    let _guard = INSTALL.try_lock().map_err(|_| anyhow::anyhow!("正在更新美术，请稍后重试"))?;
    let selection = picker::select(if global { None } else { Some(many) })?;
    ensure!(many || selection.paths.len() == 1, "多张图片请使用批量导入");
    if global {
        custom::review_import(&selection.paths)
    } else {
        custom::review(&selection.paths)
    }
}

#[cfg(target_os = "android")]
pub(crate) fn export_custom(keys: &[usize], all: bool, name: &str) -> Result<()> {
    let dir = location()?.join(".export");
    fs::create_dir_all(&dir)?;
    let temp = Temporary(dir.join(name));
    custom::export(keys, all, &temp.0)?;
    picker::publish(&temp.0)
}

// In the desktop harness of this mobile branch, use drag-and-drop for import.
#[cfg(not(target_os = "android"))]
pub(crate) fn pick_custom(_: bool, _: bool) -> Result<custom::Review> {
    anyhow::bail!("请将图片拖入窗口")
}

#[cfg(not(target_os = "android"))]
pub(crate) fn export_custom(keys: &[usize], all: bool, name: &str) -> Result<()> {
    let path = std::env::current_dir()?.join(name);
    ensure!(!path.exists(), "请先移走工作目录下的同名文件");
    custom::export(keys, all, &path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn updates_art_patch_activates_only_after_full_validation() {
        let root = std::env::temp_dir().join(format!("art-zip-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let input = root.join("manual.zip");
        let active = root.join("active.zip");
        let &(path, base, [w, h]) = HD_SOURCES
            .iter()
            .filter(|(p, _, _)| p.rsplit('/').next().unwrap().starts_with("CG"))
            .min_by_key(|(_, _, [w, h])| w * h)
            .unwrap();
        let png = |width| {
            let mut data = Cursor::new(Vec::new());
            RgbaImage::new(width, h)
                .write_to(&mut data, image::ImageFormat::Png)
                .unwrap();
            data.into_inner()
        };
        let bytes = png(w);
        let hash = digest(&bytes);
        let write =
            |revision: u32, game: &str, old: &str, check: &str, image: &[u8], extra: bool| {
                let mut zip = ZipWriter::new(File::create(&input).unwrap());
                let options = SimpleFileOptions::default();
                zip.start_file(INDEX, options).unwrap();
                let json = serde_json::json!({"schema":1,"game":game,"revision":revision,
                "images":[{"path":path,"base_sha256":old,"sha256":check}]});
                zip.write_all(json.to_string().as_bytes()).unwrap();
                zip.start_file(path, options).unwrap();
                zip.write_all(image).unwrap();
                if extra {
                    zip.start_file("../not-an-image", options).unwrap();
                    zip.write_all(b"invalid").unwrap();
                }
                zip.finish().unwrap();
            };
        let import = || install_at(&root, Source::Local(input.clone()), &Progress::default());
        write(2, VERSION, base, &hash, &bytes, false);
        let first = import().unwrap();
        assert!(first.compatible(path, &hash));
        assert!(!first.compatible(path, base));
        assert_ne!(hash, base);
        let saved = fs::read(&active).unwrap();
        write(1, VERSION, base, &hash, &bytes, false);
        assert!(import().is_err());
        write(3, "99.0.0", base, &hash, &bytes, false);
        assert!(import().is_err());
        write(3, VERSION, &hash, &hash, &bytes, false);
        assert!(import().is_err());
        write(3, VERSION, base, base, &bytes, false);
        assert!(import().is_err());
        let wrong = png(w + 1);
        write(3, VERSION, base, &digest(&wrong), &wrong, false);
        assert!(import().is_err());
        write(3, VERSION, base, &hash, &bytes, true);
        assert!(import().is_err());
        write(3, VERSION, base, &hash, &bytes, false);
        let cancel = Progress::default();
        cancel.cancel.store(true, Ordering::Relaxed);
        assert!(install_at(&root, Source::Local(input.clone()), &cancel).is_err());
        assert_eq!(fs::read(&active).unwrap(), saved);
        assert!(!root.join("incoming.tmp").exists());
        assert_eq!(import().unwrap().revision, 3);
        let reopened = Layer::open(File::open(&active).unwrap()).unwrap();
        assert_eq!(reopened.revision, 3);
        let correction = root.join(Path::new(path).file_name().unwrap());
        let colored = |value| {
            let mut data = Cursor::new(Vec::new());
            RgbaImage::from_pixel(w, h, image::Rgba([value, 5, 6, 255]))
                .write_to(&mut data, image::ImageFormat::Png)
                .unwrap();
            data.into_inner()
        };
        let manual = colored(42);
        fs::write(&correction, &manual).unwrap();
        let prior = fs::read(&active).unwrap();
        let overlay = install_at(
            &root,
            Source::selected(vec![correction]),
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(overlay.revision, 3);
        assert_eq!(overlay.hash(path).unwrap(), digest(&manual));
        assert_eq!(fs::read(&active).unwrap(), prior);
        write(4, VERSION, base, &hash, &bytes, false);
        assert_eq!(import().unwrap().hash(path).unwrap(), digest(&manual));
        let updated = colored(43);
        write(5, VERSION, base, &digest(&updated), &updated, false);
        assert_eq!(import().unwrap().hash(path).unwrap(), digest(&updated));
        assert_eq!(restore_at(&root).unwrap().images.len(), 0);
        first.validate(&Progress::default()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
