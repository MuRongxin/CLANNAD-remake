//! Locate and validate the 256-byte Siglus mask inside the engine executable.
//!
//! The offset differs between releases, so the mask is identified by behaviour:
//! a candidate must decrypt `global.sav` into a well-formed LZSS stream whose
//! declared decompressed size matches what the decoder produces.

use super::lzss;
use anyhow::{Result, bail, ensure};
use std::path::Path;

/// A known offset is tried first because it costs nothing and covers the Steam
/// release this importer was validated against.
const HINTED_OFFSET: usize = 0x6d_b6b0;

/// Sanity bound for a decoded `global.sav`; the real size is 31,480 bytes.
const MAX_DECODED: usize = 8 * 1024 * 1024;

/// Mask candidates must start on a 4-byte boundary inside the executable.
const ALIGN: usize = 4;

pub fn mask(exe: &Path) -> Result<[u8; 256]> {
    let bytes = std::fs::read(exe).map_err(|error| {
        anyhow::anyhow!("无法读取 {}：{error}", exe.display())
    })?;
    ensure!(bytes.len() > 256, "引擎可执行文件过小，无法包含掩码表");
    let probe = probe_bytes(exe)?;
    for offset in std::iter::once(HINTED_OFFSET)
        .chain((0..bytes.len().saturating_sub(256)).step_by(ALIGN))
        .filter(|&offset| offset + 256 <= bytes.len())
    {
        let mut candidate = [0u8; 256];
        candidate.copy_from_slice(&bytes[offset..offset + 256]);
        if validates(&candidate, &probe) {
            return Ok(candidate);
        }
    }
    bail!("未能在引擎可执行文件中定位存档掩码表")
}

/// Read `global.sav` bytes to test mask candidates against.
fn probe_bytes(exe: &Path) -> Result<Vec<u8>> {
    let root = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("引擎路径没有父目录"))?;
    for name in super::SAVE_DIRS {
        let path = root.join(name).join("global.sav");
        if let Ok(bytes) = std::fs::read(&path) {
            return Ok(bytes);
        }
    }
    bail!("定位掩码需要同目录下的 global.sav 作为校验样本")
}

/// True when `mask` turns the probe save into a well-formed LZSS stream.
///
/// Public so tests can synthesise an executable-shaped fixture.
pub fn validates(mask: &[u8; 256], probe: &[u8]) -> bool {
    // `global.sav` carries a 12-byte header before the masked payload.
    let Some(payload) = probe.get(12..) else {
        return false;
    };
    if payload.len() < 16 {
        return false;
    }
    let masked = lzss::unmask(payload, mask);
    let compressed = u32::from_le_bytes(masked[0..4].try_into().unwrap()) as usize;
    let original = u32::from_le_bytes(masked[4..8].try_into().unwrap()) as usize;
    if compressed == 0 || original == 0 || original > MAX_DECODED {
        return false;
    }
    let body = compressed.saturating_sub(8);
    if body == 0 || body > masked.len().saturating_sub(8) {
        return false;
    }
    match lzss::decompress(&masked[8..8 + body], original) {
        Ok(decoded) => decoded.len() == original,
        Err(_) => false,
    }
}
