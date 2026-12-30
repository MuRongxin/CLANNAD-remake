//! Timing and virtual texture slots only. Frames come from local media at playback.
pub const OPENING_COUNT: usize = 4566;
pub const MEMORY_COUNT: usize = 7200;
pub const SLOTS: usize = OPENING_COUNT + MEMORY_COUNT;
pub fn start() -> usize {
    17 + crate::assets::CHAPTER_ART.len()
}

pub fn duration_ms(resource: &str) -> Option<u64> {
    if resource == "OP00" && let Some(content) = crate::content::active() {
        return (!content.opening.is_empty()).then(|| (content.opening.len() as u64 * 1000 + 15) / 30);
    }
    match resource {
        "OP00" => Some(152818),
        "SZZC" => Some(240000),
        _ => None,
    }
}
pub fn frame_index(resource: &str, elapsed_ms: u64) -> usize {
    if let Some(book) = crate::content::active() {
        return ((elapsed_ms.saturating_mul(30)/1000) as usize).min(book.opening.len().saturating_sub(1));
    }
    match resource {
        "OP00" => {
            (elapsed_ms.saturating_mul(30000) / 1001000).min(OPENING_COUNT as u64 - 1) as usize
        }
        "SZZC" => (elapsed_ms.saturating_mul(30) / 1000).min(MEMORY_COUNT as u64 - 1) as usize,
        _ => 0,
    }
}
pub fn texture(resource: &str, index: usize) -> Option<usize> {
    if let Some(book) = crate::content::active() {
        return book.opening.get(index).filter(|_| resource=="OP00").map(|(i,_)| *i);
    }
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
/// Original 1080p H.264 excerpt duration (284s at 24000/1001 Hz = 6809 frames).
pub const TV_ENDING_COUNT: usize = 6809;

pub fn tv_ending_frame(elapsed_ms: u64) -> usize {
    (elapsed_ms.saturating_mul(24) / 1001).min(TV_ENDING_COUNT as u64 - 1) as usize
}

pub fn tv_ending_available() -> bool {
    #[cfg(target_os = "ios")]
    {
        crate::asset_data::tv_ending_slot_present()
    }
    #[cfg(not(target_os = "ios"))]
    {
        crate::asset_data::load(crate::assets::TV_ENDING_VIDEO)
            .is_ok_and(|bytes| bytes.len() >= 12 && &bytes[4..8] == b"ftyp")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tv_ending_cadence_and_bounds_keep_the_script_clock() {
        assert_eq!(tv_ending_frame(0), 0);
        assert_eq!(tv_ending_frame(41), 0);
        assert_eq!(tv_ending_frame(42), 1);
        assert_eq!(tv_ending_frame(84), 2);
        assert_eq!(tv_ending_frame(284_000), TV_ENDING_COUNT - 1);
        assert_eq!(tv_ending_frame(u64::MAX), TV_ENDING_COUNT - 1);
    }
}
