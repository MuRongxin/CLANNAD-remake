//! The editor never reads a rendered frame, an original pack or a path from a
//! script. Only entries from the same allowlist as the standard art updater.
use super::*;
use image::imageops::FilterType;
use zip::{ZipWriter, write::SimpleFileOptions};

pub(crate) type Asset = &'static Art;

pub(crate) fn asset(texture: usize) -> Option<Asset> {
    TARGETS
        .values()
        .find(|t| t.art.texture == texture)
        .map(|t| t.art)
}

pub(crate) fn changed(texture: usize) -> bool {
    active().is_some_and(|layer| layer.images.contains(texture))
}

pub(crate) fn changes() -> Vec<usize> {
    active().map_or_else(Vec::new, |layer| {
        layer.images.keys.keys().copied().collect()
    })
}

pub(crate) struct Candidate {
    pub art: Asset,
    pub preview: Arc<RgbaImage>,
    pub(super) bytes: Vec<u8>,
}

pub(crate) struct Review {
    pub items: Vec<Candidate>,
    pub skipped: Vec<String>,
}

pub(crate) enum Edit {
    Apply(Arc<Review>),
    Reset(Vec<usize>),
}

impl Edit {
    pub(in crate::render::hd_art::patch) fn len(&self) -> usize {
        match self {
            Self::Apply(r) => r.items.len(),
            Self::Reset(keys) => keys.len(),
        }
    }
}

fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .take(48)
        .collect()
}

pub(crate) fn review(paths: &[PathBuf]) -> Result<Review> {
    ensure!(
        (1..=MAX_COUNT).contains(&paths.len()),
        "请选择 1 到 1024 张图片"
    );
    let mut skipped = Vec::new();
    let mut matched = Vec::new();
    let mut seen = HashSet::new();
    for file in paths {
        let Some((_, target)) = identify(file)? else {
            skipped.push(filename(file));
            continue;
        };
        let art = target.art;
        ensure!(
            seen.insert(art.texture),
            "重复的素材编号 {}，请只选择一张",
            art.resource
        );
        matched.push((file, art, target));
    }
    ensure!(
        !matched.is_empty(),
        "所选文件的编号均不在重制素材清单中，请保留导出时的文件名。"
    );
    // Keep full compressed bytes for the transaction. Bound the combined RGBA
    // previews even if the player drops an entire directory of portraits.
    let edge = ((24_000_000 / matched.len()) as f32).sqrt().min(800.) as u32;
    let mut total = 0;
    let mut items = Vec::new();
    for (file, art, target) in matched {
        let mut prepare = || -> Result<Candidate> {
            let bytes = read_file(file)?;
            total += bytes.len() as u64;
            ensure!(total <= PATCH_LIMIT, "一次导入不能超过 512 MiB");
            let image = decode(&bytes, target.size, Some(format(file)?))?;
            if art.resource.starts_with("CG") {
                let rgba = image.to_rgba8();
                ensure!(rgba.pixels().any(|p| p[3] != 0), "立绘不能完全透明");
                ensure!(rgba.pixels().any(|p| p[3] == 0), "立绘需要保留透明背景");
            }
            let preview = Arc::new(image.thumbnail(edge, edge).into_rgba8());
            Ok(Candidate {
                art,
                bytes,
                preview,
            })
        };
        items.push(prepare().map_err(|e| anyhow::anyhow!("{}：{e}", filename(file)))?);
    }
    Ok(Review { items, skipped })
}

fn png(texture: usize) -> Result<Vec<u8>> {
    let art = asset(texture).context("只能导出重制素材")?;
    let [w, h] = TARGETS[&art.path.replace('\\', "/")].size;
    let mut image = match super::super::image(texture) {
        Some(image) => image,
        None => {
            let data = clannad_remake::asset_data::load(art.bytes.context("缺少重制素材")?)?;
            let data = data.as_ref();
            // Preserve standard PNGs exactly, including the hash used for resets.
            if data.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Ok(data.to_vec());
            }
            image::load_from_memory(data)?
        }
    };
    // Q98 is a 2x display payload. The edit canvas is the canonical patch size.
    if [image.width(), image.height()] != [w, h] {
        image = image.resize_exact(w, h, FilterType::Triangle);
    }
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png)?;
    Ok(output.into_inner())
}

