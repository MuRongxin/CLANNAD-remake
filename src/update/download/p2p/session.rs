//! Scoped single-task P2P BitTorrent session.
//!
//! Security & sharing guarantees:
//! - Only pieces belonging to the active public update task that have passed SHA-1
//!   verification are ever served to peers.
//! - Upload speed is unlimited by default and tracked live alongside download speed.
//! - On pause, cancel, completion, route-switch, or drop (game exit), `stop` halts
//!   all peer workers, closes the listener socket immediately, and announces `stopped`.
//!   Zero background seeding ever continues after download ends or stops.
use super::{
    bencode,
    magnet::Magnet,
    tracker::{self, AnnounceEvent},
    wire::{self, BLOCK_LEN, PeerMessage},
};
use crate::{
    archive::verify_artifact_file,
    atomic_write,
    manifest::{ArtifactFile, P2pSource},
    validate_safe_rel_path,
};
use anyhow::{Context, Result, bail, ensure};
use ring::digest::{Context as RingDigest, SHA1_FOR_LEGACY_USE_ONLY};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub enum P2pOutcome {
    Completed,
    Paused,
    Cancelled,
    NoPeersOrStalled(String),
}

#[derive(Clone, Debug)]
pub struct TorrentMeta {
    pub info_bytes: Vec<u8>,
    pub piece_length: u64,
    pub piece_hashes: Vec<[u8; 20]>,
    pub files: Vec<(PathBuf, u64)>,
    pub pad_flags: Vec<bool>,
    pub total_length: u64,
}

impl TorrentMeta {
    pub fn parse_info(info_bytes: Vec<u8>, expected_infohash: &[u8; 20]) -> Result<Self> {
        let mut ctx = RingDigest::new(&SHA1_FOR_LEGACY_USE_ONLY);
        ctx.update(&info_bytes);
        let actual = ctx.finish();
        ensure!(
            actual.as_ref() == expected_infohash,
            "种子元数据 SHA-1 与磁力链接不符"
        );
        let dict = bencode::decode(&info_bytes)?;
        let piece_length = dict
            .dict_get(b"piece length")
            .and_then(|v| v.as_int())
            .filter(|&n| n >= 16 * 1024 && n <= 64 * 1024 * 1024)
            .context("种子 piece length 无效")? as u64;
        let pieces_raw = dict
            .dict_get(b"pieces")
            .and_then(|v| v.as_bytes())
            .context("种子缺少 pieces 列表")?;
        ensure!(
            !pieces_raw.is_empty() && pieces_raw.len() % 20 == 0,
            "种子 pieces 校验列表长度无效"
        );
        let piece_hashes: Vec<[u8; 20]> = pieces_raw
            .chunks_exact(20)
            .map(|c| c.try_into().unwrap())
            .collect();

        let mut files = Vec::new();
        let mut pad_flags = Vec::new();
        let mut total_length = 0u64;
        if let Some(len) = dict.dict_get(b"length").and_then(|v| v.as_int()) {
            ensure!(len > 0, "种子单文件长度无效");
            let name = dict
                .dict_get(b"name")
                .and_then(|v| v.as_str())
                .context("种子缺少文件名")?;
            let rel = validate_safe_rel_path(name)?;
            files.push((rel, len as u64));
            pad_flags.push(false);
            total_length = len as u64;
        } else if let Some(list) = dict.dict_get(b"files").and_then(|v| v.as_list()) {
            ensure!(!list.is_empty() && list.len() <= 256, "种子文件数量异常");
            for item in list {
                let len = item
                    .dict_get(b"length")
                    .and_then(|v| v.as_int())
                    .filter(|&n| n > 0)
                    .context("种子文件长度无效")? as u64;
                let parts = item
                    .dict_get(b"path")
                    .and_then(|v| v.as_list())
                    .context("种子缺少文件路径")?;
                let mut rel_str = String::new();
                for (idx, p) in parts.iter().enumerate() {
                    if idx > 0 {
                        rel_str.push('/');
                    }
                    rel_str.push_str(p.as_str().context("种子路径段编码无效")?);
                }
                let rel = validate_safe_rel_path(&rel_str)?;
                let is_pad = item
                    .dict_get(b"attr")
                    .and_then(|v| v.as_bytes())
                    .is_some_and(|attrs| attrs.contains(&b'p'));
                total_length = total_length.checked_add(len).context("种子总大小溢出")?;
                files.push((rel, len));
                pad_flags.push(is_pad);
            }
            ensure!(pad_flags.iter().any(|&p| !p), "种子缺少有效文件");
        } else {
            bail!("种子缺少文件结构描述");
        }

        let expected_pieces = total_length.div_ceil(piece_length) as usize;
        ensure!(
            piece_hashes.len() == expected_pieces,
            "种子分片数量与总大小不符"
        );
        Ok(Self {
            info_bytes,
            piece_length,
            piece_hashes,
            files,
            pad_flags,
            total_length,
        })
    }

