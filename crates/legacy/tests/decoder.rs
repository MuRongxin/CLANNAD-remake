//! Component tests for the decoder.
//!
//! Fixtures are synthesised in-memory so the suite never depends on an original
//! installation. An optional read-only smoke test runs against `.legacy-ref/`
//! when the developer has a copy (`CLANNAD_LEGACY_REF`).

use clannad_legacy::{cg, global, locate, lzss, read_flags, slot, steam, tables, Snapshot};

/// Compress `data` with the Siglus LZSS variant, emitting only literals.
fn store(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in data.chunks(8) {
        out.push(0xFF);
        out.extend_from_slice(chunk);
    }
    out.push(0);
    out
}

/// Mask a payload with a 256-byte table.
fn mask(payload: &[u8], table: &[u8; 256]) -> Vec<u8> {
    payload
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ table[i % 256])
        .collect()
}

/// Build a masked container: 8-byte header, then the LZSS stream.
fn container(data: &[u8], table: &[u8; 256], prefix: &[u8]) -> Vec<u8> {
    let stream = store(data);
    let mut header = Vec::with_capacity(8 + stream.len());
    header.extend_from_slice(&((stream.len() + 8) as u32).to_le_bytes());
    header.extend_from_slice(&(data.len() as u32).to_le_bytes());
    header.extend_from_slice(&stream);
    let mut file = prefix.to_vec();
    file.extend(mask(&header, table));
    file
}

fn table() -> [u8; 256] {
    let mut table = [0u8; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        *slot = (i as u8).wrapping_mul(37).wrapping_add(11);
    }
    table
}

#[test]
fn legacy07_lzss_round_trips_literals_and_back_references() {
    let text = b"CLANNAD CLANNAD CLANNAD".to_vec();
    let stream = store(&text);
    assert_eq!(lzss::decompress(&stream, text.len()).unwrap(), text);

    // A back reference: three literals, then copy six bytes from distance three.
    let mut packed = vec![0b0000_0111u8];
    packed.extend_from_slice(b"abc");
    packed.extend_from_slice(&((3u16 << 4) | 4).to_le_bytes());
    packed.push(8);
    assert_eq!(lzss::decompress(&packed, 9).unwrap(), b"abcabcabc".to_vec());
}

#[test]
fn legacy08_lzss_rejects_impossible_back_references() {
    let mut packed = vec![0b0000_0000u8];
    packed.extend_from_slice(&((100u16 << 4) | 4).to_le_bytes());
    assert!(lzss::decompress(&packed, 16).is_err());
}

#[test]
fn legacy09_container_reports_a_masked_size_mismatch() {
    let table = table();
    let payload = b"hello world".to_vec();
    let file = container(&payload, &table, b"title");
    assert_eq!(
        lzss::container(&file, 5, &table, "test.sav").unwrap(),
        payload
    );

    // Corrupt the declared original size so the decoder must refuse it.
    let mut broken = file.clone();
    let mut masked = lzss::unmask(&file[5..], &table);
    masked[4..8].copy_from_slice(&999u32.to_le_bytes());
    let remasked = mask(&masked, &table);
    broken.truncate(5);
    broken.extend_from_slice(&remasked);
    assert!(lzss::container(&broken, 5, &table, "test.sav").is_err());
}

#[test]
fn legacy10_mask_discovery_accepts_the_right_table_only() {
    let table = table();
    let mut decoded = vec![0u8; 31_480];
    decoded[0x10..0x14].copy_from_slice(&7i32.to_le_bytes());
    let real = container(&decoded, &table, &[0u8; 12]);

    assert!(locate::validates(&table, &real));
    let wrong = {
        let mut wrong = table;
        wrong[0] ^= 0xFF;
        wrong
    };
    assert!(!locate::validates(&wrong, &real));
    assert!(!locate::validates(&table, b"not a save"));
}

