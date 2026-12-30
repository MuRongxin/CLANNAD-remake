use super::{
    Control, Installed, Kind, Pane, Ui, installed_hd, newer_hd_release, newer_legacy_patch, patch,
    updates,
};
use crate::fonts::FontTarget;
use crate::render::hd_art;
use crate::ui::{
    Action, Button, Frame, Rect, TextStyle,
    confirm::{
        Layout,
        paper::{Paper, label_at},
    },
    contains,
    settings_design::{ACCENT, INK, MUTED, color, line, rounded_all_corners as rounded},
};
use clannad_update::{
    WorkId,
    download::{TaskSnapshot, TaskStatus},
    expansion::ExpansionStatus,
};
use glyphon::Weight;

pub(super) const ENTRY: Rect = [788., 624., 184., 38.];
enum Footer {
    None,
    Pair,
    Triple,
}

const SCREEN: Rect = [0., 0., 1280., 720.];

fn stamp(day: u32) -> String {
    format!("{}.{:02}.{:02}", day / 10000, day / 100 % 100, day % 100)
}

fn refresh_icon(f: &mut Frame, x: f32, y: f32) {
    let tint = color([40, 99, 76], 1.);
    for s in [-1., 1.] {
        let point = |a: f32, b: f32| [x + s * a, y + s * b];
        for i in 0..10 {
            let angle = |i: i32| {
                let a = 0.12 + i as f32 * 0.253;
                point(7. * a.cos(), 7. * a.sin())
            };
            line(f, angle(i), angle(i + 1), tint);
        }
        line(f, point(-6., 8.), point(-6., 3.), tint);
        line(f, point(-6., 3.), point(-1., 3.), tint);
    }
}

impl Ui {
    fn update_button(&mut self, rect: Rect, control: Control) {
        self.buttons.push(Button {
            rect,
            action: Action::Update(control),
        });
    }
    fn update_selected(&self, rect: Rect, control: Control) -> bool {
        if self.menu.keyboard {
            self.updates.focus == Some(control)
        } else {
            contains(rect, self.update_pointer(self.cursor))
        }
    }

    // Each action must have its own text cache key, even for a three-item footer.
    fn draw_update_action(
        &mut self,
        f: &mut Frame,
        rect: Rect,
        action: Control,
        caption: &str,
        primary: bool,
    ) {
        let selected = self.update_selected(rect, action);
        let [x, y, w, h] = rect;
        let ink = if matches!(
            action,
            Control::UninstallExpansion | Control::ConfirmRemoval
        ) {
            [157, 67, 77]
        } else if primary || selected {
            [33, 102, 83]
        } else {
            [67, 95, 93]
        };
        label_at(
            f,
            format!("update_action_{action:?}"),
            caption,
            [x, y + (h - 26.) / 2., w, 26.],
            16.,
            ink,
            primary || selected,
        );
        if selected {
            f.rect([x + w * 0.5 - 18., y + h - 4., 36., 2.], color(ink, 0.86));
        }
        self.update_button(rect, action);
    }

    fn draw_update_tabs(
        &mut self,
        f: &mut Frame,
        paper: &Paper,
        tabs: [(Control, &str); 2],
        active: usize,
    ) {
        paper.rule(f, [403., 304., 474., 1.]);
        for (i, (action, title)) in tabs.into_iter().enumerate() {
            let rect = [403. + i as f32 * 237., 270., 237., 36.];
            let selected = self.update_selected(rect, action);
            let current = i == active;
            let ink = if current || selected {
                paper.accent
            } else {
                paper.muted
            };
            label_at(
                f,
                format!("update_tab_{action:?}"),
                title,
                [rect[0], 275., rect[2], 24.],
                15.,
                ink,
                current || selected,
            );
            if current || selected {
                let width = match (current, selected) {
                    (true, true) => 131.,
                    (true, false) => 107.,
                    _ => 41.,
                };
                f.rect(
                    [rect[0] + (rect[2] - width) / 2., 303., width, 2.],
                    color(ink, 1.),
                );
            }
            self.update_button(rect, action);
        }
    }

    pub(in crate::ui) fn draw_update_entry(&mut self, f: &mut Frame) {
        let (_, _, lift) = self.settings_hover_style(ENTRY);
        if self.updates.open() || contains(ENTRY, self.update_pointer(self.cursor)) {
            rounded(f, ENTRY, color([250, 255, 240], 0.46), 6., 0.);
        }
        refresh_icon(f, 808., 643. - lift);
        f.text(
            "check_updates",
            "检查更新",
            [825., 631. - lift, 78., 26.],
            16.,
            INK,
        );
        f.text(
            "current_version",
            format!("v{}", updates::VERSION),
            [905., 633. - lift, 62., 23.],
            14.,
            MUTED,
        );
        self.update_button(ENTRY, Control::Check);
    }

    pub(in crate::ui) fn draw_update_overlay(&mut self, f: &mut Frame) {
        let Some(pane) = self.updates.pane else {
            return;
        };
        self.buttons.clear();
        self.panel.sliders.clear();
        f.begin_overlay();
        let start = (f.quads.len(), f.text.len());
        self.update_button(SCREEN, Control::Close);
        match pane {
            Pane::Menu => self.draw_update_menu(f),
            Pane::RemoveExpansion(index) => self.draw_removal(f, &WorkId::EXPANSIONS[index]),
            Pane::Detail(kind) => self.draw_update_detail(f, kind),
        }
        if !self.settings.no_window_animation
            && let Some(since) = self.updates.opened
        {
            let t = (since.elapsed().as_secs_f32() / 0.18).min(1.);
            let alpha = 1. - (1. - t).powi(3);
            for quad in &mut f.quads[start.0..] {
                quad.tint[3] *= alpha;
                quad.bottom_tint[3] *= alpha;
            }
            for text in &mut f.text[start.1..] {
                text.color[3] = (text.color[3] as f32 * alpha) as u8;
            }
        }
    }

