//! Draws pictures on the processor.
//!
//! Lines are splatted additively (bilinear, sub-pixel) into a float
//! accumulation buffer; fields are added to the same buffer. It is then
//! mirrored, given its glow and tone-mapped to straight-alpha RGBA8 — the
//! same frame format the deck decoders produce.

use crate::field::FieldPainter;
use crate::finish::Finish;
use crate::parallel;
use crate::picture::{
    Drawing, Lines, MAX_STEPS_PER_LINE, PALETTE_ENTRIES, Painted, Picture, Trace,
};

/// A projected line, ready to be drawn by any thread.
#[derive(Clone, Copy)]
struct Stroke {
    from: [f32; 2],
    to: [f32; 2],
    color: [f32; 3],
}

#[derive(Default)]
pub(crate) struct Painter {
    extent: [usize; 2],
    pub(crate) accumulation: Vec<[f32; 3]>,
    strokes: Vec<Stroke>,
    field: FieldPainter,
    finish: Finish,
}

impl Painter {
    /// # Panics
    /// If `out` is not exactly `width × height × 4` bytes.
    pub fn paint(&mut self, picture: &Picture, out: &mut [u8]) -> Painted {
        let extent = picture.extent.map(|side| side as usize);
        assert_eq!(out.len(), extent[0] * extent[1] * 4, "frame size");
        if picture.fresh || self.extent != extent {
            self.extent = extent;
            self.accumulation.clear();
            self.accumulation.resize(extent[0] * extent[1], [0.0; 3]);
        }
        let keep = picture.keep;
        parallel::rows(&mut self.accumulation, extent[0], |_, pixels| {
            if keep > 0.0 {
                for channel in pixels.iter_mut().flatten() {
                    *channel *= keep;
                }
            } else {
                pixels.fill([0.0; 3]);
            }
        });
        let painted = match &picture.drawing {
            Drawing::Lines(lines) => {
                let cut = self.project(lines, picture);
                self.draw_strokes(lines.width);
                Painted {
                    drawn: self.strokes.len() as u32,
                    cut,
                    ..Default::default()
                }
            }
            Drawing::Field(field) => Painted {
                grid: self
                    .field
                    .draw(
                        field,
                        picture.palette,
                        picture.exposure,
                        &mut self.accumulation,
                        extent,
                    )
                    .map(|side| side as u16),
                ..Default::default()
            },
        };
        self.finish.run(picture, &self.accumulation, out);
        painted
    }

    /// Projects the revealed segments into `self.strokes`. Returns whether
    /// some had to be left out.
    fn project(&mut self, lines: &Lines, picture: &Picture) -> bool {
        let half = self.extent.map(|side| side as f32 * 0.5);
        let strokes = &mut self.strokes;
        strokes.clear();
        let mut cut = false;
        for segment in &lines.segments[..lines.revealed.min(lines.segments.len())] {
            let light = lines.echoes[(segment.echo as usize).min(23)] * segment.level;
            let index = (segment.t.clamp(0.0, 1.0) * (PALETTE_ENTRIES - 1) as f32) as usize;
            let base = picture.palette[index].map(|channel| channel * picture.exposure * light);
            trace_intervals(segment.trace, &lines.trace, |a, b| {
                if strokes.len() >= crate::MAX_SEGMENTS {
                    cut = true;
                    return;
                }
                let camera = &lines.camera;
                let (from, near) = camera.project(half, segment.start.lerp(segment.end, a));
                let (to, far) = camera.project(half, segment.start.lerp(segment.end, b));
                let fade = (near + far) * 0.5;
                strokes.push(Stroke {
                    from,
                    to,
                    color: base.map(|channel| channel * fade),
                });
            });
        }
        cut
    }

    fn draw_strokes(&mut self, line_width: f32) {
        let [width, height] = self.extent;
        // Few lines are cheaper to draw than to share out.
        let threads = if self.strokes.len() < 1_500 {
            1
        } else {
            parallel::threads(width * height)
        };
        let strokes = &self.strokes;
        parallel::bands(
            &mut self.accumulation,
            width,
            threads,
            |first_row, pixels| {
                let mut canvas = Canvas {
                    rows: pixels.len() / width,
                    pixels,
                    width,
                    height,
                    first_row,
                };
                for stroke in strokes {
                    canvas.line(stroke.from, stroke.to, stroke.color, line_width);
                }
            },
        );
    }
}

