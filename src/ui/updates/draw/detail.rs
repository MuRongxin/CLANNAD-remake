use super::*;
use std::sync::atomic::Ordering::Relaxed;
use updates::game::Package;

impl Ui {
    fn draw_game_update(&mut self, f: &mut Frame) {
        let release = &self.updates.catalogue[&Kind::Game];
        let bytes = release.package.as_ref().map_or(0, Package::bytes);
        let mut notes = release.notes.clone();
        let mut progress = None;
        let (title, info) = if let Some(job) = &self.updates.game.job {
            let p = &job.progress;
            let received = p.received.load(Relaxed);
            let percent = (received as f32 / bytes.max(1) as f32).min(1.);
            progress = Some(percent);
            let title = if p.cancel.load(Relaxed) {
                "正在暂停…"
            } else if p.unpacking.load(Relaxed) {
                "正在解压并安装"
            } else if p.verifying.load(Relaxed) {
                "正在校验分卷"
            } else {
                "正在下载新版"
            };
            (
                format!("{title} {}", release.tag),
                format!(
                    "{:.1}%　·　{:.1} / {:.1} MB",
                    percent * 100.,
                    received as f64 / 1e6,
                    bytes as f64 / 1e6
                ),
            )
        } else if matches!(release.package, Some(Package::Installed)) {
            notes.insert(
                0,
                "启动新版将关闭当前游戏。原有程序保留，可随时切回。".into(),
            );
            (
                format!("新版 {} 已安装", release.tag),
                format!("独立目录　versions/{}", release.tag),
            )
        } else {
            let mut info = format!(
                "当前 v{}　·　{} 发布",
                updates::VERSION,
                release.published_at
            );
            if bytes > 0 {
                info.push_str(&format!("　·　下载 {:.2} GB", bytes as f64 / 1e9));
                notes.insert(0, "新版将安装到独立目录。当前版本和存档都会保留。".into());
            } else {
                notes.insert(
                    0,
                    "暂时无法验证自动安装包，可前往 GitHub 发布页查看。".into(),
                );
            }
            if let Some(message) = &self.updates.game.message {
                notes.insert(0, message.clone());
            }
            (format!("发现新版本 {}", release.tag), info)
        };
        let (paper, layout) = self.update_card(f, title, info, Footer::Pair);
        if let Some(fraction) = progress {
            self.updates.max_offset = 0.;
            rounded(f, [422., 319., 436., 8.], color(paper.accent, 0.16), 4., 0.);
            if fraction > 0. {
                rounded(
                    f,
                    [422., 319., 436. * fraction, 8.],
                    color(paper.accent, 1.),
                    4.,
                    0.,
                );
            }
            for (i, text) in [
                "可在后台更新，不影响当前游戏。",
                "退出后保留下载进度，可在「检查更新」中继续。",
            ]
            .into_iter()
            .enumerate()
            {
                label_at(
                    f,
                    if i == 0 {
                        "update_background"
                    } else {
                        "update_resume"
                    },
                    text,
                    [404., 362. + i as f32 * 34., 472., 27.],
                    16.,
                    paper.muted,
                    false,
                );
            }
        } else {
            self.draw_update_notes(f, &notes, layout.card[1]);
        }
        for (rect, (action, caption)) in [layout.cancel, layout.accept]
            .into_iter()
            .zip(self.game_actions())
        {
            paper.button(
                f,
                rect,
                caption,
                rect == layout.accept,
                false,
                self.update_selected(rect, action),
            );
            self.update_button(rect, action);
        }
    }

    pub(super) fn draw_update_detail(&mut self, f: &mut Frame, kind: Kind) {
        if kind == Kind::Patch {
            return self.draw_patch_detail(f);
        }
        let item = &self.updates.catalogue[&kind];
        let need = newer(kind, item);
        if cfg!(windows) && kind == Kind::Game && need {
            return self.draw_game_update(f);
        }
        let title = if kind == Kind::Game {
            let label = if need {
                "发现新版本"
            } else {
                "更新记录"
            };
            format!("{label} {}", item.tag)
        } else {
            kind.label().into()
        };
        let current = if kind == Kind::Game {
            format!("当前版本 v{}　·　", updates::VERSION)
        } else {
            match installed(kind) {
                Installed::Dated(date) => format!("当前版本 {}　·　", stamp(date)),
                Installed::Undated => "已安装 · 版本未知　·　".into(),
                Installed::Missing => String::new(),
            }
        };
        let info = format!("{current}{} 发布", item.published_at);
        let notes = if kind != Kind::Game {
            vec![format!("本版共 {} 个 ZIP 文件，合计约 {:.1} GB。",item.parts,item.bytes as f64/1e9),
              "下载同一倍率、同一版本的全部分包，然后在「环境设置 → 显示与画面 → 素材清晰度」中一起选择并导入。".into(),
              "高清素材为可选内容，使用标准画质即可正常游玩。".into()]
        } else if item.notes.is_empty() {
            vec!["当前游戏无需更新。".into()]
        } else {
            item.notes.clone()
        };
        let downloadable = self.can_download(kind);
        let footer = if downloadable {
            Footer::Pair
        } else {
            Footer::None
        };
        let (paper, layout) = self.update_card(f, title, info, footer);
        self.draw_update_notes(f, &notes, layout.card[1]);
        if !downloadable {
            return;
        }
        for (rect, action, caption) in [
            (layout.cancel, Control::Back, "返回"),
            (layout.accept, Control::Download, "前往下载"),
        ] {
            paper.button(
                f,
                rect,
                caption,
                action == Control::Download,
                false,
                self.update_selected(rect, action),
            );
            self.update_button(rect, action);
        }
    }

    pub(super) fn draw_update_notes(&mut self, f: &mut Frame, notes: &[String], card_top: f32) {
        let track = [873., card_top + 112., 20., 158.];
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