    fn menu_row_status(&self, kind: Kind) -> Option<(bool, String)> {
        if !self.updates.catalogue.has_entry(kind) {
            return None;
        }
        if let Some(snap) = self.task_snapshot(kind)
            && snap.is_active()
        {
            return Some((true, format!("下载中 {}%", snap.percent())));
        }
        match kind {
            Kind::Game => {
                let item = self.updates.catalogue.game.as_ref()?;
                if let Some(percent) = self.updates.apk_progress() {
                    Some((true, format!("校验中 {percent}%")))
                } else if self.staged_game_version().is_some() {
                    Some((true, format!("待安装 {}", item.tag)))
                } else if item.newer_game(updates::VERSION) {
                    Some((true, format!("可更新至 {}", item.tag)))
                } else if item.tag == format!("v{}", updates::VERSION) {
                    Some((false, "已是最新版本".into()))
                } else {
                    Some((false, "本地版本较新".into()))
                }
            }
            Kind::Content => {
                if self.updates.patch_job.is_some() {
                    return Some((true, "更新中…".into()));
                }
                let work = clannad_remake::content::active_work();
                let v2_pending = self.updates.catalogue.pending_content_for(&work);
                if !v2_pending.is_empty() {
                    let bytes: u64 = v2_pending.iter().map(|p| p.total_bytes()).sum();
                    return Some((
                        true,
                        format!("{} 项 · {}", v2_pending.len(), updates::format_bytes(bytes)),
                    ));
                }
                if let Some(item) = self
                    .updates
                    .catalogue
                    .legacy_patch
                    .as_ref()
                    .filter(|r| work == WorkId::Main && newer_legacy_patch(r))
                {
                    return Some((true, format!("待更新 {} 个补丁", item.pending.len().max(1))));
                }
                let rev = updates::content_revision(&work, patch::revision());
                let images = patch::image_count() + clannad_remake::overlay::entry_count(&work);
                if images > 0 {
                    Some((false, format!("已应用 {images} 项")))
                } else if rev > 0 {
                    Some((false, format!("修订 #{rev}")))
                } else {
                    Some((false, "内置版".into()))
                }
            }
            Kind::HdArt => {
                let cov = hd_art::installed().coverage();
                let need_2x = self
                    .updates
                    .catalogue
                    .hd_2x
                    .as_ref()
                    .is_some_and(|r| newer_hd_release(2, r));
                let need_4x = self
                    .updates
                    .catalogue
                    .hd_4x
                    .as_ref()
                    .is_some_and(|r| newer_hd_release(4, r));
                if need_4x || need_2x {
                    Some((true, "已有已装倍率更新".into()))
                } else if cov.outdated > 0 {
                    Some((true, format!("{} 张已过期", cov.outdated)))
                } else if cov.quad > 0 && cov.missing() == 0 {
                    Some((false, "已装 4×".into()))
                } else if cov.double > 0 && cov.missing() == 0 {
                    Some((false, "已装 2×".into()))
                } else if cov.installed() > 0 {
                    Some((false, format!("已装 {} / {}", cov.installed(), cov.total)))
                } else {
                    Some((false, "未选装（可选）".into()))
                }
            }
            Kind::Expansions => {
                let mut installed_count = 0usize;
                let mut has_update = false;
                for work in WorkId::EXPANSIONS {
                    let st = updates::expansion_status(&work);
                    let is_inst = !matches!(st, ExpansionStatus::NotInstalled);
                    if is_inst {
                        installed_count += 1;
                        if let Some(entry) = self.updates.catalogue.expansions.get(&work) {
                            let local_rev = updates::expansion_store()
                                .map(|s| s.installed_revision(&work))
                                .unwrap_or(0);
                            if updates::expansion_available(entry, local_rev) {
                                has_update = true;
                            }
                        }
                    }
                }
                if has_update {
                    Some((true, "已装篇章有更新".into()))
                } else if installed_count > 0 {
                    Some((false, format!("已装 {installed_count} 部")))
                } else {
                    Some((false, "未选装（可选）".into()))
                }
            }
        }
    }

