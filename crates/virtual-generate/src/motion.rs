//! Scenes that move by themselves: sound drawn as lines, tunnels, stars,
//! linked points, particles in a current and strange attractors.
//!
//! A scene emits line segments in a frame-sized space: the shorter side of
//! the picture spans −1‥1 and the longer side −aspect‥aspect. From there on
//! they share the camera, colours, echoes and tracing of the fixed shapes.

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use crate::geometry::Segment;
use crate::math::{Rng, Vec3, mix64};
use crate::modulate::{GeneratorInput, SPECTRUM_BINS};
use crate::settings::{GeneratorSettings, RecursivePattern};

/// One frame's inputs, with sound already scaled by the audio amount.
pub(crate) struct SceneFrame<'a> {
    pub settings: &'a GeneratorSettings,
    pub input: &'a GeneratorInput,
    pub dt: f32,
    /// Seconds of movement in this frame, after the flow speed.
    pub flow_dt: f32,
    pub aspect: [f32; 2],
}

/// How a scene is looked at. Turning a flat picture edge-on would make it
/// disappear, so only true 3D scenes orbit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum View {
    /// The turntable goes all the way around.
    Orbit,
    /// The turntable swings gently from side to side.
    Sway,
    /// The viewer is inside; the turntable rolls the picture instead.
    Inside,
}

pub(crate) const fn view(pattern: RecursivePattern) -> View {
    use RecursivePattern::*;
    match pattern {
        SpectrumBars | SpectrumRing | Oscilloscope | SpectrumTerrain | FlowField | Phyllotaxis => {
            View::Sway
        }
        Wormhole | Starfield => View::Inside,
        _ => View::Orbit,
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Particle {
    position: Vec3,
    age: f32,
    life: f32,
    tone: f32,
}

/// One ridge of the terrain or one ring of the tunnel, remembering the
/// sound it was born with.
#[derive(Clone, Copy)]
struct Row {
    id: i64,
    levels: [f32; SPECTRUM_BINS],
    bass: f32,
}

pub(crate) struct Motion {
    key: Option<(RecursivePattern, u32)>,
    /// Kept in double precision: a show runs for hours and small steps must
    /// still count at the end of it.
    flow: f64,
    rng: Rng,
    particles: Vec<Particle>,
    rows: VecDeque<Row>,
    thread: VecDeque<Vec3>,
    head: Vec3,
    pending_steps: f32,
    levels: [f32; SPECTRUM_BINS],
    peaks: [f32; SPECTRUM_BINS],
    bass: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            key: None,
            flow: 0.0,
            rng: Rng::new(0),
            particles: Vec::new(),
            rows: VecDeque::new(),
            thread: VecDeque::new(),
            head: Vec3::ZERO,
            pending_steps: 0.0,
            levels: [0.0; SPECTRUM_BINS],
            peaks: [0.0; SPECTRUM_BINS],
            bass: 0.0,
        }
    }
}

struct Pen<'a> {
    out: &'a mut Vec<Segment>,
    budget: usize,
}

impl Pen<'_> {
    fn line(&mut self, start: Vec3, end: Vec3, t: f32, level: f32) {
        if self.out.len() < self.budget && level > 0.002 {
            self.out.push(Segment {
                start,
                end,
                t: t.clamp(0.0, 1.0),
                trace: [0.0, 1.0, 0.0],
                echo: 0,
                level,
            });
        }
    }
}

