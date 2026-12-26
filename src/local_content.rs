//! Only resource IDs are shipped. Labels are resolved after the source directory is verified.
use crate::legacy::local_text::Catalogue;
use anyhow::{Result, ensure};
use std::{path::Path, sync::OnceLock};

static TEXT: OnceLock<Catalogue> = OnceLock::new();

pub fn load(root: &Path, cancelled: impl Fn() -> bool) -> Result<Catalogue> {
    let db = Catalogue::load(root, &cancelled)?;
    // Check every binding before accepting a directory, including parallel dialogue
    // and any hot-updated text/story/caption overlays.
    let work = clannad_update::WorkId::Main;
    let sources = [
        crate::overlay::main_story_json(),
        crate::overlay::main_direction_json(),
        crate::overlay::text_or(
            &work,
            "assets/story/native-captions.json",
            include_str!("../assets/story/native-captions.json"),
        ),
        crate::overlay::text_or(
            &work,
            "assets/story/timeline.json",
            include_str!("../assets/story/timeline.json"),
        ),
        crate::overlay::text_or(
            &work,
            "assets/story/checkpoints.json",
            include_str!("../assets/story/checkpoints.json"),
        ),
        crate::overlay::text_or(
            &work,
            "assets/story/timeline-scenes.json",
            include_str!("../assets/story/timeline-scenes.json"),
        ),
    ];
    for data in &sources {
        ensure!(!cancelled(), "已取消原版检查");
        for tail in data.split("@db:").skip(1) {
            let ids = tail
                .split(|c: char| !c.is_ascii_digit() && c != ',')
                .next()
                .unwrap();
            for id in ids.split(',') {
                let row = db.line(id.parse()?)?;
                ensure!(
                    !row.zh.is_empty() && !row.ja.is_empty(),
                    "原版双语文本缺失 {id}"
                );
            }
        }
    }
    Ok(db)
}

pub fn install(db: Catalogue) -> &'static Catalogue {
    // Audio recovery may reselect a folder mid-session. Keep the already running
    // script, bookmarks, and navigation labels from the same checked edition.
    TEXT.get_or_init(|| db)
}
pub fn installed() -> Option<&'static Catalogue> {
    TEXT.get()
}

pub fn title(label: &str) -> String {
    let Some(db) = installed() else {
        return label.to_owned();
    };
    label
        .split(" · ")
        .enumerate()
        .map(|(i, part)| {
            let value = db.resolve(part, false).unwrap_or_default();
            if i > 0 && part.starts_with("@db:") && value.chars().count() > 20 {
                format!("{}…", value.chars().take(20).collect::<String>())
            } else {
                value
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}
