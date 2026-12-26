//! Magnet URI parser (xt=urn:btih hex/base32, tr, x.pe, dn).
use anyhow::{Context, Result, bail, ensure};
use std::net::SocketAddr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Magnet {
    pub infohash: [u8; 20],
    pub infohash_hex: String,
    pub display_name: Option<String>,
    pub trackers: Vec<String>,
    pub peers: Vec<SocketAddr>,
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn decode_hex_20(s: &str) -> Result<[u8; 20]> {
    ensure!(s.len() == 40, "BTIH 十六进制长度必须为 40");
    let mut out = [0u8; 20];
    let bytes = s.as_bytes();
    for i in 0..20 {
        let h = hex_val(bytes[i * 2]).context("无效十六进制")?;
        let l = hex_val(bytes[i * 2 + 1]).context("无效十六进制")?;
        out[i] = (h << 4) | l;
    }
    Ok(out)
}

fn decode_base32_20(s: &str) -> Result<[u8; 20]> {
    ensure!(s.len() == 32, "BTIH Base32 长度必须为 32");
    let mut out = [0u8; 20];
    let mut bit_buf: u32 = 0;
    let mut bits = 0u32;
    let mut idx = 0usize;
    for ch in s.bytes() {
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => bail!("无效 Base32 字符"),
        };
        bit_buf = (bit_buf << 5) | (val as u32);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[idx] = (bit_buf >> bits) as u8;
            idx += 1;
        }
    }
    ensure!(idx == 20, "Base32 解码长度不足");
    Ok(out)
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

impl Magnet {
    pub fn parse(uri: &str) -> Result<Self> {
        let query = uri.strip_prefix("magnet:?").context("不是有效的磁力链接")?;
        let mut infohash = None;
        let mut display_name = None;
        let mut trackers = Vec::new();
        let mut peers = Vec::new();

        for part in query.split('&') {
            if part.is_empty() {
                continue;
            }
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            let val = percent_decode(v);
            match k {
                "xt" => {
                    if let Some(hash) = val.strip_prefix("urn:btih:") {
                        let decoded = if hash.len() == 40 {
                            decode_hex_20(hash)?
                        } else if hash.len() == 32 {
                            decode_base32_20(hash)?
                        } else {
                            bail!("不支持的 btih 长度");
                        };
                        infohash = Some(decoded);
                    }
                }
                "tr" if !val.is_empty() => trackers.push(val),
                "dn" if !val.is_empty() => display_name = Some(val),
                "x.pe" => {
                    if let Ok(addr) = val.parse::<SocketAddr>() {
                        peers.push(addr);
                    }
                }
                _ => {}
            }
        }
        let infohash = infohash.context("磁力链接缺少 urn:btih 哈希")?;
        Ok(Self {
            infohash_hex: hex_encode(&infohash),
            infohash,
            display_name,
            trackers,
            peers,
        })
    }
}