impl Motion {
    /// Advances the scene and writes its segments into `out`.
    pub fn draw(&mut self, frame: &SceneFrame, budget: usize, out: &mut Vec<Segment>) {
        out.clear();
        let settings = frame.settings;
        let key = (settings.pattern, settings.seed);
        if self.key != Some(key) {
            // The clock runs on, so changing the scene never stutters.
            *self = Self {
                key: Some(key),
                flow: self.flow,
                rng: Rng::new(u64::from(settings.seed)),
                levels: self.levels,
                peaks: self.peaks,
                bass: self.bass,
                ..Self::default()
            };
        }
        self.flow += f64::from(frame.flow_dt);
        self.listen(frame);
        let mut pen = Pen { out, budget };
        use RecursivePattern::*;
        match settings.pattern {
            SpectrumBars => self.bars(frame, &mut pen),
            SpectrumRing => self.ring(frame, &mut pen),
            Oscilloscope => scope(frame, &mut pen),
            SpectrumTerrain => self.terrain(frame, &mut pen),
            Wormhole => self.wormhole(frame, &mut pen),
            Starfield => self.starfield(frame, &mut pen),
            Plexus => self.plexus(frame, &mut pen),
            Phyllotaxis => self.phyllotaxis(frame, &mut pen),
            FlowField => self.flow_field(frame, &mut pen),
            StrangeAttractor => self.attractor(frame, &mut pen),
            _ => {}
        }
    }

    /// Meters that jump up with the sound and sink back.
    fn listen(&mut self, frame: &SceneFrame) {
        let fall = (-7.0 * frame.dt).exp();
        let peak_fall = 0.35 * frame.dt;
        for ((level, peak), &heard) in self
            .levels
            .iter_mut()
            .zip(&mut self.peaks)
            .zip(&frame.input.spectrum)
        {
            *level = heard.max(*level * fall);
            *peak = level.max(*peak - peak_fall);
        }
        self.bass = frame.input.bands.bass.max(self.bass * fall);
    }

    /// Angle that turns `cycles` times per unit of flow.
    fn turn(&self, cycles: f64) -> f32 {
        ((self.flow * cycles).rem_euclid(1.0) * std::f64::consts::TAU) as f32
    }

    fn bars(&self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 12 + (s.depth * 52.0) as usize;
        let [half_width, _] = frame.aspect;
        let slot = 2.0 * half_width / count as f32;
        let bar = slot * (0.35 + s.spread * 0.6) * 0.5;
        // Lit steps, like a level meter, from the floor or from the middle.
        let ticks = 40;
        let height = 0.5 + s.scale * 1.8;
        let floor = -(1.0 - s.twist).clamp(0.0, 1.0) * height * 0.5;
        let up = 1.0 - s.twist * 0.5;
        for index in 0..count {
            let x = -half_width + slot * (index as f32 + 0.5);
            let at = (index as f32 + 0.5) / count as f32;
            let level = sample(&self.levels, at);
            let peak = sample(&self.peaks, at);
            let mut tick = |step: usize, level: f32| {
                let h = step as f32 / ticks as f32 * height;
                for (y, on) in [
                    (floor + h * up, true),
                    (floor - h * s.twist * 0.5, step > 0),
                ] {
                    if on && (s.twist > 0.0 || y >= floor) {
                        pen.line(
                            Vec3::new(x - bar, y, 0.0),
                            Vec3::new(x + bar, y, 0.0),
                            step as f32 / ticks as f32,
                            level,
                        );
                    }
                    if s.twist == 0.0 {
                        break;
                    }
                }
            };
            for step in 0..=(level * ticks as f32) as usize {
                tick(step, 1.0);
            }
            if peak > 0.02 {
                tick((peak * ticks as f32) as usize + 1, 1.6);
            }
        }
    }

    fn ring(&self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 48 + (s.depth * 160.0) as usize;
        let inner = 0.2 + s.spread * 0.6 + self.bass * 0.08;
        let reach = (1.05 - inner) * (0.6 + s.scale * 1.4);
        let turn = self.turn(0.04);
        let swirl = (s.twist - 0.35) * 2.0;
        let point = |angle: f32, radius: f32| {
            let angle = angle + turn + swirl * (radius - inner);
            Vec3::new(radius * angle.sin(), radius * angle.cos(), 0.0)
        };
        let mut outline: Option<Vec3> = None;
        let mut first = Vec3::ZERO;
        for index in 0..count {
            // Low notes at the top, both halves alike, so there is no seam.
            let around = index as f32 / count as f32;
            let level = sample(&self.levels, 1.0 - (around * 2.0 - 1.0).abs());
            let angle = around * TAU;
            let tip = inner + 0.015 + level * reach;
            let steps = 1 + (level * 5.0) as u32;
            for step in 0..steps {
                let along = |k: u32| inner + (tip - inner) * k as f32 / steps as f32;
                pen.line(
                    point(angle, along(step)),
                    point(angle, along(step + 1)),
                    level * (step as f32 + 1.0) / steps as f32,
                    1.0,
                );
            }
            let edge = point(angle, inner * 0.94 - level * inner * 0.35);
            if let Some(previous) = outline {
                pen.line(previous, edge, 0.0, 0.8);
            } else {
                first = edge;
            }
            outline = Some(edge);
        }
        if let Some(last) = outline {
            pen.line(last, first, 0.0, 0.8);
        }
    }