    fn draw_update_menu(&mut self, f: &mut Frame) {
        let busy = self.updates.request.is_some();
        let failed = self.updates.failed;
        let visible: Vec<(Kind, bool, String)> = Kind::ALL
            .into_iter()
            .filter_map(|k| self.menu_row_status(k).map(|(n, s)| (k, n, s)))
            .collect();
        let rows = visible.len() + usize::from(busy || failed);
        let h = 12. + 45. * rows as f32;
        let y = 610. - h;
        let bounds = [605., y, 370., h];
        self.buttons.push(Button {
            rect: bounds,
            action: Action::Ignore,
        });
        rounded(
            f,
            [602., y - 1., 376., h + 7.],
            color([20, 75, 50], 0.10),
            14.,
            0.,
        );
        rounded(f, bounds, color([255, 254, 248], 1.), 12., 0.);
        f.quads.last_mut().unwrap().bottom_tint = color([236, 248, 238], 1.);
        rounded(f, bounds, color([152, 198, 173], 1.), 12., 1.);
        for i in 0..7 {
            let size = (7 - i) as f32;
            f.rect(
                [880. - size, 609. + i as f32, size * 2., 1.1],
                color([236, 248, 238], 1.),
            );
        }
        let mut top = y + 6.;
        for (kind, need, status) in visible {
            let rect = [621., top, 338., 45.];
            let action = Control::Details(kind);
            if top > y + 6. {
                f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
            }
            if self.update_selected(rect, action) {
                rounded(f, rect, color([60, 145, 103], 0.10), 5., 0.)
            }
            f.text(
                format!("update_name_{kind:?}"),
                kind.label(),
                [627., top + 11., 142., 25.],
                15.,
                INK,
            );
            f.styled_text(
                format!("update_status_{kind:?}"),
                status,
                [764., top + 12., 167., 23.],
                14.,
                if need { ACCENT } else { MUTED },
                TextStyle {
                    right_aligned: true,
                    weight: if need {
                        Weight::SEMIBOLD
                    } else {
                        Weight::NORMAL
                    },
                    ..Default::default()
                },
            );
            for s in [-1., 1.] {
                line(
                    f,
                    [948., top + 22.],
                    [943., top + 22. + s * 5.],
                    color([57, 110, 84], 0.9),
                );
            }
            self.update_button(rect, action);
            top += 45.;
        }
        if busy || failed {
            if top > y + 6. {
                f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
            }
            f.text(
                "update_message",
                if busy {
                    "正在检查更新…"
                } else {
                    "暂时无法连接，请稍后再试。"
                },
                [627., top + 12., 265., 25.],
                14.,
                MUTED,
            );
            if failed {
                let rect = [887., top + 4., 67., 36.];
                if self.update_selected(rect, Control::Check) {
                    rounded(f, rect, color([60, 145, 103], 0.1), 6., 0.)
                }
                f.text(
                    "update_retry",
                    "重试",
                    [913., top + 12., 42., 25.],
                    15.,
                    ACCENT,
                );
                self.update_button(rect, Control::Check);
            }
        }
    }

    fn update_card(
        &mut self,
        f: &mut Frame,
        title: String,
        info: String,
        footer: Footer,
    ) -> (Paper, Layout) {
        let dy = if matches!(footer, Footer::None) {
            30.
        } else {
            0.
        };
        let extra = matches!(footer, Footer::Triple);
        let paper = Paper::new(false);
        let layout = Layout {
            card: [365., 170. + dy, 550., 380. - 2. * dy],
            cancel: [if extra { 527. } else { 452. }, 482. + dy, 180., 42.],
            accept: [if extra { 719. } else { 648. }, 482. + dy, 180., 42.],
        };
        f.rect(SCREEN, color([18, 36, 30], 0.34));
        paper.draw(f, &layout);
        self.buttons.push(Button {
            rect: layout.card,
            action: Action::Ignore,
        });
        let close = [861., 185. + dy, 36., 36.];
        if self.update_selected(close, Control::Close) {
            rounded(f, close, color(paper.accent, 0.10), 18., 0.);
        }
        for s in [-1., 1.] {
            line(
                f,
                [873., 203. + dy + s * 6.],
                [885., 203. + dy - s * 6.],
                color(paper.muted, 1.),
            )
        }
        self.update_button(close, Control::Close);
        label_at(
            f,
            "update_subject",
            title,
            [402., 194. + dy, 476., 43.],
            27.,
            paper.ink,
            true,
        );
        label_at(
            f,
            "update_date",
            info,
            [393., 243. + dy, 494., 26.],
            15.,
            paper.muted,
            false,
        );
        (paper, layout)
    }

    fn draw_active_download_card(&mut self, f: &mut Frame, kind: Kind, snap: &TaskSnapshot) {
        let route_label = snap
            .route
            .map(|r| r.label())
            .unwrap_or_else(|| self.settings.update_route.label());
        let pct = snap.percent();
        let title = format!("{}　{}%", snap.label, pct);
        let mut info = format!(
            "线路：{route_label}　·　{}/{}",
            updates::format_bytes(snap.bytes_done),
            updates::format_bytes(snap.bytes_total)
        );
        if snap.total_files > 1 {
            info.push_str(&format!(
                "　·　{}/{} 个文件",
                snap.completed_files.min(snap.total_files),
                snap.total_files
            ));
        }

        let mut notes = Vec::new();
        let mut speed_line = format!(
            "下载速度：{}/s　·　预计剩余：{}",
            updates::format_bytes(snap.download_bps),
            updates::format_eta(snap.eta_seconds)
        );
        if snap.route == Some(clannad_update::download::Route::P2pMagnet) {
            speed_line.push_str(&format!(
                "　·　上传：{}/s",
                updates::format_bytes(snap.upload_bps)
            ));
        }
        notes.push(speed_line);
        if !snap.message.is_empty() {
            notes.push(snap.message.clone());
        }
        if let TaskStatus::Failed(err) = &snap.status {
            notes.push(format!("更新中断：{err}"));
        }
        notes.push("关闭弹窗后仍会在后台继续，随时可从原入口查看或控制进度。".into());
        if snap.route == Some(clannad_update::download::Route::P2pMagnet) {
            notes.push(
                "P2P 仅在下载期间分享当前任务已校验的公开资源块，暂停/取消/完成后立即停种。".into(),
            );
        }

        let (paper, layout) = self.update_card(f, title, info, Footer::Triple);
        self.draw_update_notes(f, &notes, layout.card[1]);
        rounded(f, [424., 456., 430., 6.], color(paper.accent, 0.15), 3., 0.);
        if pct > 0 {
            rounded(
                f,
                [424., 456., 4.3 * pct as f32, 6.],
                color(paper.accent, 1.),
                3.,
                0.,
            );
        }

        if snap.status == TaskStatus::Installing {
            return;
        }
        // Route switch button on the far left of footer.
        let route_rect = [386., 482., 130., 42.];
        let route_focus = self.update_selected(route_rect, Control::CycleRoute);
        label_at(
            f,
            "update_route_switch",
            "切换线路",
            [386., 491., 130., 28.],
            15.,
            if route_focus {
                paper.accent
            } else {
                paper.muted
            },
            route_focus,
        );
        self.update_button(route_rect, Control::CycleRoute);

        let pause_label = if snap.is_active() {
            "暂停"
        } else if matches!(snap.status, TaskStatus::Failed(_)) {
            "重试"
        } else {
            "继续"
        };
        for (rect, action, caption) in [
            (layout.cancel, Control::CancelTask, "取消下载"),
            (layout.accept, Control::PauseResume, pause_label),
        ] {
            self.draw_update_action(f, rect, action, caption, action == Control::PauseResume);
        }
        let _ = kind;
    }

