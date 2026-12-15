//! Bounded scene decoding. Only one job can be outstanding, with no queue of
//! speculative work to drain after a seek, load, pack change or fast-forward.
use super::{Pack, upload};
use crate::render::ArtKey;
use anyhow::{Result, ensure};
use image::RgbaImage;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, mpsc},
};

enum Source {
    Bundled(&'static [u8]),
    Original(Arc<Pack>),
}

impl Source {
    fn decode(&self, key: ArtKey) -> Result<RgbaImage> {
        match (self, key) {
            (Self::Bundled(bytes), ArtKey::Bundled(_)) => {
                Ok(image::load_from_memory(bytes)?.into_rgba8())
            }
            (Self::Original(pack), ArtKey::Original(key)) => pack.decode(key),
            _ => anyhow::bail!("图片来源不匹配"),
        }
    }
}

struct Entry {
    group: wgpu::BindGroup,
    bytes: usize,
    used: u64,
}

pub(super) struct Cache {
    requests: mpsc::SyncSender<(ArtKey, Source)>,
    results: mpsc::Receiver<(ArtKey, Source, Result<RgbaImage>)>,
    busy: bool,
    pack: Option<Arc<Pack>>,
    entries: HashMap<ArtKey, Entry>,
    cold: HashSet<ArtKey>,
    limit: usize,
}

fn next_request(
    active: &[ArtKey],
    hints: &[ArtKey],
    missing: impl Fn(&ArtKey) -> bool,
    cold: &HashSet<ArtKey>,
) -> Option<(ArtKey, bool)> {
    if let Some(&key) = active.iter().find(|k| missing(k)) {
        return Some((key, true));
    }
    hints
        .iter()
        .find(|k| !cold.contains(k) && missing(k))
        .map(|&key| (key, false))
}

impl Cache {
    pub(super) fn new(limit: usize) -> Result<Self> {
        let (requests, work) = mpsc::sync_channel::<(ArtKey, Source)>(1);
        let (send, results) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("scene-decode".into())
            .spawn(move || {
                while let Ok((key, source)) = work.recv() {
                    let image = source.decode(key);
                    if send.send((key, source, image)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests,
            results,
            busy: false,
            pack: None,
            entries: HashMap::new(),
            cold: HashSet::new(),
            limit,
        })
    }

    pub(super) fn get(&self, key: ArtKey) -> Option<&wgpu::BindGroup> {
        self.entries.get(&key).map(|entry| &entry.group)
    }

    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        pack: &Option<Arc<Pack>>,
        active: &[ArtKey],
        hints: &[ArtKey],
        bytes: &[Option<&'static [u8]>],
        now: u64,
    ) -> Result<bool> {
        if self.pack.as_ref().map(Arc::as_ptr) != pack.as_ref().map(Arc::as_ptr) {
            self.entries.retain(|k, _| matches!(k, ArtKey::Bundled(_)));
            self.pack.clone_from(pack);
            self.cold.clear();
        }
        ensure!(
            self.pack.is_some() || !active.iter().any(|k| matches!(k, ArtKey::Original(_))),
            "当前画面需要原版图片目录"
        );
        self.cold.retain(|key| hints.contains(key));
        if self.busy {
            match self.results.try_recv() {
                Ok((key, source, image)) => {
                    self.busy = false;
                    let same_pack = match source {
                        Source::Original(p) => {
                            self.pack.as_ref().is_some_and(|pack| Arc::ptr_eq(pack, &p))
                        }
                        Source::Bundled(_) => true,
                    };
                    if same_pack && (active.contains(&key) || hints.contains(&key)) {
                        let image = image.and_then(|image| {
                            ensure!(
                                image.width().max(image.height())
                                    <= device.limits().max_texture_dimension_2d,
                                "原图超过此设备的纹理尺寸上限"
                            );
                            Ok(image)
                        });
                        match image {
                            Ok(image) => {
                                self.entries.insert(
                                    key,
                                    Entry {
                                        bytes: image.as_raw().len(),
                                        used: now,
                                        group: upload(device, queue, layout, sampler, &image),
                                    },
                                );
                            }
                            Err(_) if !active.contains(&key) => {
                                self.cold.insert(key);
                            }
                            Err(error) => {
                                if let ArtKey::Original(_) = key
                                    && let Some(pack) = &self.pack
                                {
                                    *pack.failure.lock().unwrap() = Some(format!("{error:#}"));
                                    return Ok(false);
                                }
                                return Err(error);
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("场景解码线程已停止"),
            }
        }

        let mut resident = 0;
        for (key, entry) in &mut self.entries {
            resident += entry.bytes;
            if active.contains(key) {
                entry.used = now;
            }
        }
        while resident > self.limit {
            let Some((&key, _)) = self
                .entries
                .iter()
                .filter(|(k, _)| !active.contains(k))
                .min_by_key(|(k, e)| (hints.contains(k), e.used))
            else {
                break;
            };
            resident -= self.entries.remove(&key).unwrap().bytes;
            if hints.contains(&key) {
                self.cold.insert(key);
            }
        }
        let Some((key, required)) = next_request(
            active,
            hints,
            |k| {
                !self.entries.contains_key(k)
                    && match *k {
                        ArtKey::Bundled(i) => bytes.get(i).is_some_and(Option::is_some),
                        ArtKey::Original(_) => self.pack.is_some(),
                    }
            },
            &self.cold,
        ) else {
            return Ok(true);
        };
        if !self.busy {
            let source = match key {
                ArtKey::Bundled(i) => Source::Bundled(bytes[i].unwrap()),
                ArtKey::Original(_) => Source::Original(self.pack.as_ref().unwrap().clone()),
            };
            self.requests
                .try_send((key, source))
                .map_err(|_| anyhow::anyhow!("无法提交场景解码任务"))?;
            self.busy = true;
        }
        Ok(!required)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_first_and_no_stale_prefetch_after_a_jump() {
        let [a, b, c] = [3, 4, 5].map(ArtKey::Bundled);
        let mut cold = HashSet::new();
        assert_eq!(next_request(&[a], &[b], |_| true, &cold), Some((a, true)));
        assert_eq!(
            next_request(&[a], &[b], |k| *k != a, &cold),
            Some((b, false))
        );
        assert_eq!(next_request(&[c], &[], |_| true, &cold), Some((c, true)));
        cold.insert(b);
        assert_eq!(next_request(&[], &[b], |_| true, &cold), None);
        assert_eq!(next_request(&[b], &[], |_| true, &cold), Some((b, true)));
    }
}
