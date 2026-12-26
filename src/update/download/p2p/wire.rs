//! BEP 3 Peer Wire Protocol + BEP 10 Extension Protocol + BEP 9 ut_metadata.
use super::bencode::{self, BValue};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};

pub const PROTOCOL_STR: &[u8; 19] = b"BitTorrent protocol";
pub const BLOCK_LEN: usize = 16 * 1024;
pub const MAX_WIRE_MSG: usize = 256 * 1024;
pub const LOCAL_UT_METADATA_ID: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerMessage {
    KeepAlive,
    Choke,
    Unchoke,
    Interested,
    NotInterested,
    Have(u32),
    Bitfield(Vec<u8>),
    Request {
        index: u32,
        begin: u32,
        length: u32,
    },
    Piece {
        index: u32,
        begin: u32,
        block: Vec<u8>,
    },
    Cancel {
        index: u32,
        begin: u32,
        length: u32,
    },
    Extended {
        ext_id: u8,
        payload: Vec<u8>,
    },
}

pub fn write_handshake(
    stream: &mut impl Write,
    infohash: &[u8; 20],
    peer_id: &[u8; 20],
) -> Result<()> {
    let mut buf = [0u8; 68];
    buf[0] = 19;
    buf[1..20].copy_from_slice(PROTOCOL_STR);
    // Advertise BEP 10 extension protocol support.
    buf[25] = 0x10;
    buf[28..48].copy_from_slice(infohash);
    buf[48..68].copy_from_slice(peer_id);
    stream.write_all(&buf)?;
    stream.flush()?;
    Ok(())
}

pub fn read_handshake(
    stream: &mut impl Read,
    expected_infohash: &[u8; 20],
) -> Result<([u8; 20], bool)> {
    let mut buf = [0u8; 68];
    stream.read_exact(&mut buf)?;
    ensure!(buf[0] == 19 && &buf[1..20] == PROTOCOL_STR, "无效的 BT 握手");
    ensure!(&buf[28..48] == expected_infohash, "BT infohash 不匹配");
    let supports_ext = (buf[25] & 0x10) != 0;
    let mut remote_id = [0u8; 20];
    remote_id.copy_from_slice(&buf[48..68]);
    Ok((remote_id, supports_ext))
}

pub fn write_message(stream: &mut impl Write, msg: &PeerMessage) -> Result<()> {
    match msg {
        PeerMessage::KeepAlive => {
            stream.write_all(&0u32.to_be_bytes())?;
        }
        PeerMessage::Choke => {
            stream.write_all(&[0, 0, 0, 1, 0])?;
        }
        PeerMessage::Unchoke => {
            stream.write_all(&[0, 0, 0, 1, 1])?;
        }
        PeerMessage::Interested => {
            stream.write_all(&[0, 0, 0, 1, 2])?;
        }
        PeerMessage::NotInterested => {
            stream.write_all(&[0, 0, 0, 1, 3])?;
        }
        PeerMessage::Have(idx) => {
            let mut buf = [0u8; 9];
            buf[0..4].copy_from_slice(&5u32.to_be_bytes());
            buf[4] = 4;
            buf[5..9].copy_from_slice(&idx.to_be_bytes());
            stream.write_all(&buf)?;
        }
        PeerMessage::Bitfield(bits) => {
            let len = (1 + bits.len()) as u32;
            stream.write_all(&len.to_be_bytes())?;
            stream.write_all(&[5])?;
            stream.write_all(bits)?;
        }
        PeerMessage::Request {
            index,
            begin,
            length,
        } => {
            let mut buf = [0u8; 17];
            buf[0..4].copy_from_slice(&13u32.to_be_bytes());
            buf[4] = 6;
            buf[5..9].copy_from_slice(&index.to_be_bytes());
            buf[9..13].copy_from_slice(&begin.to_be_bytes());
            buf[13..17].copy_from_slice(&length.to_be_bytes());
            stream.write_all(&buf)?;
        }
        PeerMessage::Piece {
            index,
            begin,
            block,
        } => {
            let len = (9 + block.len()) as u32;
            stream.write_all(&len.to_be_bytes())?;
            stream.write_all(&[7])?;
            stream.write_all(&index.to_be_bytes())?;
            stream.write_all(&begin.to_be_bytes())?;
            stream.write_all(block)?;
        }
        PeerMessage::Cancel {
            index,
            begin,
            length,
        } => {
            let mut buf = [0u8; 17];
            buf[0..4].copy_from_slice(&13u32.to_be_bytes());
            buf[4] = 8;
            buf[5..9].copy_from_slice(&index.to_be_bytes());
            buf[9..13].copy_from_slice(&begin.to_be_bytes());
            buf[13..17].copy_from_slice(&length.to_be_bytes());
            stream.write_all(&buf)?;
        }
        PeerMessage::Extended { ext_id, payload } => {
            let len = (2 + payload.len()) as u32;
            stream.write_all(&len.to_be_bytes())?;
            stream.write_all(&[20, *ext_id])?;
            stream.write_all(payload)?;
        }
    }
    stream.flush()?;
    Ok(())
}

