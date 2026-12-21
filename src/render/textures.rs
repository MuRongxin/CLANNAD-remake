//! Upload only artwork used by the current frame; keep a small GPU cache.
use super::{
    PresentedArtwork, Quad, hd_art,
    ArtKey, original_art::Pack,
};
use anyhow::{Result, ensure};
use image::RgbaImage;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use wgpu::util::DeviceExt;
mod hd_request;
use hd_request::{HdKey, Pending};
mod thumbnails;
mod scene;

const HD_CACHE_BYTES: u64 = 192 * 1024 * 1024;

/// 场景色相指纹：资源名（`BG031`）→ 主色相 + 平均亮度。
///
/// 副屏的「色相染纸」只需要这两个数，不需要像素本身。在贴图**首次上传**
/// 时顺手算一次（2304 个采样点，不到 0.1 ms），之后整场剧情都命中缓存——
/// 换场景不会重新解码图，也不会给渲染线程加活。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SceneTint {
    /// 主色相，0..360 度。
    pub hue: f32,
    /// 平均相对亮度，0..1。
    pub lum: f32,
    /// 本色浓度：参与投票的那批像素的平均饱和度。
    /// 用来决定下屏染多深——灰雨场和夕阳不该染得一样重。
    pub chroma: f32,
    /// 算不出来（纯黑、纯白、灰度图）时为 false。
    pub valid: bool,
}

static SCENE_TINTS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, SceneTint>>> =
    std::sync::OnceLock::new();

fn scene_tints() -> &'static std::sync::Mutex<HashMap<String, SceneTint>> {
    SCENE_TINTS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn cache_tint(key: &str, image: &RgbaImage) {
    if !key.is_empty() && let Ok(mut tints) = scene_tints().lock()
        && !tints.contains_key(key)
    {
        tints.insert(key.to_owned(), tint_of(image));
    }
}

/// 按资源名查指纹。查不到时返回 `None`，副屏保持上一次的颜色而不是闪一下。
pub(crate) fn scene_tint(name: &str) -> Option<SceneTint> {
    if name.is_empty() {
        return None;
    }
    let map = scene_tints().lock().ok()?;
    map.get(name)
        .or_else(|| map.get(art_key(name)))
        .copied()
        .filter(|tint| tint.valid)
}

/// `assets/art/may01-02/BG031.png` → `BG031`。
fn art_key(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .split('.')
        .next()
        .unwrap_or(path)
}

