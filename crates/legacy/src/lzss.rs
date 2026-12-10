//! Siglus LZSS container decoding.
//!
//! Every payload is masked with the engine's 256-byte table and then a header of
//! `(compressed_size, original_size)` precedes an LZSS stream whose flag byte is
//! read least-significant bit first.

use anyhow::{Result, bail, ensure};

/// XOR `bytes` with the 256-byte table, wrapping every 256 bytes.
pub fn unmask(bytes: &[u8], mask: &[u8; 256]) -> Vec<u8> {
    bytes
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ mask[i % 256])
        .collect()
}

/// Decode a Siglus LZSS stream, returning at most `expected` bytes.
///
/// `0` in a length nibble terminates the stream.
pub fn decompress(bytes: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(expected.min(1 << 24));
    let mut i = 0usize;
    while i < bytes.len() && out.len() < expected {
        let flags = bytes[i];
        i += 1;
        for bit in 0..8 {
            if i >= bytes.len() || out.len() >= expected {
                break;
            }
            if flags >> bit & 1 == 1 {
                out.push(bytes[i]);
                i += 1;
                continue;
            }
            ensure!(i + 1 < bytes.len(), "LZSS 回溯标记被截断");
            let word = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
            i += 2;
            let distance = usize::from(word >> 4);
            let length = usize::from(word & 0xF) + 2;
            if distance == 0 {
                return Ok(out);
            }
            ensure!(
                distance <= out.len(),
                "LZSS 回溯距离越界（{distance} > {}）",
                out.len()
            );
            let start = out.len() - distance;
            for k in 0..length {
                let byte = out[start + k];
                out.push(byte);
            }
        }
    }
    Ok(out)
}

/// A masked Siglus container: read the header, then the LZSS payload.
///
/// `offset` is where the masked payload starts inside the file.
pub fn container(bytes: &[u8], offset: usize, mask: &[u8; 256], name: &str) -> Result<Vec<u8>> {
    ensure!(offset < bytes.len(), "{name} 的载荷偏移超出文件长度");
    let masked = unmask(&bytes[offset..], mask);
    ensure!(masked.len() >= 8, "{name} 的载荷过短");
    let compressed = u32::from_le_bytes(masked[0..4].try_into().unwrap()) as usize;
    let original = u32::from_le_bytes(masked[4..8].try_into().unwrap()) as usize;
    if compressed == 0 || original == 0 {
        bail!("{name} 的压缩头无效");
    }
    // `compressed` counts from the header, so the stream is one header shorter.
    let body = compressed
        .saturating_sub(8)
        .min(masked.len().saturating_sub(8));
    let decoded = decompress(&masked[8..8 + body], original)?;
    ensure!(
        decoded.len() == original,
        "{name} 解压长度不符：期望 {original}，实际 {}",
        decoded.len()
    );
    Ok(decoded)
}
