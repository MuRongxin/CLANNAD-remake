//! HTTP/HTTPS tracker (BEP 3), UDP tracker (BEP 15), and HTTPS dynamic peer-hints discovery.
use super::bencode;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket},
    time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub enum AnnounceEvent {
    Started,
    Stopped,
    Completed,
}

impl AnnounceEvent {
    fn http_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Stopped => "stopped",
            Self::Completed => "completed",
        }
    }

    fn udp_code(self) -> u32 {
        match self {
            Self::Started => 2,
            Self::Stopped => 3,
            Self::Completed => 1,
        }
    }
}

fn percent_encode_bytes(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 3);
    for &b in data {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

pub fn announce(
    tracker_url: &str,
    infohash: &[u8; 20],
    peer_id: &[u8; 20],
    port: u16,
    uploaded: u64,
    downloaded: u64,
    left: u64,
    event: AnnounceEvent,
) -> Result<Vec<SocketAddr>> {
    if tracker_url.starts_with("udp://") {
        announce_udp(
            tracker_url,
            infohash,
            peer_id,
            port,
            uploaded,
            downloaded,
            left,
            event,
        )
    } else if tracker_url.starts_with("http://") || tracker_url.starts_with("https://") {
        announce_http(
            tracker_url,
            infohash,
            peer_id,
            port,
            uploaded,
            downloaded,
            left,
            event,
        )
    } else {
        bail!("不支持的 Tracker 协议")
    }
}

fn announce_http(
    tracker_url: &str,
    infohash: &[u8; 20],
    peer_id: &[u8; 20],
    port: u16,
    uploaded: u64,
    downloaded: u64,
    left: u64,
    event: AnnounceEvent,
) -> Result<Vec<SocketAddr>> {
    let sep = if tracker_url.contains('?') { '&' } else { '?' };
    let url = format!(
        "{tracker_url}{sep}info_hash={}&peer_id={}&port={port}&uploaded={uploaded}&downloaded={downloaded}&left={left}&compact=1&numwant=40&event={}",
        percent_encode_bytes(infohash),
        percent_encode_bytes(peer_id),
        event.http_str()
    );
    let timeout = if matches!(event, AnnounceEvent::Stopped) {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(6)
    };
    let config = ureq::Agent::config_builder()
        .tls_config(crate::tls_config())
        .max_redirects(2)
        .timeout_global(Some(timeout))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut resp = agent
        .get(&url)
        .header("User-Agent", "clannad-remake-p2p/2")
        .call()?;
    ensure!(resp.status() == 200, "Tracker HTTP 状态异常");
    let body = resp.body_mut().with_config().limit(256 * 1024).read_to_vec()?;
    if matches!(event, AnnounceEvent::Stopped) {
        return Ok(Vec::new());
    }
    let val = bencode::decode(&body)?;
    let mut peers = Vec::new();
    if let Some(p) = val.dict_get(b"peers") {
        if let Some(compact) = p.as_bytes() {
            for chunk in compact.chunks_exact(6) {
                let ip = Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]);
                let port = u16::from_be_bytes([chunk[4], chunk[5]]);
                if port > 0 {
                    peers.push(SocketAddr::V4(SocketAddrV4::new(ip, port)));
                }
            }
        } else if let Some(list) = p.as_list() {
            for entry in list {
                if let (Some(ip_s), Some(p_num)) = (
                    entry.dict_get(b"ip").and_then(|v| v.as_str()),
                    entry.dict_get(b"port").and_then(|v| v.as_int()),
                ) && let Ok(ip) = ip_s.parse::<std::net::IpAddr>()
                    && (1..=65535).contains(&p_num)
                {
                    peers.push(SocketAddr::new(ip, p_num as u16));
                }
            }
        }
    }
    Ok(peers)
}

