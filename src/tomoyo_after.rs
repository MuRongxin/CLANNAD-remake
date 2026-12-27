//! Switching works never replaces the window, event loop, renderer, or input devices.
use crate::{
    expansion_ui::Presentation,
    render,
    ui::{Ui, View},
};
use anyhow::{Context, Result};
use clannad_remake::content;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

pub(crate) mod bundle;
mod import;
mod media;
mod scenario_lz;
mod script;
#[cfg(test)]
mod tests;

// The main story can finish before an expansion has even been installed.
pub(crate) fn bridge_style() -> crate::expansion_ui::Bridge {
    import::edition()
        .and_then(|dir| Presentation::read_config(&dir))
        .map(|p| p.bridge)
        .unwrap_or_default()
}

struct Prepared {
    dir: PathBuf,
    presentation: Presentation,
}

pub(crate) const CLEARED: &str = "@智代シナリオをクリアした";

#[derive(Default)]
pub(crate) struct Works {
    library: Option<Box<Ui>>,
    status: Option<mpsc::Receiver<&'static str>>,
    message: Option<&'static str>,
    retry: bool,
    pending: Option<mpsc::Receiver<Result<Option<Prepared>>>>,
}

fn locate(saved: &Path, retry: bool) -> Option<PathBuf> {
    if retry {
        return None;
    }
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("TOMOYO_ORIGINAL") {
        return Some(dir.into());
    }
    crate::settings::read_json::<PathBuf>(saved)
        .ok()
        .flatten()
        .filter(|dir| {
            std::fs::read_dir(dir).is_ok_and(|mut files| {
                files.any(|f| {
                    f.is_ok_and(|entry| entry.file_name().eq_ignore_ascii_case("SEEN.TXT"))
                })
            })
        })
}

fn prepare(saved: &Path, retry: bool, progress: import::Progress) -> Result<Option<Prepared>> {
    let _guard = bundle::lock()?;
    let edition = import::edition()?;
    anyhow::ensure!(
        !bundle::restart_required(),
        "《智代 After》已更新，请重启游戏后进入"
    );
    let presentation = Presentation::read(&edition)?;
    if let Some(loaded) = content::installed() {
        anyhow::ensure!(
            loaded.root.is_dir(),
            "《智代 After》原版目录已移走，请恢复目录或重启后重新选择"
        );
        loaded.reload_scenes(&edition)?;
        return Ok(Some(Prepared {
            dir: loaded.root.clone(),
            presentation,
        }));
    }
    let mut staging: Option<import::Staging> = None;
    let dir = match locate(saved, retry) {
        Some(p) => p,
        None => {
            #[cfg(target_os = "ios")]
            {
                progress("请选择《智代 After》原版目录，将复制所需资源到应用内");
                let Some(tree) = crate::ios_updates::choose_folder()? else {
                    return Ok(None);
                };
                let result = import::import_tree(tree, saved, &edition, progress);
                crate::ios_updates::release_picked_folder();
                let stage = result?;
                let dir = stage.0.clone();
                staging = Some(stage);
                dir
            }
            #[cfg(not(target_os = "ios"))]
            {
                anyhow::bail!("请先选择《智代 After》资源目录")
            }
        }
    };
    let base = render::TV_ENDING_TEXTURE + clannad_remake::movies::TV_FILM.pictures.len();
    let root = import::load(
        &dir,
        saved.parent().context("找不到外传配置目录")?,
        base,
        progress,
    )?;
    if let Some(mut stage) = staging {
        stage.0.clear();
    }
    progress("正在检查《智代 After》自定义美术和高清素材…");
    content::select(true);
    let _ = render::hd_art::installed();
    Ok(Some(Prepared {
        dir: root,
        presentation,
    }))
}