    /// Adds newborn rows as the scene scrolls. Row 0 is always the present.
    fn scroll(&mut self, rows: usize, per_flow: f64) -> f32 {
        let position = self.flow * per_flow;
        let newest = position.floor() as i64;
        let first = self.rows.front().map_or(newest - rows as i64, |row| row.id);
        for id in (first + 1).max(newest - rows as i64)..=newest {
            let empty = self.rows.len() < rows && id < newest;
            self.rows.push_front(Row {
                id,
                levels: if empty {
                    [0.0; SPECTRUM_BINS]
                } else {
                    self.levels
                },
                bass: if empty { 0.0 } else { self.bass },
            });
        }
        self.rows.truncate(rows + 1);
        if let Some(row) = self.rows.front_mut() {
            row.levels = self.levels;
            row.bass = self.bass;
        }
        position.rem_euclid(1.0) as f32
    }

    fn terrain(&mut self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 14 + (s.depth * 50.0) as usize;
        let fraction = self.scroll(count, 5.0);
        let half_width = frame.aspect[0] * 1.25;
        let points = 96;
        let seed = u64::from(s.seed);
        let height = 0.25 + s.scale * 0.9;
        for (index, row) in self.rows.iter().enumerate() {
            let far = ((index as f32 + fraction) / count as f32).min(1.0);
            let depth = 0.9 - far * 3.2;
            let level = (1.0 - far).powf(0.8) * if index == 0 { fraction } else { 1.0 };
            let point = |k: usize| {
                let across = k as f32 / points as f32;
                let x = -half_width + 2.0 * half_width * across;
                // Low notes in the middle, falling away to both sides.
                let side = (across * 2.0 - 1.0).abs();
                let heard = sample(&row.levels, side * 0.92) * (1.1 - side * 0.5);
                let hill = noise(x * 1.6, 0.5, row.id, 0.13, seed) * 0.6 + 0.5;
                let rough = noise(x * 9.0, 3.0, row.id, 0.6, seed) * s.randomness * 0.25;
                let lift = heard * (0.3 + s.spread * 1.2) + hill * hill * s.twist * 0.8 + rough;
                (Vec3::new(x, -0.45 + lift * height, depth), lift)
            };
            let mut previous = point(0);
            for k in 1..=points {
                let next = point(k);
                let tone = (previous.1 + next.1) * 0.5;
                pen.line(previous.0, next.0, tone, level * (0.35 + tone));
                previous = next;
            }
        }
    }