    fn draw_content_detail(&mut self, f: &mut Frame) {
        if let Some(snap) = self.task_snapshot(Kind::Content)
            && matches!(
                snap.status,
                TaskStatus::Running
                    | TaskStatus::Installing
                    | TaskStatus::Paused
                    | TaskStatus::Failed(_)
            )
        {
            return self.draw_active_download_card(f, Kind::Content, &snap);
        }
        use std::sync::atomic::Ordering;
        let work = clannad_remake::content::active_work();
        let revision = updates::content_revision(&work, patch::revision());
        let version = if revision == 0 {
            "内置版".into()
        } else {
            format!("修订 #{revision}")
        };
        let v2_pending = self.updates.catalogue.pending_content_for(&work);
        let latest_legacy = self
            .updates
            .catalogue
            .legacy_patch
            .as_ref()
            .filter(|r| work == WorkId::Main && newer_legacy_patch(r));
        let need = !v2_pending.is_empty() || latest_legacy.is_some();
        let fallback = self.updates.patch_fallback();
        let mut info = format!(
            "{} · 游戏 v{}　·　{version}",
            work.title(),
            updates::VERSION
        );
        let images = patch::image_count() + clannad_remake::overlay::entry_count(&work);
        if images > 0 {
            info.push_str(&format!("　·　本地 {images} 项"));
        }
        let mut notes = Vec::new();
        if let Some(message) = self
            .updates
            .patch_message
            .as_ref()
            .or(self.updates.status_note.as_ref())
        {
            notes.push(message.clone());
        }
        let mut progress = None;
        let title = if let Some(job) = &self.updates.patch_job {
            let phase = if job.progress.cancel.load(Ordering::Relaxed) {
                "正在取消"
            } else if job.progress.validating.load(Ordering::Relaxed) {
                "正在校验内容"
            } else if job.online && job.progress.direct.load(Ordering::Relaxed) {
                "GitHub 直连下载"
            } else if job.online {
                "GH-Proxy 加速下载"
            } else {
                "正在读取更新包"
            };
            let percent = job.progress.percent.load(Ordering::Relaxed);
            progress = Some(percent);
            if job.online && job.progress.direct.load(Ordering::Relaxed) {
                notes.push("加速线路不可用，已切换到 GitHub 重新下载。".into());
            }
            notes.push("可以关闭弹窗，更新完成后会自动应用。".into());
            let count = job.progress.packages.load(Ordering::Relaxed);
            let current = job.progress.package.load(Ordering::Relaxed);
            if count > 1 {
                format!("{phase}　{current}/{count}　{percent}%")
            } else {
                format!("{phase}　{percent}%")
            }
        } else if fallback {
            if let Some(item) = latest_legacy {
                if notes.is_empty() {
                    notes.push("加速和直连均失败，请前往 GitHub 下载更新包。".into());
                }
                let failed = self.updates.failed_patch(item).unwrap_or(item);
                notes.push(format!("请选择 clannad-remake-{}.zip。", failed.tag));
            } else {
                notes.push("暂时无法检查更新，可前往 GitHub 查看适用的内容包。".into());
            }
            notes.push("下载后点击「本地导入」选择 ZIP，无需解压。".into());
            "手动更新内容".to_string()
        } else if !v2_pending.is_empty() {
            let total_bytes: u64 = v2_pending.iter().map(|p| p.total_bytes()).sum();
            let disk_req = updates::content_space(&v2_pending);
            let timing = v2_pending
                .iter()
                .map(|p| p.effective_timing)
                .max()
                .unwrap_or(clannad_update::manifest::EffectiveTiming::NextRenderAfterTransition);
            info.push_str(&format!(
                "　·　下载 {}　·　需空间 {}",
                updates::format_bytes(total_bytes),
                updates::format_bytes(disk_req)
            ));
            let activation = if work == WorkId::TomoyoAfter {
                if !crate::tomoyo_after::bundle::restart_required()
                    && timing == clannad_update::manifest::EffectiveTiming::NextViewOpen
                {
                    "返回本篇更新后，下次进入篇章时生效"
                } else {
                    "返回本篇更新后，重启游戏生效"
                }
            } else {
                timing.label()
            };
            notes.push(format!("生效时机：{activation}"));
            notes.push(format!("下载线路：{}", self.settings.update_route.label()));
            for part in &v2_pending {
                notes.push(format!(
                    "修订 #{}　{}",
                    part.revision,
                    updates::format_bytes(part.total_bytes())
                ));
                notes.extend(part.notes.iter().cloned());
            }
            format!("内容更新 · {} 项待补齐", v2_pending.len())
        } else if let Some(item) = latest_legacy {
            info.push_str(&format!("　·　{}", updates::format_bytes(item.bytes)));
            notes.push("生效时机：下次显示时生效（转场中则等待转场结束）。".into());
            notes.push(format!("下载线路：{}", self.settings.update_route.label()));
            for part in &item.pending {
                notes.push(format!(
                    "补丁 #{}　{}",
                    part.revision().unwrap_or(0),
                    updates::format_bytes(part.bytes)
                ));
                notes.extend(part.notes.iter().cloned());
            }
            if item.pending.is_empty() {
                notes.push("仅替换有改动的内容，无需按日期逐个安装。".into());
            }
            format!("内容更新 · {} 个补丁", item.pending.len().max(1))
        } else {
            if self.updates.failed {
                notes.push("暂时无法连接更新服务，仍可从本地导入。".into());
            } else if self.updates.request.is_some() {
                notes.push("正在检查可用的内容更新…".into());
            } else if notes.is_empty() {
                notes.push("当前作品暂无新的内容更新。".into());
            }
            "内容更新".to_string()
        };
        if progress.is_none() && (!fallback || !need) {
            notes.push(
                "支持美术、Q98、鉴赏、字幕、音画引用及演出/剧情热更新（旧档自动校验）。".into(),
            );
            notes.push("也可点击「本地导入」多选 ZIP 或 PNG/WebP 图片离线安装。".into());
        }
        let (paper, layout) = self.update_card(
            f,
            title,
            info,
            if fallback && need {
                Footer::Triple
            } else {
                Footer::Pair
            },
        );
        self.draw_update_notes(f, &notes, layout.card[1]);
        if let Some(percent) = progress {
            rounded(f, [424., 361., 430., 5.], color(paper.accent, 0.15), 2., 0.);
            if percent > 0 {
                rounded(
                    f,
                    [424., 361., 4.3 * percent as f32, 5.],
                    color(paper.accent, 1.),
                    2.,
                    0.,
                );
            }
        }
        let buttons = if progress.is_some() {
            [
                (layout.cancel, Control::CancelTask, "取消更新"),
                (layout.accept, Control::Close, "后台更新"),
            ]
        } else if fallback {
            if need {
                let rect = [390., 482., 122., 42.];
                let focus = self.update_selected(rect, Control::Download);
                label_at(
                    f,
                    "patch_retry",
                    "重新下载",
                    [390., 491., 122., 28.],
                    15.,
                    if focus { paper.accent } else { paper.muted },
                    focus,
                );
                self.update_button(rect, Control::Download);
            }
            [
                (layout.cancel, Control::ImportLocal, "本地导入"),
                (layout.accept, Control::PatchRelease, "前往 GitHub"),
            ]
        } else if need {
            [
                (layout.cancel, Control::ImportLocal, "本地导入"),
                (layout.accept, Control::Download, "立即更新"),
            ]
        } else {
            [
                (layout.cancel, Control::ImportLocal, "本地导入"),
                (layout.accept, Control::Close, "完成"),
            ]
        };
        for (rect, action, caption) in buttons {
            self.draw_update_action(
                f,
                rect,
                action,
                caption,
                matches!(
                    action,
                    Control::Download | Control::PatchRelease | Control::Close
                ),
            );
        }
    }