/// A band of whole rows of the picture.
struct Canvas<'a> {
    pixels: &'a mut [[f32; 3]],
    width: usize,
    /// Of the whole picture; the band has only `rows` of it.
    height: usize,
    rows: usize,
    first_row: usize,
}

impl Canvas<'_> {
    /// Anti-aliased additive line: samples every pixel step along the line
    /// (and across it for thick lines) and splats each sample bilinearly.
    /// The final endpoint is skipped so joined path segments don't double
    /// up at their joints. Every band takes the same samples, so the picture
    /// does not depend on how it was divided.
    fn line(&mut self, from: [f32; 2], to: [f32; 2], color: [f32; 3], width: f32) {
        let margin = width + 2.0;
        // Most strokes miss most bands.
        let top = self.first_row as f32 - margin;
        let bottom = (self.first_row + self.rows) as f32 + margin;
        if from[1].max(to[1]) < top || from[1].min(to[1]) > bottom {
            return;
        }
        let Some((x0, y0, x1, y1)) = clip(
            from[0],
            from[1],
            to[0],
            to[1],
            -margin,
            -margin,
            self.width as f32 + margin,
            self.height as f32 + margin,
        ) else {
            return;
        };
        let (dx, dy) = (x1 - x0, y1 - y0);
        let length = (dx * dx + dy * dy).sqrt();
        let steps = length.ceil().clamp(1.0, MAX_STEPS_PER_LINE);
        let (step_x, step_y) = (dx / steps, dy / steps);
        let across = width.ceil().max(1.0);
        let spacing = width / across;
        let (normal_x, normal_y) = if length > f32::EPSILON {
            (-dy / length, dx / length)
        } else {
            (0.0, 0.0)
        };
        let color = color.map(|channel| channel * spacing);
        let first_offset = -(across - 1.0) * 0.5 * spacing;
        // Only the samples that can reach this band.
        let (mut first, mut last) = (0, steps as u32);
        if step_y.abs() > 1e-6 && self.rows < self.height {
            let (a, b) = ((top - y0) / step_y, (bottom - y0) / step_y);
            first = (a.min(b).floor().max(0.0) as u32).min(last);
            last = (a.max(b).ceil().max(0.0) as u32 + 1).min(last);
        }
        for lane in 0..across as u32 {
            let offset = first_offset + lane as f32 * spacing;
            let (x, y) = (x0 + normal_x * offset, y0 + normal_y * offset);
            for index in first..last {
                let along = index as f32;
                self.splat(x + step_x * along, y + step_y * along, color);
            }
        }
    }

    #[inline]
    fn splat(&mut self, x: f32, y: f32, color: [f32; 3]) {
        let (x, y) = (x - 0.5, y - 0.5 - self.first_row as f32);
        let (fx, fy) = (x.floor(), y.floor());
        let (tx, ty) = (x - fx, y - fy);
        let (ix, iy) = (fx as isize, fy as isize);
        for (dx, dy, weight) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            let (px, py) = (ix + dx, iy + dy);
            if px < 0 || py < 0 || px >= self.width as isize || py >= self.rows as isize {
                continue;
            }
            let pixel = &mut self.pixels[py as usize * self.width + px as usize];
            pixel[0] += color[0] * weight;
            pixel[1] += color[1] * weight;
            pixel[2] += color[2] * weight;
        }
    }
}

/// Liang–Barsky clip of a segment to an axis-aligned rectangle.
#[allow(clippy::too_many_arguments)]
fn clip(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
) -> Option<(f32, f32, f32, f32)> {
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let (dx, dy) = (x1 - x0, y1 - y0);
    let (mut enter, mut exit) = (0.0f32, 1.0f32);
    for (p, q) in [
        (-dx, x0 - min_x),
        (dx, max_x - x0),
        (-dy, y0 - min_y),
        (dy, max_y - y0),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                enter = enter.max(r);
            } else {
                exit = exit.min(r);
            }
            if enter > exit {
                return None;
            }
        }
    }
    Some((
        x0 + enter * dx,
        y0 + enter * dy,
        x0 + exit * dx,
        y0 + exit * dy,
    ))
}

