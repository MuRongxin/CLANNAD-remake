//! Preserve the album's central composition while its perimeter reaches past UI insets.
type Rect = [f32; 4];
const ART: Rect = [0., 28., 1280., 720.];
const CENTER: Rect = [80., 90., 1120., 540.];

pub(super) fn paper_patches([left, top, width, height]: Rect) -> Vec<(Rect, Rect)> {
    let source_x = [ART[0], CENTER[0], CENTER[0] + CENTER[2], ART[0] + ART[2]];
    let source_y = [ART[1], CENTER[1], CENTER[1] + CENTER[3], ART[1] + ART[3]];
    // Preserve the authored paper margin, including the shadow below y=720.
    let target_x = [left, source_x[1], source_x[2], left + width];
    let target_y = [
        top + ART[1],
        source_y[1],
        source_y[2],
        top + height + ART[1],
    ];
    let mut patches = Vec::with_capacity(9);
    for row in 0..3 {
        for column in 0..3 {
            patches.push((
                [
                    target_x[column],
                    target_y[row],
                    target_x[column + 1] - target_x[column],
                    target_y[row + 1] - target_y[row],
                ],
                [
                    (source_x[column] - ART[0]) / ART[2],
                    (source_y[row] - ART[1]) / ART[3],
                    (source_x[column + 1] - source_x[column]) / ART[2],
                    (source_y[row + 1] - source_y[row]) / ART[3],
                ],
            ));
        }
    }
    patches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.001, "{a} != {b}");
    }

    #[test]
    fn original_canvas_keeps_every_texture_coordinate_in_place() {
        let patches = paper_patches([0., 0., 1280., 720.]);
        for (rect, uv) in patches {
            close(rect[0], ART[0] + uv[0] * ART[2]);
            close(rect[1], ART[1] + uv[1] * ART[3]);
            close(rect[2], uv[2] * ART[2]);
            close(rect[3], uv[3] * ART[3]);
        }
    }

    #[test]
    fn outer_paper_expands_without_moving_the_content_or_leaving_seams() {
        let normal = paper_patches([0., 0., 1280., 720.]);
        let expanded = paper_patches([-100., -70., 1490., 910.]);
        assert_eq!(expanded[4], normal[4]);
        assert_eq!(expanded[4].0, CENTER);
        close(expanded[0].0[0], -100.);
        close(expanded[0].0[1], -42.);
        close(expanded[8].0[0] + expanded[8].0[2], 1390.);
        close(expanded[8].0[1] + expanded[8].0[3], 868.);
        for row in 0..3 {
            for column in 0..3 {
                let (rect, uv) = expanded[row * 3 + column];
                assert!(rect[2] > 0. && rect[3] > 0.);
                assert!(uv[0] >= 0. && uv[1] >= 0.);
                assert!(uv[0] + uv[2] <= 1.001 && uv[1] + uv[3] <= 1.001);
                if column < 2 {
                    let (next, next_uv) = expanded[row * 3 + column + 1];
                    close(rect[0] + rect[2], next[0]);
                    close(uv[0] + uv[2], next_uv[0]);
                }
                if row < 2 {
                    let (next, next_uv) = expanded[(row + 1) * 3 + column];
                    close(rect[1] + rect[3], next[1]);
                    close(uv[1] + uv[3], next_uv[1]);
                }
            }
        }
    }
}
