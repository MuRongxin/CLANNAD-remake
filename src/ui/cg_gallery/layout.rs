use super::*;
use crate::render::{CG_THUMBNAILS_TEXTURE, TITLE_WORDMARK_TEXTURE};
use crate::ui::settings_design::{color, line};

pub(super) const RAIL: f32 = 266.;
const SCREEN: Rect = [0., 0., 1280., 720.];

struct Palette {
    ink: [u8; 3],
    soft: [u8; 3],
    paper: [u8; 3],
    accent: [u8; 3],
}
impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                ink: [255, 249, 242],
                soft: [237, 222, 217],
                paper: [31, 25, 34],
                accent: [255, 218, 197],
            }
        } else {
            Self {
                ink: [42, 35, 42],
                soft: [78, 62, 72],
                paper: [253, 250, 246],
                accent: [93, 57, 76],
            }
        }
    }
    fn rule(&self) -> [f32; 4] {
        color(self.ink, 0.23)
    }
}
fn word(f: &mut Frame, id: &str, value: &str, r: Rect, size: f32, ink: [u8; 3]) {
    f.text(id, value, r, size, [ink[0], ink[1], ink[2], 255]);
}
fn hot(buttons: &mut Vec<Button>, rect: Rect, c: Control) {
    buttons.push(Button {
        rect,
        action: Action::Gallery(c),
    });
}
fn fit(r: Rect, size: [f32; 2]) -> Rect {
    let scale = (r[2] / size[0]).min(r[3] / size[1]);
    let w = size[0] * scale;
    let h = size[1] * scale;
    [r[0] + (r[2] - w) * 0.5, r[1] + (r[3] - h) * 0.5, w, h]
}
fn thumb(f: &mut Frame, id: &str, r: Rect, alpha: f32) {
    let tile = ALBUM.pictures[id].tile;
    let rows = ALBUM.pictures.len().div_ceil(12);
    f.image(r, CG_THUMBNAILS_TEXTURE, alpha);
    // Inset half a texel so linear filtering cannot bleed in a neighboring print.
    f.quads.last_mut().unwrap().uv = [
        ((tile % 12 * 128) as f32 + 0.5) / (12. * 128.),
        ((tile / 12 * 72) as f32 + 0.5) / (rows as f32 * 72.),
        127. / (12. * 128.),
        71. / (rows as f32 * 72.),
    ];
}
fn arrow(f: &mut Frame, x: f32, y: f32, dir: f32, ink: [u8; 3]) {
    let c = color(ink, 1.);
    f.rect([x - 8., y - 0.7, 16., 1.4], c);
    // Use the antialiased icon for the arrowhead so its two strokes join cleanly.
    let cx = x + 5.5 * dir;
    f.icon(
        [cx - 10., y - 10., 20., 20.],
        crate::render::UiIcon::ChevronDown,
        c,
    );
    let quad = f.quads.last_mut().unwrap();
    quad.rotation = -dir * std::f32::consts::FRAC_PI_2;
    quad.pivot = [cx, y];
}
fn back_button(f: &mut Frame, buttons: &mut Vec<Button>, p: &Palette, full: bool) {
    arrow(f, 1125., 28., -1., p.ink);
    word(
        f,
        "album.back",
        if full {
            "返回相簿"
        } else {
            "返回特别收录"
        },
        [1145., 16., 125., 32.],
        17.,
        p.ink,
    );
    buttons.push(Button {
        rect: [1100., 3., 175., 50.],
        action: Action::Back,
    });
}