    fn draw_hd_detail(&mut self, f: &mut Frame) {
        if let Some(snap) = self.task_snapshot(Kind::HdArt)
            && matches!(
                snap.status,
                TaskStatus::Running
                    | TaskStatus::Installing
                    | TaskStatus::Paused
                    | TaskStatus::Failed(_)
            )
        {
            return self.draw_active_download_card(f, Kind::HdArt, &snap);
        }
        let work = clannad_remake::content::active_work();
        let scale = self.updates.selected_hd_scale;
        let pack = hd_art::installed();
        let cov = pack.coverage();
        let installed_state = installed_hd(scale);
        let rel_v1 = if work != WorkId::Main {
            None
        } else if scale == 2 {
            self.updates.catalogue.hd_2x.as_ref()
        } else {
            self.updates.catalogue.hd_4x.as_ref()
        };
        let rel_v2 = self
            .updates
            .catalogue
            .hd_v2
            .get(&work)
            .and_then(|m| m.get(&scale));

        let current_label = match installed_state {
            Installed::Dated(d) => format!("已装 {}", stamp(d)),
            Installed::Undated => "已装（版本未知）".into(),
            Installed::Missing => "未安装".into(),
        };
        let info = format!("{} · {}× 高清素材　·　{current_label}", work.title(), scale);
        let mut notes = Vec::new();
        if let Some(note) = &self.updates.status_note {
            notes.push(note.clone());
        }
        notes.push(format!(
            "当前覆盖：4× {} 张 · 2× {} 张 · 缺失 {} 张 · 过期 {} 张（共 {} 张）",
            cov.quad,
            cov.double,
            cov.truly_missing(),
            cov.outdated,
            cov.total
        ));
        if let Some(v2) = rel_v2 {
            let needed = pack.select_needed_parts(v2);
            let dl_bytes: u64 = needed.iter().map(|p| p.bytes).sum();
            let disk_peak = updates::hd_space(
                &needed,
                v2.p2p.is_some()
                    && needed.len() == v2.parts.len()
                    && matches!(
                        self.settings.update_route,
                        clannad_update::download::RoutePolicy::Auto
                            | clannad_update::download::RoutePolicy::Manual(
                                clannad_update::download::Route::P2pMagnet
                            )
                    ),
            );
            if needed.is_empty() {
                notes.push(format!("当前 {}× 高清素材已完整且为最新。", scale));
            } else {
                notes.push(format!(
                    "需补齐 {} / {} 个分包，实际下载 {}，峰值需空间 {}（逐包校验导入后自动清理缓存）。",
                    needed.len(),
                    v2.parts.len(),
                    updates::format_bytes(dl_bytes),
                    updates::format_bytes(disk_peak)
                ));
            }
            notes.push(format!("下载线路：{}", self.settings.update_route.label()));
        } else if let Some(v1) = rel_v1 {
            notes.push(format!(
                "共 {} 个 ZIP 分包，合计约 {}（发布日期 {}）。",
                v1.parts,
                updates::format_bytes(v1.bytes),
                v1.published_at
            ));
        } else {
            notes.push("当前清单未列出该倍率在线分包，仍可本地导入高清 ZIP。".into());
        }
        notes.push(
            "已安装的有效 4× 优先于 2×；与「显示与画面 → 素材清晰度」共用同一任务和进度。".into(),
        );

        let (paper, layout) = self.update_card(f, "高清素材".into(), info, Footer::Triple);

        self.draw_update_tabs(
            f,
            &paper,
            [
                (Control::SelectHdScale(2), "2× 高清"),
                (Control::SelectHdScale(4), "4× 高清"),
            ],
            usize::from(scale == 4),
        );
        self.draw_tab_notes(f, &notes);

        let route_rect = [386., 482., 130., 42.];
        let rfocus = self.update_selected(route_rect, Control::CycleRoute);
        label_at(
            f,
            "hd_route",
            "切换线路",
            [386., 491., 130., 28.],
            15.,
            if rfocus { paper.accent } else { paper.muted },
            rfocus,
        );
        self.update_button(route_rect, Control::CycleRoute);

        for (rect, action, caption) in [
            (layout.cancel, Control::ImportLocal, "本地导入"),
            (layout.accept, Control::Download, "在线下载"),
        ] {
            self.draw_update_action(f, rect, action, caption, action == Control::Download);
        }
    }

