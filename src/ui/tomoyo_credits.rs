//! SEEN6000. The score's BGM14 clock also survives a paused window or a reload.
use super::Frame;

fn layer(frame: &mut Frame, id: &str, opacity: f32) {
    if opacity > 0.
        && let Some(art) = clannad_remake::assets::art(id)
    {
        frame.image(art.sprite_rect, art.texture, opacity);
    }
}

fn fade(t: u64, start: u64, duration: u64) -> f32 {
    (t.saturating_sub(start) as f32 / duration as f32).min(1.)
}

pub(super) fn draw(frame: &mut Frame, t: u64) {
    frame.rect([0., 0., 1280., 720.], [1.; 4]);
    // Consecutive illustrations dissolve into one another, then into white.
    for (start, end, tail, first_fade, images) in [
        (
            42000,
            68000,
            2000,
            2000,
            &[
                (42000, "X_EV01A"),
                (48500, "X_EV01B"),
                (55000, "X_EV01C"),
                (61500, "X_EV01D"),
            ][..],
        ),
        (
            71500,
            95000,
            2500,
            2000,
            &[
                (71500, "X_EV02"),
                (76000, "X_EV03"),
                (83000, "X_EV04"),
                (90000, "X_EV05"),
            ][..],
        ),
        (126000, 141000, 3000, 2000, &[(126000, "X_EV06")][..]),
        (174000, 177000, 3000, 2000, &[(174000, "X_EV07")][..]),
        (180500, 206000, 7000, 5000, &[(180500, "X_EV08")][..]),
    ] {
        if t >= start && t < end + tail {
            for &(at, name) in images {
                layer(frame, name, fade(t, at, first_fade));
            }
            if t > end {
                frame.rect([0., 0., 1280., 720.], [1., 1., 1., fade(t, end, tail)]);
            }
        }
    }
    // All four KUMA gan files run seven consecutive 200 ms frames.
    for (bear, start, end, enter, exit) in [
        (1, 13000, 38500, 5000, 2500),
        (4, 98000, 123000, 3000, 2500),
        (2, 144000, 156500, 3000, 2000),
        (3, 156500, 172000, 2000, 2000),
    ] {
        if t >= start && t < end + exit {
            let cut = ((t - start) / 200) % 7;
            layer(
                frame,
                &format!("X_KUMA{bear:02}_{cut}"),
                fade(t, start, enter) * (1. - fade(t, end, exit)),
            );
        }
    }
    // The name plates are transparent and already contain their original layout.
    for (i, (start, end, duration)) in [
        (19000, 22000, 1500),
        (24000, 27000, 1500),
        (29000, 32000, 1500),
        (34000, 37000, 1500),
        (44000, 46500, 1500),
        (50500, 53000, 1500),
        (57000, 59500, 1500),
        (63500, 66000, 1500),
        (74000, 79000, 2000),
        (81000, 86000, 2000),
        (88000, 93000, 2000),
        (103000, 107500, 2000),
        (109500, 114000, 2000),
        (116000, 120500, 2000),
        (128000, 132000, 2000),
        (135000, 139000, 2000),
        (147000, 150000, 1500),
        (152000, 154500, 1500),
        (158500, 161000, 1500),
        (163000, 165500, 1500),
        (167500, 170000, 1500),
        (215000, 219000, 1500),
    ]
    .into_iter()
    .enumerate()
    {
        if t >= start && t < end + 2500 {
            let exit = if i == 21 { 2500 } else { duration };
            layer(
                frame,
                &format!("X_MOJI{:02}", i + 1),
                fade(t, start, duration) * (1. - fade(t, end, exit)),
            );
        }
    }
}