    fn wormhole(&mut self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 14 + (s.depth * 60.0) as usize;
        let fraction = self.scroll(count, 9.0);
        let sides = (s.symmetry.round() as usize).max(3);
        // Twelve sides and up reads as a circle, so draw a real one.
        let corners = if sides >= 12 { 60 } else { sides };
        let sway = [self.turn(0.11), self.turn(0.083)];
        let bend = s.spread * 1.6;
        let radius = 0.35 + s.scale * 1.3;
        let point = |row: &Row, far: f32, corner: usize| {
            let zoom = 0.42 / (far * 3.4 + 0.16);
            let center = |phase: f32| {
                Vec3::new(
                    (phase * 2.2 + sway[0]).sin() - sway[0].sin(),
                    (phase * 1.7 + sway[1]).cos() - sway[1].cos(),
                    0.0,
                ) * bend
            };
            let part = corner as f32 / corners as f32;
            let heard = sample(&row.levels, 1.0 - (part * 2.0 - 1.0).abs());
            let wide = radius * (1.0 + row.bass * 0.3 + heard * 0.35);
            let twist = f64::from(s.twist - 0.35) * 0.45 * row.id as f64;
            let angle = part * TAU + twist.rem_euclid(std::f64::consts::TAU) as f32;
            let at = Vec3::new(wide * angle.sin(), wide * angle.cos(), 0.0);
            (at + center(far)) * zoom
        };
        let far = |index: usize| ((index as f32 + fraction) / count as f32).min(1.0);
        let every = if corners > 12 { corners / 12 } else { 1 };
        for (index, row) in self.rows.iter().enumerate() {
            let near = far(index);
            let level = (1.0 - near) * (near * 14.0).min(1.0) * (0.55 + row.bass);
            for corner in 0..corners {
                pen.line(
                    point(row, near, corner),
                    point(row, near, (corner + 1) % corners),
                    near,
                    level * 1.6,
                );
            }
            if let Some(next) = self.rows.get(index + 1) {
                for corner in (0..corners).step_by(every) {
                    pen.line(
                        point(row, near, corner),
                        point(next, far(index + 1), corner),
                        near,
                        level * 0.6,
                    );
                }
            }
        }
    }

