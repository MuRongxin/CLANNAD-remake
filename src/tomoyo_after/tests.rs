use super::*;
use clannad_remake::{assets, direction, story};

#[test]
#[ignore = "requires the private player content directory"]
fn full_work_can_start_and_restore() -> Result<()> {
    let root = PathBuf::from(std::env::var_os("TOMOYO_ORIGINAL").context("TOMOYO_ORIGINAL")?);
    let cache = std::env::temp_dir().join(format!("after-fixture-{}", std::process::id()));
    std::fs::create_dir(&cache)?;
    import::load(&root, &cache, 90000, &|_| {})?;
    let messages = std::cell::RefCell::new(Vec::new());
    import::load(&root, &cache, 90000, &|s| messages.borrow_mut().push(s))?;
    assert!(!messages.borrow().iter().any(|s| s.contains("正在转换")));
    content::select(true);
    let c = content::active().unwrap();
    let e = story::Engine::parse(&c.story)?;
    let mut d = direction::Director::parse(&c.direction)?;
    d.validate_nodes(
        &e.story
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .collect::<Vec<_>>(),
    )?;
    d.seek(&e.story.start)?;
    d.restore(d.snapshot(), &e.story.start)?;
    assert_eq!(c.scene_index().titles.len(), 1049);
    assert_eq!(e.story.nodes.len(), 15851);
    assert!(!c.story.contains("@ta:") && !c.direction.contains("@ta:"));
    assert_eq!(c.art.len(), 470);
    assert_eq!(c.opening.len(), 5167);
    assert!(
        c.voice("TA_62900017")
            .is_some_and(|v| v.starts_with(b"RIFF") || v.starts_with(b"OggS"))
    );
    assert!(assets::art("CG19").is_some());
    let mut snapshot = e.snapshot();
    snapshot.direction = Some(d.snapshot());
    content::select(false);
    // Validate a real player-bound snapshot while the main game is active.
    let save_dir = cache.join("saves").join(content::WORK_ID);
    clannad_remake::persistence::write_protected(&save_dir.join("quick.json"), &snapshot)?;
    let remake = import::edition()?;
    let mut layout = serde_json::from_slice(&std::fs::read(remake.join("layout.json"))?)?;
    let tmp = cache.join("verify");
    std::fs::create_dir_all(tmp.join("edition"))?;
    script::prepare(&[], false, &remake, &tmp, &mut layout)?;
    content::verify_tomoyo_edition(&remake, &tmp.canonicalize()?, layout, &save_dir)?;
    std::fs::remove_dir_all(cache)?;
    assert!(assets::art("FGTM01A").is_some());
    Ok(())
}

