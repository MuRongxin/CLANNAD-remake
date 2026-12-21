//! Loose corrections never rewrite the cumulative archive. The index is the
//! commit point: until it is renamed, every reader sees the previous selection.
use super::*;
use image::ImageFormat;
use std::collections::HashSet;

const INDEX: &str = "images.json";
const LIMIT: u64 = 1 << 20;

#[derive(Serialize, Deserialize)]
struct Record {
    // Bind to the actual standard image, not the global revision. A release
    // changing an unrelated picture must not discard this correction.
    replaces: String,
    sha256: String,
}

#[derive(Default)]
pub(super) struct Images {
    dir: PathBuf,
    records: BTreeMap<String, Record>,
    keys: HashMap<usize, &'static str>,
    obsolete: HashSet<String>,
}

fn underlying<'a>(package: &'a Layer, path: &str, target: &Target) -> &'a str {
    package.package_hash(path).unwrap_or(target.base)
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path).context("无法打开图片")?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && (1..=MAX_FILE_BYTES).contains(&meta.len()),
        "请选择不超过 64 MiB 的图片"
    );
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == meta.len(), "图片读取不完整");
    Ok(bytes)
}

fn decode(data: &[u8], size: [u32; 2], expected: Option<ImageFormat>) -> Result<DynamicImage> {
    let format = image::guess_format(data).context("无法识别图片")?;
    ensure!(
        expected.is_none_or(|f| f == format),
        "图片内容与扩展名不匹配"
    );
    fn decode_with(decoder: impl ImageDecoder, [w, h]: [u32; 2]) -> Result<DynamicImage> {
        ensure!(
            decoder.dimensions() == (w, h),
            "需要 {w}×{h} 像素的原尺寸图片"
        );
        DynamicImage::from_decoder(decoder).context("图片解码失败")
    }
    match format {
        ImageFormat::Png => {
            let decoder = PngDecoder::new(Cursor::new(data)).context("PNG 文件损坏")?;
            ensure!(!decoder.is_apng()?, "请选择静态图片");
            decode_with(decoder, size)
        }
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(Cursor::new(data)).context("WebP 文件损坏")?;
            ensure!(!decoder.has_animation(), "请选择静态图片");
            decode_with(decoder, size)
        }
        _ => anyhow::bail!("仅支持 PNG 或 WebP 图片"),
    }
}

impl Images {
    pub(super) fn len(&self) -> usize {
        self.records.len()
    }

    pub(super) fn contains(&self, index: usize) -> bool {
        self.keys.contains_key(&index)
    }

    pub(super) fn texture_hash(&self, index: usize) -> Option<&str> {
        self.hash(self.keys.get(&index)?)
    }

    pub(super) fn hash(&self, path: &str) -> Option<&str> {
        self.records.get(path).map(|r| r.sha256.as_str())
    }

    pub(super) fn decode(&self, index: usize) -> Option<DynamicImage> {
        let path = *self.keys.get(&index)?;
        let hash = self.hash(path)?;
        let result = (|| {
            let bytes = read_file(&self.dir.join(hash))?;
            ensure!(digest(&bytes) == hash, "本地图片校验失败");
            decode(&bytes, TARGETS[path].size, None)
        })();
        result
            .inspect_err(|err| eprintln!("无法读取本地图片 {path}：{err}"))
            .ok()
    }

    fn save(&self, root: &Path) -> Result<()> {
        crate::settings::write_json(&root.join(INDEX), &self.records)
            .context("无法保存本地图片索引，请检查剩余空间")?;
        for hash in &self.obsolete {
            if !self.records.values().any(|r| r.sha256 == *hash) {
                let _ = fs::remove_file(self.dir.join(hash));
            }
        }
        Ok(())
    }

    pub(super) fn prune_stale(&self, root: &Path) {
        // The new ZIP is already committed. Hash matching also rejects stale
        // corrections if the app exits before this housekeeping completes.
        if !self.obsolete.is_empty()
            && let Err(e) = self.save(root)
        {
            eprintln!("清理旧图片索引失败：{e}");
        }
    }
}

pub(super) fn load(root: &Path, package: &Layer) -> Result<Images> {
    let mut images = Images {
        dir: root.join("images"),
        ..Default::default()
    };
    let file = match File::open(root.join(INDEX)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(images),
        other => other.context("无法读取本地图片索引")?,
    };
    ensure!(file.metadata()?.len() <= LIMIT, "本地图片索引过大");
    let records: BTreeMap<String, Record> =
        serde_json::from_reader(file.take(LIMIT)).context("本地图片索引损坏")?;
    for (path, record) in records {
        if !valid_hash(&record.sha256) {
            continue;
        }
        if let Some((key, target)) = TARGETS.get_key_value(&path)
            && underlying(package, key, target) == record.replaces
            && images.dir.join(&record.sha256).is_file()
        {
            images.keys.insert(target.texture, key);
            images.records.insert(path, record);
        } else {
            images.obsolete.insert(record.sha256);
        }
    }
    Ok(images)
}

fn resolve(file: &Path) -> Result<(&'static str, &'static Target, ImageFormat)> {
    let ext = file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let format = match ext.to_ascii_lowercase().as_str() {
        "png" => ImageFormat::Png,
        "webp" => ImageFormat::WebP,
        "zip" => anyhow::bail!("请单独选择一个 ZIP，不能与图片混选"),
        _ => anyhow::bail!("请选择 PNG、WebP 图片或一个 ZIP"),
    };
    let id = file
        .file_stem()
        .and_then(|s| s.to_str())
        .context("图片文件名无效")?;
    let mut matches = TARGETS.iter().filter(|(path, _)| {
        Path::new(path)
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case(id))
    });
    let (path, target) = matches.next().context("未找到同编号的立绘、CG 或背景")?;
    ensure!(matches.next().is_none(), "图片编号不唯一，请使用美术更新包");
    Ok((path, target, format))
}

