use super::super::{
    confirm::paper::label_at,
    menu::portrait_bounds,
    settings_design::{color, line, rounded_all_corners as rounded},
};
use super::*;
use crate::render::{CONFIRM_TEXTURE, EDIT_PREVIEW_TEXTURE, UiIcon};

pub(super) const LINES: usize = 5;
type Rgb = [u8; 3];
const INK: Rgb = [29, 63, 56];
const PINE: Rgb = [45, 103, 85];
const MUTED: Rgb = [68, 100, 90];
const AMBER: Rgb = [135, 76, 21];
const WHITE: Rgb = [255; 3];
const FULL: Rect = [0., 0., 1., 1.];

struct Canvas<'a> {
    f: &'a mut Frame,
    buttons: &'a mut Vec<Button>,
    cursor: (f32, f32),
    focus: Option<Control>,
}
fn shorten(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(n - 1).collect::<String>())
    }
}
fn contain([x, y, w, h]: Rect, [a, b]: [f32; 2]) -> Rect {
    let s = (w / a).min(h / b);
    [x + (w - a * s) * 0.5, y + (h - b * s) * 0.5, a * s, b * s]
}
fn kind(a: Asset) -> &'static str {
    if a.resource.starts_with("CG") {
        "立绘"
    } else if a.resource.starts_with("BG") {
        "背景"
    } else {
        "CG"
    }
}
fn dimensions(a: Asset) -> String {
    format!("{:.0} × {:.0} px", a.size[0], a.size[1])
}

