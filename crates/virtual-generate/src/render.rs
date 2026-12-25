//! CPU line rasterizer and the per-deck generator runtime.
//!
//! Segments are projected through an orbiting camera and splatted
//! additively (bilinear, sub-pixel) into a float accumulation buffer; fields
//! are added to the same buffer. It is then mirrored, given its glow and
//! tone-mapped to straight-alpha RGBA8 — the same frame format the deck
//! decoders produce, so generated decks reuse upload, effects, blending,
//! freeze and recording unchanged.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Instant;

use crate::field::{Field, FieldFrame};
use crate::finish::Finish;
use crate::geometry::{
    AudioBands, Geometry, GeometryParams, Palette, echo_copies, finish as finish_geometry, generate,
};
use crate::math::{Mat3, Vec3};
use crate::modulate::{GeneratorInput, modulated, snap_to_tempo};
use crate::motion::{Motion, SceneFrame, View, view};
use crate::parallel;
use crate::settings::GeneratorSettings;

/// Camera distance in fitted-radius units for the perspective divide.
const CAMERA_DISTANCE: f32 = 2.6;
/// Fraction of half the shortest frame dimension the fitted bounding sphere fills.
const FIT_FRACTION: f32 = 0.9;
const PALETTE_ENTRIES: usize = 256;
/// Per-line sample cap so a degenerate projection can't stall a frame.
const MAX_STEPS_PER_LINE: f32 = 8192.0;

/// Geometry-affecting inputs, quantised so tiny control/LFO jitter doesn't
/// regenerate on every frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GeometryKey {
    pattern: crate::RecursivePattern,
    levels: u32,
    extra: [i32; 16],
    controls: [i32; 4],
    seed: u32,
    flatten: bool,
    audio: [i32; 3],
    time: i32,
}

impl GeometryKey {
    fn new(settings: &GeneratorSettings, audio: AudioBands, time: f32) -> Self {
        let q = |value: f32| (value * 256.0).round() as i32;
        let reactive = settings.audio_amount > 0.0 && settings.pattern.audio_shapes_geometry();
        let audio = if reactive {
            let audio = audio.scaled(settings.audio_amount);
            [q(audio.bass), q(audio.mid), q(audio.high)]
        } else {
            [0; 3]
        };
        // Only Recursive Web animates its geometry with time, and only while
        // audio drives the displacement.
        let time = if reactive && settings.pattern == crate::RecursivePattern::RecursiveWeb {
            (time * 30.0) as i32
        } else {
            0
        };
        Self {
            pattern: settings.pattern,
            levels: settings.depth_levels(),
            extra: [
                q(settings.degree_x),
                q(settings.degree_y),
                q(settings.degree_z),
                q(settings.polynomial_mix),
                q(settings.surface_order),
                q(settings.surface_cross),
                q(settings.contours),
                q(settings.slice_axis),
                q(settings.symmetry),
                q(settings.exponent),
                q(settings.echo_copies),
                q(settings.echo_scale),
                q(settings.echo_x),
                q(settings.echo_y),
                q(settings.echo_z),
                q(settings.echo_offset),
            ],
            controls: [
                q(settings.scale),
                q(settings.spread),
                q(settings.twist),
                q(settings.randomness),
            ],
            seed: settings.seed,
            flatten: settings.flatten,
            audio,
            time,
        }
    }
}

/// Snapshot of the most recent frame for diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GeneratorStats {
    pub segments: u32,
    pub drawn: u32,
    pub requested_depth: u32,
    pub depth: u32,
    pub truncated: bool,
    pub planar: bool,
    pub generate_micros: u32,
    pub render_micros: u32,
    /// Grid a field was computed on; zero for everything drawn with lines.
    pub grid: [u16; 2],
}

/// A projected line, ready to be drawn by any thread.
#[derive(Clone, Copy)]
struct Stroke {
    from: [f32; 2],
    to: [f32; 2],
    color: [f32; 3],
}

pub struct Generator {
    settings: GeneratorSettings,
    geometry: Geometry,
    key: Option<GeometryKey>,
    motion: Motion,
    field: Field,
    finish: Finish,
    strokes: Vec<Stroke>,
    last_beat: Option<f64>,
    accumulation: Vec<[f32; 3]>,
    fit_center: Vec3,
    fit_radius: f32,
    yaw: f32,
    spin: f32,
    grow_phase: f32,
    trace_phase: f32,
    hue_phase: f32,
    last_time: Option<f64>,
    stats: GeneratorStats,
}