    fn draw_expansions_detail(&mut self, f: &mut Frame) {
        if let Some(snap) = self.task_snapshot(Kind::Expansions)
            && matches!(
                snap.status,
                TaskStatus::Running
                    | TaskStatus::Installing
                    | TaskStatus::Paused
                    | TaskStatus::Failed(_)
            )
        {
            return self.draw_active_download_card(f, Kind::Expansions, &snap);
        }
        let work = self.updates.active_expansion_work();
        let panel = self.expansion_panel(&work);
        self.draw_expansion_panel(f, &work, panel);
    }

    pub(super) fn draw_expansion_panel(
        &mut self,
        f: &mut Frame,
        work: &WorkId,
        panel: super::ExpansionPanel,
    ) {
        let entry = self.updates.catalogue.expansions.get(work);
        let local = *work == WorkId::TomoyoAfter;
        let rev = panel.revision;
        let installed = !matches!(panel.status, ExpansionStatus::NotInstalled);
        let status = if panel.installing {
            "正在校验并安装…".to_owned()
        } else {
            match panel.status {
                ExpansionStatus::InstalledManaged(_) => format!("已安装  ·  修订 #{rev}"),
                ExpansionStatus::BundledFallback(_) => "已就绪  ·  本地目录".into(),
                ExpansionStatus::NotInstalled => "未安装".into(),
            }
        };
        let mut notes = Vec::new();
        if let Some(note) = &self.updates.status_note {
            notes.push(note.clone());
        }
        if panel.installing {
            notes.push("正在核对篇章文件和已有存档，可以关闭此窗口。".into());
        } else if panel.in_use {
            notes.push("正在游玩此篇章。请先返回本篇，再更新或移除扩展包。".into());
        } else if installed {
            if local {
                notes.push(
                    if crate::tomoyo_after::bundle::restart_required() {
                        "请重启游戏，使新版篇章生效。"
                    } else if self.tomoyo_unlocked() {
                        "从「特别收录 → 智代 After」进入。首次游玩时选择原版游戏目录。"
                    } else {
                        "必须先结束本篇智代故事，之后才能从「特别收录」进入《智代 After》。"
                    }
                    .into(),
                );
                if !panel.available {
                    notes.push("本篇与此篇章的存档、时间线和解锁进度分别保存。".into());
                }
            }
        } else if local {
            notes.push("选择《智代 After》篇章 ZIP 即可安装。首次进入时请选择原版游戏文件夹，所需资源会复制到应用内。".into());
            notes.push("必须先结束本篇智代故事，之后才能进入《智代 After》。首次进入时按提示选择含 SEEN.TXT 的原版游戏目录。".into());
        } else if let Some(e) = entry {
            notes.push(e.original_requirement.clone());
            if e.full_package.is_none() {
                notes.push("扩展包正在准备中。".into());
            }
        }

        if !panel.installing
            && !panel.in_use
            && let Some(e) = entry
            && let Some(pkg) = &e.full_package
        {
            if panel.available {
                let deltas = updates::expansion_pending(e, rev);
                let mut bytes: u64 = deltas.iter().map(|p| p.total_bytes()).sum();
                let mut disk = updates::content_space(&deltas);
                if rev < e.latest_revision {
                    bytes = bytes.saturating_add(pkg.total_bytes());
                    disk = disk.saturating_add(
                        pkg.disk_required_bytes
                            .max(pkg.total_bytes().saturating_mul(3)),
                    );
                }
                let timing = if local && !crate::tomoyo_after::bundle::restart_required()
                    && rev >= e.latest_revision && !deltas.is_empty()
                    && deltas.iter().all(|d| d.effective_timing == clannad_update::manifest::EffectiveTiming::NextViewOpen) {
                    "下次进入篇章时生效"
                } else if local && clannad_remake::content::installed().is_none() {
                    "安装后即可使用"
                } else {
                    "重启游戏后生效"
                };
                notes.push(format!(
                    "下载 {}，需预留 {} 空间。{timing}。",
                    updates::format_bytes(bytes),
                    updates::format_bytes(disk)
                ));
                if rev < e.latest_revision {
                    notes.extend(e.notes.iter().cloned());
                }
                for delta in &deltas {
                    notes.extend(delta.notes.iter().cloned());
                }
            } else if !clannad_update::version_satisfies(
                updates::VERSION,
                Some(&e.min_engine_version),
                None,
            ) {
                notes.push(format!(
                    "在线安装需要游戏 v{} 或以上版本。",
                    e.min_engine_version
                ));
            } else if installed {
                notes.push("暂无可用更新。".into());
            }
        }

        let (paper, layout) = self.update_card(
            f,
            "追加篇章".into(),
            status,
            if panel.actions.len() >= 3 {
                Footer::Triple
            } else {
                Footer::Pair
            },
        );
        self.draw_update_tabs(
            f,
            &paper,
            [
                (Control::SelectExpansion(0), WorkId::TomoyoAfter.title()),
                (Control::SelectExpansion(1), WorkId::Hikari.title()),
            ],
            self.updates.selected_expansion,
        );
        self.draw_tab_notes(f, &notes);
        let count = panel.actions.len();
        for (i, (action, caption)) in panel.actions.into_iter().enumerate() {
            let caption = if action == Control::CycleRoute {
                use clannad_update::download::{Route, RoutePolicy};
                match self.settings.update_route {
                    RoutePolicy::Auto => "线路 · 自动",
                    RoutePolicy::Manual(Route::P2pMagnet) => "线路 · P2P",
                    RoutePolicy::Manual(Route::GhProxy) => "线路 · 代理",
                    RoutePolicy::Manual(Route::GitHubDirect) => "线路 · 直连",
                }
            } else { caption };
            let rect = match (count, i) {
                (4, _) => [388. + i as f32 * 126., 482., 126., 42.],
                (3, _) => [388. + i as f32 * 168., 482., 168., 42.],
                (1, _) => [550., 482., 180., 42.],
                (_, 0) if action == Control::UninstallExpansion => [390., 482., 134., 42.],
                _ if i + 1 == count => layout.accept,
                _ => layout.cancel,
            };
            self.draw_update_action(f, rect, action, caption, i + 1 == count);
        }
    }

