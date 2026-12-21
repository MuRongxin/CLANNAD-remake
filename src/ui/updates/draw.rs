use super::{Control, Installed, Kind, Pane, Ui, installed, newer, patch, updates};
use crate::fonts::FontTarget;
use crate::ui::{
    Action, Button, Frame, Rect, TextStyle,
    confirm::{
        Layout,
        paper::{Paper, label_at},
    },
    contains,
    settings_design::{ACCENT, INK, MUTED, color, line, rounded_all_corners as rounded},
};
use glyphon::Weight;
use std::time::Instant;

pub(super) const ENTRY: Rect = [788., 624., 184., 38.];
pub(super) const TRACK: Rect = [873., 282., 20., 158.];
const SCREEN: Rect = [0., 0., 1280., 720.];

fn stamp(day: u32) -> String {
    format!("{}.{:02}.{:02}", day / 10000, day / 100 % 100, day % 100)
}
fn dot(f: &mut Frame, x: f32, y: f32) {
    rounded(
        f,
        [x - 4.5, y - 4.5, 9., 9.],
        color([255, 254, 240], 1.),
        4.5,
        0.,
    );
    rounded(
        f,
        [x - 3., y - 3., 6., 6.],
        color([224, 111, 104], 1.),
        3.,
        0.,
    );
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
        if self.pending_update().is_some() {
            dot(f, 962., 632. - lift)
        }
        self.update_button(ENTRY, Control::Check);
    }

    pub(in crate::ui) fn draw_update_hint(&mut self, f: &mut Frame) {
        let Some(kind) = self.pending_update() else {
            self.updates.hint_since = None;
            return;
        };
        let tag = &self.updates.catalogue[&kind].tag;
        let label = if kind == Kind::Game {
            format!("发现新版本 {tag}")
        } else {
            format!("{}有更新", kind.label())
        };
        let (last, since) = self
            .updates
            .hint_since
            .get_or_insert_with(|| (kind, Instant::now()));
        if *last != kind {
            *last = kind;
            *since = Instant::now()
        }
        let t = if self.settings.no_window_animation {
            1.
        } else {
            (since.elapsed().as_secs_f32() / 0.45).min(1.)
        };
        let x = 942. + 338. * (1. - t).powi(3);
        let button = [x + 54., 644., 284., 46.];
        let hover = self.updates.hint_focus || contains(button, self.cursor);
        let ink = color([32, 88, 75], 1.);
        let white = color([255, 254, 242], if hover { 1. } else { 0.92 });
        f.horizontal_gradient([x, 644., 94., 46.], color([255, 254, 242], 0.), white);
        f.horizontal_gradient(
            [x + 94., 644., 244., 46.],
            white,
            color([239, 251, 234], 0.94),
        );
        for y in [644., 689.] {
            f.horizontal_gradient(
                [x + 48., y, 290., 1.],
                color([91, 147, 126], 0.),
                color([91, 147, 126], 0.54),
            );
        }
        let left = x + 76.;
        rounded(f, [left, 659., 21., 15.], ink, 2., 1.4);
        for sign in [-1., 1.] {
            line(f, [left + 10., 668.], [left + 10. + sign * 10., 660.], ink);
            line(
                f,
                [left + 10. + sign * 10., 673.],
                [left + 10. + sign * 4., 665.],
                ink,
            );
            let ax = x + if hover { 310. } else { 306. };
            line(f, [ax, 666.], [ax - 5., 666. + sign * 5.], ink);
        }
        dot(f, left + 20., 659.);
        label_at(
            f,
            "update_hint",
            label,
            [x + 100., 653., 197., 29.],
            18.,
            [32, 88, 75],
            true,
        );
        self.update_button(button, Control::Details(kind));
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

    fn draw_update_menu(&mut self, f: &mut Frame) {
        let busy = self.updates.request.is_some();
        let failed = self.updates.failed;
        let rows = self.updates.catalogue.len()
            + usize::from(!self.updates.catalogue.contains_key(&Kind::Patch))
            + usize::from(busy || failed);
        let h = 57. + 45. * rows as f32;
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
        let auto = [622., y + 6., 335., 41.];
        if self.update_selected(auto, Control::Auto) {
            rounded(f, auto, color([60, 145, 103], 0.09), 6., 0.);
        }
        f.styled_text(
            "auto_update_label",
            "自动检查更新",
            [627., y + 15., 212., 27.],
            16.,
            INK,
            TextStyle {
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        self.labeled_settings_toggle(
            f,
            "auto_update_switch",
            [910., y + 6., 42., 40.],
            "",
            self.settings.updates.auto,
            Action::Update(Control::Auto),
        );
        self.update_button(auto, Control::Auto);
        let mut top = y + 51.;
        for kind in Kind::ALL {
            let (need, status) = if kind == Kind::Patch {
                let revision = patch::revision();
                let latest = self.updates.catalogue.get(&kind).filter(|r| newer(kind, r));
                if self.updates.patch_job.is_some() {
                    (true, "更新中…".into())
                } else if let Some(item) = latest {
                    let verb = if self.settings.updates.ignored(kind, &item.tag) {
                        "已忽略"
                    } else {
                        "可更新至"
                    };
                    (true, format!("{verb} 第 {} 版", item.revision().unwrap()))
                } else if patch::image_count() > 0 {
                    (false, format!("已导入 {} 张图片", patch::image_count()))
                } else if revision > 0 {
                    (false, format!("第 {revision} 版"))
                } else {
                    (false, "内置版".into())
                }
            } else {
                let Some(item) = self.updates.catalogue.get(&kind) else {
                    continue;
                };
                let need = newer(kind, item);
                let status = if need {
                    let verb = if self.settings.updates.ignored(kind, &item.tag) {
                        "已忽略"
                    } else {
                        "可更新至"
                    };
                    format!(
                        "{verb} {}",
                        item.pack_date()
                            .map(stamp)
                            .unwrap_or_else(|| item.tag.clone())
                    )
                } else if kind == Kind::Game {
                    if item.tag == format!("v{}", updates::VERSION) {
                        "已是最新版本"
                    } else {
                        "本地版本较新"
                    }
                    .to_string()
                } else {
                    match installed(kind) {
                        Installed::Missing => "未安装".to_string(),
                        Installed::Undated => "已安装 · 版本未知".to_string(),
                        Installed::Dated(date) => format!("已安装 {}", stamp(date)),
                    }
                };
                (need, status)
            };
            let rect = [621., top, 338., 45.];
            let action = Control::Details(kind);
            f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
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
            f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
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
        need: bool,
    ) -> (Paper, Layout) {
        let paper = Paper::new(false);
        let layout = Layout {
            card: [365., 170., 550., 380.],
            cancel: [if need { 558. } else { 487. }, 482., 146., 42.],
            accept: [if need { 731. } else { 649. }, 482., 146., 42.],
        };
        f.rect(SCREEN, color([18, 36, 30], 0.34));
        paper.draw(f, &layout);
        self.buttons.push(Button {
            rect: layout.card,
            action: Action::Ignore,
        });
        let close = [854., 178., 50., 50.];
        if self.update_selected(close, Control::Close) {
            rounded(f, close, color(paper.accent, 0.10), 18., 0.);
        }
        for s in [-1., 1.] {
            line(
                f,
                [873., 203. + s * 6.],
                [885., 203. - s * 6.],
                color(paper.muted, 1.),
            )
        }
        self.update_button(close, Control::Close);
        label_at(
            f,
            "update_subject",
            title,
            [402., 194., 476., 43.],
            27.,
            paper.ink,
            true,
        );
        label_at(
            f,
            "update_date",
            info,
            [393., 243., 494., 26.],
            15.,
            paper.muted,
            false,
        );
        (paper, layout)
    }

    fn draw_patch_detail(&mut self, f: &mut Frame) {
        use std::sync::atomic::Ordering;
        let revision = patch::revision();
        let version = if revision == 0 {
            "内置版".into()
        } else {
            format!("第 {revision} 版")
        };
        let latest = self
            .updates
            .catalogue
            .get(&Kind::Patch)
            .filter(|r| newer(Kind::Patch, r));
        let ignored =
            latest.is_some_and(|item| self.settings.updates.ignored(Kind::Patch, &item.tag));
        let need = latest.is_some();
        let fallback = self.updates.patch_fallback();
        let mut info = format!("游戏 v{}　·　{version}", updates::VERSION);
        let images = patch::image_count();
        if images > 0 {
            info.push_str(&format!("　·　本地 {images} 张"));
        }
        let mut notes = Vec::new();
        if let Some(message) = &self.updates.patch_message {
            notes.push(message.clone());
        }
        let mut progress = None;
        let title = if let Some(job) = &self.updates.patch_job {
            let phase = if job.progress.cancel.load(Ordering::Relaxed) {
                "正在取消"
            } else if job.progress.validating.load(Ordering::Relaxed) {
                "正在校验图片"
            } else if job.online && job.progress.direct.load(Ordering::Relaxed) {
                "GitHub 直连下载"
            } else if job.online {
                "GH-Proxy 加速下载"
            } else {
                "正在导入美术文件"
            };
            let percent = job.progress.percent.load(Ordering::Relaxed);
            progress = Some(percent);
            if job.online && job.progress.direct.load(Ordering::Relaxed) {
                notes.push("加速线路不可用，已切换到 GitHub 重新下载。".into());
            }
            notes.push("可以关闭弹窗，更新完成后会自动应用。".into());
            format!("{phase}　{percent}%")
        } else if fallback {
            if let Some(item) = latest {
                if notes.is_empty() {
                    notes.push("加速和直连均失败，请前往 GitHub 下载美术包。".into());
                }
                notes.push(format!("请选择 clannad-remake-{}.zip。", item.tag));
            } else {
                notes.push("暂时无法检查更新，可前往 GitHub 查看适用的美术包。".into());
            }
            notes.push("下载后点击「本地导入」选择 ZIP，无需解压。".into());
            "手动更新美术".to_string()
        } else if let Some(item) = latest {
            info.push_str(&format!("　·　{:.1} MB", item.bytes as f64 / 1e6));
            notes.push("优先通过 GH-Proxy 下载，失败后自动直连 GitHub。".into());
            notes.extend(item.notes.iter().cloned());
            if item.notes.is_empty() {
                notes.push("仅替换有改动的立绘、CG 和背景，更新后立即生效。".into());
            }
            format!("美术更新 · 第 {} 版", item.revision().unwrap())
        } else {
            if self.updates.failed {
                notes.push("暂时无法连接更新服务，仍可从本地导入。".into());
            } else if self.updates.request.is_some() {
                notes.push("正在检查可用的美术更新…".into());
            } else if notes.is_empty() {
                notes.push("当前游戏版本暂无新的美术更新。".into());
            }
            "美术更新".to_string()
        };
        if progress.is_none() && (!fallback || !need) {
            notes.push("可导入单张或多张 PNG、WebP，也可选择一个 ZIP。".into());
            notes.push("图片请保留原编号和尺寸，例如 CGNG10.png。".into());
        }
        let (paper, layout) = self.update_card(f, title, info, fallback && need);
        self.draw_update_notes(f, &notes);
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
                (layout.cancel, Control::CancelPatch, "取消更新"),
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
                (layout.cancel, Control::ImportPatch, "本地导入"),
                (layout.accept, Control::PatchRelease, "前往 GitHub"),
            ]
        } else if need {
            for (x, action, caption) in [
                (
                    390.,
                    Control::Ignore,
                    if ignored {
                        "恢复提醒"
                    } else {
                        "忽略此版"
                    },
                ),
                (493., Control::Later, "稍后提醒"),
            ] {
                let rect = [x, 482., 99., 42.];
                let focused = self.update_selected(rect, action);
                label_at(
                    f,
                    if action == Control::Ignore {
                        "patch_ignore"
                    } else {
                        "patch_later"
                    },
                    caption,
                    [x, 491., 99., 28.],
                    15.,
                    if focused { paper.accent } else { paper.muted },
                    focused,
                );
                self.update_button(rect, action);
            }
            [
                ([605., 482., 128., 42.], Control::ImportPatch, "本地导入"),
                ([745., 482., 135., 42.], Control::Download, "立即更新"),
            ]
        } else {
            [
                (layout.cancel, Control::ImportPatch, "本地导入"),
                (layout.accept, Control::Close, "完成"),
            ]
        };
        for (rect, action, caption) in buttons {
            paper.button(
                f,
                rect,
                caption,
                matches!(
                    action,
                    Control::Download | Control::PatchRelease | Control::Close
                ),
                false,
                self.update_selected(rect, action),
            );
            self.update_button(rect, action);
        }
    }

    fn draw_update_detail(&mut self, f: &mut Frame, kind: Kind) {
        if kind == Kind::Patch {
            return self.draw_patch_detail(f);
        }
        let item = &self.updates.catalogue[&kind];
        let need = newer(kind, item);
        let ignored = self.settings.updates.ignored(kind, &item.tag);
        let title = if kind == Kind::Game {
            format!(
                "{} {}",
                if need {
                    "发现新版本"
                } else {
                    "更新记录"
                },
                item.tag
            )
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
              "下载同一倍率、同一版本的全部分包，然后在「环境设置 → 显示与画面 → 高清素材」中一起选择并导入。".into(),
              "高清素材为可选内容，使用标准画质即可正常游玩。".into()]
        } else if item.notes.is_empty() {
            vec!["完整更新内容请查看发布页。".into()]
        } else {
            item.notes.clone()
        };
        let (paper, layout) = self.update_card(f, title, info, need);
        self.draw_update_notes(f, &notes);
        if need {
            let rect = [403., 482., 128., 42.];
            let focus = self.update_selected(rect, Control::Ignore);
            label_at(
                f,
                "update_ignore",
                if ignored {
                    "恢复提醒"
                } else {
                    "忽略此版本"
                },
                [403., 491., 128., 28.],
                16.,
                paper.muted,
                focus,
            );
            self.update_button(rect, Control::Ignore);
        }
        for (rect, action, caption) in [
            (
                layout.cancel,
                Control::Later,
                if need { "稍后提醒" } else { "返回" },
            ),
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

    fn draw_update_notes(&mut self, f: &mut Frame, notes: &[String]) {
        let size = 16. * f.fonts.size_scale(FontTarget::Ui);
        let clip = [400., TRACK[1], 472., TRACK[3]];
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