fn linear(channel: f32) -> f32 {
    if channel <= 0.039_28 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn hue_of(r: f32, g: f32, b: f32, max: f32, min: f32) -> f32 {
    let delta = max - min;
    if delta <= f32::EPSILON {
        return 0.;
    }
    let h = if max == r {
        ((g - b) / delta).rem_euclid(6.)
    } else if max == g {
        (b - r) / delta + 2.
    } else {
        (r - g) / delta + 4.
    };
    (h * 60.).rem_euclid(360.)
}

/// 64×36 均匀取样：够代表整幅画面，又不至于在低端 SoC 上卡一下。
///
/// 取的是**色调最浓的那两成像素**的加权平均色相，不是直方图峰值。
/// 峰值会让「蓝天占四分之一」的画面被天空吃掉，取平均才像这张图的整体氛围；
/// 只取前两成，则是为了不让大面积灰路面、白天空把色相拉平。
fn tint_of(image: &RgbaImage) -> SceneTint {
    const GRID_W: u32 = 64;
    const GRID_H: u32 = 36;
    let (image_w, image_h) = (image.width().max(1), image.height().max(1));

    let mut colored: Vec<(f32, f32, f32)> = Vec::with_capacity((GRID_W * GRID_H) as usize);
    let mut luminance = 0f32;
    let mut samples = 0f32;

    for row in 0..GRID_H {
        let y = (((row as f32 + 0.5) / GRID_H as f32) * image_h as f32) as u32;
        let y = y.min(image_h - 1);
        for column in 0..GRID_W {
            let x = (((column as f32 + 0.5) / GRID_W as f32) * image_w as f32) as u32;
            let x = x.min(image_w - 1);
            let [r, g, b, _] = image.get_pixel(x, y).0;
            let (r, g, b) = (r as f32 / 255., g as f32 / 255., b as f32 / 255.);
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let saturation = if max <= f32::EPSILON {
                0.
            } else {
                (max - min) / max
            };
            // 接近黑、接近白、接近灰的像素没有可用的色相——它们只会把
            // 平均色拉平，最后算出一个「什么都不是」的灰。
            if saturation > 0.08 && max > 0.12 {
                let weight = saturation * saturation * max;
                colored.push((hue_of(r, g, b, max, min), saturation, weight));
            }
            luminance += 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
            samples += 1.;
        }
    }

    let lum = if samples > 0. { luminance / samples } else { 0. };
    if colored.is_empty() {
        return SceneTint {
            hue: 0.,
            lum,
            chroma: 0.,
            valid: false,
        };
    }
    // 按权重取前两成，再做圆周平均：单靠一个峰值会在跨色相的场景里跳来跳去。
    colored.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
    let keep = (colored.len() as f32 * 0.2).ceil() as usize;
    let keep = keep.clamp(1, colored.len());
    let mut x = 0f32;
    let mut y = 0f32;
    let mut weight = 0f32;
    let mut saturation = 0f32;
    for &(hue, item_saturation, item) in &colored[..keep] {
        let angle = hue.to_radians();
        x += angle.cos() * item;
        y += angle.sin() * item;
        saturation += item_saturation * item;
        weight += item;
    }
    let hue = if weight > f32::EPSILON {
        y.atan2(x).to_degrees().rem_euclid(360.)
    } else {
        colored[0].0
    };

    SceneTint {
        hue,
        lum,
        chroma: if weight > f32::EPSILON { saturation / weight } else { 0. },
        valid: true,
    }
}

struct HdRequest {
    key: HdKey,
    standard: &'static [u8],
    source: Option<&'static str>,
    cancelled: Arc<AtomicBool>,
}

struct HdTexture {
    group: wgpu::BindGroup,
    scale: u32,
    bytes: u64,
    last_used: u64,
}

struct HdCache {
    pack: Arc<hd_art::Pack>,
    entries: Vec<Option<usize>>,
    requests: mpsc::Sender<HdRequest>,
    results: mpsc::Receiver<(HdKey, Result<Option<RgbaImage>>)>,
    pending: Option<Pending>,
    unavailable: HashSet<usize>,
    textures: HashMap<HdKey, HdTexture>,
    edge: u32,
}

impl HdCache {
    fn new(pack: Arc<hd_art::Pack>, sources: &[Option<&str>]) -> Option<Self> {
        let (requests, work) = mpsc::channel::<HdRequest>();
        let (completed, results) = mpsc::channel();
        let worker_pack = pack.clone();
        std::thread::Builder::new()
            .name("hd-artwork".into())
            .spawn(move || {
                while let Ok(HdRequest {
                    key,
                    standard,
                    source,
                    cancelled,
                }) = work.recv()
                {
                    let result = worker_pack.decode(key.entry, standard, source, key.edge, || {
                        #[cfg(target_os = "android")]
                        if !worker_pack.fits(key.entry, hd_art::android::budget_bytes()) {
                            return true;
                        }
                        cancelled.load(Ordering::Relaxed)
                    });
                    if completed.send((key, result)).is_err() {
                        break;
                    }
                    #[cfg(target_os = "android")]
                    crate::runtime::wake_android();
                }
            })
            .ok()?;
        Some(Self {
            pack: pack.clone(),
            entries: sources
                .iter()
                .map(|source| source.and_then(|path| pack.entry(path)))
                .collect(),
            requests,
            results,
            pending: None,
            unavailable: HashSet::new(),
            textures: HashMap::new(),
            edge: 0,
        })
    }

    fn key(&self, quad: &Quad) -> Option<HdKey> {
        if self.edge == 0 || quad.original.is_some() || quad.standard_art || quad.thumbnail {
            return None;
        }
        Some(HdKey {
            entry: self.entries.get(quad.texture).copied().flatten()?,
            edge: self.edge,
        })
    }

    fn trim(&mut self, active: &HashSet<HdKey>, limit: u64) {
        let mut resident: u64 = self.textures.values().map(|texture| texture.bytes).sum();
        if resident <= limit {
            return;
        }
        let mut candidates = self
            .textures
            .iter()
            .filter(|(key, _)| !active.contains(key))
            .map(|(&key, texture)| (texture.last_used, key))
            .collect::<Vec<_>>();
        candidates.sort_unstable_by_key(|&(last_used, _)| last_used);
        for (_, key) in candidates {
            resident -= self.textures.remove(&key).unwrap().bytes;
            if resident <= limit {
                break;
            }
        }
    }
}

pub(super) struct TextureCache {
    picture_source: std::sync::Weak<crate::audio::sources::Sources>,
    movie: Option<crate::movie_stream::Playback>,
    movie_frame: Option<wgpu::BindGroup>,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bytes: Vec<Option<&'static [u8]>>,
    artwork_paths: Vec<Option<&'static str>>,
    groups: Vec<Option<wgpu::BindGroup>>,
    last_used: Vec<u64>,
    frame: u64,
    hd: Option<HdCache>,
    patch: Option<Arc<hd_art::patch::Layer>>,
    thumbnails: thumbnails::Cache,
    scene: scene::Cache,
}

impl TextureCache {
    pub fn new(
        layout: wgpu::BindGroupLayout,
        sampler: wgpu::Sampler,
        bytes: Vec<Option<&'static [u8]>>,
        sources: Vec<Option<&'static str>>,
    ) -> Result<Self> {
        let count = bytes.len();
        Ok(Self {
            picture_source: Default::default(),
            movie: None,
            movie_frame: None,
            layout,
            sampler,
            bytes,
            hd: hd_art::installed().and_then(|pack| HdCache::new(pack, &sources)),
            patch: hd_art::patch::active(),
            artwork_paths: sources,
            groups: (0..count).map(|_| None).collect(),
            last_used: vec![0; count],
            frame: 0,
            thumbnails: thumbnails::Cache::new()?,
            scene: scene::Cache::new(48 << 20)?,
        })
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        quads: &[Quad],
        dialog_portrait: Option<usize>,
        upcoming: &[ArtKey],
        fast_forward: bool,
        refine_thumbnails: bool,
        original_pack: &Option<Arc<Pack>>,
        hd_enabled: bool,
        scale: f32,
    ) -> Result<bool> {
        self.frame += 1;
        #[cfg(target_os = "android")]
        let budget = hd_art::android::budget_bytes();
        #[cfg(not(target_os = "android"))]
        let budget = u64::MAX;
        #[cfg(target_os = "android")]
        {
            let installed = hd_art::installed();
            let same = match (&self.hd, &installed) {
                (Some(cache), Some(pack)) => Arc::ptr_eq(&cache.pack, pack),
                (None, None) => true,
                _ => false,
            };
            if !same {
                self.hd = installed.and_then(|pack| HdCache::new(pack, &self.artwork_paths));
            }
        }
        let patch = hd_art::patch::active();
        if self.patch.as_ref().map(Arc::as_ptr) != patch.as_ref().map(Arc::as_ptr) {
            self.thumbnails = thumbnails::Cache::new()?;
            self.patch = patch;
            self.scene = scene::Cache::new(48 << 20)?;
            self.groups.fill(None);
            self.hd = hd_art::installed().and_then(|pack| HdCache::new(pack, &self.artwork_paths));
        }
        self.thumbnails.prepare(device, queue, &self.layout, &self.sampler, quads, &self.bytes, self.frame);
        if let Some(hd) = &mut self.hd {
            // Choose a sampling size for the current viewport. Decode one source
            // at a time off the render thread while the bundled art remains visible.
            let desired = super::W * scale * 1.25;
            hd.edge = if hd_enabled && budget > 0 {
                // Pack sources can be up to 2048 px before upscaling.
                [2160, 2880, 4096]
                    .into_iter()
                    .find(|&edge| edge as f32 >= desired)
                    .unwrap_or(4096)
                    .min(if budget < 256 << 20 { 2160 } else { 4096 })
                    .min(device.limits().max_texture_dimension_2d)
            } else {
                0
            };
            hd.textures.retain(|key, _| {
                key.edge == hd.edge && hd.pack.fits(key.entry, budget)
            });
            // 一边收集活跃的 HD key，一边记住「图集条目 → 普通贴图索引」：
            // 色相指纹要靠它换回 `artwork_paths` 里的资源名。
            let mut active = HashSet::new();
            let tint_enabled = crate::dualscreen::attached();
            let mut entry_texture = HashMap::new();
            for quad in quads {
                if let Some(key) = hd.key(quad)
                    && hd.pack.fits(key.entry, budget)
                {
                    active.insert(key);
                    if tint_enabled {
                        entry_texture.insert(key.entry, quad.texture);
                    }
                }
            }
            if let Some(job) = &hd.pending {
                job.update(&active, fast_forward);
            }
            while let Ok((key, result)) = hd.results.try_recv() {
                if !hd.pending.take().is_some_and(|job| job.accepts(key)) {
                    continue;
                }
                match result {
                    Ok(Some(image)) => {
                        #[cfg(debug_assertions)]
                        eprintln!(
                            "HD artwork: {} ({}x{})",
                            hd.pack.path(key.entry).display(),
                            image.width(),
                            image.height()
                        );
                        // 背景默认走 HD 路径：这一支才是真正在屏上的那张图，
                        // 指纹必须在这里算，否则 `used` 循环根本不会碰它。
                        // 资源名优先从 `artwork_paths` 反查（打包资源和 HD 图共用
                        // 一套索引），查不到再退回图集自己的相对路径。
                        if tint_enabled {
                            let path = hd.pack.path(key.entry).to_string_lossy();
                            let source = entry_texture.get(&key.entry)
                                .and_then(|&texture| self.artwork_paths.get(texture).copied().flatten())
                                .filter(|path| !path.is_empty())
                                .unwrap_or(&path);
                            cache_tint(art_key(source), &image);
                        }
                        hd.textures.insert(
                            key,
                            HdTexture {
                                bytes: u64::from(image.width()) * u64::from(image.height()) * 4,
                                group: upload(device, queue, &self.layout, &self.sampler, &image),
                                scale: hd.pack.scale(key.entry),
                                last_used: self.frame,
                            },
                        );
                    }
                    Ok(None) => {}
                    Err(error) => {
                        #[cfg(target_os = "android")]
                        hd.pack.mark_incomplete();
                        #[cfg(debug_assertions)]
                        eprintln!(
                            "HD fallback: {}: {error}",
                            hd.pack.path(key.entry).display()
                        );
                        let _ = error;
                        hd.unavailable.insert(key.entry);
                    }
                }
            }
            hd.trim(&active, HD_CACHE_BYTES.min(budget / 2));
            for quad in quads {
                let Some(key) = hd.key(quad) else { continue };
                if !active.contains(&key) {
                    continue;
                }
                if let Some(texture) = hd.textures.get_mut(&key) {
                    texture.last_used = self.frame;
                } else if !fast_forward && hd.pending.is_none()
                    && !hd.unavailable.contains(&key.entry)
                    && let Some(standard) = self.bytes[quad.texture]
                {
                    let job = Pending::new(key);
                    if hd
                        .requests
                        .send(HdRequest {
                            key,
                            standard,
                            source: self.artwork_paths[quad.texture],
                            cancelled: job.token(),
                        })
                        .is_ok()
                    {
                        hd.pending = Some(job);
                    } else {
                        hd.unavailable.insert(key.entry);
                    }
                }
            }
        }
        // Discard placeholders from setup and textures from a previous installation.
        let picture_source = crate::audio::sources::current();
        let source_key = std::sync::Arc::downgrade(&picture_source);
        if !self.picture_source.ptr_eq(&source_key) {
            for (index, group) in self.groups.iter_mut().enumerate() {
                if super::original_art::required::picture(index).is_some() {
                    *group = None;
                }
            }
            self.picture_source = source_key;
            self.movie = None;
            self.movie_frame = None;
        }
        if !quads.iter().any(|q| clannad_remake::movies::frame(q.texture).is_some()) {
            self.movie = None;
            self.movie_frame = None;
        }
        let mut active = Vec::new();
        let mut hints = upcoming.to_vec();
        if let Some(index) = dialog_portrait {
            hints.push(ArtKey::Bundled(index));
        }
        for q in quads {
            if q.thumbnail {
                if refine_thumbnails && thumbnails::needs_detail(q, scale)
                    && let Some(key) = self.scene_key(q)
                    && !hints.contains(&key)
                {
                    hints.push(key);
                }
                continue;
            }
            if self.hd_texture(q).is_none()
                && let Some(key) = self.scene_key(q)
            {
                if q.fixed_in_menu {
                    hints.push(key);
                } else {
                    active.push(key);
                }
            }
        }
        if !self.scene.prepare(
            device, queue, &self.layout, &self.sampler, original_pack,
            &active, &hints, &self.bytes, self.frame, &self.artwork_paths,
        )? {
            return Ok(false);
        }
        let used: HashSet<_> = quads
            .iter()
            .filter(|q| !q.thumbnail && self.hd_texture(q).is_none() && self.scene_key(q).is_none())
            .map(|q| q.texture)
            .collect();
        for &index in &used {
            ensure!(
                index < self.bytes.len(),
                "Invalid artwork texture index {index}"
            );
            self.last_used[index] = self.frame;
            if let Some((id, frame)) = clannad_remake::movies::frame(index) {
                if self.movie.as_ref().is_none_or(|m| m.id != id) {
                    self.movie_frame = None;
                    self.movie = match crate::movie_stream::Playback::start(id, picture_source.clone()) {
                        Ok(movie) => Some(movie),
                        Err(error) => {
                            crate::audio::sources::failed("movie", id, &error);
                            None
                        }
                    };
                }
                if let Some(movie) = &mut self.movie {
                    if movie.rewound(frame) {
                        self.movie_frame = None;
                    }
                    match movie.poll(frame) {
                        Ok(Some(image)) => self.movie_frame = Some(upload(
                            device, queue, &self.layout, &self.sampler, &image,
                        )),
                        Ok(None) => {}
                        Err(error) => crate::audio::sources::failed("movie", id, &error),
                    }
                }
                // Keep the last completed frame while the script clock advances.
                let view = self.movie_frame.get_or_insert_with(|| upload(
                    device, queue, &self.layout, &self.sampler, &RgbaImage::new(1, 1),
                ));
                self.groups[index] = Some(view.clone());
                continue;
            }
            if self.groups[index].is_some() {
                continue;
            }
            let image = if index == super::TITLE_LETTERS_TEXTURE {
                Cow::Borrowed(&crate::title_lettering::ATLAS.image)
            } else if (super::TIMELINE_NAV_TEXTURE..super::TIMELINE_NAV_TEXTURE + 3)
                .contains(&index)
            {
                Cow::Owned(crate::ui::timeline_navigation_texture(
                    index - super::TIMELINE_NAV_TEXTURE,
                ))
            } else if (clannad_remake::credits::texture_start()
                ..clannad_remake::credits::texture_start() + clannad_remake::credits::PHOTO_COUNT)
                .contains(&index)
            {
                Cow::Owned(clannad_remake::credits::photo_image_with(
                    index - clannad_remake::credits::texture_start(),
                    hd_art::patch::image,
                )?)
            } else if let Some(picture) = super::original_art::required::picture(index) {
                if picture_source.original_path.is_none() {
                    Cow::Owned(image::RgbaImage::new(1, 1))
                } else {
                    Cow::Owned(super::original_art::required::decode(&picture_source, picture)
                        .unwrap_or_else(|error| {
                            crate::audio::sources::failed("picture", picture.id, &error);
                            image::RgbaImage::new(1, 1)
                        }))
                }
            } else if let Some(bytes) = self.bytes[index] {
                if index >= super::TV_ENDING_TEXTURE {
                    Cow::Owned(clannad_remake::movies::decode_tv_frame(bytes).unwrap_or_else(|error| {
                        eprintln!("TV ending texture {index}: {error}");
                        RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]))
                    }))
                } else {
                    Cow::Owned(image::load_from_memory(bytes)?.into_rgba8())
                }
            } else {
                Cow::Owned(image::RgbaImage::from_pixel(
                    1,
                    1,
                    image::Rgba([255, 255, 255, 255]),
                ))
            };
            // 场景色相指纹：只在首次上传时算一次，副屏纸色靠它取。
            // 同一场剧情里重复进出的背景不会重新解码，也不会重算。
            if crate::dualscreen::attached()
                && let Some(path) = self.artwork_paths.get(index).copied().flatten()
            {
                cache_tint(art_key(path), image.as_ref());
            }
            self.groups[index] = Some(upload(device, queue, &self.layout, &self.sampler, &image));
        }
        // Movies are sequential. Keeping 24 old 720p frames would pin another 84 MiB.
        let mut resident = 0;
        for (index, group) in self.groups.iter_mut().enumerate() {
            if group.is_none() {
                continue;
            }
            if (index >= super::TV_ENDING_TEXTURE || clannad_remake::movies::frame(index).is_some())
                && !used.contains(&index)
            {
                *group = None;
            } else {
                resident += 1;
            }
        }
        let limit = if budget < 128 << 20 { 6 } else { 24 };
        let limit = limit.max(used.len());
        if resident > limit {
            let mut candidates: Vec<_> = self
                .groups
                .iter()
                .enumerate()
                .filter(|(i, g)| g.is_some() && !used.contains(i))
                .map(|(i, _)| (self.last_used[i], i))
                .collect();
            candidates.sort_unstable();
            for (_, index) in candidates {
                self.groups[index] = None;
                resident -= 1;
                if resident <= limit {
                    break;
                }
            }
        }
        Ok(true)
    }
    // Only one decoder may run at a time. A late completion retains its own
    // texture ID and never replaces the portrait of a newer dialog.
    fn scene_key(&self, quad: &Quad) -> Option<ArtKey> {
        if let Some(key) = quad.original {
            return Some(ArtKey::Original(key));
        }
        let i = quad.texture;
        (i != super::TITLE_BACKGROUND_TEXTURE
            && self.artwork_paths.get(i)?.is_some()
            && self.bytes.get(i)?.is_some()).then_some(ArtKey::Bundled(i))
    }
    pub fn dialog_ready(&self, quad: &Quad) -> bool {
        !quad.fixed_in_menu || self.hd_texture(quad).is_some()
            || self.scene_key(quad).is_none_or(|key| self.scene.get(key).is_some())
    }

    fn hd_texture(&self, quad: &Quad) -> Option<&HdTexture> {
        let hd = self.hd.as_ref()?;
        hd.textures.get(&hd.key(quad)?)
    }
    pub fn get(&self, quad: &Quad, presented: &mut Vec<PresentedArtwork>) -> &wgpu::BindGroup {
        let hd = self.hd_texture(quad);
        let detail = quad.thumbnail.then(|| self.scene.get(ArtKey::Bundled(quad.texture))).flatten();
        if (quad.tint[3] > 0. || quad.bottom_tint[3] > 0.)
            && (!quad.thumbnail || detail.is_some() || self.thumbnails.ready(quad.texture))
            && let Some(&Some(path)) = self.artwork_paths.get(quad.texture)
        {
            let variant = if quad.original.is_some() {
                "original"
            } else {
                match hd {
                    Some(texture) if texture.scale == 4 => "4x",
                    Some(texture) if texture.scale == 2 => "2x",
                    Some(_) => "1x-pack",
                    None if self.patch.is_some() && hd_art::patch::contains(quad.texture) => "art-patch",
                    None => "standard",
                }
            };
            let artwork = PresentedArtwork { path, variant };
            if !presented.contains(&artwork) {
                presented.push(artwork);
            }
        }
        if quad.thumbnail {
            return detail.unwrap_or_else(|| self.thumbnails.get(quad.texture));
        }
        if hd.is_none() && let Some(key) = self.scene_key(quad) {
            return self.scene.get(key).expect("visible scene prepared");
        }
        hd.map(|texture| &texture.group).unwrap_or_else(|| {
            self.groups[quad.texture]
                .as_ref()
                .expect("current frame texture uploaded")
        })
    }
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    image: &RgbaImage,
) -> wgpu::BindGroup {
    let (width, height) = image.dimensions();
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("current artwork"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        image.as_raw(),
    );
    let view = texture.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("cached artwork"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}
