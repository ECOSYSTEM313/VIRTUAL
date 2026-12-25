//! Pictures computed for every point of the frame.
//!
//! A field is worked out on a grid no wider than [`GRID_LIMIT`] and enlarged
//! smoothly, so its cost does not grow with the output size.

use std::f32::consts::TAU;

use crate::math::{Rng, mix64};
use crate::modulate::{GeneratorInput, SPECTRUM_BINS};
use crate::parallel::rows;
use crate::settings::{GeneratorSettings, RecursivePattern};

const GRID_LIMIT: usize = 640;
/// The chemistry runs on its own coarser grid: its features are several
/// cells wide whatever the output is.
const CHEMISTRY_LIMIT: [usize; 2] = [160, 336];

pub(crate) struct FieldFrame<'a> {
    pub settings: &'a GeneratorSettings,
    pub input: &'a GeneratorInput,
    pub flow_dt: f32,
    pub extent: [usize; 2],
    pub zoom: f32,
    pub spin: f32,
    pub reveal: f32,
    /// Colours for 0‥1, already at full intensity.
    pub palette: &'a [[f32; 3]],
    pub exposure: f32,
}

#[derive(Default)]
pub(crate) struct Field {
    key: Option<(RecursivePattern, u32)>,
    flow: f64,
    colors: Vec<[f32; 3]>,
    chemistry: Chemistry,
}

/// A smooth wave with period 1, close to a sine but far cheaper.
#[inline(always)]
fn wave(turns: f32) -> f32 {
    let x = turns - turns.floor();
    let side = if x < 0.5 { 1.0 } else { -1.0 };
    let y = if x < 0.5 { x } else { x - 0.5 };
    side * 16.0 * y * (0.5 - y)
}