#[test]
#[ignore = "requires a local Tomoyo After full ZIP and its test delta"]
fn expansion_round_trip() -> Result<()> {
    use clannad_update::{WorkId::TomoyoAfter as work, expansion::ExpansionStore};
    let package = |key, revision, full| -> Result<bundle::Package> {
        Ok(bundle::Package {
            path: std::env::var_os(key).context("missing test ZIP")?.into(),
            expected: Some((revision, full)),
        })
    };
    let full = package("TOMOYO_TEST_PACKAGE", 1, true)?;
    let delta = package("TOMOYO_TEST_DELTA", 2, false)?;
    let root = std::env::temp_dir().join(format!("ta-edition-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let saves = root.join("saves").join(work.story_id());
    std::fs::create_dir_all(&saves)?;
    std::fs::write(saves.join("progress.json"), "preserve")?;
    let store = ExpansionStore::new(root.clone());
    let run = |p| bundle::install_into(&store, &saves, p);
    assert!(run(std::slice::from_ref(&delta)).is_err());
    assert_eq!(run(std::slice::from_ref(&full))?, (1, false));
    // Simulate interruption between moving the old directory and publishing
    // the new one. Both the old revision and its payload must remain visible.
    std::fs::rename(
        store.active_dir(&work),
        store.work_root(&work).join("previous"),
    )?;
    assert_eq!(store.installed_revision(&work), 1);
    let file = store.work_root(&work).join("active/scenes.json");
    let before = std::fs::read(store.active_dir(&work).join("scenes.json"))?;
    std::fs::write(saves.join("quick.json"), "invalid save")?;
    let rejected = run(std::slice::from_ref(&delta)).unwrap_err();
    assert!(rejected.to_string().contains("存档"), "{rejected:#}");
    assert_eq!(store.installed_revision(&work), 1);
    assert_eq!(
        std::fs::read(store.active_dir(&work).join("scenes.json"))?,
        before
    );
    std::fs::remove_file(saves.join("quick.json"))?;
    assert_eq!(run(std::slice::from_ref(&delta))?, (2, true));
    assert_ne!(std::fs::read(&file)?, before);
    assert!(run(std::slice::from_ref(&full)).is_err());
    store.uninstall(&work, true)?;
    assert_eq!(store.installed_revision(&work), 0);
    assert!(!file.exists());
    assert_eq!(std::fs::read(saves.join("progress.json"))?, b"preserve");
    assert_eq!(
        bundle::install_into(&store, &saves, &[full, delta])?,
        (2, false)
    );
    assert!(file.exists());
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
#[ignore = "requires fresh temporary XDG_DATA_HOME, TOMOYO_TEST_PACKAGE (r1) and TOMOYO_ORIGINAL"]
fn presentation_update_in_loaded_work() -> Result<()> {
    use clannad_update::WorkId::TomoyoAfter as work;
    use std::{fs, io::Write};
    let root = crate::updates::data_local_dir()?;
    assert!(root.starts_with(std::env::temp_dir()) && !root.exists());
    let original = PathBuf::from(std::env::var_os("TOMOYO_ORIGINAL").context("TOMOYO_ORIGINAL")?);
    let zip =
        PathBuf::from(std::env::var_os("TOMOYO_TEST_PACKAGE").context("TOMOYO_TEST_PACKAGE")?);
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip)?)?;
    let mut index: serde_json::Value = serde_json::from_reader(archive.by_name("expansion.json")?)?;
    bundle::install(&[bundle::Package {
        path: zip,
        expected: Some((1, true)),
    }])?;
    let store = crate::updates::expansion_store()?;
    let dir = store.active_dir(&work);
    assert_eq!(import::edition()?, dir.canonicalize()?);
    let saved = root.join("saves/tomoyo-after.json");
    crate::settings::write_json(&saved, &original)?;
    let enter = || -> Result<Ui> {
        let prepared = prepare(&saved, false, &|_| {})?.context("篇章未加载")?;
        content::select(true);
        let mut ui = Ui::new(root.join("saves"))?;
        ui.initialize_book(prepared.presentation);
        Ok(ui)
    };
    let mut first = enter()?;
    let old = content::installed().unwrap().scene_index();
    assert!(!first.frame().text.iter().any(|t| t.value == "新版菜单"));
    drop(first);
    content::select(false);

    // Build small deltas from this exact package, without editing source or installed files.
    let mut delta = |revision: u32, files: &[(&str, &[u8])]| -> Result<bundle::Package> {
        use sha2::{Digest, Sha256};
        let path = root.join("delta.zip");
        let mut out = zip::ZipWriter::new(fs::File::create(&path)?);
        let opt = zip::write::SimpleFileOptions::default();
        index["revision"] = revision.into();
        index["base_revision"] = (revision - 1).into();
        for &(name, data) in files {
            index["files"][name] = format!("{:x}", Sha256::digest(data)).into();
            out.start_file(format!("assets/tomoyo-after/{name}"), opt)?;
            out.write_all(data)?;
        }
        out.start_file("expansion.json", opt)?;
        serde_json::to_writer(&mut out, &index)?;
        out.finish()?;
        Ok(bundle::Package {
            path,
            expected: Some((revision, false)),
        })
    };
    let mut cfg: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("presentation.json"))?)?;
    cfg["timeline"]["nodes"]["missing.reference"] = serde_json::json!({"title":"无效场景"});
    let invalid = delta(2, &[("presentation.json", &serde_json::to_vec(&cfg)?)])?;
    let error = bundle::install(&[invalid]).unwrap_err();
    assert!(format!("{error:#}").contains("不存在的场景"), "{error:#}");
    assert_eq!(store.installed_revision(&work), 1);
    cfg["timeline"]["nodes"]
        .as_object_mut()
        .unwrap()
        .remove("missing.reference");
    cfg["title"]["labels"][0] = "新版菜单".into();
    cfg["timeline"]["heading"] = "新版时间线".into();
    let mut scenes: serde_json::Value = serde_json::from_str(&old.raw)?;
    scenes["scenes"][0]["title"] = "新版场景".into();
    let patch = delta(
        2,
        &[
            ("presentation.json", &serde_json::to_vec(&cfg)?),
            ("scenes.json", &serde_json::to_vec(&scenes)?),
        ],
    )?;
    bundle::install(&[patch])?;
    assert!(!bundle::restart_required());
    let mut next = enter()?;
    assert_ne!(
        content::installed().unwrap().scene_index().titles,
        old.titles
    );
    assert!(next.frame().text.iter().any(|t| t.value == "新版菜单"));
    next.perform(crate::ui::Action::Open(View::Timeline));
    assert!(next.frame().text.iter().any(|t| t.value == "新版时间线"));
    drop(next);
    content::select(false);

    let mut loops = fs::read(dir.join("loops.json"))?;
    loops.push(b'\n');
    bundle::install(&[delta(3, &[("loops.json", &loops)])?])?;
    assert!(bundle::restart_required());
    assert!(prepare(&saved, false, &|_| {}).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}