    pub fn piece_size(&self, index: usize) -> usize {
        let start = index as u64 * self.piece_length;
        (self.total_length - start).min(self.piece_length) as usize
    }
}

#[derive(Serialize, Deserialize)]
struct PersistedP2pState {
    infohash: String,
    verified: Vec<bool>,
}

/// Maps torrent byte offsets strictly to the manifest-declared expected files inside `storage_dir`.
/// BEP 47 pad files (`attr` containing `p`) are handled as virtual zero-filled regions and never written to disk.
struct ScopedPieceStore {
    storage_dir: PathBuf,
    meta: TorrentMeta,
    /// Maps each torrent file index -> resolved file path inside `storage_dir`, or `None` for BEP 47 pad files.
    mapped_paths: Vec<Option<PathBuf>>,
    verified: Vec<bool>,
    in_flight: HashSet<usize>,
    state_path: PathBuf,
    infohash_hex: String,
}

impl ScopedPieceStore {
    fn new(
        storage_dir: &Path,
        meta: TorrentMeta,
        expected_files: &[ArtifactFile],
        infohash_hex: &str,
    ) -> Result<Self> {
        fs::create_dir_all(storage_dir)?;
        let expected_map: HashMap<&str, &ArtifactFile> = expected_files
            .iter()
            .map(|f| (f.name.as_str(), f))
            .collect();
        let mut mapped_paths = Vec::with_capacity(meta.files.len());
        let mut matched_expected = HashSet::new();
        for ((rel, len), &is_pad) in meta.files.iter().zip(&meta.pad_flags) {
            if is_pad {
                mapped_paths.push(None);
                continue;
            }
            let basename = rel
                .file_name()
                .and_then(|s| s.to_str())
                .context("种子文件名无效")?;
            let exp = expected_map
                .get(basename)
                .with_context(|| format!("种子包含清单未声明的文件：{basename}"))?;
            ensure!(exp.bytes == *len, "种子文件大小与清单不符：{basename}");
            ensure!(
                matched_expected.insert(basename.to_owned()),
                "种子包含重复文件：{basename}"
            );
            let path = storage_dir.join(basename);
            if !path.exists() {
                let file = OpenOptions::new()
                    .create(true)
                    .write(true)
                    .read(true)
                    .open(&path)?;
                file.set_len(*len)?;
            } else if fs::metadata(&path)?.len() != *len {
                let file = OpenOptions::new().write(true).open(&path)?;
                file.set_len(*len)?;
            }
            mapped_paths.push(Some(path));
        }
        ensure!(
            matched_expected.len() == expected_files.len(),
            "种子未覆盖清单声明的全部文件"
        );

        let state_path = storage_dir.join(".p2p-pieces.json");
        let mut verified = vec![false; meta.piece_hashes.len()];
        if let Ok(bytes) = fs::read(&state_path)
            && let Ok(saved) = serde_json::from_slice::<PersistedP2pState>(&bytes)
            && saved.infohash == infohash_hex
            && saved.verified.len() == verified.len()
        {
            verified = saved.verified;
        }
        let mut store = Self {
            storage_dir: storage_dir.to_path_buf(),
            meta,
            mapped_paths,
            verified,
            in_flight: HashSet::new(),
            state_path,
            infohash_hex: infohash_hex.to_owned(),
        };
        // Re-verify persisted true pieces quickly only if file exists; drop any stale flags.
        store.revalidate_claimed_pieces();
        Ok(store)
    }

    fn revalidate_claimed_pieces(&mut self) {
        for idx in 0..self.verified.len() {
            if self.verified[idx] {
                if let Ok(data) = self.read_raw_piece(idx) {
                    if !self.check_piece_sha1(idx, &data) {
                        self.verified[idx] = false;
                    }
                } else {
                    self.verified[idx] = false;
                }
            }
        }
    }

    fn check_piece_sha1(&self, index: usize, data: &[u8]) -> bool {
        if data.len() != self.meta.piece_size(index) {
            return false;
        }
        let mut ctx = RingDigest::new(&SHA1_FOR_LEGACY_USE_ONLY);
        ctx.update(data);
        ctx.finish().as_ref() == self.meta.piece_hashes[index]
    }

    fn read_raw_piece(&self, index: usize) -> Result<Vec<u8>> {
        let len = self.meta.piece_size(index);
        let mut out = vec![0u8; len];
        let mut remaining = len;
        let mut out_off = 0usize;
        let mut global_off = index as u64 * self.meta.piece_length;
        let mut file_start = 0u64;

        for ((_, flen), path) in self.meta.files.iter().zip(&self.mapped_paths) {
            let file_end = file_start + *flen;
            if global_off < file_end && remaining > 0 {
                let inner_off = global_off - file_start;
                let take = ((file_end - global_off) as usize).min(remaining);
                if let Some(path) = path {
                    let mut f = File::open(path)?;
                    f.seek(SeekFrom::Start(inner_off))?;
                    f.read_exact(&mut out[out_off..out_off + take])?;
                }
                // Pad files (`None`) are virtual zero-filled regions; `out` is already zeroed.
                out_off += take;
                global_off += take as u64;
                remaining -= take;
            }
            file_start = file_end;
        }
        ensure!(remaining == 0, "读取分片超出文件范围");
        Ok(out)
    }