#[inline(always)]
fn step(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn grid_for([width, height]: [usize; 2], limit: usize) -> [usize; 2] {
    let longest = width.max(height);
    if longest <= limit {
        return [width, height];
    }
    [
        (width * limit).div_ceil(longest).max(2),
        (height * limit).div_ceil(longest).max(2),
    ]
}

impl Field {
    /// Adds the field to `pixels`. Returns the grid it was computed on.
    pub fn draw(&mut self, frame: &FieldFrame, pixels: &mut [[f32; 3]]) -> [usize; 2] {
        let settings = frame.settings;
        let key = (settings.pattern, settings.seed);
        let fresh = self.key != Some(key);
        self.key = Some(key);
        self.flow += f64::from(frame.flow_dt);
        let [width, height] = frame.extent;
        let short = width.min(height) as f32;
        let aspect = [width as f32 / short, height as f32 / short];

        let grid = grid_for(frame.extent, GRID_LIMIT);
        self.colors.resize(grid[0] * grid[1], [0.0; 3]);
        let last = (frame.palette.len() - 1) as f32;
        let (sin, cos) = frame.spin.sin_cos();
        let inverse_zoom = 1.0 / frame.zoom;
        let reveal = frame.reveal;
        // From a grid cell to the space the pictures are drawn in.
        let place = |column: usize, row: usize| {
            let x = ((column as f32 + 0.5) / grid[0] as f32 * 2.0 - 1.0) * aspect[0];
            let y = (1.0 - (row as f32 + 0.5) / grid[1] as f32 * 2.0) * aspect[1];
            (
                (x * cos + y * sin) * inverse_zoom,
                (y * cos - x * sin) * inverse_zoom,
            )
        };
        let farthest = (aspect[0] * aspect[0] + aspect[1] * aspect[1]).sqrt() * inverse_zoom;
        let exposure = frame.exposure;
        // Tone, 0‥1 through the palette, and brightness.
        let paint = |colors: &mut [[f32; 3]], shade: &(dyn Fn(f32, f32) -> (f32, f32) + Sync)| {
            rows(colors, grid[0], |first, chunk| {
                for (offset, line) in chunk.chunks_exact_mut(grid[0]).enumerate() {
                    for (column, color) in line.iter_mut().enumerate() {
                        let (x, y) = place(column, first + offset);
                        let (tone, mut light) = shade(x, y);
                        if reveal < 1.0 {
                            let radius = (x * x + y * y).sqrt() / farthest;
                            light *= 1.0 - step(reveal * 1.1 - 0.1, reveal * 1.1, radius);
                        }
                        let base = frame.palette[(tone.clamp(0.0, 1.0) * last) as usize];
                        // The final tone curve bends each channel alone, which
                        // fades strong colours. Full pictures show that far
                        // more than lines do, so undo it in advance and keep
                        // the ramp's own colour.
                        let strength = light / (1.0 + base[0].max(base[1]).max(base[2]) * light);
                        *color = base.map(|channel| {
                            let shown = (channel * strength).min(0.96);
                            shown / (1.0 - shown) * exposure
                        });
                    }
                }
            });
        };
        let mut colors = std::mem::take(&mut self.colors);
        match settings.pattern {
            RecursivePattern::Plasma => paint(&mut colors, &self.plasma(frame)),
            RecursivePattern::Liquid => paint(&mut colors, &self.liquid(frame, aspect)),
            RecursivePattern::JuliaSet => paint(&mut colors, &self.julia(frame)),
            RecursivePattern::Cells => paint(&mut colors, &self.cells(frame)),
            RecursivePattern::ReactionDiffusion => {
                self.chemistry.advance(frame, fresh, self.flow);
                let chemistry = &self.chemistry;
                paint(&mut colors, &|x, y| chemistry.shade(x, y, aspect));
            }
            _ => colors.fill([0.0; 3]),
        }
        self.colors = colors;
        enlarge(&self.colors, grid, pixels, frame.extent);
        grid
    }

    /// A phase that advances `cycles` per unit of flow.
    fn phase(&self, cycles: f64) -> f32 {
        (self.flow * cycles).rem_euclid(1.0) as f32
    }

    fn plasma(&self, frame: &FieldFrame) -> impl Fn(f32, f32) -> (f32, f32) + Sync + use<> {
        let s = frame.settings;
        let frequency = 0.25 + (1.0 - s.spread) * 0.9;
        let fold = s.twist * 0.55 + frame.input.bands.mid * 0.15;
        let detail = 1.0 + (s.depth * 6.0).floor();
        let offset = [0, 1, 2].map(|salt| unit(u64::from(s.seed), salt));
        let t = [0.05, 0.037, 0.061, 0.029, 0.043].map(|cycles| self.phase(cycles));
        let bass = frame.input.bands.bass;
        move |x, y| {
            let (mut u, mut v) = (x * frequency + offset[0], y * frequency + offset[1]);
            // Each fold bends the space the next one is drawn in.
            (u, v) = (
                u + fold * wave(v * 1.1 + t[0]),
                v + fold * wave(u * 0.9 - t[1]),
            );
            (u, v) = (
                u + fold * 0.6 * wave(v * 1.9 - t[2] + offset[2]),
                v + fold * 0.6 * wave(u * 1.7 + t[3]),
            );
            let height = (wave(u + t[4]) + wave(v * 1.2 - t[0]) + wave((u + v) * 0.7 + t[1])) / 3.0;
            let bands = wave(height * detail * 0.5 + t[2]);
            let light = 0.12 + 0.88 * (0.5 + 0.5 * bands).powi(2);
            (0.5 + 0.5 * height, light * (1.5 + bass * 1.2))
        }
    }

    fn liquid(
        &self,
        frame: &FieldFrame,
        aspect: [f32; 2],
    ) -> impl Fn(f32, f32) -> (f32, f32) + Sync + use<> {
        let s = frame.settings;
        let count = 4 + (s.depth * 14.0) as u64;
        let seed = u64::from(s.seed);
        let size = 0.1 + s.spread * 0.3;
        let drops: Vec<[f32; 4]> = (0..count)
            .map(|index| {
                let of = |salt: u64| unit(seed, index * 16 + salt);
                let path = |salt: u64| {
                    let cycles = 0.02 + 0.05 * f64::from(of(salt));
                    0.7 * wave(self.phase(cycles) + of(salt + 1))
                        + 0.3 * wave(self.phase(cycles * 2.3) + of(salt + 2))
                };
                let bin = (index as usize * SPECTRUM_BINS / count as usize).min(SPECTRUM_BINS - 1);
                let heard = frame.input.spectrum[bin];
                let radius = size * (0.55 + 0.9 * of(9)) * (1.0 + heard * 0.8);
                [
                    path(0) * aspect[0] * 0.85,
                    path(4) * aspect[1] * 0.85,
                    radius * radius,
                    of(12),
                ]
            })
            .collect();
        let rim = s.twist;
        move |x, y| {
            let (mut sum, mut tone) = (0.0, 0.0);
            for [cx, cy, strength, color] in &drops {
                let (dx, dy) = (x - cx, y - cy);
                let pull = strength / (dx * dx + dy * dy + 0.0008);
                sum += pull;
                tone += pull * color;
            }
            let inside = step(0.92, 1.08, sum);
            let edge = step(0.8, 1.0, sum) * (1.0 - step(1.05, 1.9, sum));
            let body = inside * (0.55 + 0.45 * (sum * 0.25).min(1.0));
            let halo = (sum * 0.55).min(1.0).powi(3) * 0.25;
            let light = (body * (1.0 - rim * 0.75) + edge * (0.4 + rim * 1.6) + halo) * 1.7;
            (tone / sum.max(1e-6), light)
        }
    }

    fn julia(&self, frame: &FieldFrame) -> impl Fn(f32, f32) -> (f32, f32) + Sync + use<> {
        let s = frame.settings;
        let limit = 24 + (s.depth * 90.0) as u32;
        let angle = (self.phase(0.012) + s.twist) * TAU;
        let radius = 0.70 + s.spread * 0.16 + frame.input.bands.bass * 0.03;
        let c = [radius * angle.cos(), radius * angle.sin()];
        let size = 1.9 - s.scale * 0.9;
        let drift = self.phase(0.03);
        move |x, y| {
            let (mut re, mut im) = (x * size, y * size);
            let mut nearest = f32::MAX;
            for index in 0..limit {
                let (a, b) = (re * re, im * im);
                let distance = a + b;
                if distance > 64.0 {
                    let smooth = index as f32 + 1.0 - (distance.ln() * 0.5).log2();
                    let tone = wave(smooth * 0.021 + drift) * 0.5 + 0.5;
                    let light = (smooth / 30.0).clamp(0.0, 1.0).powf(1.8);
                    return (tone, light * 2.2);
                }
                nearest = nearest.min(distance);
                (re, im) = (a - b + c[0], 2.0 * re * im + c[1]);
            }
            // The inside is lit by how close its orbit comes to the middle.
            (
                nearest.sqrt().min(1.0),
                (1.0 - nearest.sqrt()).max(0.0) * 0.5,
            )
        }
    }

    fn cells(&self, frame: &FieldFrame) -> impl Fn(f32, f32) -> (f32, f32) + Sync + use<> {
        let s = frame.settings;
        let frequency = 1.2 + s.depth * 6.0;
        let seed = u64::from(s.seed);
        let wander = 0.15 + s.twist * 0.35;
        let wall = 0.03 + s.spread * 0.22;
        // A small table of points, repeated so far apart nobody can tell.
        const SIDE: usize = 32;
        let points: Vec<[f32; 3]> = (0..(SIDE * SIDE) as u64)
            .map(|index| {
                let of = |salt: u64| unit(seed, index * 8 + salt);
                let path = |salt: u64| {
                    let cycles = 0.05 + 0.1 * f64::from(of(salt));
                    0.5 + wander * wave(self.phase(cycles) + of(salt + 1))
                };
                [path(0), path(2), of(5)]
            })
            .collect();
        let spectrum = frame.input.spectrum;
        move |x, y| {
            let (u, v) = (x * frequency + 100.0, y * frequency + 100.0);
            let (cu, cv) = (u.floor(), v.floor());
            let (fu, fv) = (u - cu, v - cv);
            let (mut first, mut second, mut tone) = (f32::MAX, f32::MAX, 0.0);
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let column = (cu as i32 + dx).rem_euclid(SIDE as i32) as usize;
                    let row = (cv as i32 + dy).rem_euclid(SIDE as i32) as usize;
                    let [px, py, color] = points[row * SIDE + column];
                    let (ox, oy) = (dx as f32 + px - fu, dy as f32 + py - fv);
                    let distance = ox * ox + oy * oy;
                    if distance < first {
                        (second, first, tone) = (first, distance, color);
                    } else if distance < second {
                        second = distance;
                    }
                }
            }
            let gap = second.sqrt() - first.sqrt();
            let line = 1.0 - step(0.0, wall, gap);
            let heard = spectrum[(tone * (SPECTRUM_BINS - 1) as f32) as usize];
            let fill = (0.18 + heard * 1.6) * (1.0 - first.sqrt()).max(0.0);
            (tone, line * 1.5 + fill)
        }
    }
}