fn announce_udp(
    tracker_url: &str,
    infohash: &[u8; 20],
    peer_id: &[u8; 20],
    port: u16,
    uploaded: u64,
    downloaded: u64,
    left: u64,
    event: AnnounceEvent,
) -> Result<Vec<SocketAddr>> {
    let host_port = tracker_url
        .strip_prefix("udp://")
        .context("无效 UDP Tracker")?
        .split('/')
        .next()
        .context("缺少主机名")?;
    let addr = host_port
        .to_socket_addrs()?
        .find(|a| a.is_ipv4())
        .context("无法解析 UDP Tracker IPv4 地址")?;

    let sock = UdpSocket::bind("0.0.0.0:0")?;
    let timeout = if matches!(event, AnnounceEvent::Stopped) {
        Duration::from_millis(800)
    } else {
        Duration::from_secs(4)
    };
    sock.set_read_timeout(Some(timeout))?;
    sock.set_write_timeout(Some(timeout))?;
    sock.connect(addr)?;

    let tx_id: u32 = 0x51a2_9c17 ^ (port as u32);
    let mut connect_req = [0u8; 16];
    connect_req[0..8].copy_from_slice(&0x0000_0417_2710_1980u64.to_be_bytes());
    connect_req[8..12].copy_from_slice(&0u32.to_be_bytes());
    connect_req[12..16].copy_from_slice(&tx_id.to_be_bytes());
    sock.send(&connect_req)?;

    let mut connect_resp = [0u8; 16];
    let n = sock.recv(&mut connect_resp)?;
    ensure!(n >= 16, "UDP Tracker 连接响应不足");
    let action = u32::from_be_bytes(connect_resp[0..4].try_into()?);
    let resp_tx = u32::from_be_bytes(connect_resp[4..8].try_into()?);
    ensure!(action == 0 && resp_tx == tx_id, "UDP Tracker 连接握手不匹配");
    let conn_id = u64::from_be_bytes(connect_resp[8..16].try_into()?);

    let tx2 = tx_id.wrapping_add(1);
    let mut req = [0u8; 98];
    req[0..8].copy_from_slice(&conn_id.to_be_bytes());
    req[8..12].copy_from_slice(&1u32.to_be_bytes());
    req[12..16].copy_from_slice(&tx2.to_be_bytes());
    req[16..36].copy_from_slice(infohash);
    req[36..56].copy_from_slice(peer_id);
    req[56..64].copy_from_slice(&downloaded.to_be_bytes());
    req[64..72].copy_from_slice(&left.to_be_bytes());
    req[72..80].copy_from_slice(&uploaded.to_be_bytes());
    req[80..84].copy_from_slice(&event.udp_code().to_be_bytes());
    req[84..88].copy_from_slice(&0u32.to_be_bytes()); // IP
    req[88..92].copy_from_slice(&tx2.to_be_bytes()); // key
    req[92..96].copy_from_slice(&(-1i32).to_be_bytes()); // num_want
    req[96..98].copy_from_slice(&port.to_be_bytes());
    sock.send(&req)?;

    if matches!(event, AnnounceEvent::Stopped) {
        return Ok(Vec::new());
    }

    let mut resp = vec![0u8; 4096];
    let n = sock.recv(&mut resp)?;
    ensure!(n >= 20, "UDP Tracker 响应不足");
    let action = u32::from_be_bytes(resp[0..4].try_into()?);
    let resp_tx = u32::from_be_bytes(resp[4..8].try_into()?);
    ensure!(action == 1 && resp_tx == tx2, "UDP Tracker 响应校验失败");

    let mut peers = Vec::new();
    for chunk in resp[20..n].chunks_exact(6) {
        let ip = Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]);
        let p = u16::from_be_bytes([chunk[4], chunk[5]]);
        if p > 0 {
            peers.push(SocketAddr::V4(SocketAddrV4::new(ip, p)));
        }
    }
    Ok(peers)
}

#[derive(Deserialize)]
struct PeerHintsDoc {
    #[serde(default)]
    peers: Vec<String>,
    #[serde(default)]
    trackers: Vec<String>,
}

/// Optional HTTPS dynamic peer-hints discovery (e.g. seeding server's dynamic port).
/// Never supplies or overrides expected file hashes.
pub fn fetch_peer_hints(url: &str) -> Result<(Vec<SocketAddr>, Vec<String>)> {
    ensure!(
        url.starts_with("https://") || url.starts_with("http://127.0.0.1:"),
        "节点提示地址无效"
    );
    let config = ureq::Agent::config_builder()
        .tls_config(crate::tls_config())
        .max_redirects(1)
        .timeout_global(Some(Duration::from_secs(5)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut resp = agent
        .get(url)
        .header("User-Agent", "clannad-remake-p2p/2")
        .call()?;
    ensure!(resp.status() == 200, "无法读取节点提示");
    let bytes = resp.body_mut().with_config().limit(64 * 1024).read_to_vec()?;
    let doc: PeerHintsDoc = serde_json::from_slice(&bytes)?;
    let mut addrs = Vec::new();
    for raw in doc.peers.into_iter().take(64) {
        if let Ok(resolved) = raw.to_socket_addrs() {
            addrs.extend(resolved.take(2));
        }
    }
    Ok((addrs, doc.trackers))
}
