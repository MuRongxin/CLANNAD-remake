//! One slot save (`0000.sav` … `0099.sav`).
//!
//! A slot begins with unencrypted UTF-16 title text, then the masked payload at a
//! fixed offset. The decoded buffer holds the current scene name, a line number,
//! and up to sixteen `2000`-element arrays. Older layout revisions ship only the
//! first eight arrays, so both shapes are accepted.

use super::lzss;
use anyhow::{Context, Result, ensure};
use std::path::Path;

/// Masked payload offset in this release.
const PAYLOAD_OFFSET: usize = 0x122c;
const ARRAY_LEN: usize = 2000;
const ARRAY_BYTES: usize = ARRAY_LEN * 4;
/// Distance between two consecutive block headers: a `count` word, the array, and
/// four bytes of padding. Measured on all 41 reference slots (1373 -> 9381).
const BLOCK_STRIDE: usize = ARRAY_BYTES + 8;

/// `F[]` carries the scene-local flags; the remake keeps them in the slot.
const LOCAL_ARRAY: usize = 5;
const MONTH_SLOT: usize = 1109;
const DAY_SLOT: usize = 1110;
const WEEKDAY_SLOT: usize = 1111;
const PATCH_SLOT: usize = 1119;

#[derive(Debug, Clone)]
pub struct Slot {
    /// `seenNNNN`, lower case.
    pub scene: String,
    /// Zero-based source line inside the scene.
    pub line: u32,
    /// `F[]` entry values.
    pub local: Vec<i32>,
}

impl Slot {
    pub fn read(path: &Path, mask: &[u8; 256]) -> Result<Self> {
        let raw =
            std::fs::read(path).with_context(|| format!("无法读取 {}", path.display()))?;
        let decoded = lzss::container(&raw, PAYLOAD_OFFSET, mask, &file_label(path))?;
        Self::parse(&decoded)
    }

    pub fn parse(decoded: &[u8]) -> Result<Self> {
        let (scene, line) = locate_bookmark(decoded)?;
        let local = read_array(decoded, LOCAL_ARRAY)?;
        Ok(Self { scene, line, local })
    }

    /// April/May day derived from the local flags, when the slot records one.
    pub fn day(&self) -> Option<i32> {
        let month = *self.local.get(MONTH_SLOT)?;
        let day = *self.local.get(DAY_SLOT)?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        Some(month * 100 + day)
    }

    /// Remake review day ordinal: April stays 1..=30, May continues past 30.
    pub fn review_day(&self) -> Option<i32> {
        review_day(self.day()?)
    }

    pub fn weekday(&self) -> Option<i32> {
        self.local.get(WEEKDAY_SLOT).copied()
    }

    pub fn patch(&self) -> Option<i32> {
        self.local.get(PATCH_SLOT).copied()
    }
}

pub(crate) fn review_day(date: i32) -> Option<i32> {
    let day = date % 100;
    match (date / 100, day) {
        (4, 1..=30) => Some(day),
        (5, 1..=31) => Some(30 + day),
        _ => None,
    }
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("槽位存档")
        .to_string()
}

/// Find the `(scene, line)` bookmark stored in the first non-array region.
pub(super) fn locate_bookmark(bytes: &[u8]) -> Result<(String, u32)> {
    for start in 0..bytes.len().saturating_sub(20) {
        if bytes[start] != 0x08 {
            continue;
        }
        let mut units = Vec::with_capacity(8);
        let mut cursor = start + 4;
        let mut ok = true;
        for _ in 0..8 {
            if cursor + 2 > bytes.len() {
                ok = false;
                break;
            }
            units.push(u16::from_le_bytes([bytes[cursor], bytes[cursor + 1]]));
            cursor += 2;
        }
        if !ok {
            continue;
        }
        let name: String = units
            .iter()
            .map(|&unit| char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}'))
            .collect();
        if name.len() == 8
            && name.starts_with("seen")
            && name[4..].chars().all(|c| c.is_ascii_digit())
            && cursor + 4 <= bytes.len()
        {
            let line = u32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap());
            if line < 100_000 {
                return Ok((name, line));
            }
        }
    }
    anyhow::bail!("槽位存档中没有找到 seenNNNN 书签")
}

/// Read one `2000 × i32` array by its ordinal inside the payload.
fn read_array(bytes: &[u8], ordinal: usize) -> Result<Vec<i32>> {
    let arrays = array_positions(bytes);
    ensure!(
        ordinal < arrays.len(),
        "槽位存档只包含 {} 个数组，缺少第 {ordinal} 个",
        arrays.len()
    );
    let start = arrays[ordinal];
    ensure!(start + ARRAY_BYTES <= bytes.len(), "数组越界");
    Ok((0..ARRAY_LEN)
        .map(|i| {
            let at = start + i * 4;
            i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
        })
        .collect())
}

/// Data offsets of the array group.
///
/// Each block is `count: u32 = 2000` followed by 2000 `i32` values, and blocks
/// follow each other exactly [`BLOCK_STRIDE`] bytes apart. A file can hold two
/// copies of the group; the earliest complete chain is the live snapshot.
fn array_positions(bytes: &[u8]) -> Vec<usize> {
    let marker = (ARRAY_LEN as u32).to_le_bytes();
    let mut heads = Vec::new();
    let mut at = 0usize;
    while at + 4 + ARRAY_BYTES <= bytes.len() {
        if bytes[at..at + 4] == marker {
            heads.push(at);
        }
        at += 1;
    }
    let set: std::collections::HashSet<usize> = heads.iter().copied().collect();
    let mut best: Vec<usize> = Vec::new();
    for &head in &heads {
        let mut chain = vec![head];
        while set.contains(&(chain[chain.len() - 1] + BLOCK_STRIDE)) {
            chain.push(chain[chain.len() - 1] + BLOCK_STRIDE);
        }
        if chain.len() > best.len() {
            best = chain;
        }
    }
    best.into_iter().map(|head| head + 4).collect()
}
