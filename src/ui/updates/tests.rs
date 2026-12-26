use super::*;
use crate::ui::{Action, tests::temporary_ui};

fn example() -> Catalogue {
    Catalogue::from([(
        Kind::Game,
        Release {
            tag: "v99.5.0".into(),
            published_at: "2026.12.18".into(),
            notes: vec!["示例内容".repeat(12); 8],
            parts: 0,
            sha256: String::new(),
            paths: vec![],
            pending: vec![],
            package: None,
            delta: false,
            bytes: 0,
        },
    )])
}

#[test]
fn updates_patch_offline_import_and_online_action() {
    let (mut ui, path) = temporary_ui("updates-art");
    ui.settings.no_window_animation = true;
    ui.perform(Action::Open(View::Settings));
    ui.menu.tick(1000, false);
    ui.perform(Action::SettingsTab(4));
    ui.updates.failed = true;
    ui.updates.pane = Some(Pane::Menu);
    let has = |ui: &Ui, control| {
        ui.buttons
            .iter()
            .any(|b| matches!(b.action,Action::Update(c) if c == control))
    };
    ui.frame();
    assert!(has(&ui, Control::Details(Kind::Patch)));
    ui.perform(Action::Update(Control::Details(Kind::Patch)));
    ui.frame();
    assert!(has(&ui, Control::ImportPatch));
    assert!(!has(&ui, Control::Download));
    assert!(has(&ui, Control::PatchRelease));
    ui.updates.failed = false;
    let mut item = example().remove(&Kind::Game).unwrap();
    item.tag = format!("patch-v{}-4294967295", updates::VERSION);
    ui.updates.catalogue.insert(Kind::Patch, item);
    ui.frame();
    assert!(has(&ui, Control::ImportPatch));
    assert!(has(&ui, Control::Download));
    assert!(!has(&ui, Control::PatchRelease));
    let (tx, result) = mpsc::channel();
    ui.updates.patch_job = Some(PatchJob {
        online: true,
        progress: Default::default(),
        result,
    });
    tx.send(Err(
        anyhow::anyhow!("offline").context(patch::DownloadFailed(u32::MAX))
    ))
    .unwrap();
    ui.poll_updates();
    ui.frame();
    assert!(has(&ui, Control::PatchRelease));
    assert!(has(&ui, Control::Download));
    assert!(has(&ui, Control::ImportPatch));
    assert!(ui.updates.browser.is_none());
    ui.perform(Action::Update(Control::Close));
    ui.updates.pane = Some(Pane::Menu);
    ui.perform(Action::Update(Control::Details(Kind::Patch)));
    ui.frame();
    assert!(has(&ui, Control::PatchRelease));
    ui.updates.catalogue.get_mut(&Kind::Patch).unwrap().tag =
        format!("patch-v{}-3", updates::VERSION);
    ui.frame();
    assert!(!has(&ui, Control::PatchRelease));
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn updates_only_prompt_on_an_idle_title_and_respect_dismissal() {
    let (mut ui, path) = temporary_ui("updates-prompt");
    ui.settings.no_window_animation = true;
    ui.updates.game.startup = game::Startup::Checking;
    ui.updates.catalogue = example();
    ui.view = View::Play;
    ui.poll_updates();
    assert!(!ui.updates.open());
    ui.view = View::Title;
    ui.title.finish();
    ui.poll_updates();
    assert!(matches!(ui.updates.pane, Some(Pane::Detail(Kind::Game))));
    assert_eq!(ui.updates.focus, Some(Control::Close));
    let frame = ui.frame();
    assert!(frame.text.iter().any(|t| t.id == "update_subject"));
    ui.key_pressed(&Key::Named(NamedKey::Enter));
    ui.poll_updates();
    assert!(!ui.updates.open() && ui.updates.browser.is_none());
    for tag in ["v0.1.0".to_owned(), format!("v{}", updates::VERSION)] {
        ui.updates.game.startup = game::Startup::Checking;
        ui.updates.catalogue.get_mut(&Kind::Game).unwrap().tag = tag;
        ui.poll_updates();
        assert!(!ui.updates.open());
    }
    ui.updates.catalogue = example();
    ui.updates.catalogue.get_mut(&Kind::Game).unwrap().package =
        Some(updates::game::Package::Installed);
    ui.updates.game.startup = game::Startup::Checking;
    ui.poll_updates();
    assert!(!ui.updates.open());
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn updates_legacy_auto_setting_never_starts_a_check() {
    let (mut ui, path) = temporary_ui("updates-title");
    ui.settings = serde_json::from_value(serde_json::json!({
        "updates": {"auto": true, "dismissals": {}},
        "no_window_animation": true
    }))
    .unwrap();
    assert!(ui.settings.no_window_animation);
    assert!(!ui.settings.check_updates_on_start);
    assert!(
        serde_json::to_value(&ui.settings)
            .unwrap()
            .get("updates")
            .is_none()
    );
    ui.title.finish();
    ui.poll_updates();
    assert!(ui.updates.request.is_none() && !ui.updates.failed);
    ui.updates.catalogue = example();
    assert!(!ui.frame().text.iter().any(|t| t.id == "update_hint"));
    ui.perform(Action::Update(Control::Check));
    assert!(!ui.updates.open());
    ui.perform(Action::Open(View::Settings));
    ui.menu.tick(1000, false);
    ui.perform(Action::SettingsTab(0));
    assert!(!ui.frame().text.iter().any(|t| t.id == "check_updates"));
    ui.perform(Action::SettingsTab(4));
    ui.poll_updates();
    assert!(ui.frame().text.iter().any(|t| t.id == "check_updates"));
    assert!(ui.updates.request.is_none() && !ui.updates.failed);
    #[cfg(windows)]
    {
        ui.updates.pane = Some(Pane::Menu);
        for expected in [true, false] {
            ui.perform(Action::Update(Control::AutoCheck));
            let saved = crate::settings::Settings::load(&ui.settings_path).unwrap();
            assert_eq!(saved.check_updates_on_start, expected);
            assert!(ui.updates.request.is_none());
        }
    }
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn updates_manual_retry_and_current_version_read_only() {
    let (mut ui, path) = temporary_ui("updates-system");
    ui.settings.no_window_animation = true;
    ui.perform(Action::Open(View::Settings));
    ui.menu.tick(1000, false);
    ui.perform(Action::SettingsTab(4));
    // Supply the worker results locally so this test never needs a network.
    let (tx, rx) = mpsc::channel();
    ui.updates.request = Some(rx);
    ui.perform(Action::Update(Control::Check));
    tx.send(Err(anyhow::anyhow!("offline"))).unwrap();
    ui.poll_updates();
    assert!(ui.frame().text.iter().any(|t| t.id == "update_retry"));
    assert_eq!(ui.updates.focus, Some(Control::Check));
    ui.poll_updates();
    assert!(ui.updates.request.is_none());
    ui.perform(Action::SettingsTab(2));
    assert_eq!(ui.settings_tab, 4);
    let (tx, rx) = mpsc::channel();
    ui.updates.request = Some(rx);
    ui.key_pressed(&Key::Named(NamedKey::Enter));
    let mut data = example();
    data.get_mut(&Kind::Game).unwrap().tag = format!("v{}", updates::VERSION);
    tx.send(Ok(data)).unwrap();
    ui.poll_updates();
    assert!(!ui.updates.failed);
    assert_eq!(ui.updates.focus, Some(Control::Details(Kind::Game)));
    ui.key_pressed(&Key::Named(NamedKey::Enter));
    assert!(ui.frame().text.iter().any(|t| t.id == "update_subject"));
    assert!(ui.buttons.iter().all(|b| match b.action {
        Action::Update(control) => control == Control::Close,
        _ => true,
    }));
    ui.wheel(-1.);
    assert!(ui.updates.offset > 0.);
    ui.key_pressed(&Key::Named(NamedKey::PageUp));
    assert_eq!(ui.updates.offset, 0.);
    ui.gamepad(clannad_remake::gamepad::Event::Scroll(0., -1.));
    assert!(ui.updates.offset > 0.);
    ui.key_pressed(&Key::Named(NamedKey::Enter));
    assert!(!ui.updates.open());
    assert!(ui.updates.browser.is_none());
    ui.updates.catalogue = example();
    ui.updates.pane = Some(Pane::Menu);
    ui.perform(Action::Update(Control::Details(Kind::Game)));
    ui.frame();
    assert!(
        ui.buttons
            .iter()
            .any(|b| matches!(b.action, Action::Update(Control::Download)))
    );
    ui.perform(Action::Update(Control::Back));
    assert!(matches!(ui.updates.pane, Some(Pane::Menu)));
    assert_eq!(ui.updates.focus, Some(Control::Details(Kind::Game)));
    let _ = std::fs::remove_dir_all(path);
}