impl Works {
    pub fn message(&self) -> &'static str {
        self.message.unwrap_or("正在准备《智代 After》…")
    }
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }
    pub fn in_after(&self) -> bool {
        self.library.is_some()
    }

    pub fn begin(&mut self, ui: &mut Ui, settings: &Path, preview: bool) {
        if self.loading()
            || self.in_after()
            || (!preview
                && (!ui.tomoyo_unlocked() || (ui.view != View::Extras && !ui.at_after_prompt())))
        {
            return;
        }
        ui.clear_held_inputs();
        if crate::updates::tomoyo_busy() {
            ui.after_import_failed("正在安装《智代 After》，请稍后进入。".into());
            return;
        }
        if import::edition().is_err() && !preview {
            ui.prompt_after_install();
            return;
        }
        if bundle::restart_required() {
            ui.after_import_failed("《智代 After》已更新，请重启游戏后进入。".into());
            return;
        }
        let config = settings.with_file_name("tomoyo-after.json");
        let (tx, rx) = mpsc::channel();
        let (update, status) = mpsc::channel();
        let retry = self.retry;
        match std::thread::Builder::new()
            .name("tomoyo-resources".into())
            .spawn(move || {
                let _ = tx.send(prepare(&config, retry, &|msg| {
                    let _ = update.send(msg);
                }));
            }) {
            Ok(_) => {
                self.pending = Some(rx);
                self.status = Some(status);
                self.message = None;
            }
            Err(e) => ui.after_import_failed(format!("无法载入外传：{e}")),
        }
    }

    pub fn tick(&mut self, ui: &mut Ui, config: &Path) -> bool {
        if let Some(main) = self.library.as_mut() {
            if ui.take_school_roll_viewed() {
                main.record_school_roll();
            }
            return false;
        }
        if !self.loading() && ui.bridge_due() {
            if import::edition().is_err() {
                ui.prompt_after_install();
            } else if content::installed().is_some()
                || locate(&config.with_file_name("tomoyo-after.json"), self.retry).is_some()
            {
                self.begin(ui, config, false);
            } else {
                ui.prompt_after_import(None);
            }
        }
        let Some(rx) = &self.pending else {
            return false;
        };
        if let Some(msg) = self.status.as_ref().and_then(|rx| rx.try_iter().last()) {
            self.message = Some(msg);
        }
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err(anyhow::anyhow!("外传资源读取中断")),
            Ok(result) => result,
        };
        self.pending = None;
        self.status = None;
        let Prepared { dir, presentation } = match result {
            Ok(None) => {
                if ui.at_after_prompt() {
                    ui.prompt_after_import(None);
                }
                return false;
            }
            Err(error) => {
                self.retry = true;
                eprintln!("{error:#}");
                if error.chain().any(|e| {
                    e.downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull)
                }) {
                    ui.after_import_failed(
                        "磁盘空间不足，请为原版资源和转换缓存腾出空间后重试".into(),
                    );
                } else {
                    ui.after_import_failed(error.to_string());
                }
                return false;
            }
            Ok(Some(dir)) => dir,
        };
        self.retry = false;
        content::select(true);
        let mut after = match Ui::new(config.parent().unwrap_or(Path::new(".")).to_path_buf()) {
            Ok(after) => after,
            Err(e) => {
                content::select(false);
                eprintln!("智代 After：{e:#}");
                ui.after_import_failed(format!("外传载入失败：{e}"));
                return false;
            }
        };
        if let Err(e) =
            crate::settings::write_json(&config.with_file_name("tomoyo-after.json"), &dir)
        {
            eprintln!("外传资源目录未能保存：{e}");
        } else if let Ok(data) = crate::updates::data_local_dir() {
            let parent = data.join("player-tomoyo-after");
            for slot in ["a", "b"] {
                let path = parent.join(slot);
                if dir.parent() == Some(parent.as_path()) && path != dir {
                    let _ = std::fs::remove_dir_all(path);
                }
            }
        }
        after.initialize_book(presentation);
        ui.audio.suspend_title();
        ui.audio.set_stream_active(false);
        after.start_audio();
        if ui.at_after_prompt() {
            ui.exit_bridge();
            after.start_linked_book();
        }
        self.library = Some(Box::new(std::mem::replace(ui, after)));
        true
    }

    pub fn leave(&mut self, ui: &mut Ui) {
        let Some(library) = self.library.take() else {
            return;
        };
        ui.autosave();
        content::select(false);
        let after = std::mem::replace(ui, *library);
        ui.restore_shared_settings(&after);
        drop(after);
        ui.clear_held_inputs();
        if !ui.audio.set_stream_active(true) {
            ui.start_audio();
        }
        ui.audio.resume_scene_audio();
        ui.audio.resume_title();
        ui.reset_frame_clock();
    }
}