    fn draw_removal(&mut self, f: &mut Frame, work: &WorkId) {
        let (_, layout) = self.update_card(
            f,
            "移除扩展包？".into(),
            format!("《{}》", work.title()),
            Footer::Pair,
        );
        self.draw_update_notes(
            f,
            &[
                "将移除此篇章和已安装的篇章更新。".into(),
                "原版游戏、存档、已读记录、时间线和解锁进度都会保留。单独导入的高清素材不受影响。"
                    .into(),
            ],
            layout.card[1],
        );
        self.draw_update_action(f, layout.cancel, Control::Back, "取消", true);
        self.draw_update_action(f, layout.accept, Control::ConfirmRemoval, "确认移除", false);
    }

    fn draw_update_detail(&mut self, f: &mut Frame, kind: Kind) {
        match kind {
            Kind::Content => return self.draw_content_detail(f),
            Kind::HdArt => return self.draw_hd_detail(f),
            Kind::Expansions => return self.draw_expansions_detail(f),
            Kind::Game => {}
        }
        if let Some(snap) = self.task_snapshot(Kind::Game)
            && matches!(
                snap.status,
                TaskStatus::Running
                    | TaskStatus::Installing
                    | TaskStatus::Paused
                    | TaskStatus::Failed(_)
            )
        {
            return self.draw_active_download_card(f, Kind::Game, &snap);
        }
        let Some(item) = self.updates.catalogue.game.as_ref().cloned() else {
            return;
        };
        let need = item.newer_game(updates::VERSION);
        let staged = self.staged_game_version();
        let checking = self.updates.apk_progress();
        let title = format!(
            "{} {}",
            if checking.is_some() {
                "正在校验安装包"
            } else if staged.is_some() {
                "新版本已就绪"
            } else if need {
                "发现新版本"
            } else {
                "更新记录"
            },
            item.tag
        );
        let mut info = format!(
            "当前版本 v{}　·　{} 发布",
            updates::VERSION,
            item.published_at
        );
        if let Some((_, art)) = self.updates.catalogue.game_v2.as_ref()
            && need
        {
            info.push_str(&format!(
                "　·　下载 {}",
                updates::format_bytes(art.total_download_bytes())
            ));
        }

        let mut notes = Vec::new();
        if let Some(job) = &self.updates.verifying {
            notes.push(if job.launch_on_ready {
                "校验通过后将保存进度并打开系统安装器。离开此页后只保留安装包。".into()
            } else {
                "本次校验完成后不会自动安装，届时可再次点击「立即安装」。".into()
            });
        } else if let Some((tag, message)) = &self.updates.apk_note
            && tag == &item.tag
        {
            notes.push(message.clone());
        }
        if let Some(note) = &self.updates.status_note {
            notes.push(note.clone());
        }
        if staged.is_some() && checking.is_none() {
            notes.push(
                "选择「立即安装」将重新校验 APK、保存进度并打开系统安装器。请按系统提示允许安装。"
                    .into(),
            );
            notes.push(
                "选择「稍后安装」会保留已下载版本，下次安装前重新校验，无需重复下载。".into(),
            );
        } else if need && checking.is_none() {
            if let Some((_, art)) = self.updates.catalogue.game_v2.as_ref() {
                notes.push(format!(
                    "需磁盘空间：{}　·　生效时机：确认安装并重启程序后生效",
                    updates::format_bytes(art.disk_required_bytes)
                ));
                notes.push(format!("下载线路：{}", self.settings.update_route.label()));
            }
        }
        if item.notes.is_empty() && !need {
            notes.push("当前游戏无需更新。".into());
        } else if item.notes.is_empty() {
            notes.push("完整更新内容请查看发布页。".into());
        } else {
            notes.extend(item.notes.iter().cloned());
        }

        let footer = if staged.is_some() || checking.is_some() {
            Footer::Pair
        } else if need {
            if self.updates.catalogue.game_v2.is_some() {
                Footer::Triple
            } else {
                Footer::Pair
            }
        } else {
            Footer::None
        };
        let (paper, layout) = self.update_card(f, title, info, footer);
        self.draw_update_notes(f, &notes, layout.card[1]);

        if let Some(percent) = checking {
            self.draw_update_action(f, layout.cancel, Control::InstallLater, "稍后安装", false);
            label_at(
                f,
                "apk_progress",
                format!("校验中 {percent}%"),
                layout.accept,
                18.,
                paper.accent,
                false,
            );
            return;
        }
        if staged.is_some() {
            for (rect, action, caption) in [
                (layout.cancel, Control::InstallLater, "稍后安装"),
                (layout.accept, Control::InstallNow, "立即安装"),
            ] {
                self.draw_update_action(f, rect, action, caption, action == Control::InstallNow);
            }
            return;
        }
        if !need {
            return;
        }
        if self.updates.catalogue.game_v2.is_some() {
            let route_rect = [386., 482., 130., 42.];
            let rfocus = self.update_selected(route_rect, Control::CycleRoute);
            label_at(
                f,
                "game_route",
                "切换线路",
                [386., 491., 130., 28.],
                15.,
                if rfocus { paper.accent } else { paper.muted },
                rfocus,
            );
            self.update_button(route_rect, Control::CycleRoute);
        }
        let dl_caption = if self.updates.catalogue.game_v2.is_some() {
            "立即下载"
        } else {
            "前往下载"
        };
        for (rect, action, caption) in [
            (layout.cancel, Control::Back, "返回"),
            (layout.accept, Control::Download, dl_caption),
        ] {
            self.draw_update_action(f, rect, action, caption, action == Control::Download);
        }
    }