    /// Serves ONLY blocks inside SHA-1 verified pieces of the active public task.
    fn read_verified_block(&self, index: usize, begin: usize, length: usize) -> Option<Vec<u8>> {
        if index >= self.verified.len() || !self.verified[index] {
            return None;
        }
        if length == 0 || length > 64 * 1024 {
            return None;
        }
        let psize = self.meta.piece_size(index);
        if begin.checked_add(length)? > psize {
            return None;
        }
        let piece = self.read_raw_piece(index).ok()?;
        Some(piece[begin..begin + length].to_vec())
    }

    fn commit_piece(&mut self, index: usize, data: &[u8]) -> Result<bool> {
        self.in_flight.remove(&index);
        if !self.check_piece_sha1(index, data) {
            return Ok(false);
        }
        // Ensure BEP 47 pad bytes are zero before writing real files so re-reads match piece SHA-1.
        {
            let mut rem = data.len();
            let mut off = 0usize;
            let mut goff = index as u64 * self.meta.piece_length;
            let mut fstart = 0u64;
            for ((_, flen), path) in self.meta.files.iter().zip(&self.mapped_paths) {
                let fend = fstart + *flen;
                if goff < fend && rem > 0 {
                    let take = ((fend - goff) as usize).min(rem);
                    if path.is_none() && data[off..off + take].iter().any(|&b| b != 0) {
                        return Ok(false);
                    }
                    off += take;
                    goff += take as u64;
                    rem -= take;
                }
                fstart = fend;
            }
        }

        let mut remaining = data.len();
        let mut in_off = 0usize;
        let mut global_off = index as u64 * self.meta.piece_length;
        let mut file_start = 0u64;

        for ((_, flen), path) in self.meta.files.iter().zip(&self.mapped_paths) {
            let file_end = file_start + *flen;
            if global_off < file_end && remaining > 0 {
                let inner_off = global_off - file_start;
                let take = ((file_end - global_off) as usize).min(remaining);
                if let Some(path) = path {
                    let mut f = OpenOptions::new().write(true).open(path)?;
                    f.seek(SeekFrom::Start(inner_off))?;
                    f.write_all(&data[in_off..in_off + take])?;
                }
                in_off += take;
                global_off += take as u64;
                remaining -= take;
            }
            file_start = file_end;
        }
        self.verified[index] = true;
        let _ = self.persist();
        Ok(true)
    }

    fn persist(&self) -> Result<()> {
        let doc = PersistedP2pState {
            infohash: self.infohash_hex.clone(),
            verified: self.verified.clone(),
        };
        atomic_write(&self.state_path, &serde_json::to_vec(&doc)?)
    }

    fn claim_next_piece(&mut self, remote_bitfield: &[u8]) -> Option<usize> {
        for idx in 0..self.verified.len() {
            if !self.verified[idx]
                && !self.in_flight.contains(&idx)
                && wire::bitfield_has(remote_bitfield, idx)
            {
                self.in_flight.insert(idx);
                return Some(idx);
            }
        }
        None
    }

    fn release_piece(&mut self, index: usize) {
        self.in_flight.remove(&index);
    }

    fn is_complete(&self) -> bool {
        self.verified.iter().all(|&v| v)
    }

    fn verified_bytes(&self) -> u64 {
        let mut done = 0u64;
        let mut file_start = 0u64;
        for ((_, flen), path) in self.meta.files.iter().zip(&self.mapped_paths) {
            let file_end = file_start + *flen;
            if path.is_some() && *flen > 0 {
                let first_piece = (file_start / self.meta.piece_length) as usize;
                let last_piece = ((file_end - 1) / self.meta.piece_length) as usize;
                for idx in first_piece..=last_piece {
                    if self.verified[idx] {
                        let p_start = idx as u64 * self.meta.piece_length;
                        let p_end = p_start + self.meta.piece_size(idx) as u64;
                        let overlap_start = file_start.max(p_start);
                        let overlap_end = file_end.min(p_end);
                        if overlap_end > overlap_start {
                            done += overlap_end - overlap_start;
                        }
                    }
                }
            }
            file_start = file_end;
        }
        done
    }

    fn bitfield(&self) -> Vec<u8> {
        wire::build_bitfield(&self.verified)
    }

    fn remove_state_file(&self) {
        let _ = fs::remove_file(&self.state_path);
        let _ = fs::remove_file(self.storage_dir.join(".p2p-info.bencode"));
    }
}