#[test]
fn legacy11_global_parses_flags_cg_and_bgm_tables() {
    let table = table();
    let mut decoded = vec![0u8; 32_768];
    decoded[0x10..0x14].copy_from_slice(&8i32.to_le_bytes()); // g[0] = 8
    decoded[0x10 + 4..0x10 + 8].copy_from_slice(&1i32.to_le_bytes()); // g[1] = 1
    decoded[0x68ec..0x68ec + 4].copy_from_slice(&1i32.to_le_bytes()); // cg[0]
    decoded[0x7898..0x7898 + 4].copy_from_slice(&1i32.to_le_bytes()); // bgm[0]

    let file = container(&decoded, &table, &[0u8; 12]);
    let dir = tempdir();
    let path = dir.join("global.sav");
    std::fs::write(&path, &file).unwrap();

    let parsed = global::Global::read(&path, &table).unwrap();
    assert_eq!(parsed.g[0], 8);
    assert_eq!(parsed.g[1], 1);
    assert_eq!(parsed.cg[0], 1);
    assert_eq!(parsed.bgm[0], 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy12_achievement_bits_read_the_documented_slot_range() {
    let mut parsed = global::Global {
        g: vec![0; 2000],
        ..Default::default()
    };
    // Achievement N lives in g[100 + N]: a real save stores the prologue at
    // g[101] and the last achievement at g[122]. g[100] is not a slot.
    parsed.g[100] = 1; // ignored
    parsed.g[101] = 1; // id 1
    parsed.g[103] = 1; // id 3
    parsed.g[122] = 1; // id 22
    let (ids, count) = global::achievement_bits(&parsed).unwrap();
    assert_eq!(ids, vec![1, 3, 22]);
    assert_eq!(count, 3);
}

#[test]
fn legacy13_slot_reads_bookmark_and_local_flags_for_both_layouts() {
    for arrays in [8usize, 16] {
        // bookmark block, then `arrays` blocks of (count:u32, values[2000])
        let mut decoded = vec![0u8; 64];
        decoded[0] = 0x08;
        let name = "seen3415";
        for (i, unit) in name.encode_utf16().enumerate() {
            let at = 4 + i * 2;
            decoded[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        decoded[20..24].copy_from_slice(&130u32.to_le_bytes());
        decoded.resize(24 + arrays * 8008, 0);
        let mut cursor = 24;
        for index in 0..arrays {
            decoded[cursor..cursor + 4].copy_from_slice(&2000u32.to_le_bytes());
            if index == 5 {
                let base = cursor + 4;
                decoded[base + 1109 * 4..base + 1110 * 4]
                    .copy_from_slice(&4i32.to_le_bytes());
                decoded[base + 1110 * 4..base + 1111 * 4]
                    .copy_from_slice(&15i32.to_le_bytes());
                decoded[base + 1111 * 4..base + 1112 * 4]
                    .copy_from_slice(&2i32.to_le_bytes());
            }
            cursor += 8008;
        }
        let parsed = slot::Slot::parse(&decoded).unwrap();
        assert_eq!(parsed.scene, "seen3415");
        assert_eq!(parsed.line, 130);
        assert_eq!(parsed.day(), Some(415));
        assert_eq!(parsed.review_day(), Some(15));
        assert_eq!(parsed.weekday(), Some(2));
    }
}

#[test]
fn legacy14_slot_bookmark_maps_to_a_remake_node() {
    let node = tables::node_id("seen3415", 130).expect("known bookmark");
    assert_eq!(node, "chapter2.ryou.02002430");
    // Nine of the observed slots stop one line before the speaking node.
    assert!(tables::node_id("seen3415", 320).is_none());
    assert!(tables::node_id_on_next_line("seen3415", 320).is_some());
}

#[test]
fn legacy15_cg_entries_parse_and_filter_by_flag_number() {
    let mut decoded = Vec::new();
    for (index, name) in ["FGNG01A", "FGNG01B", "BG029C"].iter().enumerate() {
        let mut record = [0u8; 60];
        record[..name.len()].copy_from_slice(name.as_bytes());
        record[32..36].copy_from_slice(&(index as u32).to_le_bytes());
        decoded.extend_from_slice(&record);
    }
    let entries = cg::parse(&decoded).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].name, "FGNG01A");
    assert_eq!(entries[2].flag, 2);

    let unlocked = cg::unlocked_names(&entries, &[1, 0, 5]);
    assert_eq!(unlocked, vec!["FGNG01A".to_string(), "BG029C".to_string()]);
}

#[test]
fn legacy16_read_sav_flags_map_to_scene_lines() {
    let mut decoded = Vec::new();
    let name = "seen3415";
    decoded.extend_from_slice(&(name.len() as u32).to_le_bytes());
    for unit in name.encode_utf16() {
        decoded.extend_from_slice(&unit.to_le_bytes());
    }
    decoded.extend_from_slice(&1u32.to_le_bytes());
    decoded.push(0b0000_0010); // only line 130 minus 128 is set below
    // A second scene with a wider bitmap, line 9 set.
    let other = "seen0414";
    decoded.extend_from_slice(&(other.len() as u32).to_le_bytes());
    for unit in other.encode_utf16() {
        decoded.extend_from_slice(&unit.to_le_bytes());
    }
    decoded.extend_from_slice(&2u32.to_le_bytes());
    decoded.extend_from_slice(&[0b0000_0010, 0b0000_0010]);

    let flags = read_flags::ReadFlags::parse(&decoded).unwrap();
    assert_eq!(flags.scene_count(), 2);
    assert_eq!(flags.read_bit_count(), 3);
    assert!(flags.is_read("seen0414", 1));
    assert!(flags.is_read("seen0414", 9));
    assert!(!flags.is_read("seen0414", 0));
    assert!(!flags.is_read("seen9999", 1));
}

#[test]
fn legacy17_steam_vdf_reads_mask_and_second_precision_times() {
    // cache { 1 { data 0b1010 ; AchievementTimes { "1" 1688456154 "3" 1792843999 } } }
    let mut raw = Vec::new();
    raw.push(0x00);
    raw.extend_from_slice(b"cache\0");
    raw.push(0x00);
    raw.extend_from_slice(b"1\0");
    raw.push(0x02);
    raw.extend_from_slice(b"data\0");
    raw.extend_from_slice(&10i32.to_le_bytes());
    raw.push(0x00);
    raw.extend_from_slice(b"AchievementTimes\0");
    for (key, value) in [("1", 1_688_456_154i32), ("3", 1_792_843_999i32)] {
        raw.push(0x02);
        raw.extend_from_slice(key.as_bytes());
        raw.push(0);
        raw.extend_from_slice(&value.to_le_bytes());
    }
    raw.push(0x08);
    raw.push(0x08);
    raw.push(0x08);

    let stats = steam::Stats::parse(&raw).unwrap();
    assert_eq!(stats.masked_ids(), vec![2, 4]);
    assert_eq!(stats.millis(1), Some(1_688_456_154_000));
    assert_eq!(stats.millis(3), Some(1_792_843_999_000));
    assert_eq!(stats.millis(2), None);
}

#[test]
fn legacy18_corrupt_inputs_are_rejected_without_panicking() {
    let table = table();
    assert!(lzss::container(&[], 0, &table, "empty").is_err());
    assert!(lzss::container(b"short", 0, &table, "short").is_err());
    assert!(global::Global::parse(&[0u8; 12]).is_err());
    assert!(slot::Slot::parse(&[0u8; 12]).is_err());
    assert!(read_flags::ReadFlags::parse(&[]).is_err());
    assert!(cg::parse(&[0u8; 59]).is_err());
    assert!(steam::Stats::parse(b"\x00cache\x00\x08").is_err());
}

#[test]
fn legacy19_read_only_install_smoke_test() {
    let Ok(root) = std::env::var("CLANNAD_LEGACY_REF") else {
        return;
    };
    let path = std::path::Path::new(&root);
    if !path.join("original/SiglusEngine_Steam.exe").is_file() {
        return;
    }
    let snapshot = Snapshot::read(path.join("original"), None).expect("decode reference");
    // Every slot file the reference copy ships must decode and map to a node.
    let mut exact = 0usize;
    let mut next_line = 0usize;
    for (index, decoded) in &snapshot.slots {
        if snapshot.node_id(decoded).is_some() {
            exact += 1;
            continue;
        }
        // The original stops one line before the speaking node in some slots.
        assert!(
            tables::node_id_on_next_line(&decoded.scene, decoded.line).is_some(),
            "slot {index:04} ({:?}:{}) did not map to a remake node",
            decoded.scene,
            decoded.line
        );
        next_line += 1;
    }
    assert_eq!(exact + next_line, 41, "only {} slots decoded", exact + next_line);
    assert_eq!((exact, next_line), (32, 9), "exact/line+1 split drifted");
    assert!(!snapshot.global.g.is_empty());
    assert!(snapshot.story_flags().unwrap().len() >= 20);
    assert!(!snapshot.unlocked_cg().is_empty());
    assert!(!snapshot.heard_themes().is_empty());
    assert!(snapshot.read_flags.as_ref().is_some_and(|r| r.read_bit_count() > 0));
}

fn tempdir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "clannad-legacy-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
