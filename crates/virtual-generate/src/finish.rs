//! The last steps over a finished picture: mirrored wedges, glow, and the
//! conversion to the bytes a deck takes.

use std::f32::consts::{PI, TAU};

use crate::parallel::rows;
use crate::picture::Picture;

/// Glow is soft, so it is worked out on a picture this many times smaller.
const GLOW_SHRINK: usize = 4;

#[derive(Default)]
pub(crate) struct Finish {
    mirrored: Vec<[f32; 3]>,
    /// Where each pixel of the mirrored picture looks, and for what.
    lookup: Vec<[f32; 2]>,
    lookup_key: Option<([usize; 2], u32)>,
    glow: Vec<[f32; 3]>,
    scratch: Vec<[f32; 3]>,
}

impl Finish {
    pub fn run(&mut self, frame: &Picture, picture: &[[f32; 3]], out: &mut [u8]) {
        let extent = frame.extent.map(|side| side as usize);
        let wedges = frame.wedges;
        if wedges > 1 {
            self.mirror(extent, wedges, picture);
        }
        let picture = if wedges > 1 { &self.mirrored } else { picture };
        let transparent = frame.transparent;
        let width = extent[0];
        if frame.glow <= 0.0 {
            rows(out, width * 4, |first, bytes| {
                let pixels = &picture[first * width..];
                for (pixel, rgba) in pixels.iter().zip(bytes.chunks_exact_mut(4)) {
                    tone_map(*pixel, rgba, transparent);
                }
            });
            return;
        }
        let small = extent.map(|side| side.div_ceil(GLOW_SHRINK));
        blur(picture, extent, small, &mut self.glow, &mut self.scratch);
        let strength = frame.glow * 1.6;
        let glow = &self.glow;
        let along = |index: usize, count: usize| {
            let at = ((index as f32 + 0.5) / GLOW_SHRINK as f32 - 0.5).max(0.0);
            let low = (at as usize).min(count - 1);
            (low, (low + 1).min(count - 1), at - low as f32)
        };
        let across: Vec<_> = (0..width).map(|x| along(x, small[0])).collect();
        rows(out, width * 4, |first, bytes| {
            for (offset, line) in bytes.chunks_exact_mut(width * 4).enumerate() {
                let y = first + offset;
                let (top, bottom, down) = along(y, small[1]);
                let top = &glow[top * small[0]..][..small[0]];
                let bottom = &glow[bottom * small[0]..][..small[0]];
                let source = &picture[y * width..][..width];
                for ((rgba, pixel), &(left, right, blend)) in
                    line.chunks_exact_mut(4).zip(source).zip(&across)
                {
                    let lit = std::array::from_fn(|channel| {
                        let upper =
                            top[left][channel] + (top[right][channel] - top[left][channel]) * blend;
                        let lower = bottom[left][channel]
                            + (bottom[right][channel] - bottom[left][channel]) * blend;
                        pixel[channel] + (upper + (lower - upper) * down) * strength
                    });
                    tone_map(lit, rgba, transparent);
                }
            }
        });
    }