    fn starfield(&mut self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 200 + (s.depth * 2_800.0) as usize;
        let [w, h] = frame.aspect;
        let born = |rng: &mut Rng, z: f32| Particle {
            position: Vec3::new(rng.jitter(w * 5.0), rng.jitter(h * 5.0), z),
            age: 0.0,
            life: 0.4 + rng.next_f32(),
            tone: rng.next_f32(),
        };
        while self.particles.len() < count {
            let z = self.rng.next_f32().max(0.03);
            let mut star = born(&mut self.rng, z);
            // The first sky is already lit; later stars fade in.
            star.age = 1.0;
            self.particles.push(star);
        }
        self.particles.truncate(count);
        let swirl = (s.twist - 0.35) * 2.5;
        let size = 0.12 + s.scale * 0.26;
        let place = |p: Vec3, z: f32| {
            let (sin, cos) = (swirl * (1.0 - z)).sin_cos();
            let zoom = size / z.max(0.01);
            Vec3::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos, 0.0) * zoom
        };
        let speed = 0.45 * (1.0 + self.bass * 1.5);
        for star in &mut self.particles {
            star.position.z -= frame.flow_dt * speed * star.life;
            star.age += frame.dt;
            let z = star.position.z;
            let head = place(star.position, z);
            if z < 0.015 || head.x.abs() > w * 1.8 || head.y.abs() > h * 1.8 {
                *star = born(&mut self.rng, 1.0);
                continue;
            }
            // Always a little length, so a still sky shows points.
            let tail = z + 0.002 + s.spread * 0.12 * star.life;
            let level = (1.0 - z).powf(1.4) * 1.8 * (star.age * 3.0).min(1.0);
            pen.line(place(star.position, tail), head, star.tone, level);
        }
    }

    fn plexus(&self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 24 + (s.depth * 176.0) as usize;
        let [w, h] = frame.aspect;
        let seed = u64::from(s.seed);
        let wander = s.twist * 0.8;
        let size = (0.45 + s.scale * 1.1) * (1.0 + self.bass * 0.2);
        let points: Vec<(Vec3, f32)> = (0..count as u64)
            .map(|index| {
                let unit = |salt: u64| hash(seed, index, salt);
                let drift = |salt: u64| {
                    let rate = 0.03 + 0.07 * f64::from(unit(salt));
                    (self.turn(rate) + unit(salt + 1) * TAU).sin() * wander
                };
                let at = |salt: u64| unit(salt) * 2.0 - 1.0;
                let home = Vec3::new(at(0) * w + drift(3), at(1) * h + drift(5), at(2) + drift(7));
                (home * size, unit(9))
            })
            .collect();
        let reach = (0.3 + s.spread * 0.8) * size;
        for (index, &(a, tone)) in points.iter().enumerate() {
            let heard = sample(&self.levels, tone);
            let dot = 0.006 + heard * 0.03;
            pen.line(
                a - Vec3::X * dot,
                a + Vec3::X * dot,
                tone,
                1.6 + heard * 3.0,
            );
            pen.line(
                a - Vec3::Y * dot,
                a + Vec3::Y * dot,
                tone,
                1.6 + heard * 3.0,
            );
            for &(b, other) in &points[index + 1..] {
                let distance = (a - b).length();
                if distance < reach {
                    let near = 1.0 - distance / reach;
                    pen.line(
                        a,
                        b,
                        (tone + other) * 0.5,
                        near * near * (1.0 + frame.input.bands.high * 2.0),
                    );
                }
            }
        }
    }

    fn phyllotaxis(&self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 120 + (s.depth * 1_100.0) as usize;
        let growth = self.flow * 14.0;
        let newest = growth.floor() as i64;
        let fraction = growth.rem_euclid(1.0) as f32;
        let golden = 2.399_963_229_728_653 + f64::from(s.twist - 0.35) * 0.035;
        let reach = 0.45 + s.scale * 0.9;
        const CORNERS: usize = 6;
        for index in 0..count {
            // Each floret keeps its own angle while it is pushed outward.
            let angle =
                ((newest - index as i64) as f64 * golden).rem_euclid(std::f64::consts::TAU) as f32;
            let age = (index as f32 + fraction) / count as f32;
            let radius = age.sqrt();
            let heard = sample(&self.levels, radius);
            let outward = Vec3::new(angle.cos(), angle.sin(), 0.0);
            let across = Vec3::new(-angle.sin(), angle.cos(), 0.0);
            let dome = 0.55 * (1.0 - radius * radius) - 0.2 + heard * 0.3;
            let center = (outward * radius + Vec3::Z * dome) * reach;
            let size = (0.008 + s.spread * 0.055 * radius) * (1.0 + heard * 1.8) * reach;
            let corner = |k: usize| {
                let (sin, cos) = (k as f32 / CORNERS as f32 * TAU).sin_cos();
                center + outward * (cos * size * 1.5) + across * (sin * size)
            };
            let level = (1.0 - radius.powi(8)) * (age * count as f32).min(1.0) * (1.0 + heard);
            for k in 0..CORNERS {
                pen.line(corner(k), corner(k + 1), radius, level);
            }
        }
    }

    fn flow_field(&mut self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let count = 800 + (s.depth * s.depth * 15_000.0) as usize;
        let [w, h] = [frame.aspect[0] * 1.15, frame.aspect[1] * 1.15];
        let seed = u64::from(s.seed);
        let born = |rng: &mut Rng| Particle {
            position: Vec3::new(rng.jitter(2.0 * w), rng.jitter(2.0 * h), 0.0),
            age: 0.0,
            life: 1.0 + rng.next_f32() * 3.0,
            tone: 0.0,
        };
        while self.particles.len() < count {
            let mut particle = born(&mut self.rng);
            particle.age = particle.life * self.rng.next_f32();
            self.particles.push(particle);
        }
        self.particles.truncate(count);
        let frequency = 0.7 + (1.0 - s.spread) * 2.6;
        let layer = self.flow * 0.22;
        let (cell, between) = (layer.floor() as i64, layer.rem_euclid(1.0) as f32);
        let speed = (0.35 + s.scale * 0.9) * (1.0 + self.bass * 1.6);
        // A second, turned layer of finer eddies breaks up the large ones.
        let field = |x: f32, y: f32| {
            noise_at(x, y, cell, between, seed)
                + 0.45
                    * noise_at(
                        x * 1.6 - y * 1.2 + 7.3,
                        x * 1.2 + y * 1.6 - 2.9,
                        cell,
                        between,
                        seed ^ 0x5EED,
                    )
        };
        for particle in &mut self.particles {
            let start = particle.position;
            let (x, y) = (start.x * frequency, start.y * frequency);
            // The curl of a height field never bunches particles up.
            const STEP: f32 = 0.05;
            let here = field(x, y);
            let slope_x = (field(x + STEP, y) - here) / STEP;
            let slope_y = (field(x, y + STEP) - here) / STEP;
            let shake = s.randomness * 0.8;
            let velocity = Vec3::new(
                slope_y + s.twist * 0.35 + self.rng.jitter(shake),
                -slope_x + self.rng.jitter(shake),
                0.0,
            );
            let end = start + velocity * (speed * frame.flow_dt * 0.5);
            particle.position = end;
            particle.age += frame.flow_dt;
            particle.tone = here * 0.6 + 0.5;
            let fade = (particle.age / particle.life * PI).sin().max(0.0);
            pen.line(start, end, particle.tone, fade * 0.8);
            if particle.age >= particle.life || end.x.abs() > w || end.y.abs() > h {
                *particle = born(&mut self.rng);
            }
        }
    }

    fn attractor(&mut self, frame: &SceneFrame, pen: &mut Pen) {
        let s = frame.settings;
        let kind = ((s.spread * 4.0) as usize).min(3);
        let length = 1_200 + (s.depth * 9_000.0) as usize;
        let bias = s.twist - 0.35;
        if self.thread.is_empty() || self.particles.len() != kind {
            // `particles` is unused here; its length remembers the system.
            self.particles = vec![Particle::default(); kind];
            self.thread.clear();
            self.head = Vec3::new(0.1, 0.12, 0.2);
            for _ in 0..800 {
                self.head = attractor_step(kind, self.head, bias);
            }
        }
        self.pending_steps += frame.flow_dt * 420.0;
        let mut steps = self.pending_steps as usize;
        self.pending_steps -= steps as f32;
        // Arrive as a finished figure instead of growing from a dot.
        steps += length.saturating_sub(self.thread.len() + steps);
        for _ in 0..steps.min(length) {
            self.head = attractor_step(kind, self.head, bias);
            self.thread.push_back(self.head);
        }
        while self.thread.len() > length {
            self.thread.pop_front();
        }
        let size = (0.45 + s.scale * 0.95) * (1.0 + self.bass * 0.2);
        let count = self.thread.len() as f32;
        let mut previous: Option<Vec3> = None;
        for (index, &point) in self.thread.iter().enumerate() {
            let along = index as f32 / count;
            let heard = sample(&self.levels, along) * 0.12;
            let at = attractor_view(kind, point) * (size * (1.0 + heard));
            if let Some(previous) = previous {
                pen.line(previous, at, along, 0.12 + 0.88 * along * along);
            }
            previous = Some(at);
        }
    }
}

