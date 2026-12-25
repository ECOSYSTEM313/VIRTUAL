//! The per-deck generator runtime: settings, sound and time in, one
//! described [`Picture`] per frame out.
//!
//! [`Generator::render`] also draws it on the processor, as straight-alpha
//! RGBA8. [`Generator::render_with`] leaves the drawing to another painter.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Instant;

use crate::field::{Field, FieldFrame};
use crate::geometry::{
    AudioBands, Geometry, GeometryParams, Palette, echo_copies, finish as finish_geometry, generate,
};
use crate::math::{Mat3, Vec3};
use crate::modulate::{GeneratorInput, modulated, snap_to_tempo};
use crate::motion::{Motion, SceneFrame, View, view};
use crate::painter::Painter;
use crate::picture::{Camera, Drawing, Lines, PALETTE_ENTRIES, Painted, Picture, Trace};
use crate::settings::GeneratorSettings;

/// Fraction of half the shortest frame dimension the fitted bounding sphere fills.
const FIT_FRACTION: f32 = 0.9;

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
    /// Drawn on the graphics card rather than the processor.
    pub graphics_card: bool,
}

pub struct Generator {
    settings: GeneratorSettings,
    geometry: Geometry,
    key: Option<GeometryKey>,
    motion: Motion,
    revision: u64,
    field: Field,
    painter: Painter,
    /// The next picture has nothing to build on.
    fresh: bool,
    last_beat: Option<f64>,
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
        Self {
            settings: settings.sanitized(),
            geometry: Geometry::default(),
            key: None,
            motion: Motion::default(),
            revision: 0,
            field: Field::default(),
            painter: Painter::default(),
            fresh: true,
            last_beat: None,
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
        self.fresh |= settings.resolution != self.settings.resolution;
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

    /// Renders one frame at `time` seconds into tightly packed RGBA8 rows, on
    /// the processor. Bare [`AudioBands`] do as input where there is no
    /// spectrum or tempo.
    ///
    /// # Panics
    /// If `out` is not exactly `width × height × 4` bytes.
    pub fn render(&mut self, time: f64, input: impl Into<GeneratorInput>, out: &mut [u8]) {
        let mut painter = std::mem::take(&mut self.painter);
        self.render_with(time, input, |picture| painter.paint(picture, out));
        self.painter = painter;
    }

    /// Starts the picture anew: trails, and fields that grow. For a painter
    /// that takes over from another one and has none of its memory.
    pub fn restart_picture(&mut self) {
        self.fresh = true;
        self.painter = Painter::default();
        self.field.restart();
    }

    /// Works out the frame at `time` seconds and has `paint` draw it. One
    /// painter has to see every frame, or trails and growing fields suffer.
    pub fn render_with(
        &mut self,
        time: f64,
        input: impl Into<GeneratorInput>,
        paint: impl FnOnce(&Picture) -> Painted,
    ) {
        let input = input.into();
        let [width, height] = self.settings.resolution;
        let started = Instant::now();
        let dt = self
            .last_time
            .map_or(0.0, |last| (time - last).clamp(0.0, 0.25) as f32);
        self.last_time = Some(time);
        let settings = modulated(&self.settings, &input);
        let flow_dt = self.animate(&settings, &input, dt);

        // A swell on the beat, in size and in light.
        let pulse = settings.beat_pulse * input.pulse();
        let zoom = settings.zoom * (1.0 + pulse * 0.14);
        let brightness = settings.brightness * (1.0 + pulse * 1.1);

        let (keep, exposure) = if settings.trails > 0.0 {
            let keep = settings.trails.powf(dt * 60.0);
            let exposure = if dt > 0.0 {
                (1.0 - keep) / (1.0 - settings.trails)
            } else {
                1.0
            };
            (keep, exposure)
        } else {
            (0.0, 1.0)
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

        let field = self.field.picture(&FieldFrame {
            settings: &settings,
            input: &input.scaled(settings.audio_amount),
            flow_dt,
            zoom,
            spin: self.spin,
            reveal,
        });
        let drawing = if let Some(field) = field {
            self.geometry = Geometry::default();
            self.key = None;
            Drawing::Field(field)
        } else {
            self.shape(&settings, &input, dt, flow_dt);
            let count = self.geometry.segments.len();
            Drawing::Lines(Lines {
                segments: &self.geometry.segments,
                revision: self.revision,
                revealed: ((count as f32 * reveal).ceil() as usize).min(count),
                camera: self.camera(&settings, zoom),
                trace: Trace {
                    length: settings.trace_length,
                    heads: settings.trace_heads.round().clamp(1.0, 8.0) as u32,
                    spread: settings.trace_spread,
                    phase: self.trace_phase,
                },
                echoes: std::array::from_fn(|echo| settings.echo_fade.powi(echo as i32)),
                width: settings.line_width,
            })
        };
        let painted = paint(&Picture {
            extent: [width, height],
            fresh: self.fresh,
            keep,
            exposure,
            palette: &lut,
            drawing,
            wedges: settings.kaleidoscope.round().max(1.0) as u32,
            glow: settings.glow,
            transparent: settings.transparent,
        });
        self.fresh = false;

        self.stats = GeneratorStats {
            segments: self.geometry.segments.len() as u32,
            drawn: painted.drawn,
            requested_depth: self.geometry.requested_depth,
            depth: self.geometry.depth,
            truncated: self.geometry.truncated || painted.cut,
            planar: self.geometry.dimension != Some(crate::Dimension::Spatial),
            generate_micros: self.stats.generate_micros,
            render_micros: started.elapsed().as_micros().min(u32::MAX as u128) as u32,
            grid: painted.grid,
            graphics_card: painted.graphics_card,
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
        self.revision += 1;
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

    fn camera(&self, settings: &GeneratorSettings, zoom: f32) -> Camera {
        let [width, height] = settings.resolution;
        let (yaw, roll) = match view(settings.pattern) {
            View::Orbit => (self.yaw, 0.0),
            View::Sway => (self.yaw.sin() * 0.5, 0.0),
            View::Inside => (0.0, self.yaw),
        };
        Camera {
            turn: Mat3::rotation_y(yaw)
                .then(&Mat3::rotation_x(settings.tilt * FRAC_PI_2))
                .then(&Mat3::rotation_z(self.spin + roll)),
            center: self.fit_center,
            inverse_radius: 1.0 / self.fit_radius,
            pixels_per_unit: zoom * FIT_FRACTION * 0.5 * width.min(height) as f32,
            perspective: settings.perspective,
            depth_fade: settings.depth_fade,
        }
    }
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            generator.painter.accumulation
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
}