/// Clip by path distance, preserving partial segments and wrapping tails.
fn trace_intervals(trace: [f32; 3], moving: &Trace, mut draw: impl FnMut(f32, f32)) {
    if moving.length >= 1.0 {
        draw(0.0, 1.0);
        return;
    }
    if moving.length <= 0.0 {
        return;
    }
    let [start, end, offset] = trace;
    let span = end - start;
    if span <= 1e-9 {
        return;
    }
    let heads = moving.heads;
    for head in 0..heads {
        let tip =
            (moving.phase + offset * moving.spread + head as f32 / heads as f32).rem_euclid(1.0);
        let tail = tip - moving.length / heads as f32;
        for shift in [0.0, 1.0] {
            let a = start.max(tail + shift);
            let b = end.min(tip + shift);
            if b > a {
                draw(
                    ((a - start) / span).clamp(0.0, 1.0),
                    ((b - start) / span).clamp(0.0, 1.0),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioBands, Generator, GeneratorSettings};

    fn heads(length: f32, phase: f32) -> Trace {
        Trace {
            length,
            heads: 1,
            spread: 0.0,
            phase,
        }
    }

    fn intervals(path: [f32; 3], trace: &Trace) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        trace_intervals(path, trace, |a, b| out.push((a, b)));
        out
    }

    #[test]
    fn default_tracing_draws_whole_segments() {
        let trace = heads(1.0, 0.7);
        assert_eq!(intervals([0.2, 0.4, 0.5], &trace), vec![(0.0, 1.0)]);
    }

    #[test]
    fn trace_heads_clip_and_wrap_along_the_path() {
        let trace = heads(0.2, 0.5);
        // Head at 0.5 lights 0.3–0.5 of the path: half of a 0.4–0.6 segment.
        let half = intervals([0.4, 0.6, 0.0], &trace);
        assert_eq!(half.len(), 1);
        assert!(half[0].0 == 0.0 && (half[0].1 - 0.5).abs() < 1e-5);
        assert!(intervals([0.6, 0.8, 0.0], &trace).is_empty());
        // A head at 0.05 wraps its tail onto 0.85–1.0 of the path.
        let wrapped = intervals([0.8, 1.0, 0.0], &heads(0.2, 0.05));
        assert_eq!(wrapped.len(), 1);
        assert!((wrapped[0].0 - 0.25).abs() < 1e-5 && (wrapped[0].1 - 1.0).abs() < 1e-5);
        assert!(intervals([0.0, 1.0, 0.0], &heads(0.0, 0.5)).is_empty());
    }

    #[test]
    fn dividing_the_picture_does_not_change_it() {
        let mut painter = Painter::default();
        let settings = GeneratorSettings {
            pattern: crate::RecursivePattern::MengerSponge,
            resolution: [160, 90],
            ..Default::default()
        };
        let mut out = vec![0; 160 * 90 * 4];
        Generator::new(settings).render_with(0.0, AudioBands::default(), |picture| {
            painter.paint(picture, &mut out)
        });
        let [width, height] = [160, 90];
        let paint = |bands: usize, line_width: f32| {
            let mut pixels = vec![[0.0f32; 3]; width * height];
            parallel::bands(&mut pixels, width, bands, |first_row, pixels| {
                let mut canvas = Canvas {
                    rows: pixels.len() / width,
                    pixels,
                    width,
                    height,
                    first_row,
                };
                for stroke in &painter.strokes {
                    canvas.line(stroke.from, stroke.to, stroke.color, line_width);
                }
            });
            pixels
        };
        for line_width in [0.5, 1.25, 6.0] {
            let whole = paint(1, line_width);
            assert!(whole.iter().any(|pixel| pixel[0] > 0.0));
            for bands in 2..6 {
                for (a, b) in whole
                    .iter()
                    .flatten()
                    .zip(paint(bands, line_width).iter().flatten())
                {
                    assert!(
                        (a - b).abs() < 1e-2 * a.max(1.0),
                        "{a} {b} in {bands} bands"
                    );
                }
            }
        }
    }

    #[test]
    fn clip_rejects_outside_and_trims_crossing_segments() {
        assert!(clip(-10.0, -10.0, -5.0, -1.0, 0.0, 0.0, 100.0, 100.0).is_none());
        let (x0, _, x1, _) = clip(-50.0, 10.0, 150.0, 10.0, 0.0, 0.0, 100.0, 100.0).unwrap();
        assert_eq!((x0, x1), (0.0, 100.0));
        assert!(clip(f32::NAN, 0.0, 1.0, 1.0, 0.0, 0.0, 10.0, 10.0).is_none());
    }
}