fn scope(frame: &SceneFrame, pen: &mut Pen) {
    let s = frame.settings;
    let points = &frame.input.scope;
    let copies = 1 + (s.spread * 8.0) as usize;
    let half_width = frame.aspect[0];
    let height = 0.25 + s.scale * 1.1;
    let count = points.len();
    for copy in 0..copies {
        let shrink = 1.0 - copy as f32 / copies as f32;
        let point = |k: usize| {
            // Meet at both ends so the ring closes.
            let window = ((k as f32 / (count - 1) as f32) * PI)
                .sin()
                .max(0.0)
                .powf(0.35);
            let value = points[k.min(count - 1)] * window * height * shrink;
            let across = k as f32 / (count - 1) as f32;
            let flat = Vec3::new((across * 2.0 - 1.0) * half_width, value, 0.0);
            let angle = across * TAU;
            let radius = 0.55 + value * 0.6;
            let round = Vec3::new(radius * angle.sin(), radius * angle.cos(), 0.0);
            flat.lerp(round, s.twist)
        };
        for (k, value) in points.iter().enumerate().skip(1) {
            let tone = (value.abs() * 0.8 + copy as f32 / copies as f32).min(1.0);
            pen.line(point(k - 1), point(k), tone, 0.35 + 1.4 * shrink * shrink);
        }
    }
}

/// Reads meters between their steps; `at` runs 0‥1 from low to high.
fn sample(levels: &[f32; SPECTRUM_BINS], at: f32) -> f32 {
    let position = at.clamp(0.0, 1.0) * (SPECTRUM_BINS - 1) as f32;
    let low = position as usize;
    let high = (low + 1).min(SPECTRUM_BINS - 1);
    levels[low] + (levels[high] - levels[low]) * (position - low as f32)
}