fn unit(seed: u64, index: u64) -> f32 {
    (mix64(seed.wrapping_mul(0x9E37_79B9) ^ index) >> 40) as f32 / (1u64 << 24) as f32
}

/// Adds `source` to `target`, smoothly enlarged to fill it.
fn enlarge(
    source: &[[f32; 3]],
    [columns, lines]: [usize; 2],
    target: &mut [[f32; 3]],
    [width, height]: [usize; 2],
) {
    if [columns, lines] == [width, height] {
        rows(target, width, |first, chunk| {
            for (pixel, add) in chunk.iter_mut().zip(&source[first * width..]) {
                for (channel, add) in pixel.iter_mut().zip(add) {
                    *channel += add;
                }
            }
        });
        return;
    }
    let along = |index: usize, from: usize, to: usize| {
        let at = ((index as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.0);
        let low = (at as usize).min(from - 1);
        (low, (low + 1).min(from - 1), at - low as f32)
    };
    let across: Vec<_> = (0..width).map(|x| along(x, columns, width)).collect();
    rows(target, width, |first, chunk| {
        for (offset, line) in chunk.chunks_exact_mut(width).enumerate() {
            let (top, bottom, down) = along(first + offset, lines, height);
            let top = &source[top * columns..][..columns];
            let bottom = &source[bottom * columns..][..columns];
            for (pixel, &(left, right, blend)) in line.iter_mut().zip(&across) {
                for channel in 0..3 {
                    let upper =
                        top[left][channel] + (top[right][channel] - top[left][channel]) * blend;
                    let lower = bottom[left][channel]
                        + (bottom[right][channel] - bottom[left][channel]) * blend;
                    pixel[channel] += upper + (lower - upper) * down;
                }
            }
        }
    });
}

/// Two chemicals feeding on each other (Gray–Scott), which grow into spots,
/// worms and mazes.
#[derive(Default)]
struct Chemistry {
    size: [usize; 2],
    now: Vec<[f32; 2]>,
    next: Vec<[f32; 2]>,
    rng: Option<Rng>,
    pending: f32,
    disturb_at: f64,
    was_loud: bool,
}

impl Chemistry {
    fn advance(&mut self, frame: &FieldFrame, fresh: bool, flow: f64) {
        let s = frame.settings;
        let limit = CHEMISTRY_LIMIT[0]
            + (s.depth * (CHEMISTRY_LIMIT[1] - CHEMISTRY_LIMIT[0]) as f32) as usize;
        // Steps of 16 keep a moving fineness control from restarting it.
        let size = grid_for(frame.extent, limit / 16 * 16);
        let mut steps = 0;
        if fresh || self.size != size {
            self.size = size;
            self.now = vec![[1.0, 0.0]; size[0] * size[1]];
            self.next = self.now.clone();
            let mut rng = Rng::new(u64::from(s.seed));
            for _ in 0..size[0] * size[1] / 260 {
                self.drop_in(&mut rng, 3.0);
            }
            self.rng = Some(rng);
            self.disturb_at = flow + 3.0;
            steps = 240;
        }
        self.pending += frame.flow_dt * 900.0;
        steps += (self.pending as usize).min(24);
        self.pending = self.pending.fract();

        // A settled pattern stands still, so stir it now and then, and on
        // every hard bass hit.
        let loud = frame.input.bands.bass > 0.55;
        if let Some(mut rng) = self.rng.take() {
            if flow >= self.disturb_at {
                self.disturb_at = flow + 1.5;
                self.drop_in(&mut rng, 9.0);
            }
            if loud && !self.was_loud {
                for _ in 0..4 {
                    self.drop_in(&mut rng, 6.0);
                }
            }
            self.rng = Some(rng);
        }
        self.was_loud = loud;

        let feed = 0.022 + s.spread * 0.040;
        let kill = 0.0555 + s.twist * 0.0095;
        let [width, height] = self.size;
        for _ in 0..steps {
            let now = &self.now;
            rows(&mut self.next, width, |first, chunk| {
                for (offset, line) in chunk.chunks_exact_mut(width).enumerate() {
                    let y = first + offset;
                    let here = &now[y * width..][..width];
                    let above = &now[(y + height - 1) % height * width..][..width];
                    let below = &now[(y + 1) % height * width..][..width];
                    let mut cell = |x: usize, left: usize, right: usize| {
                        let [a, b] = here[x];
                        let spread = |k: usize| {
                            (here[left][k] + here[right][k] + above[x][k] + below[x][k]) * 0.2
                                + (above[left][k]
                                    + above[right][k]
                                    + below[left][k]
                                    + below[right][k])
                                    * 0.05
                                - here[x][k]
                        };
                        let react = a * b * b;
                        line[x] = [
                            (a + spread(0) - react + feed * (1.0 - a)).clamp(0.0, 1.0),
                            (b + 0.5 * spread(1) + react - (kill + feed) * b).clamp(0.0, 1.0),
                        ];
                    };
                    cell(0, width - 1, 1);
                    for x in 1..width - 1 {
                        cell(x, x - 1, x + 1);
                    }
                    cell(width - 1, width - 2, 0);
                }
            });
            std::mem::swap(&mut self.now, &mut self.next);
        }
    }

    /// A drop of the second chemical inside a cleared patch.
    fn drop_in(&mut self, rng: &mut Rng, radius: f32) {
        let [width, height] = self.size;
        let center = [
            (rng.next_f32() * width as f32) as i32,
            (rng.next_f32() * height as f32) as i32,
        ];
        let reach = radius.ceil() as i32;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let distance = ((dx * dx + dy * dy) as f32).sqrt();
                if distance > radius {
                    continue;
                }
                let x = (center[0] + dx).rem_euclid(width as i32) as usize;
                let y = (center[1] + dy).rem_euclid(height as i32) as usize;
                self.now[y * width + x] = if distance < radius * 0.7 {
                    [0.5, 0.35]
                } else {
                    [1.0, 0.0]
                };
            }
        }
    }

    fn shade(&self, x: f32, y: f32, aspect: [f32; 2]) -> (f32, f32) {
        let [width, height] = self.size;
        let u = ((x / aspect[0] + 1.0) * 0.5 * width as f32 - 0.5).rem_euclid(width as f32);
        let v = ((1.0 - y / aspect[1]) * 0.5 * height as f32 - 0.5).rem_euclid(height as f32);
        let (left, top) = ((u as usize).min(width - 1), (v as usize).min(height - 1));
        let (right, bottom) = ((left + 1) % width, (top + 1) % height);
        let (tx, ty) = (u - left as f32, v - top as f32);
        let at = |x: usize, y: usize| self.now[y * width + x][1];
        let (a, b, c, d) = (
            at(left, top),
            at(right, top),
            at(left, bottom),
            at(right, bottom),
        );
        let amount = (a + (b - a) * tx) * (1.0 - ty) + (c + (d - c) * tx) * ty;
        // Light from the upper left turns the ridges into relief.
        let slope = (b + d - a - c) + (c + d - a - b);
        let ridge = step(0.08, 0.3, amount);
        let shine = (slope * 3.0).clamp(0.0, 1.0) * ridge;
        ((amount * 2.6).min(1.0), ridge * 1.1 + shine * 1.8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cheap_wave_is_close_to_a_sine() {
        for index in -200..200 {
            let x = index as f32 * 0.037;
            assert!((wave(x) - (x * TAU).sin()).abs() < 0.06, "{x}");
        }
    }

    #[test]
    fn grids_keep_their_shape_and_their_limit() {
        assert_eq!(grid_for([320, 180], 640), [320, 180]);
        assert_eq!(grid_for([1920, 1080], 640), [640, 360]);
        assert_eq!(grid_for([1080, 1920], 640), [360, 640]);
    }

    #[test]
    fn enlarging_keeps_a_flat_colour_flat() {
        let source = vec![[0.25, 0.5, 1.0]; 12];
        let mut target = vec![[1.0, 0.0, 0.0]; 70];
        enlarge(&source, [4, 3], &mut target, [10, 7]);
        for pixel in target {
            for (got, want) in pixel.iter().zip([1.25, 0.5, 1.0]) {
                assert!((got - want).abs() < 1e-6);
            }
        }
    }
}
