//! Screen geometry shared by drawing and pointer input.
pub const W: f32 = 1280.;
pub const H: f32 = 720.;
/// The 4:3 game stage inside the 16:9 remake canvas.
pub const ORIGINAL_STAGE: [f32; 4] = [(W - H * 4. / 3.) * 0.5, 0., H * 4. / 3., H];

pub fn original_margins([x, y, w, h]: [f32; 4]) -> [[f32; 4]; 4] {
    let [left, top, width, height] = ORIGINAL_STAGE;
    let right = left + width;
    let bottom = top + height;
    [
        [x, y, left - x, h],
        [right, y, x + w - right, h],
        [left, y, width, top - y],
        [left, bottom, width, y + h - bottom],
    ]
}

#[cfg(any(target_os = "android", target_os = "ios"))]
static INSETS: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([0.; 4]);
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn set_insets(insets: [i32; 4]) {
    *INSETS.lock().unwrap() = insets.map(|value| value.max(0) as f32);
}
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn insets() -> [f32; 4] {
    *INSETS.lock().unwrap()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Placement {
    #[default]
    Ui,
    /// UI coordinates, with decorations allowed to reach every screen edge.
    Surface,
    Background,
    /// Proportional scene artwork centered on the full screen.
    Canvas,
    Portrait,
}

#[derive(Clone, Copy, Debug)]
pub struct Transform {
    pub scale: f32,
    pub origin: [f32; 2],
}
impl Transform {
    pub fn point(self, [x, y]: [f32; 2]) -> [f32; 2] {
        [
            self.origin[0] + x * self.scale,
            self.origin[1] + y * self.scale,
        ]
    }
    pub fn inverse(self, [x, y]: [f32; 2]) -> [f32; 2] {
        [
            (x - self.origin[0]) / self.scale,
            (y - self.origin[1]) / self.scale,
        ]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub ui: Transform,
    pub background: Transform,
    pub safe: [f32; 4],
    pub surface: [f32; 2],
    adaptive: bool,
}
impl Layout {
    pub fn new(surface: [f32; 2], safe: [f32; 4], adaptive: bool) -> Self {
        let [width, height] = surface.map(|value| value.max(1.));
        let left = safe[0].clamp(0., width - 1.);
        let top = safe[1].clamp(0., height - 1.);
        let right = (safe[0] + safe[2]).clamp(left + 1., width);
        let bottom = (safe[1] + safe[3]).clamp(top + 1., height);
        let scale = ((right - left) / W).min((bottom - top) / H);
        let ui = Transform {
            scale,
            origin: [
                left + (right - left - W * scale) * 0.5,
                top + (bottom - top - H * scale) * 0.5,
            ],
        };
        let cover = (width / W).max(height / H);
        let background = if adaptive {
            Transform {
                scale: cover,
                origin: [(width - W * cover) * 0.5, (height - H * cover) * 0.5],
            }
        } else {
            ui
        };
        Self {
            ui,
            background,
            safe: [left, top, right - left, bottom - top],
            surface: [width, height],
            adaptive,
        }
    }
    pub fn transform(self, placement: Placement, inset: bool) -> Transform {
        if !self.adaptive || inset {
            return self.ui;
        }
        match placement {
            Placement::Ui | Placement::Surface => self.ui,
            Placement::Background => self.background,
            Placement::Canvas | Placement::Portrait => {
                let scale = (self.surface[0] / W).min(self.surface[1] / H);
                Transform {
                    scale,
                    origin: [
                        (self.surface[0] - W * scale) * 0.5,
                        (self.surface[1] - H * scale)
                            * if placement == Placement::Portrait { 1. } else { 0.5 },
                    ],
                }
            }
        }
    }
    /// Let a whole page use the physical surface for both drawing and input.
    pub fn without_safe_area(self) -> Self {
        let [width, height] = self.surface;
        Self::new(self.surface, [0., 0., width, height], self.adaptive)
    }
    /// The safe screen expressed in the UI's authored coordinates.
    pub fn ui_bounds(self) -> [f32; 4] {
        if !self.adaptive {
            return [0., 0., W, H];
        }
        let [x, y] = self.ui.inverse([self.safe[0], self.safe[1]]);
        [
            x,
            y,
            self.safe[2] / self.ui.scale,
            self.safe[3] / self.ui.scale,
        ]
    }
    pub fn surface_bounds(self) -> [f32; 4] {
        if !self.adaptive {
            return [0., 0., W, H];
        }
        let [x, y] = self.ui.inverse([0., 0.]);
        [
            x,
            y,
            self.surface[0] / self.ui.scale,
            self.surface[1] / self.ui.scale,
        ]
    }
    pub fn canvas_bounds(self) -> [f32; 4] {
        if !self.adaptive {
            return [0., 0., W, H];
        }
        let transform = self.transform(Placement::Canvas, false);
        let [x, y] = transform.inverse([0., 0.]);
        [x, y, self.surface[0] / transform.scale, self.surface[1] / transform.scale]
    }
    #[cfg(any(target_os = "android", target_os = "ios", test))]
    pub fn contains(self, [x, y]: [f32; 2]) -> bool {
        x >= self.safe[0]
            && y >= self.safe[1]
            && x < self.safe[0] + self.safe[2]
            && y < self.safe[1] + self.safe[3]
    }
    pub fn scissor(self, placement: Placement, clip: Option<[f32; 4]>) -> [u32; 4] {
        let mut bounds = if self.adaptive {
            if placement != Placement::Ui && clip.is_none() {
                [0., 0., self.surface[0], self.surface[1]]
            } else {
                self.safe
            }
        } else {
            [
                self.ui.origin[0],
                self.ui.origin[1],
                W * self.ui.scale,
                H * self.ui.scale,
            ]
        };
        if let Some([x, y, w, h]) = clip {
            let [left, top] = self.ui.point([x, y]);
            let [right, bottom] = self.ui.point([x + w, y + h]);
            let end_x = (bounds[0] + bounds[2]).min(right);
            let end_y = (bounds[1] + bounds[3]).min(bottom);
            bounds[0] = bounds[0].max(left);
            bounds[1] = bounds[1].max(top);
            bounds[2] = (end_x - bounds[0]).max(0.);
            bounds[3] = (end_y - bounds[1]).max(0.);
        }
        let left = bounds[0].floor().clamp(0., self.surface[0]) as u32;
        let top = bounds[1].floor().clamp(0., self.surface[1]) as u32;
        let right = (bounds[0] + bounds[2])
            .ceil()
            .clamp(left as f32, self.surface[0]) as u32;
        let bottom = (bounds[1] + bounds[3])
            .ceil()
            .clamp(top as f32, self.surface[1]) as u32;
        [left, top, right - left, bottom - top]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.001, "{a} != {b}");
    }
    #[test]
    fn original_stage_is_centered_and_margins_cover_the_mobile_surface() {
        for [w, h] in [[2400., 1080.], [1920., 1080.], [2560., 1600.], [1600., 1200.]] {
            let layout = Layout::new([w, h], [80., 0., w - 100., h - 16.], true);
            let canvas = layout.transform(Placement::Canvas, false);
            let [x, y, width, height] = ORIGINAL_STAGE;
            let [left, top] = canvas.point([x, y]);
            let [right, bottom] = canvas.point([x + width, y + height]);
            close(left, w - right);
            close(top, h - bottom);
            close((right - left) / (bottom - top), 4. / 3.);
            let bars = original_margins(layout.canvas_bounds());
            let area = bars.iter().map(|r| r[2].max(0.) * r[3].max(0.)).sum::<f32>();
            close((area + width * height) * canvas.scale.powi(2) / (w * h), 1.);
        }
    }
    #[test]
    fn backgrounds_fill_tablets_and_wide_phones_without_stretching() {
        for [w, h] in [
            [2560., 1600.],
            [1600., 1200.],
            [1920., 1080.],
            [2160., 1080.],
            [2400., 1080.],
        ] {
            let layout = Layout::new([w, h], [0., 0., w, h], true);
            let a = layout.background.point([0., 0.]);
            let b = layout.background.point([W, H]);
            assert!(a[0] <= 0.001 && a[1] <= 0.001);
            assert!(b[0] >= w - 0.001 && b[1] >= h - 0.001);
            close((b[0] - a[0]) / (b[1] - a[1]), W / H);
            let portrait = layout.transform(Placement::Portrait, false);
            close(portrait.point([W * 0.5, H])[1], h);
            close(portrait.scale, layout.ui.scale);
        }
    }
    #[test]
    fn controls_avoid_cutouts_and_navigation_and_touch_round_trips() {
        let layout = Layout::new([2400., 1080.], [96., 0., 2256., 1032.], true);
        for p in [[0., 0.], [1280., 720.], [1000., 680.]] {
            let screen = layout.ui.point(p);
            let back = layout.ui.inverse(screen);
            close(back[0], p[0]);
            close(back[1], p[1]);
            assert!(screen[0] >= 96. && screen[0] <= 2352.);
            assert!(screen[1] >= 0. && screen[1] <= 1032.);
        }
        assert!(!layout.contains([30., 500.]));
        assert!(!layout.contains([1200., 1060.]));
        assert_eq!(
            layout.scissor(Placement::Background, None),
            [0, 0, 2400, 1080]
        );
        assert_eq!(layout.scissor(Placement::Ui, None), [96, 0, 2256, 1032]);
    }
    #[test]
    fn full_screen_pages_ignore_insets_for_controls_clips_and_pointer_mapping() {
        for (surface, safe) in [
            ([2400., 1080.], [136., 20., 2138., 997.]),
            ([2560., 1600.], [0., 0., 2560., 1552.]),
            ([1600., 1200.], [48., 24., 1520., 1122.]),
        ] {
            let [w, h] = surface;
            let restricted = Layout::new(surface, safe, true);
            let full = restricted.without_safe_area();
            let plain = Layout::new(surface, [0., 0., w, h], true);
            close(full.ui.scale, plain.ui.scale);
            assert_eq!(full.ui.origin, plain.ui.origin);
            assert_eq!(full.ui_bounds(), plain.ui_bounds());
            assert_eq!(full.surface_bounds(), plain.surface_bounds());
            assert_eq!(full.scissor(Placement::Ui, None), [0, 0, w as u32, h as u32]);
            // Insets must not clip the timeline's own authored viewport, either.
            let viewport = Some([234., 64., 1046., 616.]);
            assert_eq!(full.scissor(Placement::Ui, viewport), plain.scissor(Placement::Ui, viewport));
            for point in [[20., 20.], [1260., 700.], [640., 360.]] {
                let pixel = full.ui.point(point);
                let hit = full.ui.inverse(pixel);
                close(hit[0], point[0]);
                close(hit[1], point[1]);
                assert!(full.contains(pixel));
            }
            let bottom = [w * 0.5, h - 2.];
            assert!(full.contains(bottom));
            // Switching back leaves the original safe layout intact.
            assert!(!restricted.contains(bottom));
            assert!(restricted.ui.origin != full.ui.origin
                || (restricted.ui.scale - full.ui.scale).abs() > 0.001);
        }
        let desktop = Layout::new([1600., 1200.], [0., 0., 1600., 1200.], false);
        let full = desktop.without_safe_area();
        assert_eq!(full.ui.origin, desktop.ui.origin);
        close(full.ui.scale, desktop.ui.scale);
        assert_eq!(full.scissor(Placement::Ui, None), desktop.scissor(Placement::Ui, None));
    }
    #[test]
    fn scene_layers_ignore_cutouts_and_navigation_insets() {
        for (surface, safe) in [
            ([2400., 1080.], [136., 0., 2138., 1080.]),
            ([2400., 1080.], [136., 0., 2264., 1017.]),
            ([2560., 1600.], [0., 0., 2560., 1552.]),
        ] {
            let [w, h] = surface;
            let plain = Layout::new(surface, [0., 0., w, h], true);
            let inset = Layout::new(surface, safe, true);
            for placement in [Placement::Background, Placement::Canvas, Placement::Portrait] {
                let expected = plain.transform(placement, false);
                let actual = inset.transform(placement, false);
                close(actual.scale, expected.scale);
                close(actual.origin[0], expected.origin[0]);
                close(actual.origin[1], expected.origin[1]);
                assert_eq!(inset.scissor(placement, None), [0, 0, w as u32, h as u32]);
                // A scene shown inside a history/preview card must stay in that card.
                close(inset.transform(placement, true).scale, inset.ui.scale);
                assert_eq!(
                    inset.scissor(placement, Some([0., 0., W, H])),
                    inset.scissor(Placement::Ui, Some([0., 0., W, H])),
                );
            }
            close(inset.transform(Placement::Portrait, false).point([W * 0.5, H])[1], h);
            let canvas = inset.canvas_bounds();
            assert_eq!(canvas, plain.canvas_bounds());
            let transform = inset.transform(Placement::Canvas, false);
            let top = transform.point([canvas[0], canvas[1]]);
            let bottom = transform.point([canvas[0] + canvas[2], canvas[1] + canvas[3]]);
            close(top[0], 0.);
            close(top[1], 0.);
            close(bottom[0], w);
            close(bottom[1], h);
        }
    }
    #[test]
    fn inset_previews_and_desktop_keep_the_authored_canvas() {
        let tablet = Layout::new([1600., 1200.], [0., 0., 1600., 1200.], true);
        let inset = tablet.transform(Placement::Background, true);
        close(inset.scale, tablet.ui.scale);
        assert_eq!(
            tablet.scissor(Placement::Background, Some([0., 0., W, H])),
            [0, 150, 1600, 900]
        );
        let desktop = Layout::new([1600., 1200.], [0., 0., 1600., 1200.], false);
        assert_eq!(desktop.ui_bounds(), [0., 0., W, H]);
        assert_eq!(
            desktop.scissor(Placement::Background, None),
            [0, 150, 1600, 900]
        );
    }
    #[test]
    fn reading_controls_stay_on_the_safe_bottom_edge() {
        for [w, h] in [[2560., 1600.], [1600., 1200.], [2400., 1080.]] {
            let layout = Layout::new([w, h], [0., 0., w, h - 54.], true);
            let bounds = layout.ui_bounds();
            let offset = bounds[1] + bounds[3] - H;
            let bottom = layout.ui.point([1200., H + offset]);
            close(bottom[1], h - 54.);
            let center = [1158., 704. + offset];
            let screen = layout.ui.point(center);
            assert!(layout.contains(screen));
            let hit = layout.ui.inverse(screen);
            close(hit[0], center[0]);
            close(hit[1], center[1]);
        }
    }
    #[test]
    fn surface_panels_cover_tablets_and_phones_including_navigation() {
        for [w, h] in [[2560., 1600.], [1600., 1200.], [2400., 1080.]] {
            let layout = Layout::new([w, h], [48., 0., w - 48., h - 54.], true);
            let [x, y, width, height] = layout.surface_bounds();
            let transform = layout.transform(Placement::Surface, false);
            let top = transform.point([x, y]);
            let bottom = transform.point([x + width, y + height]);
            close(top[0], 0.);
            close(top[1], 0.);
            close(bottom[0], w);
            close(bottom[1], h);
            assert_eq!(
                layout.scissor(Placement::Surface, None),
                [0, 0, w as u32, h as u32]
            );
            assert_eq!(
                layout.transform(Placement::Surface, true).scale,
                layout.ui.scale
            );
        }
        let desktop = Layout::new([1600., 1200.], [0., 0., 1600., 1200.], false);
        assert_eq!(desktop.surface_bounds(), [0., 0., W, H]);
        assert_eq!(
            desktop.scissor(Placement::Surface, None),
            [0, 150, 1600, 900]
        );
    }
}