/// Uniform in `[0, 1)`, fixed for each element.
fn hash(seed: u64, index: u64, salt: u64) -> f32 {
    let bits = mix64(seed ^ index.wrapping_mul(0x9E37_79B9) ^ (salt << 48));
    (bits >> 40) as f32 / (1u64 << 24) as f32
}

/// Smooth noise in `[-1, 1]`; the third axis is split so it can run for
/// hours without losing its fine steps.
fn noise_at(x: f32, y: f32, layer: i64, between: f32, seed: u64) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (fx as i64, fy as i64);
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty, tz) = (ease(x - fx), ease(y - fy), ease(between));
    // A slope at every corner instead of a height, so currents run in every
    // direction and the lattice behind them does not show.
    let (dx_in, dy_in) = (x - fx, y - fy);
    let corner = |dx: i64, dy: i64, dz: i64| {
        let bits = mix64(
            seed ^ ((ix + dx) as u64).wrapping_mul(0x8DA6_B343)
                ^ ((iy + dy) as u64).wrapping_mul(0xD816_3841)
                ^ ((layer + dz) as u64).wrapping_mul(0xCB1A_B31F),
        );
        let part = |shift: u32| ((bits >> shift) & 0xFFFF) as f32 / 32_768.0 - 1.0;
        (part(8) * (dx_in - dx as f32) + part(32) * (dy_in - dy as f32)) * 1.5
    };
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let plane = |dz: i64| {
        mix(
            mix(corner(0, 0, dz), corner(1, 0, dz), tx),
            mix(corner(0, 1, dz), corner(1, 1, dz), tx),
            ty,
        )
    };
    mix(plane(0), plane(1), tz).clamp(-1.0, 1.0)
}

/// Noise for row `id` of a scrolling scene, `step` apart from its neighbour.
fn noise(x: f32, y: f32, id: i64, step: f64, seed: u64) -> f32 {
    let layer = id as f64 * step;
    noise_at(
        x,
        y,
        layer.floor() as i64,
        layer.rem_euclid(1.0) as f32,
        seed,
    )
}

/// One step along Lorenz, Aizawa, Thomas or Halvorsen.
fn attractor_step(kind: usize, p: Vec3, bias: f32) -> Vec3 {
    let slope = |p: Vec3| match kind {
        0 => {
            let rho = 28.0 + bias * 16.0;
            Vec3::new(
                10.0 * (p.y - p.x),
                p.x * (rho - p.z) - p.y,
                p.x * p.y - 8.0 / 3.0 * p.z,
            )
        }
        1 => {
            let d = 3.5 + bias * 1.2;
            Vec3::new(
                (p.z - 0.7) * p.x - d * p.y,
                d * p.x + (p.z - 0.7) * p.y,
                0.6 + 0.95 * p.z - p.z.powi(3) / 3.0 - (p.x * p.x + p.y * p.y) * (1.0 + 0.25 * p.z)
                    + 0.1 * p.z * p.x.powi(3),
            )
        }
        2 => {
            let b = 0.19 + bias * 0.05;
            Vec3::new(
                p.y.sin() - b * p.x,
                p.z.sin() - b * p.y,
                p.x.sin() - b * p.z,
            )
        }
        _ => {
            let a = 1.4 + bias * 0.35;
            Vec3::new(
                -a * p.x - 4.0 * p.y - 4.0 * p.z - p.y * p.y,
                -a * p.y - 4.0 * p.z - 4.0 * p.x - p.z * p.z,
                -a * p.z - 4.0 * p.x - 4.0 * p.y - p.x * p.x,
            )
        }
    };
    let dt = [0.007, 0.014, 0.07, 0.006][kind];
    let middle = p + slope(p) * (dt * 0.5);
    let next = p + slope(middle) * dt;
    if next.length() < 1_000.0 {
        next
    } else {
        // An extreme parameter can throw the thread out; start over.
        Vec3::new(0.1, 0.12, 0.2)
    }
}

