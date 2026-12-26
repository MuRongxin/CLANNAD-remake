//! Strict Bencode parser and encoder with raw `info` dictionary byte extraction.
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BValue {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<BValue>),
    Dict(BTreeMap<Vec<u8>, BValue>),
}

impl BValue {
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(self.as_bytes()?).ok()
    }

    pub fn as_list(&self) -> Option<&[BValue]> {
        match self {
            Self::List(l) => Some(l),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&BTreeMap<Vec<u8>, BValue>> {
        match self {
            Self::Dict(d) => Some(d),
            _ => None,
        }
    }

    pub fn dict_get(&self, key: &[u8]) -> Option<&BValue> {
        self.as_dict()?.get(key)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode_into(&mut out);
        out
    }

    fn encode_into(&self, out: &mut Vec<u8>) {
        match self {
            Self::Int(n) => {
                out.push(b'i');
                out.extend_from_slice(n.to_string().as_bytes());
                out.push(b'e');
            }
            Self::Bytes(b) => {
                out.extend_from_slice(b.len().to_string().as_bytes());
                out.push(b':');
                out.extend_from_slice(b);
            }
            Self::List(items) => {
                out.push(b'l');
                for item in items {
                    item.encode_into(out);
                }
                out.push(b'e');
            }
            Self::Dict(map) => {
                out.push(b'd');
                for (k, v) in map {
                    out.extend_from_slice(k.len().to_string().as_bytes());
                    out.push(b':');
                    out.extend_from_slice(k);
                    v.encode_into(out);
                }
                out.push(b'e');
            }
        }
    }
}

pub fn decode(data: &[u8]) -> Result<BValue> {
    let (val, rest) = decode_prefix(data)?;
    ensure!(rest.is_empty(), "Bencode 末尾包含多余字节");
    Ok(val)
}

pub fn decode_prefix(data: &[u8]) -> Result<(BValue, &[u8])> {
    decode_inner(data, 0)
}

fn decode_inner(data: &[u8], depth: usize) -> Result<(BValue, &[u8])> {
    ensure!(depth <= 32, "Bencode 嵌套过深");
    let &first = data.first().context("Bencode 数据为空")?;
    match first {
        b'i' => {
            let end = data[1..]
                .iter()
                .position(|&b| b == b'e')
                .context("Bencode 整数缺少结束符")?;
            let text = std::str::from_utf8(&data[1..1 + end])?;
            let num: i64 = text.parse().context("Bencode 整数无效")?;
            Ok((BValue::Int(num), &data[2 + end..]))
        }
        b'l' => {
            let mut rest = &data[1..];
            let mut list = Vec::new();
            while !rest.starts_with(b"e") {
                let (item, next) = decode_inner(rest, depth + 1)?;
                list.push(item);
                rest = next;
            }
            Ok((BValue::List(list), &rest[1..]))
        }
        b'd' => {
            let mut rest = &data[1..];
            let mut map = BTreeMap::new();
            while !rest.starts_with(b"e") {
                let (key, next) = decode_inner(rest, depth + 1)?;
                let BValue::Bytes(k) = key else {
                    bail!("Bencode 字典键必须为字节串");
                };
                let (val, next2) = decode_inner(next, depth + 1)?;
                map.insert(k, val);
                rest = next2;
            }
            Ok((BValue::Dict(map), &rest[1..]))
        }
        b'0'..=b'9' => {
            let colon = data
                .iter()
                .position(|&b| b == b':')
                .context("Bencode 字节串缺少冒号")?;
            let len: usize = std::str::from_utf8(&data[..colon])?.parse()?;
            let start = colon + 1;
            let end = start.checked_add(len).context("Bencode 字节串长度溢出")?;
            ensure!(end <= data.len(), "Bencode 字节串被截断");
            Ok((BValue::Bytes(data[start..end].to_vec()), &data[end..]))
        }
        _ => bail!("未知 Bencode 起始字节：0x{first:02x}"),
    }
}