impl Canvas<'_> {
    fn text(&mut self, r: Rect, s: impl Into<String>, size: f32, rgb: Rgb, left: bool) {
        let [x, y, w, h] = r;
        let height = size * 1.55;
        label_at(
            self.f,
            format!("art_{}", self.f.text.len()),
            s,
            [x, y + (h - height) * 0.5, w, height],
            size,
            rgb,
            size > 19.,
        );
        self.f.text.last_mut().unwrap().style.centered = !left;
    }
    fn target(&mut self, r: Rect, c: Control) -> bool {
        self.buttons.push(Button {
            rect: r,
            action: Action::Customize(c),
        });
        self.focus
            .map_or_else(|| contains(r, self.cursor), |f| f == c)
    }
    fn card(&mut self, r: Rect) {
        self.buttons.clear();
        self.buttons.push(Button {
            rect: [0., 0., 1280., 720.],
            action: Action::Back,
        });
        self.buttons.push(Button {
            rect: r,
            action: Action::Ignore,
        });
        let [x, y, w, h] = r;
        for (d, a) in [(12., 0.035), (6., 0.06), (2., 0.08)] {
            rounded(
                self.f,
                [x - d, y + 5. - d, w + 2. * d, h + 2. * d],
                color([13, 44, 35], a),
                5. + d,
                0.,
            );
        }
        rounded(self.f, r, color([253, 250, 244], 0.99), 5., 0.);
        self.f.quads.last_mut().unwrap().bottom_tint = color([237, 244, 236], 0.98);
        rounded(self.f, r, color(WHITE, 0.88), 5., 1.);
    }
    fn btn(&mut self, r: Rect, c: Control, s: &str, primary: bool) {
        let hot = self.target(r, c);
        let fill = if primary {
            if hot { [33, 83, 66] } else { PINE }
        } else if hot {
            [215, 235, 223]
        } else {
            [252, 250, 242]
        };
        rounded(self.f, r, color(fill, 1.), 3., 0.);
        if !primary {
            rounded(self.f, r, color(PINE, 0.48), 3., 1.);
        }
        let ink = if primary { WHITE } else { PINE };
        let mut label = r;
        if matches!(c, Control::Export(false) | Control::Import(false)) {
            let x = r[0] + 17.;
            let y = r[1] + (r[3] - 16.) * 0.5;
            let strokes: &[&[[f32; 2]]] = if primary {
                &[
                    &[[1., 5.], [14., 5.], [10., 1.]],
                    &[[14., 11.], [1., 11.], [5., 15.]],
                ]
            } else {
                &[
                    &[[8., 0.], [8., 10.]],
                    &[[4., 6.], [8., 10.], [12., 6.]],
                    &[[1., 9.], [1., 14.], [15., 14.], [15., 9.]],
                ]
            };
            for stroke in strokes {
                for pair in stroke.windows(2) {
                    let at = |i: usize| [x + pair[i][0], y + pair[i][1]];
                    line(self.f, at(0), at(1), color(ink, 1.));
                }
            }
            label[0] += 36.;
            label[2] -= 48.;
        }
        self.text(label, s, 17., ink, false);
    }
    fn link(&mut self, r: Rect, c: Control, s: &str, active: bool) {
        if self.target(r, c) || active {
            rounded(self.f, r, color(PINE, 0.11), 3., 0.)
        }
        self.text(r, s, 16., PINE, false);
    }
    fn arrow(&mut self, x: f32, y: f32, c: Control, right: bool) {
        let r = [x, y, 35., 40.];
        if self.target(r, c) {
            rounded(self.f, r, color(PINE, 0.11), 3., 0.)
        }
        self.f.icon(
            [x + 8., y + 10., 19., 19.],
            UiIcon::ChevronDown,
            color(INK, 1.),
        );
        let q = self.f.quads.last_mut().unwrap();
        q.pivot = [x + 17.5, y + 19.5];
        q.rotation = std::f32::consts::FRAC_PI_2 * if right { -1. } else { 1. };
    }
    fn heading(&mut self, x: f32, y: f32, s: &str) {
        self.arrow(x + 12., y + 16., Control::Back, false);
        self.text([x + 55., y + 12., 220., 48.], s, 22., INK, true);
    }
    fn image(&mut self, r: Rect, texture: usize, uv: Rect) {
        self.f.image(r, texture, 1.);
        let q = self.f.quads.last_mut().unwrap();
        q.standard_art = true;
        q.uv = uv;
    }
    fn checker(&mut self, [x, y, w, h]: Rect) {
        self.f.rect([x, y, w, h], color([246, 248, 245], 1.));
        let tile = 14.;
        for j in 0..(h / tile).ceil() as usize {
            for i in ((j % 2)..(w / tile).ceil() as usize).step_by(2) {
                let (u, v) = (tile * i as f32, tile * j as f32);
                self.f.rect(
                    [x + u, y + v, tile.min(w - u), tile.min(h - v)],
                    color([231, 237, 233], 1.),
                );
            }
        }
    }
    fn thumb(&mut self, a: Asset, r: Rect, index: usize, selected: bool) {
        let [x, y, w, h] = r;
        let hot = self.target(r, Control::Select(index));
        self.f
            .rect([x - 2., y + 2., w + 4., h + 2.], color(INK, 0.10));
        self.f.rect(r, color(WHITE, 1.));
        let mut dest = [x + 4., y + 4., w - 8., h - 8.];
        let [sw, sh] = a.size;
        let ratio = dest[2] / dest[3];
        let uv = if let Some([sx, sy, bw, bh]) = portrait_bounds(a.resource) {
            let pastel = if index % 2 == 0 {
                [255, 232, 219]
            } else {
                [239, 232, 245]
            };
            self.f.rect(dest, color(pastel, 1.));
            // Frame the face by height. A wider tile must not crop the chin
            // (or even the eyes) on a tall, transparent portrait canvas.
            let h = (bh * 0.62).max(bw * 0.70).min(sh);
            let w = (h * ratio).min(sw);
            dest = contain(dest, [w, h]);
            [
                (sx + bw * 0.5 - w * 0.5).clamp(0., sw - w) / sw,
                (sy + bh * 0.13).clamp(0., (sh - h).max(0.)) / sh,
                w / sw,
                h / sh,
            ]
        } else {
            let w = (sh * ratio / sw).min(1.);
            let h = (sw / ratio / sh).min(1.);
            [(1. - w) * 0.5, (1. - h) * 0.5, w, h]
        };
        self.image(dest, a.texture, uv);
        if custom::changed(a.texture) {
            rounded(
                self.f,
                [x + w - 26., y + 7., 18., 18.],
                color(PINE, 0.95),
                9.,
                0.,
            );
            line(
                self.f,
                [x + w - 22., y + 16.],
                [x + w - 18., y + 19.],
                color(WHITE, 1.),
            );
            line(
                self.f,
                [x + w - 18., y + 19.],
                [x + w - 12., y + 12.],
                color(WHITE, 1.),
            );
        }
        if hot || selected {
            rounded(
                self.f,
                [x - 1., y - 1., w + 2., h + 2.],
                color(PINE, if selected { 1. } else { 0.6 }),
                1.,
                2.,
            );
        }
        if selected {
            self.f
                .rect([x + 4., y + h - 30., 28., 26.], color(INK, 0.72));
            self.f.icon(
                [x + 10., y + h - 25., 16., 16.],
                UiIcon::Search,
                color(WHITE, 1.),
            );
        }
    }
}

