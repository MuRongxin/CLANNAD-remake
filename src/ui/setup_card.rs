use crate::render::{Frame, Rect, TextStyle};

pub(super) fn paper_card(frame: &mut Frame, y: f32, height: f32) {
    frame.begin_overlay();
    frame.rect([0., 0., 1280., 720.], [0.07, 0.20, 0.16, 0.06]);
    // A few translucent expanded rectangles give the card its quiet paper shadow.
    for (spread, alpha) in [(18., 0.018), (12., 0.025), (7., 0.035), (3., 0.045)] {
        frame.rect(
            [
                230. - spread,
                y + 8. - spread,
                820. + spread * 2.,
                height + spread * 2.,
            ],
            [0.12, 0.22, 0.17, alpha],
        );
        frame.quads.last_mut().unwrap().rounding = [3. + spread, 0.];
    }
    frame.rect([230., y, 820., height], [1., 1., 1., 1.]);
    frame.quads.last_mut().unwrap().rounding = [3., 0.];
    // The notch is drawn in the card's white, with no image or duplicated asset.
    frame.rect([256., y - 9., 22., 65.], [0.247, 0.424, 0.318, 1.]);
    frame.rect([259.2, y + 49., 15.6, 15.6], [1., 1., 1., 1.]);
    let notch = frame.quads.last_mut().unwrap();
    notch.rotation = std::f32::consts::FRAC_PI_4;
    notch.pivot = [267., y + 56.8];
}
pub(super) fn outline(frame: &mut Frame, r: Rect, c: [u8; 4]) {
    let c = c.map(|v| v as f32 / 255.);
    for rect in [
        [r[0], r[1], r[2], 1.],
        [r[0], r[1] + r[3] - 1., r[2], 1.],
        [r[0], r[1], 1., r[3]],
        [r[0] + r[2] - 1., r[1], 1., r[3]],
    ] {
        frame.rect(rect, c);
    }
}
pub(super) fn text(
    frame: &mut Frame,
    id: &str,
    value: &str,
    rect: Rect,
    size: f32,
    color: [u8; 4],
    heading: bool,
) {
    frame.styled_text(
        id,
        value,
        rect,
        size,
        color,
        TextStyle {
            weight: if heading {
                glyphon::Weight::SEMIBOLD
            } else {
                glyphon::Weight::NORMAL
            },
            ..Default::default()
        },
    );
    frame.text.last_mut().unwrap().set_fixed_font(if heading {
        "Noto Serif CJK SC"
    } else {
        "Noto Sans CJK SC"
    });
}