impl Generator {
    pub fn new(settings: GeneratorSettings) -> Self {
        let settings = settings.sanitized();
        let [width, height] = settings.resolution;
        Self {
            settings,
            geometry: Geometry::default(),
            key: None,
            motion: Motion::default(),
            field: Field::default(),
            finish: Finish::default(),
            strokes: Vec::new(),
            last_beat: None,
            accumulation: vec![[0.0; 3]; (width * height) as usize],
            fit_center: Vec3::ZERO,
            fit_radius: 0.0,
            yaw: 0.0,
            spin: 0.0,
            grow_phase: 0.0,
            trace_phase: 0.0,
            hue_phase: 0.0,
            last_time: None,
            stats: GeneratorStats::default(),
        }
    }

    pub fn settings(&self) -> &GeneratorSettings {
        &self.settings
    }

    /// Applies new settings. Animation phase (rotation, growth, trails) is
    /// kept so live tweaks never jump; geometry regenerates on next render
    /// only if a geometry input changed.
    pub fn set_settings(&mut self, settings: GeneratorSettings) {
        let settings = settings.sanitized();
        if settings.resolution != self.settings.resolution {
            let [width, height] = settings.resolution;
            self.accumulation = vec![[0.0; 3]; (width * height) as usize];
        }
        if settings.pattern != self.settings.pattern {
            self.fit_radius = 0.0;
        }
        if settings.hue != self.settings.hue {
            self.hue_phase = 0.0;
        }
        self.settings = settings;
    }

    pub fn extent(&self) -> [u32; 2] {
        self.settings.resolution
    }

    pub fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    pub fn stats(&self) -> GeneratorStats {
        self.stats
    }

    /// Renders one frame at `time` seconds into tightly packed RGBA8 rows.
    /// Bare [`AudioBands`] do as input where there is no spectrum or tempo.
    ///
    /// # Panics
    /// If `out` is not exactly `width × height × 4` bytes.
    pub fn render(&mut self, time: f64, input: impl Into<GeneratorInput>, out: &mut [u8]) {
        let input = input.into();
        let [width, height] = self.settings.resolution;
        assert_eq!(out.len(), (width * height * 4) as usize, "frame size");
        let started = Instant::now();
        let dt = self
            .last_time
            .map_or(0.0, |last| (time - last).clamp(0.0, 0.25) as f32);
        self.last_time = Some(time);
        let settings = modulated(&self.settings, &input);
        let extent = [width as usize, height as usize];
        let flow_dt = self.animate(&settings, &input, dt);

        // A swell on the beat, in size and in light.
        let pulse = settings.beat_pulse * input.pulse();
        let zoom = settings.zoom * (1.0 + pulse * 0.14);
        let brightness = settings.brightness * (1.0 + pulse * 1.1);

        let keep = settings.trails.powf(dt * 60.0);
        let trails = settings.trails > 0.0;
        parallel::rows(&mut self.accumulation, extent[0], |_, pixels| {
            if trails {
                for channel in pixels.iter_mut().flatten() {
                    *channel *= keep;
                }
            } else {
                pixels.fill([0.0; 3]);
            }
        });
        let exposure = if trails && dt > 0.0 {
            (1.0 - keep) / (1.0 - settings.trails)
        } else {
            1.0
        };

        let mut palette = Palette::from_settings(&settings, input.bands, 0.0);
        palette.hue += self.hue_phase;
        let lut: [[f32; 3]; PALETTE_ENTRIES] = std::array::from_fn(|index| {
            let color = palette.color(index as f32 / (PALETTE_ENTRIES - 1) as f32);
            color.map(|channel| channel * brightness)
        });
        let reveal = settings.reveal
            * if settings.grow_speed > 0.0 {
                smooth(self.grow_phase)
            } else {
                1.0
            };

        let mut grid = [0, 0];
        let mut drawn = 0;
        let mut strokes_cut = false;
        if settings.pattern.is_field() {
            self.geometry = Geometry::default();
            self.key = None;
            grid = self
                .field
                .draw(
                    &FieldFrame {
                        settings: &settings,
                        input: &input.scaled(settings.audio_amount),
                        flow_dt,
                        extent,
                        zoom,
                        spin: self.spin,
                        reveal,
                        palette: &lut,
                        exposure,
                    },
                    &mut self.accumulation,
                )
                .map(|side| side as u16);
        } else {
            self.shape(&settings, &input, dt, flow_dt);
            let count = self.geometry.segments.len();
            let revealed = ((count as f32 * reveal).ceil() as usize).min(count);
            strokes_cut = self.project(&settings, zoom, revealed, |t, echo| {
                let index = (t.clamp(0.0, 1.0) * (PALETTE_ENTRIES - 1) as f32) as usize;
                lut[index].map(|channel| channel * exposure * echo)
            });
            drawn = self.strokes.len() as u32;
            self.draw_strokes(settings.line_width);
        }

        self.finish.run(&settings, extent, &self.accumulation, out);

        self.stats = GeneratorStats {
            segments: self.geometry.segments.len() as u32,
            drawn,
            requested_depth: self.geometry.requested_depth,
            depth: self.geometry.depth,
            truncated: self.geometry.truncated || strokes_cut,
            planar: self.geometry.dimension != Some(crate::Dimension::Spatial),
            generate_micros: self.stats.generate_micros,
            render_micros: started.elapsed().as_micros().min(u32::MAX as u128) as u32,
            grid,
        };
    }

