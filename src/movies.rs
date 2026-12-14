//! Timing and virtual texture slots only. Frames come from local media at playback.
pub const OPENING_COUNT: usize = 4566;
pub const MEMORY_COUNT: usize = 7200;
pub const SLOTS: usize = OPENING_COUNT + MEMORY_COUNT;
pub fn start() -> usize {
    17 + crate::assets::CHAPTER_ART.len()
}

pub fn duration_ms(resource: &str) -> Option<u64> {
    match resource {
        "OP00" => Some(152818),
        "SZZC" => Some(240000),
        _ => None,
    }
}
pub fn frame_index(resource: &str, elapsed_ms: u64) -> usize {
    match resource {
        "OP00" => {
            (elapsed_ms.saturating_mul(30000) / 1001000).min(OPENING_COUNT as u64 - 1) as usize
        }
        "SZZC" => (elapsed_ms.saturating_mul(30) / 1000).min(MEMORY_COUNT as u64 - 1) as usize,
        _ => 0,
    }
}
pub fn texture(resource: &str, index: usize) -> Option<usize> {
    match resource {
        "OP00" if index < OPENING_COUNT => Some(start() + index),
        "SZZC" if index < MEMORY_COUNT => Some(start() + OPENING_COUNT + index),
        _ => None,
    }
}
pub fn frame(texture: usize) -> Option<(&'static str, usize)> {
    let i = texture.checked_sub(start())?;
    if i < OPENING_COUNT {
        Some(("OP00", i))
    } else if i < SLOTS {
        Some(("SZZC", i - OPENING_COUNT))
    } else {
        None
    }
}
pub fn frame_file(resource: &str, _: usize) -> &'static str {
    match resource {
        "OP00" => "mov/OP00_HIGH.wmv",
        "SZZC" => "mov/SZZC.omv",
        _ => "",
    }
}

pub const TV_ENDING: &str = "TV_ENDING";

/// The original frame cadence is 24000/1001 Hz. Held frames share a texture.
/// Each little-endian size consumes one JPEG from the banks, or repeats the previous frame.
pub struct TvEnding {
    pub pictures: Vec<&'static [u8]>,
    timeline: Vec<usize>,
}

impl TvEnding {
    pub fn picture_at(&self, elapsed_ms: u64) -> usize {
        let frame = elapsed_ms.saturating_mul(24) / 1001;
        self.timeline[(frame as usize).min(self.timeline.len() - 1)]
    }
}

pub static TV_FILM: std::sync::LazyLock<TvEnding> = std::sync::LazyLock::new(|| {
    let mut pictures = Vec::new();
    let mut timeline = Vec::new();
    let mut banks = crate::assets::TV_ENDING_BANKS.iter().copied().map(crate::asset_data::resolve);
    let mut bytes: &[u8] = &[];
    for size in crate::asset_data::resolve(crate::assets::TV_ENDING_SIZES).chunks_exact(4) {
        let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
        if size > 0 {
            if bytes.is_empty() {
                bytes = banks.next().expect("missing TV ending bank");
            }
            let (picture, remaining) = bytes.split_at(size);
            pictures.push(picture);
            bytes = remaining;
        }
        timeline.push(pictures.len() - 1);
    }
    assert!(bytes.is_empty() && banks.next().is_none());
    TvEnding { pictures, timeline }
});