/// Centres each system and brings it to a common size.
fn attractor_view(kind: usize, p: Vec3) -> Vec3 {
    match kind {
        0 => Vec3::new(p.x, p.z - 25.0, p.y) * (1.0 / 28.0),
        1 => Vec3::new(p.x, p.z - 0.6, p.y) * (1.0 / 1.6),
        2 => p * (1.0 / 4.6),
        _ => (p + Vec3::new(3.5, 3.5, 3.5)) * (1.0 / 11.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVING: [RecursivePattern; 10] = [
        RecursivePattern::SpectrumBars,
        RecursivePattern::SpectrumRing,
        RecursivePattern::Oscilloscope,
        RecursivePattern::SpectrumTerrain,
        RecursivePattern::Wormhole,
        RecursivePattern::Starfield,
        RecursivePattern::Plexus,
        RecursivePattern::Phyllotaxis,
        RecursivePattern::FlowField,
        RecursivePattern::StrangeAttractor,
    ];

    fn run(settings: &GeneratorSettings, input: impl Fn(u32) -> GeneratorInput) -> Vec<Segment> {
        let mut motion = Motion::default();
        let mut out = Vec::new();
        for step in 0..40 {
            motion.draw(
                &SceneFrame {
                    settings,
                    input: &input(step),
                    dt: 1.0 / 60.0,
                    flow_dt: 1.0 / 60.0,
                    aspect: [16.0 / 9.0, 1.0],
                },
                200_000,
                &mut out,
            );
        }
        out
    }

    #[test]
    fn scenes_stay_finite_repeatable_and_within_budget_at_every_extreme() {
        let demo = |step: u32| GeneratorInput::demo(f64::from(step) / 60.0);
        for pattern in MOVING {
            for extreme in [0.0, 0.35, 1.0] {
                let settings = GeneratorSettings {
                    pattern,
                    depth: extreme,
                    scale: extreme,
                    spread: extreme,
                    twist: extreme,
                    randomness: extreme,
                    ..Default::default()
                };
                let segments = run(&settings, demo);
                assert!(!segments.is_empty(), "{pattern:?} at {extreme}");
                assert!(segments.len() < 60_000, "{pattern:?}: {}", segments.len());
                for segment in &segments {
                    for v in [segment.start, segment.end] {
                        assert!(v.length().is_finite() && v.length() < 60.0, "{pattern:?}");
                    }
                    assert!((0.0..=1.0).contains(&segment.t) && segment.level.is_finite());
                }
                assert_eq!(segments, run(&settings, demo), "{pattern:?}");
            }
        }
    }

    #[test]
    fn sound_scenes_follow_the_sound() {
        for pattern in &MOVING[..4] {
            let settings = GeneratorSettings {
                pattern: *pattern,
                ..Default::default()
            };
            let quiet = run(&settings, |_| GeneratorInput::default());
            let loud = run(&settings, |step| {
                GeneratorInput::demo(f64::from(step) / 60.0)
            });
            assert_ne!(quiet, loud, "{pattern:?}");
        }
        // One pure note lifts its own bar and no other.
        let settings = GeneratorSettings {
            pattern: RecursivePattern::SpectrumBars,
            twist: 0.0,
            ..Default::default()
        };
        let mut input = GeneratorInput::default();
        input.spectrum[SPECTRUM_BINS / 2] = 1.0;
        let bars = run(&settings, |_| input);
        let top = bars
            .iter()
            .max_by(|a, b| a.start.y.total_cmp(&b.start.y))
            .unwrap();
        assert!(top.start.x.abs() < 0.2, "{:?}", top.start);
    }

    #[test]
    fn a_long_show_moves_as_finely_as_a_new_one() {
        let settings = GeneratorSettings {
            pattern: RecursivePattern::Phyllotaxis,
            ..Default::default()
        };
        let mut motion = Motion {
            flow: 200_000.0,
            ..Default::default()
        };
        let input = GeneratorInput::default();
        let mut step = || {
            let mut out = Vec::new();
            motion.draw(
                &SceneFrame {
                    settings: &settings,
                    input: &input,
                    dt: 1.0 / 60.0,
                    flow_dt: 1.0 / 600.0,
                    aspect: [1.0, 1.0],
                },
                10_000,
                &mut out,
            );
            out
        };
        assert_ne!(step(), step());
    }
}
