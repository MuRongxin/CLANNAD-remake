//! Remake archives never enter the original CLANNAD save converter.
mod package;
use super::*;
use package::{Prepared, Work};

pub(super) enum Outcome {
    Ready(Prepared),
    Saved(usize),
    Cancelled,
}

#[derive(Default)]
pub(super) struct Backup {
    pub job: Option<std::thread::JoinHandle<anyhow::Result<Outcome>>>,
    pub preview: Option<Prepared>,
    pub message: String,
}

#[cfg(target_os = "android")]
fn choose(work: Work, export: bool) -> anyhow::Result<Outcome> {
    if export {
        let prefix = if work.after {
            "Tomoyo-After"
        } else {
            "CLANNAD"
        };
        let name = format!(
            "{prefix}-remake-{}.zip",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        Ok(
            crate::android_updates::export_backup(&name, |path| work.export(path))?
                .map_or(Outcome::Cancelled, Outcome::Saved),
        )
    } else {
        let Some(selection) = crate::android_updates::pick_zip("save", false)? else {
            return Ok(Outcome::Cancelled);
        };
        Ok(Outcome::Ready(work.preview(&selection.paths[0])?))
    }
}

/// 桌面端没有系统文件选择器：存档备份的导入/导出只在 Android 上提供。
#[cfg(not(target_os = "android"))]
fn choose(_work: Work, _export: bool) -> anyhow::Result<Outcome> {
    anyhow::bail!("桌面端暂不支持在此导入或导出存档备份")
}

impl Ui {
    pub(super) fn pick_backup(&mut self, export: bool) {
        if self.view != View::LegacyImport || !matches!(self.legacy_import.stage, Stage::Home) {
            return;
        }
        self.flush_read_progress();
        let backup = &mut self.legacy_import.backup;
        if backup.job.is_some() || backup.preview.is_some() {
            return;
        }
        backup.message.clear();
        {
            let work = Work {
                id: self.engine.story.id.clone(),
                dir: self.save_dir.clone(),
                nodes: self
                    .engine
                    .story
                    .nodes
                    .iter()
                    .map(|n| n.id.clone())
                    .collect(),
                after: self.book.linked,
            };
            match std::thread::Builder::new()
                .name("save-backup".into())
                .spawn(move || choose(work, export))
            {
                Ok(job) => backup.job = Some(job),
                Err(_) => backup.message = "无法打开存档选择器".into(),
            }
        }
    }

    pub(super) fn poll_backup(&mut self) {
        let b = &mut self.legacy_import.backup;
        if !b.job.as_ref().is_some_and(|job| job.is_finished()) {
            return;
        }
        let result = b
            .job
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("存档操作意外中断")));
        match result {
            Ok(Outcome::Ready(data)) => b.preview = Some(data),
            Ok(Outcome::Saved(n)) => b.message = format!("已导出 {n} 项存档数据"),
            Ok(Outcome::Cancelled) => {}
            Err(e) => b.message = e.to_string(),
        }
    }

    pub(super) fn restore_backup(&mut self) {
        let Some(data) = self.legacy_import.backup.preview.take() else {
            return;
        };
        if let Err(e) = data.install(&self.save_dir) {
            self.legacy_import.backup.message = e.to_string();
            return;
        }
        // No pending chapter or slot may overwrite the newly restored resume.
        self.director.state.flags.clear();
        self.director.state.message = None;
        self.read_dirty = false;
        self.pending_read_count = 0;
        self.timeline = timeline::Timeline::new(&self.save_dir);
        self.reload_imported_progress();
        self.legacy_import.undo = None;
        if self.book.linked {
            let presentation = std::mem::take(&mut self.book.presentation);
            self.book = Default::default();
            self.book.presentation = presentation;
            self.open_book();
            self.reload_book_gallery();
        } else {
            self.refresh_extras();
        }
        self.legacy_import.backup.message = "导入完成，已保留原进度备份".into();
    }
}