impl Editor {
    pub(in crate::ui) fn draw(
        &mut self,
        f: &mut Frame,
        buttons: &mut Vec<Button>,
        cursor: (f32, f32),
        animate: bool,
    ) {
        let (q, t) = (f.quads.len(), f.text.len());
        let mut p = Canvas {
            f,
            buttons,
            cursor,
            focus: self.focus,
        };
        self.slider = None;
        if let Some((status, _)) = &self.job {
            p.card([472., 313., 336., 94.]);
            p.text([484., 321., 312., 78.], *status, 19., INK, false);
            p.buttons.clear();
        } else if self.items.is_empty() {
            p.card([401., 270., 478., 180.]);
            p.text([414., 289., 452., 47.], "美术自定义", 22., INK, false);
            let msg = if self.original {
                "原版画面不提供导出或替换，请先切换到重制画面。"
            } else {
                "当前画面没有可编辑的重制素材。"
            };
            p.text([416., 338., 448., 32.], msg, 16., MUTED, false);
            p.btn([581., 389., 118., 41.], Control::Close, "返回菜单", false);
        } else {
            match self.page {
                Page::Select => self.select(&mut p),
                Page::Inspect(mode) => self.inspect(&mut p, mode),
                Page::Import(batch) => self.import(&mut p, batch),
                Page::Compare => self.compare(&mut p),
                Page::Reset(all) => self.reset(&mut p, all),
            }
        }
        if !self.error.is_empty() {
            let message = shorten(&self.error, 46);
            rounded(
                p.f,
                [245., 641., 790., 48.],
                color([255, 244, 221], 0.99),
                4.,
                0.,
            );
            p.text([254., 641., 772., 48.], message, 16., AMBER, false);
        }
        if animate {
            let ease = |since: Instant, length: f32| {
                1. - (1. - since.elapsed().as_secs_f32() / length)
                    .clamp(0., 1.)
                    .powi(3)
            };
            let opacity = ease(self.opened, 0.24).min(ease(self.changed, 0.16));
            let dy = 9. * (1. - opacity);
            for quad in &mut p.f.quads[q..] {
                quad.rect[1] += dy;
                quad.pivot[1] += dy;
                quad.tint[3] *= opacity;
                quad.bottom_tint[3] *= opacity;
            }
            for text in &mut p.f.text[t..] {
                text.rect[1] += dy;
                text.color[3] = (opacity * text.color[3] as f32) as u8;
            }
            for b in p.buttons.iter_mut().skip(1) {
                b.rect[1] += dy;
            }
            if let Some(r) = &mut self.slider {
                r[1] += dy;
            }
        }
    }
    fn select(&self, p: &mut Canvas) {
        let a = self.items[self.selected];
        let custom = custom::changed(a.texture);
        let extra = if self.items.len() == 1 { 96. } else { 0. };
        let height = 298. + extra + if custom { 48. } else { 0. };
        let y = (720. - height) * 0.5;
        p.card([384., y, 512., height]);
        p.text([412., y + 15., 126., 49.], "美术自定义", 23., INK, true);
        p.image(
            [543., y + 21., 68., 46.],
            CONFIRM_TEXTURE,
            [200. / 384., 0., 134. / 384., 92. / 144.],
        );
        let more = [791., y + 19., 41., 41.];
        if p.target(more, Control::More) || self.more {
            rounded(p.f, more, color(PINE, 0.1), 3., 0.)
        }
        for x in [804., 811., 818.] {
            rounded(p.f, [x, y + 38., 3., 3.], color(MUTED, 1.), 1.5, 0.);
        }
        let close = [835., y + 19., 41., 41.];
        if p.target(close, Control::Close) {
            rounded(p.f, close, color(PINE, 0.1), 3., 0.)
        }
        p.f.icon([844., y + 28., 23., 23.], UiIcon::Close, color(MUTED, 1.));
        let start = self.selected / 3 * 3;
        let n = (self.items.len() - start).min(3);
        let w = (456. - 13. * (n - 1) as f32) / n as f32;
        for i in 0..n {
            p.thumb(
                self.items[start + i],
                [412. + (w + 13.) * i as f32, y + 79., w, 117. + extra],
                start + i,
                self.selected == start + i,
            );
        }
        if self.items.len() > 3 {
            p.arrow(379., y + 117., Control::Step(-1), false);
            p.arrow(866., y + 117., Control::Step(1), true);
        }
        let footer = y + extra;
        p.text(
            [412., footer + 214., 184., 35.],
            shorten(name(a), 8),
            21.,
            INK,
            true,
        );
        p.text(
            [412., footer + 248., 190., 26.],
            format!("{}  ─  {}", kind(a), a.resource),
            14.,
            MUTED,
            true,
        );
        p.btn(
            [607., footer + 224., 125., 43.],
            Control::Export(false),
            "导出图片",
            false,
        );
        p.btn(
            [742., footer + 224., 126., 43.],
            Control::Import(false),
            "替换图片",
            true,
        );
        if custom {
            p.f.rect([412., footer + 284., 456., 1.], color(PINE, 0.2));
            p.text(
                [412., footer + 290., 180., 38.],
                "已自定义",
                16.,
                MUTED,
                true,
            );
            p.link(
                [759., footer + 290., 109., 38.],
                Control::Reset(false),
                "恢复默认",
                false,
            );
        }
        if self.more {
            p.f.begin_overlay();
            let reset = !custom::changes().is_empty();
            p.card([622., y + 63., 210., if reset { 144. } else { 100. }]);
            p.link(
                [630., y + 69., 194., 44.],
                Control::Export(true),
                "导出本场景全部图片",
                false,
            );
            p.link(
                [630., y + 113., 194., 44.],
                Control::Import(true),
                "批量导入",
                false,
            );
            if reset {
                p.link(
                    [630., y + 157., 194., 44.],
                    Control::Reset(true),
                    "全部恢复默认",
                    false,
                );
            }
        }
    }
    fn inspect(&self, p: &mut Canvas, mode: usize) {
        let a = self.items[self.selected];
        p.card([237., 94., 806., 532.]);
        p.heading(237., 94., &shorten(name(a), 9));
        p.text(
            [703., 110., 312., 40.],
            format!("{}    {}", a.resource, dimensions(a)),
            16.,
            MUTED,
            false,
        );
        let area = [262., 167., 756., 384.];
        let portrait = kind(a) == "立绘";
        if mode == 2 {
            p.checker(area);
        } else {
            p.f.rect(area, color([231, 235, 229], 1.));
        }
        if mode == 1 {
            let [x, y, w, _] = contain(area, [1280., 720.]);
            let scale = w / 1280.;
            let end = p.f.frost.map_or(0, |v| v.0);
            for i in 0..end {
                let mut layer = p.f.quads[i].clone();
                if !self.items.iter().any(|a| a.texture == layer.texture) {
                    continue;
                }
                let [l, t, width, height] = layer.rect;
                if width <= 0. || height <= 0. {
                    continue;
                }
                let (l0, t0) = (l.max(0.), t.max(0.));
                let (dw, dh) = ((l + width).min(1280.) - l0, (t + height).min(720.) - t0);
                if dw <= 0. || dh <= 0. {
                    continue;
                }
                let [u, v, uw, vh] = layer.uv;
                layer.rect = [x + l0 * scale, y + t0 * scale, dw * scale, dh * scale];
                layer.uv = [
                    u + (l0 - l) * uw / width,
                    v + (t0 - t) * vh / height,
                    dw * uw / width,
                    dh * vh / height,
                ];
                layer.standard_art = true;
                layer.rotation = 0.;
                p.f.quads.push(layer);
            }
        } else {
            if portrait
                && mode == 0
                && let Some(bg) = self.items.iter().find(|b| b.resource.starts_with("BG"))
            {
                p.image(contain(area, bg.size), bg.texture, FULL);
            }
            p.image(contain(area, a.size), a.texture, FULL);
        }
        if portrait {
            for (i, s) in ["单独查看", "场景预览", "透明底"].iter().enumerate() {
                p.link(
                    [262. + 104. * i as f32, 566., 100., 42.],
                    Control::Inspect(i),
                    s,
                    i == mode,
                );
            }
        }
        p.btn(
            [752., 566., 127., 42.],
            Control::Export(false),
            "导出图片",
            false,
        );
        p.btn(
            [891., 566., 127., 42.],
            Control::Import(false),
            "替换图片",
            true,
        );
    }
    fn import(&self, p: &mut Canvas, batch: bool) {
        let a = self.items[self.selected];
        p.card([376., 212., 528., 296.]);
        p.heading(
            376.,
            212.,
            if batch {
                "批量导入"
            } else {
                "替换图片"
            },
        );
        let info = if batch {
            "将按文件名匹配目录中的所有图片".into()
        } else {
            format!(
                "{}    {}    {}",
                shorten(name(a), 8),
                a.resource,
                dimensions(a)
            )
        };
        p.text([394., 280., 492., 38.], info, 18., INK, false);
        p.text(
            [394., 325., 492., 32.],
            "保留导出时的编号和尺寸，立绘须保留透明背景。",
            16.,
            MUTED,
            false,
        );
        p.text(
            [394., 358., 492., 32.],
            "请把 PNG 或 WebP 放入游戏目录的 art-edit/import。",
            16.,
            MUTED,
            false,
        );
        p.btn([551., 423., 178., 46.], Control::Pick, "读取 SD 卡", true);
    }
    fn reset(&self, p: &mut Canvas, all: bool) {
        p.card([378., 244., 524., 232.]);
        p.heading(
            378.,
            244.,
            if all {
                "全部恢复默认"
            } else {
                "恢复默认"
            },
        );
        let msg = if all {
            format!(
                "将移除所有场景的 {} 张本地替换图片。",
                custom::changes().len()
            )
        } else {
            format!(
                "将移除 {} 在所有场景中的替换图片。",
                self.items[self.selected].resource
            )
        };
        p.text([393., 319., 494., 33.], msg, 17., INK, false);
        p.text(
            [393., 352., 494., 33.],
            "游戏自带图片和 SD 卡导入目录中的文件会保留。",
            16.,
            MUTED,
            false,
        );
        p.btn([615., 409., 105., 42.], Control::Back, "取消", false);
        p.btn([733., 409., 140., 42.], Control::Apply, "确认恢复", true);
    }
    fn compare(&mut self, p: &mut Canvas) {
        let review = self.review.as_ref().unwrap();
        let item = &review.items[self.index];
        let a = item.art;
        let count = review.items.len();
        let unknown = review.skipped.len();
        let other = review.items.iter().filter(|c| !self.here(c.art)).count();
        let selected = self.items[self.selected];
        let different = count == 1 && a.texture != selected.texture;
        let mut notice = if other == 1 && count == 1 {
            format!(
                "{} 不在当前场景，将替换其他场景的「{}」。",
                a.resource,
                shorten(name(a), 8)
            )
        } else if other > 0 {
            format!("有 {other} 个编号不在当前场景，将替换其他场景的素材。")
        } else if different {
            format!(
                "编号与所选图片不同，将替换 {}，保留 {}。",
                a.resource, selected.resource
            )
        } else {
            String::new()
        };
        if unknown > 0 {
            notice.push_str(&format!("已跳过 {unknown} 个未知编号。"));
        }
        let warn = !notice.is_empty();
        if !warn {
            notice = "按编号替换，所有使用这些素材的场景都会同步更新。".into();
        }
        p.card([264., 90., 752., 540.]);
        p.heading(264., 90., "替换预览");
        let pages = if self.details {
            (count + unknown).div_ceil(LINES)
        } else {
            count
        };
        let header = if self.details {
            format!("导入明细    {} / {pages}", self.detail_page + 1)
        } else {
            format!(
                "{} / {count}    {}    {}    {}",
                self.index + 1,
                shorten(name(a), 8),
                a.resource,
                dimensions(a)
            )
        };
        p.text([539., 106., 414., 40.], header, 16., MUTED, false);
        if pages > 1 {
            p.arrow(501., 106., Control::Step(-1), false);
            p.arrow(955., 106., Control::Step(1), true);
        }
        let accent = if warn { AMBER } else { PINE };
        p.f.rect(
            [289., 162., 702., 42.],
            color(
                if warn {
                    [255, 230, 180]
                } else {
                    [209, 232, 219]
                },
                0.47,
            ),
        );
        p.f.rect([289., 162., 2., 42.], color(accent, 0.82));
        p.text([304., 162., 609., 42.], notice, 15., accent, true);
        p.link(
            [915., 164., 72., 38.],
            Control::Details,
            if self.details { "收起" } else { "明细" },
            self.details,
        );
        let area = [289., 218., 702., 331.];
        if self.details {
            for j in 0..LINES {
                let i = self.detail_page * LINES + j;
                if i >= count + unknown {
                    break;
                }
                let y = 218. + j as f32 * 65.;
                let (file, label, rgb) = if let Some(c) = review.items.get(i) {
                    let here = self.here(c.art);
                    (
                        format!(
                            "{}    {}    {}",
                            c.art.resource,
                            name(c.art),
                            dimensions(c.art)
                        ),
                        if here { "当前场景" } else { "其他场景" },
                        if here { PINE } else { AMBER },
                    )
                } else {
                    (
                        shorten(&review.skipped[i - count], 27),
                        "未知编号 · 跳过",
                        MUTED,
                    )
                };
                p.text([305., y, 487., 64.], file, 16., INK, true);
                p.text([803., y, 181., 64.], label, 16., rgb, false);
                p.f.rect([289., y + 64., 702., 1.], color(PINE, 0.18));
            }
        } else {
            p.f.edit_preview = Some(item.preview.clone());
            p.checker(area);
            if self.pair {
                for (i, tex) in [a.texture, EDIT_PREVIEW_TEXTURE].into_iter().enumerate() {
                    let mut r = [289. + 351. * i as f32, 218., 351., 331.];
                    let mut uv = FULL;
                    if kind(a) == "立绘"
                        && let Some([x, _, w, _]) = portrait_bounds(a.resource)
                    {
                        let width = (a.size[1] * r[2] / r[3]).max(w).min(a.size[0]);
                        uv[0] =
                            (x + w * 0.5 - width * 0.5).clamp(0., a.size[0] - width) / a.size[0];
                        uv[2] = width / a.size[0];
                        r = contain(r, [width, a.size[1]]);
                    } else {
                        r = contain(r, a.size)
                    }
                    p.image(r, tex, uv);
                }
                p.f.rect([639., 218., 1., 331.], color(PINE, 0.3));
            } else {
                let r = contain(area, a.size);
                self.slider = Some(r);
                let [x, y, w, h] = r;
                let s = self.split;
                if s > 0. {
                    p.image([x, y, w * s, h], a.texture, [0., 0., s, 1.]);
                }
                if s < 1. {
                    p.image(
                        [x + w * s, y, w * (1. - s), h],
                        EDIT_PREVIEW_TEXTURE,
                        [s, 0., 1. - s, 1.],
                    );
                }
                let mid = x + w * s;
                p.f.rect([mid - 1., y, 2., h], color(WHITE, 1.));
                let knob = [mid - 19., y + h / 2. - 19., 38., 38.];
                rounded(p.f, knob, color(PINE, 0.95), 19., 0.);
                p.text(knob, "↔", 21., WHITE, false);
            }
            for (i, s) in ["替换前", "替换后"].iter().enumerate() {
                let r = [
                    if i == 0 {
                        304.
                    } else if self.pair {
                        655.
                    } else {
                        906.
                    },
                    233.,
                    70.,
                    33.,
                ];
                rounded(p.f, r, color([33, 59, 52], 0.83), 2., 0.);
                p.text(r, *s, 15., WHITE, false);
            }
            p.link(
                [285., 566., 106., 43.],
                Control::Compare,
                if self.pair {
                    "滑动对比"
                } else {
                    "并排对比"
                },
                false,
            );
        }
        p.btn([753., 566., 79., 43.], Control::Back, "取消", false);
        p.btn(
            [845., 566., 146., 43.],
            Control::Apply,
            &format!("确认替换 {count} 张"),
            true,
        );
    }
}