pub fn read_message(stream: &mut impl Read) -> Result<PeerMessage> {
    let mut len_b = [0u8; 4];
    stream.read_exact(&mut len_b)?;
    let len = u32::from_be_bytes(len_b) as usize;
    if len == 0 {
        return Ok(PeerMessage::KeepAlive);
    }
    ensure!(len <= MAX_WIRE_MSG, "BT 消息超过安全大小限制");
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload)?;
    let id = payload[0];
    let body = &payload[1..];
    match id {
        0 => Ok(PeerMessage::Choke),
        1 => Ok(PeerMessage::Unchoke),
        2 => Ok(PeerMessage::Interested),
        3 => Ok(PeerMessage::NotInterested),
        4 => {
            ensure!(body.len() == 4, "Have 消息长度错误");
            Ok(PeerMessage::Have(u32::from_be_bytes(body.try_into()?)))
        }
        5 => Ok(PeerMessage::Bitfield(body.to_vec())),
        6 => {
            ensure!(body.len() == 12, "Request 消息长度错误");
            Ok(PeerMessage::Request {
                index: u32::from_be_bytes(body[0..4].try_into()?),
                begin: u32::from_be_bytes(body[4..8].try_into()?),
                length: u32::from_be_bytes(body[8..12].try_into()?),
            })
        }
        7 => {
            ensure!(body.len() >= 8, "Piece 消息长度错误");
            Ok(PeerMessage::Piece {
                index: u32::from_be_bytes(body[0..4].try_into()?),
                begin: u32::from_be_bytes(body[4..8].try_into()?),
                block: body[8..].to_vec(),
            })
        }
        8 => {
            ensure!(body.len() == 12, "Cancel 消息长度错误");
            Ok(PeerMessage::Cancel {
                index: u32::from_be_bytes(body[0..4].try_into()?),
                begin: u32::from_be_bytes(body[4..8].try_into()?),
                length: u32::from_be_bytes(body[8..12].try_into()?),
            })
        }
        20 => {
            ensure!(!body.is_empty(), "Extended 消息缺少扩展 ID");
            Ok(PeerMessage::Extended {
                ext_id: body[0],
                payload: body[1..].to_vec(),
            })
        }
        _ => Ok(PeerMessage::KeepAlive),
    }
}

pub fn build_ext_handshake(metadata_size: Option<usize>) -> PeerMessage {
    let mut m = BTreeMap::new();
    m.insert(
        b"ut_metadata".to_vec(),
        BValue::Int(LOCAL_UT_METADATA_ID as i64),
    );
    let mut root = BTreeMap::new();
    root.insert(b"m".to_vec(), BValue::Dict(m));
    if let Some(sz) = metadata_size {
        root.insert(b"metadata_size".to_vec(), BValue::Int(sz as i64));
    }
    PeerMessage::Extended {
        ext_id: 0,
        payload: BValue::Dict(root).encode(),
    }
}

pub fn parse_ext_handshake(payload: &[u8]) -> Result<(Option<u8>, Option<usize>)> {
    let val = bencode::decode(payload)?;
    let ut_meta = val
        .dict_get(b"m")
        .and_then(|m| m.dict_get(b"ut_metadata"))
        .and_then(|v| v.as_int())
        .and_then(|n| u8::try_from(n).ok())
        .filter(|&id| id > 0);
    let size = val
        .dict_get(b"metadata_size")
        .and_then(|v| v.as_int())
        .and_then(|n| usize::try_from(n).ok());
    Ok((ut_meta, size))
}

pub fn build_metadata_request(remote_ext_id: u8, piece: usize) -> PeerMessage {
    let mut d = BTreeMap::new();
    d.insert(b"msg_type".to_vec(), BValue::Int(0));
    d.insert(b"piece".to_vec(), BValue::Int(piece as i64));
    PeerMessage::Extended {
        ext_id: remote_ext_id,
        payload: BValue::Dict(d).encode(),
    }
}

pub fn build_metadata_data(
    remote_ext_id: u8,
    piece: usize,
    total_size: usize,
    chunk: &[u8],
) -> PeerMessage {
    let mut d = BTreeMap::new();
    d.insert(b"msg_type".to_vec(), BValue::Int(1));
    d.insert(b"piece".to_vec(), BValue::Int(piece as i64));
    d.insert(b"total_size".to_vec(), BValue::Int(total_size as i64));
    let mut payload = BValue::Dict(d).encode();
    payload.extend_from_slice(chunk);
    PeerMessage::Extended {
        ext_id: remote_ext_id,
        payload,
    }
}

pub fn parse_metadata_msg(payload: &[u8]) -> Result<(i64, usize, Option<usize>, &[u8])> {
    let (dict, rest) = bencode::decode_prefix(payload)?;
    let msg_type = dict
        .dict_get(b"msg_type")
        .and_then(|v| v.as_int())
        .context("ut_metadata 缺少 msg_type")?;
    let piece = dict
        .dict_get(b"piece")
        .and_then(|v| v.as_int())
        .and_then(|n| usize::try_from(n).ok())
        .context("ut_metadata 缺少 piece")?;
    let total_size = dict
        .dict_get(b"total_size")
        .and_then(|v| v.as_int())
        .and_then(|n| usize::try_from(n).ok());
    Ok((msg_type, piece, total_size, rest))
}

pub fn build_bitfield(verified: &[bool]) -> Vec<u8> {
    let mut bits = vec![0u8; verified.len().div_ceil(8)];
    for (i, &has) in verified.iter().enumerate() {
        if has {
            bits[i / 8] |= 1 << (7 - (i % 8));
        }
    }
    bits
}

pub fn bitfield_has(bits: &[u8], piece: usize) -> bool {
    bits.get(piece / 8)
        .is_some_and(|&byte| (byte & (1 << (7 - (piece % 8)))) != 0)
}