pub struct P2pProgress {
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
    pub downloaded_bytes_live: AtomicU64,
    pub uploaded_bytes_live: AtomicU64,
    pub peers_connected: AtomicU64,
}

impl Default for P2pProgress {
    fn default() -> Self {
        Self {
            bytes_done: AtomicU64::new(0),
            bytes_total: AtomicU64::new(0),
            downloaded_bytes_live: AtomicU64::new(0),
            uploaded_bytes_live: AtomicU64::new(0),
            peers_connected: AtomicU64::new(0),
        }
    }
}

pub struct P2pConfig {
    pub no_peer_timeout: Duration,
    pub stall_timeout: Duration,
    pub allow_upload: bool,
}

impl Default for P2pConfig {
    fn default() -> Self {
        Self {
            no_peer_timeout: Duration::from_secs(12),
            stall_timeout: Duration::from_secs(20),
            allow_upload: true,
        }
    }
}

fn generate_peer_id() -> [u8; 20] {
    let mut id = [0u8; 20];
    id[0..8].copy_from_slice(b"-CL0230-");
    let rng = ring::rand::SystemRandom::new();
    let _ = ring::rand::SecureRandom::fill(&rng, &mut id[8..]);
    id
}

// Seeders commonly send availability and unchoke before the metadata reply.
// Keep both the connection and that state. A rapid second connection with the
// same peer id can be dropped as a duplicate by real seeders.
#[derive(Default)]
struct PeerState {
    bits: Vec<u8>,
    unchoked: bool,
    ut_metadata: Option<u8>,
}

enum PeerStart {
    Inbound,
    Outbound,
    Negotiated(PeerState),
}

// A socket timeout is a chance to check cancellation, not a frame boundary.
// Once a length prefix or payload has started, never treat the next byte as
// the length of a new message.
struct FrameReader<'a, R, F> {
    input: &'a mut R,
    stop: F,
    started: bool,
}

impl<R: Read, F: Fn() -> bool> Read for FrameReader<'_, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            match self.input.read(buf) {
                Err(e)
                    if self.started
                        && matches!(
                            e.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        )
                        && !(self.stop)() =>
                {
                    continue;
                }
                Ok(n) => {
                    self.started |= n > 0;
                    return Ok(n);
                }
                Err(e) => return Err(e),
            }
        }
    }
}

fn read_frame(input: &mut impl Read, stop: impl Fn() -> bool) -> Result<PeerMessage> {
    wire::read_message(&mut FrameReader {
        input,
        stop,
        started: false,
    })
}

#[test]
fn split_wire_message_survives_timeouts_in_header_and_payload() {
    struct Fragmented(std::io::Cursor<Vec<u8>>, bool);
    impl Read for Fragmented {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                self.0.read(&mut buf[..1])
            } else {
                Err(std::io::ErrorKind::TimedOut.into())
            }
        }
    }
    let mut data = Vec::new();
    wire::write_message(&mut data, &PeerMessage::Have(42)).unwrap();
    let mut stream = Fragmented(std::io::Cursor::new(data), false);
    assert!(matches!(
        read_frame(&mut stream, || false).unwrap(),
        PeerMessage::Have(42)
    ));
}

fn fetch_metadata_from_peer(
    stream: &mut TcpStream,
    infohash: &[u8; 20],
    peer_id: &[u8; 20],
    should_stop: &impl Fn() -> bool,
    deadline: Instant,
) -> Result<(TorrentMeta, PeerState)> {
    wire::write_handshake(stream, infohash, peer_id)?;
    let (_, supports_ext) = wire::read_handshake(stream, infohash)?;
    ensure!(supports_ext, "节点不支持 BEP 10 磁力元数据交换");
    wire::write_message(stream, &wire::build_ext_handshake(None))?;
    stream.set_read_timeout(Some(Duration::from_millis(250)))?;

    let mut meta_size: Option<usize> = None;
    let mut pieces: Vec<Option<Vec<u8>>> = Vec::new();
    let mut requested = false;
    let mut state = PeerState::default();

    while !should_stop() && Instant::now() < deadline {
        let msg = match read_frame(stream, || should_stop() || Instant::now() >= deadline) {
            Ok(m) => m,
            Err(e) => {
                if let Some(ioe) = e.downcast_ref::<std::io::Error>()
                    && matches!(
                        ioe.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    )
                {
                    continue;
                }
                return Err(e);
            }
        };
        match msg {
            PeerMessage::Bitfield(bits) => state.bits = bits,
            PeerMessage::Unchoke => state.unchoked = true,
            PeerMessage::Choke => state.unchoked = false,
            PeerMessage::Have(i) if (i as usize) < 4 * 1024 * 1024 / 20 => {
                let byte = i as usize / 8;
                if byte >= state.bits.len() {
                    state.bits.resize(byte + 1, 0);
                }
                state.bits[byte] |= 1 << (7 - i % 8);
            }
            PeerMessage::Extended { ext_id, payload } => {
                if ext_id == 0 {
                    let (ut, sz) = wire::parse_ext_handshake(&payload)?;
                    state.ut_metadata = ut;
                    meta_size = sz;
                    if let (Some(ut_id), Some(total)) = (ut, meta_size) {
                        ensure!(total > 0 && total <= 4 * 1024 * 1024, "种子元数据过大");
                        let count = total.div_ceil(BLOCK_LEN);
                        pieces = vec![None; count];
                        for idx in 0..count {
                            wire::write_message(stream, &wire::build_metadata_request(ut_id, idx))?;
                        }
                        requested = true;
                    }
                } else if ext_id == wire::LOCAL_UT_METADATA_ID && requested {
                    let (msg_type, piece, _, data) = wire::parse_metadata_msg(&payload)?;
                    if msg_type == 1 && piece < pieces.len() {
                        pieces[piece] = Some(data.to_vec());
                        if pieces.iter().all(|p| p.is_some()) {
                            let mut full = Vec::with_capacity(meta_size.unwrap_or(0));
                            for chunk in pieces.into_iter().flatten() {
                                full.extend_from_slice(&chunk);
                            }
                            if let Some(sz) = meta_size {
                                full.truncate(sz);
                            }
                            return Ok((TorrentMeta::parse_info(full, infohash)?, state));
                        }
                    } else if msg_type == 2 {
                        bail!("节点拒绝提供磁力元数据");
                    }
                }
            }
            _ => {}
        }
    }
    bail!("获取磁力元数据超时")
}