    fn mirror(&mut self, extent: [usize; 2], wedges: u32, picture: &[[f32; 3]]) {
        let [width, height] = extent;
        self.mirrored.resize(width * height, [0.0; 3]);
        if self.lookup_key != Some((extent, wedges)) {
            self.lookup_key = Some((extent, wedges));
            self.lookup.resize(width * height, [0.0; 2]);
            let wedge = TAU / wedges as f32;
            let half = [width as f32 * 0.5, height as f32 * 0.5];
            rows(&mut self.lookup, width, |first, chunk| {
                for (offset, line) in chunk.chunks_exact_mut(width).enumerate() {
                    let y = (first + offset) as f32 + 0.5 - half[1];
                    for (column, target) in line.iter_mut().enumerate() {
                        let x = column as f32 + 0.5 - half[0];
                        let radius = (x * x + y * y).sqrt();
                        // Fold the angle into one half wedge about straight up.
                        let angle = (x.atan2(-y) + PI / 2.0).rem_euclid(wedge);
                        let folded = (angle - wedge * 0.5).abs();
                        let (sin, cos) = folded.sin_cos();
                        // Wide frames reach past the short side; reflect back
                        // instead of running out of picture.
                        let mut at = [half[0] + radius * sin, half[1] - radius * cos];
                        for (value, side) in at.iter_mut().zip([width as f32, height as f32]) {
                            let wrapped = value.rem_euclid(2.0 * side);
                            *value = if wrapped > side {
                                2.0 * side - wrapped
                            } else {
                                wrapped
                            };
                        }
                        *target = [at[0] - 0.5, at[1] - 0.5];
                    }
                }
            });
        }
        let lookup = &self.lookup;
        rows(&mut self.mirrored, width, |first, chunk| {
            for (pixel, &[x, y]) in chunk.iter_mut().zip(&lookup[first * width..]) {
                let (x, y) = (
                    x.clamp(0.0, (width - 1) as f32),
                    y.clamp(0.0, (height - 1) as f32),
                );
                let (left, top) = (x as usize, y as usize);
                let (right, bottom) = ((left + 1).min(width - 1), (top + 1).min(height - 1));
                let (tx, ty) = (x - left as f32, y - top as f32);
                let corner = [
                    picture[top * width + left],
                    picture[top * width + right],
                    picture[bottom * width + left],
                    picture[bottom * width + right],
                ];
                *pixel = std::array::from_fn(|channel| {
                    let upper = corner[0][channel] + (corner[1][channel] - corner[0][channel]) * tx;
                    let lower = corner[2][channel] + (corner[3][channel] - corner[2][channel]) * tx;
                    upper + (lower - upper) * ty
                });
            }
        });
    }
}

/// Shrinks `picture` and blurs it twice, close and wide, so light falls off
/// quickly at first and then lingers.
fn blur(
    picture: &[[f32; 3]],
    [width, height]: [usize; 2],
    [columns, lines]: [usize; 2],
    glow: &mut Vec<[f32; 3]>,
    scratch: &mut Vec<[f32; 3]>,
) {
    glow.resize(columns * lines, [0.0; 3]);
    scratch.resize(columns * lines, [0.0; 3]);
    let shrink = |first: usize, chunk: &mut [[f32; 3]]| {
        for (offset, line) in chunk.chunks_exact_mut(columns).enumerate() {
            let top = (first + offset) * GLOW_SHRINK;
            line.fill([0.0; 3]);
            let bottom = (top + GLOW_SHRINK).min(height);
            for y in top..bottom {
                let source = &picture[y * width..][..width];
                for (cell, block) in line.iter_mut().zip(source.chunks(GLOW_SHRINK)) {
                    for pixel in block {
                        for (sum, value) in cell.iter_mut().zip(pixel) {
                            // One blinding pixel must not light the room.
                            *sum += value.min(4.0);
                        }
                    }
                }
            }
            let share = 1.0 / ((bottom - top).max(1) * GLOW_SHRINK) as f32;
            for value in line.iter_mut().flatten() {
                *value *= share;
            }
        }
    };
    // The source is what is large here, so split by its size.
    let threads = crate::parallel::threads(width * height);
    crate::parallel::bands(glow, columns, threads, shrink);
    let reach = (lines.min(columns) as f32 / 90.0).max(1.0);
    smear(glow, scratch, [columns, lines], reach.round() as usize);
    let close = glow.clone();
    smear(
        glow,
        scratch,
        [columns, lines],
        (reach * 5.0).round() as usize,
    );
    for (wide, close) in glow.iter_mut().flatten().zip(close.iter().flatten()) {
        *wide = *wide * 0.7 + close * 0.5;
    }
}

