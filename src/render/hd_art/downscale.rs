//! Separable triangle downsampling with one floating-point scanline. A 4x image
//! must not need a second full-sized float buffer on a memory-constrained phone.
use image::{Rgba, RgbaImage};

fn weights(input: u32, output: u32) -> Vec<Vec<(usize, f32)>> {
    let ratio = input as f32 / output as f32;
    (0..output)
        .map(|position| {
            let center = (position as f32 + 0.5) * ratio;
            let left = (center - ratio).floor().max(0.) as u32;
            let right = ((center + ratio).ceil() as u32).min(input);
            let mut taps: Vec<_> = (left..right)
                .map(|i| {
                    let distance = (i as f32 - (center - 0.5)).abs() / ratio;
                    (i as usize, (1. - distance).max(0.))
                })
                .collect();
            let total: f32 = taps.iter().map(|t| t.1).sum();
            for (_, weight) in &mut taps {
                *weight /= total;
            }
            taps
        })
        .collect()
}

pub(super) fn triangle(input: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let horizontal = weights(input.width(), width);
    let vertical = weights(input.height(), height);
    let stride = input.width() as usize * 4;
    let mut row = vec![[0f32; 4]; input.width() as usize];
    let mut output = RgbaImage::new(width, height);
    for (dst, taps) in output.rows_mut().zip(&vertical) {
        row.fill([0.; 4]);
        for &(y, weight) in taps {
            let src = &input.as_raw()[y * stride..(y + 1) * stride];
            for (acc, pixel) in row.iter_mut().zip(src.chunks_exact(4)) {
                for channel in 0..4 {
                    acc[channel] += f32::from(pixel[channel]) * weight;
                }
            }
        }
        for (pixel, taps) in dst.zip(&horizontal) {
            let mut sum = [0.; 4];
            for &(x, weight) in taps {
                for channel in 0..4 {
                    sum[channel] += row[x][channel] * weight;
                }
            }
            *pixel = Rgba(sum.map(|v| v.round() as u8));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scanlines_match_the_previous_full_buffer_filter() {
        let src = RgbaImage::from_fn(61, 37, |x, y| {
            Rgba([
                (x * y) as u8,
                (x + 5 * y) as u8,
                (7 * x + y) as u8,
                (x * 23 + y * 17) as u8,
            ])
        });
        for (w, h) in [(1, 1), (1, 19), (19, 1), (31, 18), (61, 16), (60, 36)] {
            let expected =
                image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
            assert_eq!(triangle(&src, w, h), expected);
        }
    }
}