    /// Moves every phase on by one frame and returns how far scenes and
    /// fields advance. Speeds are integrated, so changing one never jumps.
    fn animate(&mut self, settings: &GeneratorSettings, input: &GeneratorInput, dt: f32) -> f32 {
        // A clock that jumped or restarted counts as no movement at all.
        let beats = self
            .last_beat
            .map_or(0.0, |last| input.beat - last)
            .clamp(0.0, 1.0) as f32;
        self.last_beat = Some(input.beat);
        let cycles = |per_second: f32| {
            if settings.tempo_sync {
                snap_to_tempo(per_second, input.bpm) * beats
            } else {
                per_second * dt
            }
        };
        self.yaw = (self.yaw + cycles(settings.rotate_speed * 0.5) * TAU).rem_euclid(TAU);
        self.spin = (self.spin + cycles(settings.spin_speed * 0.5) * TAU).rem_euclid(TAU);
        self.hue_phase = (self.hue_phase + settings.color_speed * 0.04 * dt).rem_euclid(1.0);
        // In time with the music, loops also start on the beat.
        let looped = |phase: f32, per_second: f32| {
            if settings.tempo_sync && per_second != 0.0 {
                let rate = f64::from(snap_to_tempo(per_second, input.bpm));
                (input.beat * rate).rem_euclid(1.0) as f32
            } else {
                (phase + per_second * dt).rem_euclid(1.0)
            }
        };
        if settings.grow_speed > 0.0 {
            self.grow_phase = looped(self.grow_phase, settings.grow_speed * 0.5);
        }
        self.trace_phase = looped(self.trace_phase, settings.trace_speed);
        let flow = settings.flow_speed * 2.0;
        if settings.tempo_sync {
            snap_to_tempo(flow, input.bpm) * beats
        } else {
            flow * dt
        }
    }

    /// Brings `self.geometry` up to date for this frame.
    fn shape(
        &mut self,
        settings: &GeneratorSettings,
        input: &GeneratorInput,
        dt: f32,
        flow_dt: f32,
    ) {
        let started = Instant::now();
        let seconds = self.last_time.unwrap_or_default() as f32;
        if settings.pattern.is_shape() {
            let key = GeometryKey::new(settings, input.bands, seconds);
            if self.key == Some(key) {
                self.ease_framing(dt);
                return;
            }
            let params = GeometryParams::from_settings(settings, input.bands, seconds);
            self.geometry = generate(&params);
            self.key = Some(key);
        } else {
            let params = GeometryParams::from_settings(settings, AudioBands::default(), 0.0);
            let [width, height] = settings.resolution.map(|side| side as f32);
            let short = width.min(height);
            let mut segments = std::mem::take(&mut self.geometry.segments);
            self.motion.draw(
                &SceneFrame {
                    settings,
                    input: &input.scaled(settings.audio_amount),
                    dt,
                    flow_dt,
                    aspect: [width / short, height / short],
                },
                params.budget / echo_copies(params.echo_copies),
                &mut segments,
            );
            self.geometry = finish_geometry(&params, segments, params.levels, params.levels, false);
            self.key = None;
        }
        self.stats.generate_micros = started.elapsed().as_micros().min(u32::MAX as u128) as u32;
        self.ease_framing(dt);
    }