    fn draw_update_notes(&mut self, f: &mut Frame, notes: &[String], card_top: f32) {
        self.draw_notes_in(f, notes, [873., card_top + 112., 20., 158.]);
    }

    fn draw_tab_notes(&mut self, f: &mut Frame, notes: &[String]) {
        // Leave the tab underline and the footer ornament outside the scroll clip.
        self.draw_notes_in(f, notes, [873., 317., 20., 132.]);
    }

    fn draw_notes_in(&mut self, f: &mut Frame, notes: &[String], track: Rect) {
        self.updates.track = track;
        let size = 16. * f.fonts.size_scale(FontTarget::Ui);
        let clip = [400., track[1], 472., track[3]];
        let heights: Vec<_> = notes
            .iter()
            .map(|s| crate::ui::text::lines(s, 444., size) as f32 * size * 1.5)
            .collect();
        let height = heights.iter().sum::<f32>() + 9. * notes.len().saturating_sub(1) as f32;
        let max = (height - clip[3]).max(0.);
        self.updates.max_offset = max;
        self.updates.offset = self.updates.offset.min(max);
        let mut y = clip[1] - self.updates.offset;
        for (i, (note, h)) in notes.iter().zip(heights).enumerate() {
            if y + h > clip[1] && y < clip[1] + clip[3] {
                if y + 9. >= clip[1] && y + 16. < clip[1] + clip[3] {
                    f.rect([406., y + 9., 6., 6.], color([90, 155, 137], 1.));
                    let q = f.quads.last_mut().unwrap();
                    q.pivot = [409., y + 12.];
                    q.rotation = std::f32::consts::FRAC_PI_4;
                }
                f.text(
                    format!("update_note_{i}"),
                    note,
                    [423., y, 444., h + 1.],
                    size,
                    [48, 77, 76, 255],
                );
                let text = f.text.last_mut().unwrap();
                text.clip = Some(clip);
                text.font_size_is_final = true;
            }
            y += h + 9.;
        }
        if max > 0. {
            let thumb = (clip[3] * clip[3] / height).max(15.);
            rounded(
                f,
                [881., clip[1], 5., clip[3]],
                color([39, 100, 86], 0.09),
                2.5,
                0.,
            );
            rounded(
                f,
                [
                    881.,
                    clip[1] + (clip[3] - thumb) * self.updates.offset / max,
                    5.,
                    thumb,
                ],
                color([118, 173, 159], 1.),
                2.5,
                0.,
            );
        }
    }
}
