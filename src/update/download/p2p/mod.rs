//! Pure-Rust BitTorrent Magnet client scoped strictly to active update tasks.
pub mod bencode;
pub mod magnet;
pub mod session;
pub mod tracker;
pub mod wire;

pub use session::{P2pConfig, P2pOutcome, P2pProgress, TorrentMeta, run_p2p_download};

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        manifest::{ArtifactFile, P2pLayout, P2pSource},
        sha256_bytes,
    };
    use bencode::BValue;
    use ring::digest::{Context as RingDigest, SHA1_FOR_LEGACY_USE_ONLY};
    use std::{
        collections::BTreeMap,
        fs,
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicU64, Ordering},
        },
        thread,
        time::Duration,
    };

    /// Spawns an in-process BitTorrent seeder speaking BEP 3 + BEP 10 + BEP 9 ut_metadata.
    pub(in crate::download) fn spawn_test_seeder(
        filename: &str,
        payload: Vec<u8>,
        piece_length: usize,
    ) -> (
        std::net::SocketAddr,
        [u8; 20],
        Arc<AtomicBool>,
        thread::JoinHandle<()>,
    ) {
        let mut pieces = Vec::new();
        for chunk in payload.chunks(piece_length) {
            let mut ctx = RingDigest::new(&SHA1_FOR_LEGACY_USE_ONLY);
            ctx.update(chunk);
            pieces.extend_from_slice(ctx.finish().as_ref());
        }
        let mut info = BTreeMap::new();
        info.insert(b"length".to_vec(), BValue::Int(payload.len() as i64));
        info.insert(
            b"name".to_vec(),
            BValue::Bytes(filename.as_bytes().to_vec()),
        );
        info.insert(b"piece length".to_vec(), BValue::Int(piece_length as i64));
        info.insert(b"pieces".to_vec(), BValue::Bytes(pieces));
        let info_bytes = BValue::Dict(info).encode();
        let mut hctx = RingDigest::new(&SHA1_FOR_LEGACY_USE_ONLY);
        hctx.update(&info_bytes);
        let infohash: [u8; 20] = hctx.finish().as_ref().try_into().unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let piece_count = payload.len().div_ceil(piece_length);
        let handle = thread::spawn(move || {
            let peer_id = *b"-TESTSEED00000000001";
            let mut conns = Vec::new();
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Windows accepts in the listener's non-blocking mode.
                        let _ = stream.set_nonblocking(false);
                        // The same connection must serve metadata and data. Real
                        // seeders can reject an immediate duplicate peer id.
                        if !conns.is_empty() {
                            continue;
                        }
                        let data = payload.clone();
                        let info_b = info_bytes.clone();
                        let stop_c = stop_clone.clone();
                        conns.push(thread::spawn(move || {
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                            if wire::read_handshake(&mut stream, &infohash).is_err() {
                                return;
                            }
                            if wire::write_handshake(&mut stream, &infohash, &peer_id).is_err() {
                                return;
                            }
                            let _ = wire::write_message(
                                &mut stream,
                                &wire::build_ext_handshake(Some(info_b.len())),
                            );
                            let _ = wire::write_message(
                                &mut stream,
                                &wire::PeerMessage::Bitfield(wire::build_bitfield(&vec![
                                    true;
                                    piece_count
                                ])),
                            );
                            let _ = wire::write_message(&mut stream, &wire::PeerMessage::Unchoke);
                            let mut remote_ut = Some(1u8);
                            while !stop_c.load(Ordering::Relaxed) {
                                match wire::read_message(&mut stream) {
                                    Ok(wire::PeerMessage::Extended { ext_id: 0, payload }) => {
                                        if let Ok((ut, _)) = wire::parse_ext_handshake(&payload) {
                                            remote_ut = ut;
                                        }
                                    }
                                    Ok(wire::PeerMessage::Extended { ext_id: 1, payload }) => {
                                        if let Ok((0, piece, _, _)) =
                                            wire::parse_metadata_msg(&payload)
                                        {
                                            let start = piece * wire::BLOCK_LEN;
                                            let end = (start + wire::BLOCK_LEN).min(info_b.len());
                                            if let Some(id) = remote_ut {
                                                let _ = wire::write_message(
                                                    &mut stream,
                                                    &wire::build_metadata_data(
                                                        id,
                                                        piece,
                                                        info_b.len(),
                                                        &info_b[start..end],
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                    Ok(wire::PeerMessage::Request {
                                        index,
                                        begin,
                                        length,
                                    }) => {
                                        let off = index as usize * piece_length + begin as usize;
                                        let end = (off + length as usize).min(data.len());
                                        if off < end {
                                            let _ = wire::write_message(
                                                &mut stream,
                                                &wire::PeerMessage::Piece {
                                                    index,
                                                    begin,
                                                    block: data[off..end].to_vec(),
                                                },
                                            );
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(e) => {
                                        if let Some(ioe) = e.downcast_ref::<std::io::Error>()
                                            && matches!(
                                                ioe.kind(),
                                                std::io::ErrorKind::WouldBlock
                                                    | std::io::ErrorKind::TimedOut
                                            )
                                        {
                                            continue;
                                        }
                                        break;
                                    }
                                }
                            }
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
            for h in conns {
                let _ = h.join();
            }
        });
        (addr, infohash, stop, handle)
    }

    #[test]
    fn p2p_downloads_from_magnet_verifies_sha256_and_stops_immediately() {
        let payload = b"CLANNAD P2P verified block test! ".repeat(2400);
        let (addr, infohash, seeder_stop, seeder_handle) =
            spawn_test_seeder("patch.zip", payload.clone(), 16 * 1024);
        let hash_hex = magnet::hex_encode(&infohash);
        let p2p = P2pSource {
            magnet: format!("magnet:?xt=urn:btih:{hash_hex}&x.pe={addr}"),
            infohash_v1: hash_hex,
            infohash_v2: None,
            layout: P2pLayout::Files,
            trackers: vec![],
            peer_hints_url: None,
        };
        let expected = vec![ArtifactFile {
            name: "patch.zip".into(),
            bytes: payload.len() as u64,
            sha256: sha256_bytes(&payload),
            url_override: None,
        }];
        let root = std::env::temp_dir().join(format!("clannad-p2p-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let progress = Arc::new(P2pProgress::default());
        let outcome = run_p2p_download(
            &p2p,
            &expected,
            &root,
            progress.clone(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            P2pConfig {
                no_peer_timeout: Duration::from_secs(5),
                stall_timeout: Duration::from_secs(5),
                allow_upload: true,
            },
        )
        .unwrap();
        assert!(matches!(outcome, P2pOutcome::Completed));
        assert_eq!(fs::read(root.join("patch.zip")).unwrap(), payload);
        // Must have zero active peer connections immediately upon completion!
        assert_eq!(progress.peers_connected.load(Ordering::Relaxed), 0);
        assert_eq!(
            progress.bytes_done.load(Ordering::Relaxed),
            payload.len() as u64
        );

        seeder_stop.store(true, Ordering::Relaxed);
        let _ = seeder_handle.join();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn p2p_reports_no_peers_fast_for_auto_failover() {
        let p2p = P2pSource {
            magnet: format!("magnet:?xt=urn:btih:{}", "2".repeat(40)),
            infohash_v1: "2".repeat(40),
            infohash_v2: None,
            layout: P2pLayout::Files,
            trackers: vec![],
            peer_hints_url: None,
        };
        let expected = vec![ArtifactFile {
            name: "a.bin".into(),
            bytes: 128,
            sha256: sha256_bytes(&[0u8; 128]),
            url_override: None,
        }];
        let root = std::env::temp_dir().join(format!("clannad-p2p-nopeer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let outcome = run_p2p_download(
            &p2p,
            &expected,
            &root,
            Arc::new(P2pProgress::default()),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            P2pConfig {
                no_peer_timeout: Duration::from_millis(200),
                stall_timeout: Duration::from_millis(200),
                allow_upload: true,
            },
        )
        .unwrap();
        assert!(matches!(outcome, P2pOutcome::NoPeersOrStalled(_)));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn p2p_rejects_hash_mismatch_against_signed_manifest() {
        let payload = b"Tampered P2P bytes!".repeat(1000);
        let (addr, infohash, seeder_stop, seeder_handle) =
            spawn_test_seeder("evil.zip", payload.clone(), 16 * 1024);
        let hash_hex = magnet::hex_encode(&infohash);
        let p2p = P2pSource {
            magnet: format!("magnet:?xt=urn:btih:{hash_hex}&x.pe={addr}"),
            infohash_v1: hash_hex,
            infohash_v2: None,
            layout: P2pLayout::Files,
            trackers: vec![],
            peer_hints_url: None,
        };
        let expected = vec![ArtifactFile {
            name: "evil.zip".into(),
            bytes: payload.len() as u64,
            // Signed manifest expects different SHA-256!
            sha256: sha256_bytes(b"real-good-archive"),
            url_override: None,
        }];
        let root = std::env::temp_dir().join(format!("clannad-p2p-badhash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let res = run_p2p_download(
            &p2p,
            &expected,
            &root,
            Arc::new(P2pProgress::default()),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            P2pConfig {
                no_peer_timeout: Duration::from_secs(5),
                stall_timeout: Duration::from_secs(5),
                allow_upload: true,
            },
        );
        assert!(res.is_err());
        seeder_stop.store(true, Ordering::Relaxed);
        let _ = seeder_handle.join();
        let _ = fs::remove_dir_all(root);
        let _ = AtomicU64::new(0);
    }
}
