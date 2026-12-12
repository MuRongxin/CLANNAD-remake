//! Keep provider I/O and G00 decompression off Android's rendering thread.
use super::{Key, Pack, Quad, upload};
use anyhow::Result;
use image::RgbaImage;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, mpsc},
};

pub(super) struct Cache {
    pub pack: Arc<Pack>,
    requests: mpsc::SyncSender<Key>,
    results: mpsc::Receiver<(Key, Result<RgbaImage>)>,
    pending: HashSet<Key>,
    resident: HashMap<Key, (wgpu::BindGroup, usize, u64)>,
}
impl Cache {
    pub fn new(pack: Arc<Pack>) -> Result<Self> {
        let (requests, work) = mpsc::sync_channel(2);
        let (completed, results) = mpsc::channel();
        let source = pack.clone();
        std::thread::Builder::new()
            .name("original-art".into())
            .spawn(move || {
                while let Ok(key) = work.recv() {
                    if completed.send((key, source.decode(key))).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            pack,
            requests,
            results,
            pending: Default::default(),
            resident: Default::default(),
        })
    }
    pub fn get(&self, key: Key) -> Option<&wgpu::BindGroup> {
        self.resident.get(&key).map(|t| &t.0)
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        quads: &[Quad],
        frame: u64,
    ) -> Result<bool> {
        let active: HashSet<_> = quads.iter().filter_map(|q| q.original).collect();
        let mut ready = true;
        while let Ok((key, result)) = self.results.try_recv() {
            self.pending.remove(&key);
            if !active.contains(&key) {
                continue;
            }
            let image = result?;
            // 原版素材模式下，背景从 G00 解出来，不经过 HD 也不经过 `used`
            // 循环——色相指纹只能在这里算一次。
            if let Some(name) = self.pack.name_of(key)
                && let Ok(mut tints) = super::scene_tints().lock()
                && !tints.contains_key(&name)
            {
                let tint = super::tint_of(&image);
                eprintln!(
                    "SCENE_TINT {name} hue={:.1} lum={:.2} valid={}",
                    tint.hue, tint.lum, tint.valid
                );
                tints.insert(name, tint);
            }
            let limit = device.limits().max_texture_dimension_2d;
            anyhow::ensure!(
                image.width().max(image.height()) <= limit,
                "原图超过此设备的纹理尺寸上限"
            );
            self.resident.insert(
                key,
                (
                    upload(device, queue, layout, sampler, &image),
                    image.as_raw().len(),
                    frame,
                ),
            );
            // The next layout uses the exact dimensions learned by this decode.
            ready = false;
        }
        for &key in &active {
            if let Some(texture) = self.resident.get_mut(&key) {
                texture.2 = frame;
                continue;
            }
            ready = false;
            if self.pending.len() < 2 && !self.pending.contains(&key) {
                self.requests.try_send(key)?;
                self.pending.insert(key);
            }
        }
        let mut bytes: usize = self.resident.values().map(|t| t.1).sum();
        if bytes > 64 << 20 {
            let mut old: Vec<_> = self
                .resident
                .iter()
                .filter(|(k, _)| !active.contains(k))
                .map(|(&k, t)| (k, t.2))
                .collect();
            old.sort_unstable_by_key(|t| t.1);
            for (key, _) in old {
                bytes -= self.resident.remove(&key).unwrap().1;
                if bytes <= 64 << 20 {
                    break;
                }
            }
        }
        Ok(ready)
    }
}