pub(super) fn import(
    root: &Path,
    package: &Layer,
    paths: &[PathBuf],
    progress: &Progress,
) -> Result<Images> {
    ensure!(
        (1..=MAX_COUNT).contains(&paths.len()),
        "请选择 1 到 1024 张图片"
    );
    let mut images = load(root, package)?;
    fs::create_dir_all(&images.dir).context("无法创建本地图片目录")?;
    let mut seen = HashSet::new();
    let mut total = 0;
    let mut pending = Vec::new();
    progress.validating.store(true, Ordering::Relaxed);
    for (i, file) in paths.iter().enumerate() {
        progress.advance(i as u64, paths.len() as u64)?;
        let mut add = || -> Result<()> {
            let (path, target, format) = resolve(file)?;
            ensure!(seen.insert(target.texture), "一次只能选一张相同编号的图片");
            let data = read_file(file)?;
            total += data.len() as u64;
            ensure!(total <= PATCH_LIMIT, "一次导入的图片总大小不能超过 512 MiB");
            decode(&data, target.size, Some(format))?;
            let hash = digest(&data);
            let replaces = underlying(package, path, target);
            if let Some(old) = images.records.remove(path) {
                images.obsolete.insert(old.sha256);
                images.keys.remove(&target.texture);
            }
            if hash != replaces {
                let tmp = Temporary(images.dir.join(format!("{}.tmp", target.texture)));
                let mut output = File::create(&tmp.0)?;
                output.write_all(&data)?;
                output.sync_all()?;
                pending.push((tmp, images.dir.join(&hash)));
                images.records.insert(
                    path.to_owned(),
                    Record {
                        sha256: hash,
                        replaces: replaces.to_owned(),
                    },
                );
                images.keys.insert(target.texture, path);
            }
            Ok(())
        };
        add().map_err(|e| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            anyhow::anyhow!("{}：{e}", name.chars().take(32).collect::<String>())
        })?;
    }
    progress.advance(1, 1)?;
    for (tmp, dest) in pending {
        fs::rename(&tmp.0, dest).context("无法保存图片，请检查剩余空间")?;
    }
    images.save(root)?;
    Ok(images)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_individual_images_persist_and_batches_are_atomic() {
        let root = std::env::temp_dir().join(format!("art-images-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut targets = TARGETS.iter().collect::<Vec<_>>();
        targets.sort_by_key(|(_, t)| t.size[0] * t.size[1]);
        let (path, one) = targets[0];
        let (other, two) = targets[1];
        let file = root.join(Path::new(path).file_name().unwrap().to_ascii_lowercase());
        let webp = root
            .join(Path::new(other).file_name().unwrap())
            .with_extension("WEBP");
        let import = |paths: &[&Path]| {
            install_at(
                &root,
                Source::selected(paths.iter().map(|p| p.to_path_buf()).collect()),
                &Progress::default(),
            )
        };
        let write = |file: &Path, [w, h]: [u32; 2], color, format| {
            RgbaImage::from_pixel(w, h, image::Rgba([color, 33, 55, 165]))
                .save_with_format(file, format)
                .unwrap();
            digest(&fs::read(file).unwrap())
        };
        let first = write(&file, one.size, 20, ImageFormat::Png);
        let selected = import(&[&file]).unwrap();
        assert_eq!(selected.revision, 0);
        assert_eq!(selected.hash(path), Some(first.as_str()));
        let next = write(&file, one.size, 21, ImageFormat::Png);
        let stored = fs::read(root.join(INDEX)).unwrap();
        write(&webp, [1, 2], 20, ImageFormat::WebP);
        assert!(import(&[&file, &webp]).is_err());
        assert!(import(&[&file, &file]).is_err());
        assert!(import(&[&file, &root.join("pack.zip")]).is_err());
        assert!(import(&[&root.join("unknown.png")]).is_err());
        fs::write(&webp, b"bad").unwrap();
        assert!(import(&[&webp]).is_err());
        assert_eq!(fs::read(root.join(INDEX)).unwrap(), stored);
        assert_eq!(fs::read_dir(root.join("images")).unwrap().count(), 1);
        let second = write(&webp, two.size, 117, ImageFormat::WebP);
        let multiple = import(&[&file, &webp]).unwrap();
        assert_eq!(multiple.images.len(), 2);
        assert_eq!(multiple.hash(path), Some(next.as_str()));
        assert_eq!(multiple.hash(other), Some(second.as_str()));
        assert_eq!(fs::read_dir(root.join("images")).unwrap().count(), 2);
        let final_hash = write(&file, one.size, 72, ImageFormat::Png);
        import(&[&file]).unwrap();
        fs::remove_file(file).unwrap();
        fs::remove_file(webp).unwrap();
        let reopened = restore_at(&root).unwrap();
        assert_eq!(reopened.images.len(), 2);
        assert_eq!(reopened.hash(path), Some(final_hash.as_str()));
        assert_eq!(
            reopened
                .images
                .decode(one.texture)
                .unwrap()
                .to_rgba8()
                .get_pixel(0, 0)[0],
            72
        );
        assert_eq!(
            reopened
                .images
                .decode(two.texture)
                .unwrap()
                .to_rgba8()
                .get_pixel(0, 0)[0],
            117
        );
        let hd = catalogue(Some(reopened));
        assert_eq!(hd.images[hd.paths[path]].0, final_hash);
        fs::remove_dir_all(root).unwrap();
    }
}
