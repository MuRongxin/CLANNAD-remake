use super::{Control, Kind, Pane, TryRecvError, Ui, View, mpsc, newer};
use crate::updates::game::{self, Package, Progress};
use std::{
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Instant,
};

#[derive(Default)]
pub(super) enum Startup {
    #[default]
    Waiting,
    Checking,
    Installed,
    Done,
}

pub(super) struct Job {
    pub progress: Arc<Progress>,
    result: mpsc::Receiver<anyhow::Result<()>>,
}

#[derive(Default)]
pub(super) struct State {
    pub startup: Startup,
    pub job: Option<Job>,
    pub message: Option<String>,
}

impl Ui {
    pub(super) fn poll_game_update(&mut self) {
        if let Some(job) = &self.updates.game.job {
            let message = match job.result.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(())) => {
                    if let Some(release) = self.updates.catalogue.get_mut(&Kind::Game) {
                        release.package = Some(Package::Installed);
                    }
                    if !matches!(self.updates.pane, Some(Pane::Detail(Kind::Game))) {
                        self.updates.game.startup = Startup::Installed;
                    }
                    "新版已安装，可在标题画面启动。".to_owned()
                }
                Ok(Err(_)) if job.progress.cancel.load(Relaxed) => {
                    "已暂停，点击继续更新即可复用下载进度。".into()
                }
                Ok(Err(error)) => {
                    eprintln!("游戏更新失败：{error:#}");
                    let message = error.to_string();
                    if message.chars().any(char::is_control) || message.chars().count() > 65 {
                        "安装失败，当前版本未改动。请检查网络和磁盘空间。".into()
                    } else {
                        message
                    }
                }
                Err(_) => "更新中断，请重试。".into(),
            };
            self.updates.game.job = None;
            self.updates.game.message = Some(message.clone());
            if matches!(self.updates.pane, Some(Pane::Detail(Kind::Game))) {
                self.updates.focus = Some(Control::Close);
                self.updates.offset = 0.;
                self.buttons.clear();
            } else if self.view == View::Settings
                || (self.view == View::Title
                    && !matches!(self.updates.game.startup, Startup::Installed))
            {
                self.notify(&message);
            }
        }
        if matches!(self.updates.game.startup, Startup::Done)
            || !self.title_menu_ready()
            || self.menu.closing()
            || self.extras.progress > 0.
            || self.updates.open()
            || self.legacy_import.running()
            || self.art_editor.is_some()
        {
            return;
        }
        match self.updates.game.startup {
            Startup::Waiting => {
                self.updates.game.startup = Startup::Done;
                if cfg!(windows)
                    && !cfg!(test)
                    && self.settings.check_updates_on_start
                    && !std::env::args_os().any(|a| {
                        a == "--smoke-test"
                            || a == "--preview"
                            || a == "--shot"
                            || a == "--no-update-check"
                    })
                {
                    self.updates.game.startup = Startup::Checking;
                    self.request_updates(true);
                }
            }
            Startup::Checking | Startup::Installed if self.updates.request.is_none() => {
                let completed = matches!(self.updates.game.startup, Startup::Installed);
                self.updates.game.startup = Startup::Done;
                if self.updates.catalogue.get(&Kind::Game).is_some_and(|r| {
                    newer(Kind::Game, r)
                        && (completed || !matches!(r.package, Some(Package::Installed)))
                }) {
                    self.updates.pane = Some(Pane::Detail(Kind::Game));
                    self.updates.focus = Some(Control::Close);
                    self.updates.opened = Some(Instant::now());
                    self.updates.offset = 0.;
                    self.updates.max_offset = 0.;
                    self.buttons.clear();
                }
            }
            _ => {}
        }
    }

    pub(super) fn game_actions(&self) -> [(Control, &'static str); 2] {
        use Control::*;
        if self.updates.game.job.is_some() {
            return [(PauseGame, "暂停更新"), (Close, "后台更新")];
        }
        let back = if self.view == View::Title {
            (Close, "稍后再说")
        } else {
            (Back, "返回")
        };
        let primary = match &self.updates.catalogue[&Kind::Game].package {
            None => (Download, "前往发布页"),
            Some(Package::Installed) => (Download, "启动新版"),
            Some(_) if self.updates.game.message.is_some() => {
                return [(GameRelease, "前往发布页"), (Download, "继续更新")];
            }
            Some(_) => (Download, "立即更新"),
        };
        [back, primary]
    }

    pub(super) fn install_or_launch_game(&mut self) {
        if self.updates.game.job.is_some() {
            return;
        }
        let item = &self.updates.catalogue[&Kind::Game];
        match &item.package {
            Some(Package::Installed) => {
                if self.view != View::Title && self.previous != View::Title {
                    self.notify("请先保存进度并返回标题画面，再启动新版。");
                } else if let Err(e) = game::launch(&item.tag) {
                    eprintln!("启动新版失败：{e:#}");
                    self.notify("无法启动新版，请检查版本目录。");
                }
            }
            Some(Package::Download(parts)) => {
                let tag = item.tag.clone();
                let parts = parts.clone();
                let progress = Arc::<Progress>::default();
                let worker = progress.clone();
                let (tx, result) = mpsc::channel();
                if std::thread::Builder::new()
                    .name("windows-update".into())
                    .spawn(move || {
                        let _ = tx.send(game::install(&tag, &parts, &worker));
                    })
                    .is_err()
                {
                    self.notify("无法开始更新，请稍后重试。");
                    return;
                }
                self.updates.game.job = Some(Job { progress, result });
                self.updates.game.message = None;
                self.updates.offset = 0.;
                self.updates.focus = Some(Control::Close);
            }
            None => self.open_release(Kind::Game),
        }
    }
}