    /// Eases the framing toward new geometry instead of popping.
    fn ease_framing(&mut self, dt: f32) {
        let target = self.geometry.radius.max(1e-3);
        if self.fit_radius <= 0.0 {
            self.fit_radius = target;
            self.fit_center = self.geometry.center;
        } else {
            let ease = 1.0 - (-dt * 6.0).exp();
            self.fit_radius += (target - self.fit_radius) * ease;
            self.fit_center = self.fit_center.lerp(self.geometry.center, ease);
        }
    }

    /// Projects the first `count` segments into `self.strokes`. Returns
    /// whether some had to be left out.
    fn project(
        &mut self,
        settings: &GeneratorSettings,
        zoom: f32,
        count: usize,
        color: impl Fn(f32, f32) -> [f32; 3],
    ) -> bool {
        let [width, height] = settings.resolution;
        let (yaw, roll) = match view(settings.pattern) {
            View::Orbit => (self.yaw, 0.0),
            View::Sway => (self.yaw.sin() * 0.5, 0.0),
            View::Inside => (0.0, self.yaw),
        };
        let camera = Mat3::rotation_y(yaw)
            .then(&Mat3::rotation_x(settings.tilt * FRAC_PI_2))
            .then(&Mat3::rotation_z(self.spin + roll));
        // Points are normalised by the fitted radius before projection.
        let pixels_per_unit = zoom * FIT_FRACTION * 0.5 * width.min(height) as f32;
        let half = [width as f32 * 0.5, height as f32 * 0.5];
        let inverse_radius = 1.0 / self.fit_radius;
        let project = |point: Vec3| {
            let q = camera.transform((point - self.fit_center) * inverse_radius);
            let divide = CAMERA_DISTANCE / (CAMERA_DISTANCE - q.z).max(0.2);
            let s = 1.0 + (divide - 1.0) * settings.perspective;
            let fade = 1.0 - settings.depth_fade * (1.0 - ((q.z + 1.0) * 0.5).clamp(0.0, 1.0));
            (
                [
                    half[0] + q.x * s * pixels_per_unit,
                    half[1] - q.y * s * pixels_per_unit,
                ],
                fade,
            )
        };
        let echoes: [f32; 24] = std::array::from_fn(|echo| settings.echo_fade.powi(echo as i32));
        let strokes = &mut self.strokes;
        strokes.clear();
        let mut cut = false;
        for segment in &self.geometry.segments[..count] {
            let light = echoes[(segment.echo as usize).min(23)] * segment.level;
            let base = color(segment.t, light);
            trace_intervals(segment.trace, self.trace_phase, settings, |a, b| {
                if strokes.len() >= crate::MAX_SEGMENTS {
                    cut = true;
                    return;
                }
                let (from, near) = project(segment.start.lerp(segment.end, a));
                let (to, far) = project(segment.start.lerp(segment.end, b));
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
        let [width, height] = self.settings.resolution.map(|side| side as usize);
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

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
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
fn trace_intervals(
    trace: [f32; 3],
    phase: f32,
    settings: &GeneratorSettings,
    mut draw: impl FnMut(f32, f32),
) {
    if settings.trace_length >= 1.0 {
        draw(0.0, 1.0);
        return;
    }
    if settings.trace_length <= 0.0 {
        return;
    }
    let [start, end, offset] = trace;
    let span = end - start;
    if span <= 1e-9 {
        return;
    }
    let heads = settings.trace_heads.round().clamp(1.0, 8.0) as u32;
    for head in 0..heads {
        let tip =
            (phase + offset * settings.trace_spread + head as f32 / heads as f32).rem_euclid(1.0);
        let tail = tip - settings.trace_length / heads as f32;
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

    fn intervals(trace: [f32; 3], phase: f32, settings: &GeneratorSettings) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        trace_intervals(trace, phase, settings, |a, b| out.push((a, b)));
        out
    }

    #[test]
    fn default_tracing_draws_whole_segments() {
        let settings = GeneratorSettings::default();
        assert_eq!(intervals([0.2, 0.4, 0.5], 0.7, &settings), vec![(0.0, 1.0)]);
    }

    #[test]
    fn trace_heads_clip_and_wrap_along_the_path() {
        let settings = GeneratorSettings {
            trace_length: 0.2,
            ..GeneratorSettings::default()
        };
        // Head at 0.5 lights 0.3–0.5 of the path: half of a 0.4–0.6 segment.
        let half = intervals([0.4, 0.6, 0.0], 0.5, &settings);
        assert_eq!(half.len(), 1);
        assert!(half[0].0 == 0.0 && (half[0].1 - 0.5).abs() < 1e-5);
        assert!(intervals([0.6, 0.8, 0.0], 0.5, &settings).is_empty());
        // A head at 0.05 wraps its tail onto 0.85–1.0 of the path.
        let wrapped = intervals([0.8, 1.0, 0.0], 0.05, &settings);
        assert_eq!(wrapped.len(), 1);
        assert!((wrapped[0].0 - 0.25).abs() < 1e-5 && (wrapped[0].1 - 1.0).abs() < 1e-5);
        let off = GeneratorSettings {
            trace_length: 0.0,
            ..settings
        };
        assert!(intervals([0.0, 1.0, 0.0], 0.5, &off).is_empty());
    }
    use crate::RecursivePattern;

    fn small(pattern: RecursivePattern) -> GeneratorSettings {
        GeneratorSettings {
            pattern,
            resolution: [160, 90],
            ..GeneratorSettings::default()
        }
    }

    fn frame(generator: &mut Generator, time: f64) -> Vec<u8> {
        let [w, h] = generator.extent();
        let mut out = vec![0; (w * h * 4) as usize];
        generator.render(time, AudioBands::default(), &mut out);
        out
    }

    #[test]
    fn dividing_the_picture_does_not_change_it() {
        let mut generator = Generator::new(small(RecursivePattern::MengerSponge));
        frame(&mut generator, 0.0);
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
                for stroke in &generator.strokes {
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
    fn sound_tempo_and_modulators_reach_the_picture() {
        let render = |settings: GeneratorSettings, beat: f64| {
            let mut generator = Generator::new(settings);
            let mut input = GeneratorInput::demo(0.0);
            input.beat = beat;
            let mut out = vec![0; 160 * 90 * 4];
            generator.render(0.0, input, &mut out);
            out
        };
        let still = small(RecursivePattern::Mandala);
        assert_eq!(render(still.clone(), 4.0), render(still.clone(), 4.5));
        let pulsing = GeneratorSettings {
            beat_pulse: 1.0,
            ..still.clone()
        };
        assert_ne!(render(pulsing.clone(), 4.0), render(pulsing, 4.5));
        let mut moved = still;
        moved.modulators[1] = crate::Modulator {
            source: crate::ModSource::Sine,
            target: 2,
            amount: 0.5,
            beats: 4.0,
        };
        assert_ne!(render(moved.clone(), 0.0), render(moved, 1.0));
    }

    #[test]
    fn growth_in_time_with_the_music_restarts_on_the_beat() {
        let mut generator = Generator::new(GeneratorSettings {
            tempo_sync: true,
            grow_speed: 1.0,
            ..small(RecursivePattern::HilbertCurve)
        });
        let mut out = vec![0; 160 * 90 * 4];
        let mut drawn = |beat: f64| {
            let input = GeneratorInput {
                beat,
                ..Default::default()
            };
            generator.render(beat * 0.5, input, &mut out);
            generator.stats().drawn
        };
        // Half a loop a second is four beats at 120.
        assert_eq!(drawn(8.0), 0);
        let half = drawn(10.0);
        assert!(drawn(11.5) > half && half > 0);
        assert_eq!(drawn(12.0), 0);
    }

    #[test]
    fn stopping_hue_drift_preserves_current_color() {
        let mut generator = Generator::new(GeneratorSettings {
            rotate_speed: 0.0,
            ..small(RecursivePattern::Spirograph)
        });
        frame(&mut generator, 0.0);
        let before = frame(&mut generator, 0.25);
        let mut settings = generator.settings().clone();
        settings.color_speed = 0.0;
        generator.set_settings(settings);
        assert_eq!(before, frame(&mut generator, 0.5));
    }

    #[test]
    fn trail_decay_matches_elapsed_time_at_different_frame_rates() {
        let run = |fps: u32| {
            let mut generator = Generator::new(GeneratorSettings {
                trails: 0.9,
                rotate_speed: 0.0,
                color_speed: 0.0,
                ..small(RecursivePattern::Spirograph)
            });
            frame(&mut generator, 0.0);
            generator.settings.reveal = 0.0;
            for step in 1..=fps {
                frame(&mut generator, step as f64 / fps as f64);
            }
            generator.accumulation
        };
        let a = run(30);
        let b = run(60);
        for (a, b) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn portrait_framing_keeps_planar_curve_inside_frame() {
        let mut generator = Generator::new(GeneratorSettings {
            resolution: [90, 160],
            perspective: 0.0,
            rotate_speed: 0.0,
            ..small(RecursivePattern::Spirograph)
        });
        let pixels = frame(&mut generator, 0.0);
        assert!(pixels.chunks_exact(4).any(|p| p[3] > 0));
        for y in 0..160 {
            for x in [0, 89] {
                assert_eq!(pixels[(y * 90 + x) * 4 + 3], 0);
            }
        }
    }

    #[test]
    fn every_pattern_draws_visible_pixels() {
        for pattern in RecursivePattern::ALL {
            let mut generator = Generator::new(small(pattern));
            let out = frame(&mut generator, 0.0);
            let lit = out.chunks_exact(4).filter(|p| p[3] > 0).count();
            assert!(lit > 50, "{} lit only {lit} pixels", pattern.label());
            let stats = generator.stats();
            assert_eq!(stats.segments == 0, pattern.is_field());
            assert_eq!(stats.grid != [0, 0], pattern.is_field());
        }
    }

    #[test]
    fn opaque_mode_writes_full_alpha_and_transparent_background_is_clear() {
        let mut generator = Generator::new(GeneratorSettings {
            transparent: false,
            ..small(RecursivePattern::KochSnowflake)
        });
        assert!(
            frame(&mut generator, 0.0)
                .chunks_exact(4)
                .all(|p| p[3] == 255)
        );
        let mut generator = Generator::new(small(RecursivePattern::KochSnowflake));
        let out = frame(&mut generator, 0.0);
        assert_eq!(&out[..4], &[0, 0, 0, 0], "corner stays transparent");
    }

    #[test]
    fn reveal_zero_draws_nothing_and_rendering_is_deterministic() {
        let mut generator = Generator::new(GeneratorSettings {
            reveal: 0.0,
            ..small(RecursivePattern::FractalTree)
        });
        assert!(frame(&mut generator, 0.0).iter().all(|&b| b == 0));
        let mut a = Generator::new(small(RecursivePattern::MengerSponge));
        let mut b = Generator::new(small(RecursivePattern::MengerSponge));
        assert_eq!(frame(&mut a, 0.5), frame(&mut b, 0.5));
    }

    #[test]
    fn geometry_regenerates_only_when_geometry_inputs_change() {
        let mut generator = Generator::new(small(RecursivePattern::CrystalGrowth));
        frame(&mut generator, 0.0);
        let before = generator.geometry().clone();
        let mut look = generator.settings().clone();
        look.hue = 0.1;
        look.zoom = 2.0;
        generator.set_settings(look.clone());
        frame(&mut generator, 0.1);
        assert_eq!(generator.geometry(), &before);
        look.spread = 0.9;
        generator.set_settings(look);
        frame(&mut generator, 0.2);
        assert_ne!(generator.geometry(), &before);
    }

    #[test]
    fn resolution_change_resizes_output() {
        let mut generator = Generator::new(small(RecursivePattern::HTree));
        let mut settings = generator.settings().clone();
        settings.resolution = [64, 64];
        generator.set_settings(settings);
        assert_eq!(frame(&mut generator, 0.0).len(), 64 * 64 * 4);
    }

    #[test]
    fn clip_rejects_outside_and_trims_crossing_segments() {
        assert!(clip(-10.0, -10.0, -5.0, -1.0, 0.0, 0.0, 100.0, 100.0).is_none());
        let (x0, _, x1, _) = clip(-50.0, 10.0, 150.0, 10.0, 0.0, 0.0, 100.0, 100.0).unwrap();
        assert_eq!((x0, x1), (0.0, 100.0));
        assert!(clip(f32::NAN, 0.0, 1.0, 1.0, 0.0, 0.0, 10.0, 10.0).is_none());
    }
}