/// Two box blurs in each direction, which together look round.
fn smear(
    pixels: &mut Vec<[f32; 3]>,
    scratch: &mut Vec<[f32; 3]>,
    [width, height]: [usize; 2],
    reach: usize,
) {
    let mut size = [width, height];
    for _ in 0..4 {
        // Blurs along rows and turns the picture, so two passes do both ways.
        let [w, h] = size;
        let share = 1.0 / (2 * reach + 1) as f32;
        for y in 0..h {
            let row = &pixels[y * w..][..w];
            let at = |x: isize| {
                if (0..w as isize).contains(&x) {
                    row[x as usize]
                } else {
                    [0.0; 3]
                }
            };
            let mut sum = [0.0f32; 3];
            for x in 0..=reach as isize {
                let pixel = at(x);
                sum = std::array::from_fn(|channel| sum[channel] + pixel[channel]);
            }
            for x in 0..w {
                scratch[x * h + y] = sum.map(|value| value.max(0.0) * share);
                let (enter, leave) = (
                    at((x + reach + 1) as isize),
                    at(x as isize - reach as isize),
                );
                sum = std::array::from_fn(|channel| sum[channel] + enter[channel] - leave[channel]);
            }
        }
        std::mem::swap(pixels, scratch);
        size = [h, w];
    }
}

/// Reinhard per channel. Transparent output stores straight alpha equal to
/// the brightest channel, so `rgb × a` over black reproduces the opaque look.
#[inline]
fn tone_map(pixel: [f32; 3], rgba: &mut [u8], transparent: bool) {
    let mapped = pixel.map(|value| value / (1.0 + value));
    if transparent {
        let alpha = mapped[0].max(mapped[1]).max(mapped[2]);
        if alpha <= 1.0 / 512.0 {
            rgba.copy_from_slice(&[0, 0, 0, 0]);
            return;
        }
        let inverse = 1.0 / alpha;
        rgba[0] = to_byte(mapped[0] * inverse);
        rgba[1] = to_byte(mapped[1] * inverse);
        rgba[2] = to_byte(mapped[2] * inverse);
        rgba[3] = to_byte(alpha);
    } else {
        rgba[0] = to_byte(mapped[0]);
        rgba[1] = to_byte(mapped[1]);
        rgba[2] = to_byte(mapped[2]);
        rgba[3] = 255;
    }
}

#[inline]
fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioBands, Generator, GeneratorSettings};

    const EXTENT: [usize; 2] = [96, 64];

    fn run(settings: GeneratorSettings, light: &[[f32; 3]]) -> Vec<u8> {
        let mut out = vec![0; EXTENT[0] * EXTENT[1] * 4];
        let settings = GeneratorSettings {
            resolution: EXTENT.map(|side| side as u32),
            ..settings
        };
        Generator::new(settings).render_with(0.0, AudioBands::default(), |picture| {
            Finish::default().run(picture, light, &mut out);
            Default::default()
        });
        out
    }

    fn dot() -> Vec<[f32; 3]> {
        let mut picture = vec![[0.0; 3]; EXTENT[0] * EXTENT[1]];
        for y in 12..18 {
            for x in 46..56 {
                picture[y * EXTENT[0] + x] = [3.0, 1.0, 0.5];
            }
        }
        picture
    }

    #[test]
    fn glow_only_adds_light_and_spreads_it() {
        let plain = run(GeneratorSettings::default(), &dot());
        let glowing = run(
            GeneratorSettings {
                glow: 0.8,
                ..Default::default()
            },
            &dot(),
        );
        let lit = |out: &[u8]| out.chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(lit(&glowing) > lit(&plain) * 2);
        for (a, b) in plain.chunks_exact(4).zip(glowing.chunks_exact(4)) {
            assert!(b[3] >= a[3]);
        }
    }

    #[test]
    fn a_kaleidoscope_repeats_the_picture_evenly() {
        let settings = GeneratorSettings {
            kaleidoscope: 4.0,
            ..Default::default()
        };
        let out = run(settings, &dot());
        let alpha = |x: usize, y: usize| i32::from(out[(y * EXTENT[0] + x) * 4 + 3]);
        let [width, height] = EXTENT;
        let mut lit = 0;
        for y in 0..height {
            for x in 0..width {
                lit += i32::from(alpha(x, y) > 0);
                assert!((alpha(x, y) - alpha(width - 1 - x, y)).abs() <= 2);
                assert!((alpha(x, y) - alpha(x, height - 1 - y)).abs() <= 2);
            }
        }
        assert!(lit > 100, "{lit}");
        // One wedge is the untouched picture.
        assert_eq!(
            run(GeneratorSettings::default(), &dot()),
            run(
                GeneratorSettings {
                    kaleidoscope: 1.2,
                    ..Default::default()
                },
                &dot()
            )
        );
    }
}