pub(crate) fn export(keys: &[usize], archive: bool, destination: &Path) -> Result<()> {
    ensure!(
        !keys.is_empty() && (archive || keys.len() == 1),
        "没有可导出的图片"
    );
    let assets = keys
        .iter()
        .map(|&key| asset(key).context("只能导出重制素材"))
        .collect::<Result<Vec<_>>>()?;
    let mut name = destination.as_os_str().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let mut file = File::create_new(&name).context("无法创建导出文件")?;
    let temp = Temporary(PathBuf::from(name));
    if archive {
        let mut zip = ZipWriter::new(&mut file);
        for art in assets {
            zip.start_file(
                format!("{}.png", art.resource),
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            zip.write_all(&png(art.texture)?)?;
        }
        zip.finish()?;
    } else {
        file.write_all(&png(keys[0])?)?;
    }
    file.sync_all()?;
    drop(file);
    fs::rename(&temp.0, destination).context("无法保存导出的图片")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clannad_remake::assets::{CHAPTER_ART, art};

    #[test]
    fn art_editor_opening_uses_story_ids_and_never_exposes_the_title() {
        for &(id, scene) in crate::render::OPENING_ART {
            let tex = art(id).map_or_else(|| crate::render::scene_texture(scene), |a| a.texture);
            let (_, t) = identify(Path::new(&format!("{id}.png"))).unwrap().unwrap();
            assert_eq!(t.art.texture, tex);
            assert_eq!(asset(tex).unwrap().resource, id);
        }
        assert!(asset(crate::render::TITLE_BACKGROUND_TEXTURE).is_none());
        assert!(identify(Path::new("nagisa-c.png")).unwrap().is_none());
        assert!(identify(Path::new("grove.png")).unwrap().is_none());
    }
    #[test]
    fn art_editor_only_exports_editable_remake_images_and_imports_reviewed_bytes() {
        let root =
            std::env::temp_dir().join(format!("art-editor-roundtrip-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let a = art("CGNG10").unwrap();
        let background = art("BG044").unwrap();
        let excluded = CHAPTER_ART.iter().find(|a| a.bytes.is_none()).unwrap();
        let file = root.join("cgng10.png");
        let unknown = root.join("not-in-the-catalog.png");
        let zip = root.join("scene.zip");
        assert!(export(&[excluded.texture], false, &file).is_err());
        assert!(export(&[a.texture, excluded.texture], true, &zip).is_err());
        assert!(!file.exists() && !zip.exists());
        assert!(asset(0).is_none());
        export(&[a.texture, background.texture], true, &zip).unwrap();
        let mut archive = zip::ZipArchive::new(File::open(&zip).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let mut first = archive.by_name("CGNG10.png").unwrap();
        let mut pixels = vec![];
        first.read_to_end(&mut pixels).unwrap();
        export(&[a.texture], false, &file).unwrap();
        assert_eq!(pixels, fs::read(&file).unwrap());
        assert_eq!(
            image::image_dimensions(&file).unwrap(),
            (a.size[0] as u32, a.size[1] as u32)
        );
        assert!(review(std::slice::from_ref(&unknown)).is_err());
        assert!(review(&[file.clone(), root.join("CGNG10.webp")]).is_err());
        let batch = review(&[unknown, file.clone()]).unwrap();
        assert_eq!(batch.skipped, ["not-in-the-catalog.png"]);
        assert_eq!(batch.items.len(), 1);
        assert_eq!(batch.items[0].art.texture, a.texture);
        let mut img = RgbaImage::from_pixel(
            a.size[0] as u32,
            a.size[1] as u32,
            image::Rgba([23, 61, 71, 255]),
        );
        img.save(&file).unwrap();
        assert!(review(std::slice::from_ref(&file)).is_err());
        img.put_pixel(0, 0, image::Rgba([0; 4]));
        img.save(&file).unwrap();
        let batch = review(std::slice::from_ref(&file)).unwrap();
        let bytes = fs::read(&file).unwrap();
        fs::write(&file, b"invalid").unwrap();
        assert!(review(std::slice::from_ref(&file)).is_err());
        let install = |edit| install_at(&root, Source::Custom(edit), &Progress::default()).unwrap();
        let layer = install(Edit::Apply(Arc::new(batch)));
        assert_eq!(layer.images.hash(a.path), Some(digest(&bytes).as_str()));
        assert_eq!(layer.images.decode(a.texture).unwrap().into_rgba8(), img);
        assert!(
            !install(Edit::Reset(vec![a.texture]))
                .images
                .contains(a.texture)
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