fn serve_and_download_peer(
    mut stream: TcpStream,
    start: PeerStart,
    infohash: [u8; 20],
    peer_id: [u8; 20],
    store: Arc<Mutex<ScopedPieceStore>>,
    progress: Arc<P2pProgress>,
    stop: Arc<AtomicBool>,
    allow_upload: bool,
    last_activity: Arc<Mutex<Instant>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let state = match start {
        PeerStart::Negotiated(state) => state,
        PeerStart::Outbound => {
            if wire::write_handshake(&mut stream, &infohash, &peer_id).is_err()
                || wire::read_handshake(&mut stream, &infohash).is_err()
            {
                return;
            }
            PeerState::default()
        }
        PeerStart::Inbound => {
            if wire::read_handshake(&mut stream, &infohash).is_err()
                || wire::write_handshake(&mut stream, &infohash, &peer_id).is_err()
            {
                return;
            }
            PeerState::default()
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));

    let (bitfield, info_bytes, piece_count) = {
        let s = store.lock().unwrap();
        (s.bitfield(), s.meta.info_bytes.clone(), s.verified.len())
    };
    let _ = wire::write_message(
        &mut stream,
        &wire::build_ext_handshake(Some(info_bytes.len())),
    );
    let _ = wire::write_message(&mut stream, &PeerMessage::Bitfield(bitfield));
    if allow_upload {
        let _ = wire::write_message(&mut stream, &PeerMessage::Unchoke);
    }

    progress.peers_connected.fetch_add(1, Ordering::Relaxed);
    let mut remote_bits = state.bits;
    remote_bits.resize(piece_count.div_ceil(8), 0);
    if remote_bits.iter().any(|&v| v != 0) {
        let _ = wire::write_message(&mut stream, &PeerMessage::Interested);
    }
    let mut remote_choking = !state.unchoked;
    let mut remote_ut_meta = state.ut_metadata;
    let mut active_piece: Option<(usize, Vec<u8>, usize, usize)> = None; // (idx, buf, received, expected)

    while !stop.load(Ordering::Relaxed) {
        if store.lock().unwrap().is_complete() {
            break;
        }

        // Request next piece if unchoked and idle.
        if !remote_choking && active_piece.is_none() {
            let next = store.lock().unwrap().claim_next_piece(&remote_bits);
            if let Some(idx) = next {
                let psize = store.lock().unwrap().meta.piece_size(idx);
                let mut begin = 0usize;
                let mut ok = true;
                while begin < psize {
                    let len = (psize - begin).min(BLOCK_LEN);
                    if wire::write_message(
                        &mut stream,
                        &PeerMessage::Request {
                            index: idx as u32,
                            begin: begin as u32,
                            length: len as u32,
                        },
                    )
                    .is_err()
                    {
                        ok = false;
                        break;
                    }
                    begin += len;
                }
                if ok {
                    active_piece = Some((idx, vec![0u8; psize], 0, psize));
                } else {
                    store.lock().unwrap().release_piece(idx);
                    break;
                }
            }
        }

        match read_frame(&mut stream, || stop.load(Ordering::Relaxed)) {
            Ok(PeerMessage::KeepAlive | PeerMessage::Interested | PeerMessage::NotInterested) => {}
            Ok(PeerMessage::Choke) => {
                remote_choking = true;
                if let Some((idx, _, _, _)) = active_piece.take() {
                    store.lock().unwrap().release_piece(idx);
                }
            }
            Ok(PeerMessage::Unchoke) => {
                remote_choking = false;
            }
            Ok(PeerMessage::Bitfield(bits)) => {
                remote_bits = bits;
                let _ = wire::write_message(&mut stream, &PeerMessage::Interested);
            }
            Ok(PeerMessage::Have(idx)) => {
                let idx = idx as usize;
                if idx / 8 < remote_bits.len() {
                    remote_bits[idx / 8] |= 1 << (7 - (idx % 8));
                    let _ = wire::write_message(&mut stream, &PeerMessage::Interested);
                }
            }
            Ok(PeerMessage::Piece {
                index,
                begin,
                block,
            }) => {
                let blen = block.len();
                progress
                    .downloaded_bytes_live
                    .fetch_add(blen as u64, Ordering::Relaxed);
                *last_activity.lock().unwrap() = Instant::now();
                if let Some((idx, ref mut buf, ref mut got, expected)) = active_piece
                    && idx == index as usize
                {
                    let b = begin as usize;
                    if b + blen <= buf.len() {
                        buf[b..b + blen].copy_from_slice(&block);
                        *got += blen;
                    }
                    if *got >= expected {
                        let (idx, data, _, _) = active_piece.take().unwrap();
                        let mut s = store.lock().unwrap();
                        if s.commit_piece(idx, &data).unwrap_or(false) {
                            let done = s.verified_bytes();
                            progress.bytes_done.store(done, Ordering::Relaxed);
                            let complete = s.is_complete();
                            drop(s);
                            let _ =
                                wire::write_message(&mut stream, &PeerMessage::Have(idx as u32));
                            if complete {
                                // Immediately stop sharing as soon as the download completes!
                                stop.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    }
                }
            }
            Ok(PeerMessage::Request {
                index,
                begin,
                length,
            }) => {
                // Only serve verified public pieces while actively downloading (never after stop!).
                if allow_upload && !stop.load(Ordering::Relaxed) {
                    let block = store.lock().unwrap().read_verified_block(
                        index as usize,
                        begin as usize,
                        length as usize,
                    );
                    if let Some(block) = block {
                        let n = block.len() as u64;
                        if wire::write_message(
                            &mut stream,
                            &PeerMessage::Piece {
                                index,
                                begin,
                                block,
                            },
                        )
                        .is_ok()
                        {
                            progress.uploaded_bytes_live.fetch_add(n, Ordering::Relaxed);
                        } else {
                            break;
                        }
                    }
                }
            }
            Ok(PeerMessage::Extended { ext_id, payload }) => {
                if ext_id == 0 {
                    if let Ok((ut, _)) = wire::parse_ext_handshake(&payload) {
                        remote_ut_meta = ut;
                    }
                } else if ext_id == wire::LOCAL_UT_METADATA_ID
                    && allow_upload
                    && !stop.load(Ordering::Relaxed)
                    && let Ok((0, piece, _, _)) = wire::parse_metadata_msg(&payload)
                    && let Some(ut_id) = remote_ut_meta
                {
                    let Some(start) = piece.checked_mul(BLOCK_LEN) else {
                        continue;
                    };
                    if start < info_bytes.len() {
                        let end = (start + BLOCK_LEN).min(info_bytes.len());
                        let _ = wire::write_message(
                            &mut stream,
                            &wire::build_metadata_data(
                                ut_id,
                                piece,
                                info_bytes.len(),
                                &info_bytes[start..end],
                            ),
                        );
                    }
                }
            }
            Ok(PeerMessage::Cancel { .. }) => {}
            Err(e) => {
                if let Some(ioe) = e.downcast_ref::<std::io::Error>()
                    && matches!(
                        ioe.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    )
                {
                    continue;
                }
                break;
            }
        }
    }

    if let Some((idx, _, _, _)) = active_piece.take() {
        store.lock().unwrap().release_piece(idx);
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    progress.peers_connected.fetch_sub(1, Ordering::Relaxed);
}

/// Runs a complete scoped P2P download for `expected_files` into `storage_dir`.
/// Immediately terminates all peer connections & listener sockets before returning.
pub fn run_p2p_download(
    p2p: &P2pSource,
    expected_files: &[ArtifactFile],
    storage_dir: &Path,
    progress: Arc<P2pProgress>,
    pause_flag: Arc<AtomicBool>,
    cancel_flag: Arc<AtomicBool>,
    route_abort_flag: Arc<AtomicBool>,
    config: P2pConfig,
) -> Result<P2pOutcome> {
    let magnet = Magnet::parse(&p2p.magnet)?;
    ensure!(
        magnet.infohash_hex.eq_ignore_ascii_case(&p2p.infohash_v1),
        "磁力链接与清单 infohash 不一致"
    );

    let total_bytes: u64 = expected_files.iter().map(|f| f.bytes).sum();
    progress.bytes_total.store(total_bytes, Ordering::Relaxed);

    // If all expected files are already verified on disk, no P2P session needed!
    if expected_files
        .iter()
        .all(|f| verify_artifact_file(&storage_dir.join(&f.name), f).is_ok())
    {
        progress.bytes_done.store(total_bytes, Ordering::Relaxed);
        return Ok(P2pOutcome::Completed);
    }

    let peer_id = generate_peer_id();
    let listener = TcpListener::bind("0.0.0.0:0")?;
    let listen_port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;

    // Gather candidate peers from magnet x.pe, optional HTTPS peer hints, and trackers.
    let mut candidate_peers: VecDeque<SocketAddr> = VecDeque::new();
    let mut seen_peers: HashSet<SocketAddr> = HashSet::new();
    let mut trackers: Vec<String> = magnet.trackers.clone();
    for tr in &p2p.trackers {
        if !trackers.contains(tr) {
            trackers.push(tr.clone());
        }
    }
    for endpoint in magnet.peers {
        if let Ok(addrs) = endpoint.to_socket_addrs() {
            for peer in addrs.take(4) {
                if seen_peers.insert(peer) {
                    candidate_peers.push_back(peer);
                }
            }
        }
    }
    if let Some(hints_url) = &p2p.peer_hints_url
        && let Ok((hint_peers, hint_trackers)) = tracker::fetch_peer_hints(hints_url)
    {
        for peer in hint_peers {
            if seen_peers.insert(peer) {
                candidate_peers.push_back(peer);
            }
        }
        for tr in hint_trackers {
            if !trackers.contains(&tr) {
                trackers.push(tr);
            }
        }
    }

    let should_stop = || {
        pause_flag.load(Ordering::Relaxed)
            || cancel_flag.load(Ordering::Relaxed)
            || route_abort_flag.load(Ordering::Relaxed)
    };

    let mut announced_trackers = Vec::new();
    for tr in &trackers {
        if should_stop() {
            break;
        }
        if let Ok(peers) = tracker::announce(
            tr,
            &magnet.infohash,
            &peer_id,
            listen_port,
            0,
            0,
            total_bytes,
            AnnounceEvent::Started,
        ) {
            announced_trackers.push(tr.clone());
            for peer in peers {
                if seen_peers.insert(peer) {
                    candidate_peers.push_back(peer);
                }
            }
        }
    }

    let stop_announces = |trackers: &[String]| {
        let up = progress.uploaded_bytes_live.load(Ordering::Relaxed);
        let down = progress.downloaded_bytes_live.load(Ordering::Relaxed);
        for tr in trackers {
            let _ = tracker::announce(
                tr,
                &magnet.infohash,
                &peer_id,
                listen_port,
                up,
                down,
                0,
                AnnounceEvent::Stopped,
            );
        }
    };

    if cancel_flag.load(Ordering::Relaxed) {
        stop_announces(&announced_trackers);
        return Ok(P2pOutcome::Cancelled);
    }
    if pause_flag.load(Ordering::Relaxed) {
        stop_announces(&announced_trackers);
        return Ok(P2pOutcome::Paused);
    }
    if candidate_peers.is_empty() {
        stop_announces(&announced_trackers);
        return Ok(P2pOutcome::NoPeersOrStalled("P2P 当前无可用节点".into()));
    }

    // Step 1: Load cached info dict or fetch via BEP 9 ut_metadata from a candidate peer.
    let info_cache = storage_dir.join(".p2p-info.bencode");
    let mut meta: Option<TorrentMeta> = fs::read(&info_cache)
        .ok()
        .and_then(|raw| TorrentMeta::parse_info(raw, &magnet.infohash).ok());

    let meta_deadline = Instant::now() + config.no_peer_timeout;
    let mut peer_list: Vec<SocketAddr> = candidate_peers.into_iter().collect();
    let mut negotiated = None;
    if meta.is_none() {
        for &addr in &peer_list {
            if should_stop() || Instant::now() >= meta_deadline {
                break;
            }
            if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                if let Ok((m, state)) = fetch_metadata_from_peer(
                    &mut stream,
                    &magnet.infohash,
                    &peer_id,
                    &should_stop,
                    meta_deadline,
                ) {
                    let _ = fs::create_dir_all(storage_dir);
                    let _ = atomic_write(&info_cache, &m.info_bytes);
                    meta = Some(m);
                    negotiated = Some((addr, stream, state));
                    break;
                }
            }
        }
    }

    let Some(meta) = meta else {
        stop_announces(&announced_trackers);
        if cancel_flag.load(Ordering::Relaxed) {
            return Ok(P2pOutcome::Cancelled);
        }
        if pause_flag.load(Ordering::Relaxed) {
            return Ok(P2pOutcome::Paused);
        }
        return Ok(P2pOutcome::NoPeersOrStalled(
            "P2P 无法从节点获取资源元数据".into(),
        ));
    };

    let store = Arc::new(Mutex::new(ScopedPieceStore::new(
        storage_dir,
        meta,
        expected_files,
        &magnet.infohash_hex,
    )?));
    progress
        .bytes_done
        .store(store.lock().unwrap().verified_bytes(), Ordering::Relaxed);

    let session_stop = Arc::new(AtomicBool::new(false));
    let last_activity = Arc::new(Mutex::new(Instant::now()));
    let mut workers = Vec::new();

    // Accept incoming peers ONLY while active; exits immediately when session_stop flips true.
    let accept_stop = session_stop.clone();
    let accept_store = store.clone();
    let accept_progress = progress.clone();
    let accept_activity = last_activity.clone();
    let infohash_copy = magnet.infohash;
    let allow_upload = config.allow_upload;
    let accept_thread = thread::Builder::new()
        .name("p2p-accept".into())
        .spawn(move || {
            let mut inbound_handles = Vec::new();
            while !accept_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        // Windows accepts in the listener's non-blocking mode; peer I/O
                        // expects blocking sockets with read timeouts.
                        if stream.set_nonblocking(false).is_err() {
                            continue;
                        }
                        if accept_stop.load(Ordering::Relaxed) {
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            break;
                        }
                        let st = accept_store.clone();
                        let pr = accept_progress.clone();
                        let sp = accept_stop.clone();
                        let la = accept_activity.clone();
                        if let Ok(h) =
                            thread::Builder::new().name("p2p-in".into()).spawn(move || {
                                serve_and_download_peer(
                                    stream,
                                    PeerStart::Inbound,
                                    infohash_copy,
                                    peer_id,
                                    st,
                                    pr,
                                    sp,
                                    allow_upload,
                                    la,
                                );
                            })
                        {
                            inbound_handles.push(h);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => break,
                }
            }
            for h in inbound_handles {
                let _ = h.join();
            }
        })?;

    // Connect outbound peers (bounded concurrency).
    if let Some((addr, _, _)) = &negotiated {
        peer_list.retain(|peer| peer != addr);
        peer_list.insert(0, *addr);
    }
    peer_list.truncate(12);
    for addr in peer_list {
        let existing = negotiated.take();
        let st = store.clone();
        let pr = progress.clone();
        let sp = session_stop.clone();
        let la = last_activity.clone();
        if let Ok(h) = thread::Builder::new()
            .name("p2p-out".into())
            .spawn(move || {
                if sp.load(Ordering::Relaxed) {
                    return;
                }
                let connection = match existing {
                    Some((_, stream, state)) => Ok((stream, PeerStart::Negotiated(state))),
                    None => TcpStream::connect_timeout(&addr, Duration::from_secs(3))
                        .map(|stream| (stream, PeerStart::Outbound)),
                };
                if let Ok((stream, start)) = connection {
                    serve_and_download_peer(
                        stream,
                        start,
                        infohash_copy,
                        peer_id,
                        st,
                        pr,
                        sp,
                        allow_upload,
                        la,
                    );
                }
            })
        {
            workers.push(h);
        }
    }

    // Supervisor loop: watches completion, pause/cancel/route-switch, and stall timeout.
    let started = Instant::now();
    let outcome = loop {
        if store.lock().unwrap().is_complete() {
            break P2pOutcome::Completed;
        }
        if cancel_flag.load(Ordering::Relaxed) {
            break P2pOutcome::Cancelled;
        }
        if pause_flag.load(Ordering::Relaxed) {
            break P2pOutcome::Paused;
        }
        if route_abort_flag.load(Ordering::Relaxed) {
            break P2pOutcome::NoPeersOrStalled("已切换下载线路".into());
        }
        let idle = last_activity.lock().unwrap().elapsed();
        let connected = progress.peers_connected.load(Ordering::Relaxed);
        if connected == 0 && started.elapsed() >= config.no_peer_timeout {
            break P2pOutcome::NoPeersOrStalled("P2P 无可用做种节点".into());
        }
        if idle >= config.stall_timeout {
            break P2pOutcome::NoPeersOrStalled("P2P 下载长时间无进度".into());
        }
        thread::sleep(Duration::from_millis(80));
    };

    // IMMEDIATELY stop all sharing & networking before returning!
    session_stop.store(true, Ordering::Relaxed);
    let _ = accept_thread.join();
    for h in workers {
        let _ = h.join();
    }
    stop_announces(&announced_trackers);

    if matches!(outcome, P2pOutcome::Completed) {
        // Authoritative SHA-256 verification against signed GitHub manifest!
        for expected in expected_files {
            verify_artifact_file(&storage_dir.join(&expected.name), expected)
                .with_context(|| format!("P2P 文件 SHA-256 校验失败：{}", expected.name))?;
        }
        store.lock().unwrap().remove_state_file();
    }
    Ok(outcome)
}