impl State {
    fn image(&self, f: &mut Frame, bounds: Rect) -> Rect {
        let id = self.current().frames[self.shown()];
        let pic = &ALBUM.pictures[id];
        let fade = self.fade as f32 / DISSOLVE as f32;
        if let Some(old) = self
            .previous
            .filter(|_| !self.compare_key && !self.compare_mouse)
        {
            let prev = &ALBUM.pictures[old];
            f.gallery_picture_in(old, prev.texture, bounds, prev.size, 1.);
            f.gallery_picture_in(id, pic.texture, bounds, pic.size, fade)
        } else {
            f.gallery_picture_in(id, pic.texture, bounds, pic.size, 1.)
        }
    }
    fn backdrop(&self, f: &mut Frame, p: &Palette) {
        let shown = self.current().frames[self.shown()];
        if let Some(old) = self
            .previous
            .filter(|_| !self.compare_key && !self.compare_mouse)
        {
            thumb(f, old, SCREEN, 1.);
            thumb(f, shown, SCREEN, self.fade as f32 / DISSOLVE as f32);
        } else {
            thumb(f, shown, SCREEN, 1.);
        }
        f.frost = Some((f.quads.len(), 0, 1.));
        f.rect(SCREEN, color(p.paper, 0.27));
        let t = self.clock as f32 / 1000.;
        for i in 0..12 {
            let n = i as f32;
            let phase = t * (0.12 + 0.013 * n) + n * 2.4;
            let x = (47. + n * 317. + 18. * phase.sin()).rem_euclid(1270.);
            let y = (750. + n * 137. - t * (4. + (i % 4) as f32)).rem_euclid(765.) - 21.;
            let d = 5. + (i % 5) as f32 * 2.;
            f.glow(
                [x - d, y - d, d * 2., d * 2.],
                color([255, 242, 211], 0.28 + 0.18 * phase.cos()),
                false,
            );
            f.glow(
                [x - d * 0.24, y - d * 0.24, d * 0.48, d * 0.48],
                color([255, 255, 241], 0.8),
                false,
            );
        }
    }
    fn strip(&self, f: &mut Frame, buttons: &mut Vec<Button>, p: &Palette, bounds: Rect) {
        let group = self.current();
        let frames = self.visible_frames_of(self.group);
        let n = frames.len();
        if n == 0 {
            return;
        }
        let gap = 5.;
        let width = ((bounds[2] - gap * (n - 1) as f32) / n as f32).min(61.);
        let height = width * 9. / 16.;
        let left = bounds[0] + (bounds[2] - (width + gap) * n as f32 + gap) * 0.5;
        for (i, &raw) in frames.iter().enumerate() {
            let id = group.frames[raw];
            let x = left + i as f32 * (width + gap);
            let y = bounds[1] + (bounds[3] - height) * 0.5;
            let r = [x, y, width, height];
            let active = raw == self.shown();
            if active {
                f.rect(
                    [x - 2., y - 2., width + 4., height + 4.],
                    color(p.accent, 1.),
                );
            }
            thumb(f, id, r, if active { 1. } else { 0.81 });
            if self.seen.contains(id) {
                f.rect(
                    [x + 2., y + height - 4., 5., 2.],
                    color([255, 252, 237], 1.),
                );
            }
            hot(
                buttons,
                [x - 2., bounds[1], width + 4., bounds[3]],
                Control::Frame(raw),
            );
        }
    }
    fn rail(&self, f: &mut Frame, buttons: &mut Vec<Button>, p: &Palette, mouse: (f32, f32)) {
        f.rect([0., 56., RAIL, 664.], color(p.paper, 0.78));
        f.rect([RAIL - 1., 56., 1., 664.], p.rule());
        word(
            f,
            "album.directory",
            "场景目录",
            [19., 70., 130., 34.],
            20.,
            p.ink,
        );
        for (i, delta) in [-1isize, 1].into_iter().enumerate() {
            let x = 193. + i as f32 * 31.;
            let next = self.neighbor_group(delta);
            let tint = color(p.ink, if next.is_some() { 0.90 } else { 0.28 });
            let y = 80.;
            let dy = delta as f32 * 4.;
            line(f, [x + 9., y - dy / 2.], [x + 15., y + dy / 2.], tint);
            line(f, [x + 15., y + dy / 2.], [x + 21., y - dy / 2.], tint);
            if let Some(group) = next {
                hot(buttons, [x, 58., 30., 46.], Control::Group(group));
            }
        }
        let groups = self.visible_groups();
        for (position, row) in groups
            .iter()
            .copied()
            .enumerate()
            .skip(self.offset)
            .take(VISIBLE)
        {
            let g = &ALBUM.groups[row];
            let y = 108. + (position - self.offset) as f32 * 72.;
            let r = [0., y, RAIL - 1., 72.];
            let selected = row == self.group;
            if selected || contains(r, mouse) {
                f.rect(r, color(p.paper, if selected { 0.8 } else { 0.36 }));
                if selected {
                    f.rect([0., y + 4., 3., 64.], color(p.accent, 1.));
                }
            }
            f.rect([14., y, RAIL - 28., 1.], p.rule());
            let first = self
                .visible_frames_of(row)
                .into_iter()
                .next()
                .unwrap_or(0);
            thumb(f, g.frames[first], [16., y + 12., 79., 45.], 1.);
            word(
                f,
                &format!("album.g{row}"),
                g.title,
                [105., y + 10., 155., 28.],
                17.,
                p.ink,
            );
            let seen = g
                .frames
                .iter()
                .filter(|id| self.seen.contains(**id))
                .count();
            word(
                f,
                &format!("album.s{row}"),
                &format!("{} 张  ·  已看 {}", g.frames.len(), seen),
                [106., y + 38., 150., 24.],
                13.,
                p.soft,
            );
            hot(buttons, r, Control::Group(row));
        }
        if !groups.is_empty() {
            let top = 109. + self.offset as f32 / groups.len() as f32 * 576.;
            f.rect(
                [
                    RAIL - 3.,
                    top,
                    2.,
                    576. * VISIBLE as f32 / groups.len() as f32,
                ],
                color(p.ink, 0.42),
            );
        }
        word(
            f,
            "album.seen",
            &format!("剧情已看  {} / {}", self.seen.len(), ALBUM.pictures.len()),
            [20., 691., 235., 24.],
            14.,
            p.soft,
        );
    }
    fn toggles(
        &self,
        f: &mut Frame,
        buttons: &mut Vec<Button>,
        p: &Palette,
        original_available: bool,
    ) {
        let locked = [714., 34., 150., 22.];
        let original = [874., 34., 150., 22.];
        f.rect(locked, color(p.paper, 0.55));
        f.rect(original, color(p.paper, 0.55));
        word(
            f,
            "album.locked",
            if self.show_locked {
                "未解锁：显示"
            } else {
                "未解锁：隐藏"
            },
            [locked[0] + 8., locked[1] + 2., locked[2] - 16., locked[3] - 2.],
            14.,
            p.ink,
        );
        let ink = if original_available { p.ink } else { p.soft };
        word(
            f,
            "album.original",
            if self.original {
                "画面：原版"
            } else {
                "画面：重绘"
            },
            [
                original[0] + 8.,
                original[1] + 2.,
                original[2] - 16.,
                original[3] - 2.,
            ],
            14.,
            ink,
        );
        hot(buttons, locked, Control::ToggleLocked);
        hot(buttons, original, Control::ToggleOriginal);
    }
    fn page(
        &self,
        f: &mut Frame,
        buttons: &mut Vec<Button>,
        p: &Palette,
        mouse: (f32, f32),
        original_available: bool,
    ) {
        f.rect([0., 0., 1280., 56.], color(p.paper, 0.79));
        f.rect([0., 55., 1280., 1.], p.rule());
        f.image([25., 16., 110., 25.], TITLE_WORDMARK_TEXTURE, 0.88);
        let logo = f.quads.last_mut().unwrap();
        logo.overlay_tint = color(p.ink, 1.);
        logo.bottom_overlay_tint = logo.overlay_tint;
        f.rect([151., 14., 1., 29.], p.rule());
        word(
            f,
            "album.name",
            "CG 鉴赏",
            [170., 13., 170., 35.],
            23.,
            p.ink,
        );
        back_button(f, buttons, p, false);
        self.toggles(f, buttons, p, original_available);
        self.rail(f, buttons, p, mouse);
        let frames = self.visible_frames_of(self.group);
        if frames.is_empty() {
            f.rect([295., 622., 958., 77.], color(p.paper, 0.85));
            word(
                f,
                "album.empty",
                "还没有已解锁的 CG",
                [420., 286., 460., 36.],
                24.,
                p.soft,
            );
            word(
                f,
                "album.empty.hint",
                "完成剧情后会自动记录；可在上方切换为显示全部。",
                [340., 330., 640., 28.],
                15.,
                p.soft,
            );
            word(
                f,
                "album.count",
                "差分  00 / 00",
                [1094., 631., 145., 26.],
                16.,
                p.ink,
            );
            return;
        }
        let bounds = [300., 87., 948., 526.];
        let pic = &ALBUM.pictures[self.id()];
        let size = f
            .original_pack
            .as_ref()
            .and_then(|p| p.key(self.id()).and_then(|k| p.size(k)))
            .unwrap_or(pic.size);
        let r = fit(bounds, size);
        f.rect(
            [r[0] - 5., r[1] - 5., r[2] + 10., r[3] + 10.],
            color(p.paper, 0.9),
        );
        self.image(f, bounds);
        hot(buttons, r, Control::Enlarge);
        if contains(r, mouse) {
            let rect = [r[0] + r[2] - 103., r[1] + r[3] - 39., 93., 29.];
            f.rect(rect, color(p.paper, 0.90));
            word(
                f,
                "album.enlarge",
                "查看大图",
                [rect[0] + 12., rect[1] + 3., 83., 25.],
                15.,
                p.ink,
            );
        }
        let g = self.current();
        f.rect([295., 622., 958., 77.], color(p.paper, 0.85));
        word(
            f,
            "album.title",
            g.title,
            [309., 627., 210., 34.],
            22.,
            p.ink,
        );
        word(
            f,
            "album.section",
            g.section,
            [310., 664., 194., 25.],
            15.,
            p.soft,
        );
        self.strip(f, buttons, p, [512., 636., 563., 46.]);
        word(
            f,
            "album.count",
            &format!(
                "差分  {:02} / {:02}",
                self.visible_position().unwrap_or(0) + 1,
                frames.len()
            ),
            [1094., 631., 145., 26.],
            16.,
            p.ink,
        );
        if frames.len() > 1 {
            word(
                f,
                "album.rotate",
                if self.playing {
                    "Ⅱ  暂停轮播"
                } else {
                    "▷  继续轮播"
                },
                [1094., 661., 145., 26.],
                15.,
                p.soft,
            );
            hot(buttons, [1084., 656., 160., 40.], Control::Rotate);
        }
    }
    fn viewer(
        &self,
        f: &mut Frame,
        buttons: &mut Vec<Button>,
        p: &Palette,
        original_available: bool,
    ) {
        if self.clean {
            f.rect(SCREEN, [0., 0., 0., 1.]);
            self.image(f, SCREEN);
            hot(buttons, SCREEN, Control::Clean);
            return;
        }
        let group = self.current();
        let frames = self.visible_frames_of(self.group);
        f.rect([0., 0., 1280., 55.], color(p.paper, 0.83));
        word(
            f,
            "album.full.title",
            group.title,
            [28., 10., 310., 38.],
            24.,
            p.ink,
        );
        word(
            f,
            "album.full.section",
            group.section,
            [343., 16., 320., 30.],
            17.,
            p.soft,
        );
        back_button(f, buttons, p, true);
        self.toggles(f, buttons, p, original_available);
        if frames.is_empty() {
            f.rect([0., 640., 1280., 80.], color(p.paper, 0.83));
            word(
                f,
                "album.full.empty",
                "还没有已解锁的 CG",
                [450., 260., 380., 40.],
                24.,
                p.soft,
            );
            word(
                f,
                "album.full.count",
                "00  /  00",
                [1143., 657., 125., 38.],
                23.,
                p.ink,
            );
            return;
        }
        let r = self.image(f, [73., 63., 1134., 568.]);
        hot(buttons, r, Control::Clean);
        if frames.len() > 1 {
            for (x, d) in [(31., -1), (1247., 1)] {
                f.rect([x - 22., 323., 44., 46.], color(p.paper, 0.66));
                arrow(f, x, 346., d as f32, p.ink);
                hot(buttons, [x - 30., 303., 60., 86.], Control::Step(d));
            }
        }
        f.rect([0., 640., 1280., 80.], color(p.paper, 0.83));
        if frames.len() > 1 {
            let ink = if self.last_frame.is_some() {
                p.ink
            } else {
                p.soft
            };
            word(
                f,
                "album.compare",
                if self.compare_key || self.compare_mouse {
                    "对照中"
                } else {
                    "空格  按住对照"
                },
                [29., 665., 167., 30.],
                16.,
                ink,
            );
        }
        self.strip(f, buttons, p, [207., 648., 862., 55.]);
        word(
            f,
            "album.full.count",
            &format!(
                "{:02}  /  {:02}",
                self.visible_position().unwrap_or(0) + 1,
                frames.len()
            ),
            [1143., 657., 125., 38.],
            23.,
            p.ink,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gallery_typography_follows_ui_settings() {
        let path = std::env::temp_dir().join(format!("gallery-font-{}", std::process::id()));
        let mut state = State::load(&path);
        for full in [false, true] {
            state.full = full;
            let mut fonts = crate::fonts::FontPreferences::default();
            fonts.ui_size = 18;
            let mut frame = Frame::with_fonts(fonts);
            let mut buttons = Vec::new();
            let palette = Palette::new(false);
            if full {
                state.viewer(&mut frame, &mut buttons, &palette, true);
                assert!(frame.text.iter().any(|text| text.id == "album.full.count"));
            } else {
                state.page(&mut frame, &mut buttons, &palette, (-1., -1.), true);
            }
            assert!(!frame.text.is_empty());
            for text in &frame.text {
                assert_eq!(text.font, crate::fonts::FontTarget::Ui);
                assert!((text.effective_size(&frame.fonts) - text.size * 0.9).abs() < 0.001,
                    "{} must follow the UI font preferences", text.id);
            }
        }
    }

    #[test]
    fn empty_hidden_gallery_renders_no_picture_or_viewer_actions() {
        let path = std::env::temp_dir().join(format!(
            "gallery-empty-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut state = State::load(&path);
        state.enter(false);
        for full in [false, true] {
            state.full = full;
            let mut frame = Frame::default();
            let mut buttons = Vec::new();
            let palette = Palette::new(false);
            if full {
                state.viewer(&mut frame, &mut buttons, &palette, true);
                assert!(frame.text.iter().any(|text| text.id == "album.full.empty"));
                assert!(!buttons
                    .iter()
                    .any(|button| matches!(button.action, Action::Gallery(Control::Clean))));
            } else {
                state.page(&mut frame, &mut buttons, &palette, (-1., -1.), true);
                assert!(frame.text.iter().any(|text| text.id == "album.empty"));
                assert!(!buttons.iter().any(|button| matches!(
                    button.action,
                    Action::Gallery(Control::Enlarge | Control::Rotate | Control::Step(_))
                )));
            }
            assert!(buttons
                .iter()
                .any(|button| matches!(button.action, Action::Gallery(Control::ToggleLocked))));
            assert!(buttons
                .iter()
                .any(|button| matches!(button.action, Action::Gallery(Control::ToggleOriginal))));
        }
    }
}
impl Ui {
    pub(in crate::ui) fn draw_cg_gallery(&mut self, f: &mut Frame) {
        let original_available = self.gallery_artwork_available();
        let s = &self.cg_gallery;
        let p = Palette::new(s.current().dark & (1 << s.shown()) != 0);
        if !s.clean {
            if s.has_content() {
                s.backdrop(f, &p);
            } else {
                f.rect(SCREEN, color(p.paper, 1.));
            }
        }
        if s.full {
            s.viewer(f, &mut self.buttons, &p, original_available);
        } else {
            s.page(f, &mut self.buttons, &p, self.cursor, original_available);
        }
    }
}
