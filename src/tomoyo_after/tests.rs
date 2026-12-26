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
    assert_eq!(c.scene_titles.len(), 1049);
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
    assert_eq!(run(std::slice::from_ref(&full))?, 1);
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
    assert_eq!(run(std::slice::from_ref(&delta))?, 2);
    assert_ne!(std::fs::read(&file)?, before);
    assert!(run(std::slice::from_ref(&full)).is_err());
    store.uninstall(&work, true)?;
    assert_eq!(store.installed_revision(&work), 0);
    assert!(!file.exists());
    assert_eq!(std::fs::read(saves.join("progress.json"))?, b"preserve");
    assert_eq!(bundle::install_into(&store, &saves, &[full, delta])?, 2);
    assert!(file.exists());
    std::fs::remove_dir_all(root)?;
    Ok(())
}
