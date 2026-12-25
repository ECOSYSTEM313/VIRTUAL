//! What the show feeds a generator, and the modulators that turn it into
//! movement of any control.

use crate::geometry::AudioBands;
use crate::parameters::{GENERATOR_PARAMETERS, is_switch};
use crate::settings::GeneratorSettings;

pub const SPECTRUM_BINS: usize = 64;
pub const SCOPE_POINTS: usize = 256;
pub const MODULATORS: usize = 3;
/// The control that chooses the pattern, which must not flicker.
const PATTERN: u8 = 45;
const HUE: u8 = 12;

/// Live sound and tempo for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeneratorInput {
    pub bands: AudioBands,
    /// Low to high, each in `[0, 1]`.
    pub spectrum: [f32; SPECTRUM_BINS],
    /// The newest stretch of sound, in `[-1, 1]`.
    pub scope: [f32; SCOPE_POINTS],
    /// Beats since the show clock started.
    pub beat: f64,
    pub bpm: f32,
}

impl Default for GeneratorInput {
    fn default() -> Self {
        Self {
            bands: AudioBands::default(),
            spectrum: [0.0; SPECTRUM_BINS],
            scope: [0.0; SCOPE_POINTS],
            beat: 0.0,
            bpm: 120.0,
        }
    }
}

impl From<AudioBands> for GeneratorInput {
    fn from(bands: AudioBands) -> Self {
        Self {
            bands,
            ..Self::default()
        }
    }
}

impl GeneratorInput {
    /// Fills in the sound from a dBFS curve and raw samples of any length.
    pub fn with_sound(mut self, spectrum_db: &[f32], samples: &[f32]) -> Self {
        for (index, bin) in self.spectrum.iter_mut().enumerate() {
            let span = |edge: usize| edge * spectrum_db.len() / SPECTRUM_BINS;
            let loudest = spectrum_db[span(index)..span(index + 1)]
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            // Music loses roughly this much toward the top, so lift it back.
            let tilt = 14.0 * index as f32 / SPECTRUM_BINS as f32;
            let level = (loudest + tilt + 66.0) / 60.0;
            *bin = if level.is_finite() {
                level.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        for (index, point) in self.scope.iter_mut().enumerate() {
            let sample = samples
                .get(index * samples.len() / SCOPE_POINTS)
                .copied()
                .unwrap_or(0.0);
            *point = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        self
    }

    /// A lively made-up moment, for previews drawn without any sound.
    pub fn demo(seconds: f64) -> Self {
        let beat = seconds * 2.0;
        let kick = (-5.0 * beat.fract()).exp() as f32;
        let time = seconds as f32;
        Self {
            bands: AudioBands {
                bass: 0.25 + kick * 0.6,
                mid: 0.35 + 0.2 * (time * 2.3).sin(),
                high: 0.25 + 0.15 * (time * 5.1).sin(),
            },
            spectrum: std::array::from_fn(|index| {
                let x = index as f32 / SPECTRUM_BINS as f32;
                let ripple = (x * 23.0 + time * 3.0).sin() * (x * 9.0 - time * 1.7).sin();
                ((0.85 - x * 0.55) * (0.62 + 0.38 * ripple) + kick * (0.3 - x).max(0.0))
                    .clamp(0.0, 1.0)
            }),
            scope: std::array::from_fn(|index| {
                let x = index as f32 / SCOPE_POINTS as f32 * std::f32::consts::TAU;
                0.45 * (x * 3.0).sin() + 0.25 * (x * 7.0 + time).sin() + 0.12 * (x * 19.0).sin()
            }),
            beat,
            bpm: 120.0,
        }
    }

    pub(crate) fn scaled(mut self, amount: f32) -> Self {
        self.bands = self.bands.scaled(amount);
        self.spectrum = self.spectrum.map(|v| (v * amount).clamp(0.0, 1.0));
        self.scope = self.scope.map(|v| (v * amount).clamp(-1.0, 1.0));
        self
    }

    /// 1 on the beat, falling away before the next one.
    pub(crate) fn pulse(&self) -> f32 {
        (-4.5 * self.beat.rem_euclid(1.0)).exp() as f32
    }
}

/// What moves a modulator. Ids are stored in projects.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ModSource {
    #[default]
    Off,
    Sine,
    Triangle,
    Ramp,
    Square,
    /// A new random value every cycle.
    Steps,
    /// The same random values, blended into each other.
    Drift,
    Beat,
    Bass,
    Mid,
    High,
}

impl ModSource {
    pub const ALL: [Self; 11] = [
        Self::Off,
        Self::Sine,
        Self::Triangle,
        Self::Ramp,
        Self::Square,
        Self::Steps,
        Self::Drift,
        Self::Beat,
        Self::Bass,
        Self::Mid,
        Self::High,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Ramp => "ramp",
            Self::Square => "square",
            Self::Steps => "steps",
            Self::Drift => "drift",
            Self::Beat => "beat",
            Self::Bass => "bass",
            Self::Mid => "mid",
            Self::High => "high",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.id() == id)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Ramp => "Ramp",
            Self::Square => "Square",
            Self::Steps => "Random steps",
            Self::Drift => "Random drift",
            Self::Beat => "Beat",
            Self::Bass => "Bass",
            Self::Mid => "Mid",
            Self::High => "High",
        }
    }

    /// Whether the source repeats over a length the operator sets.
    pub const fn has_cycle(self) -> bool {
        !matches!(
            self,
            Self::Off | Self::Beat | Self::Bass | Self::Mid | Self::High
        )
    }
}

/// Moves one control around the value the operator set for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Modulator {
    pub source: ModSource,
    /// A [`GENERATOR_PARAMETERS`] id.
    pub target: u8,
    /// How far it moves, as a part of the control's whole range.
    pub amount: f32,
    /// Length of one cycle.
    pub beats: f32,
}

impl Default for Modulator {
    fn default() -> Self {
        Self {
            source: ModSource::Off,
            target: 3,
            amount: 0.25,
            beats: 8.0,
        }
    }
}

impl Modulator {
    pub fn can_target(id: u8) -> bool {
        id != PATTERN && !is_switch(id) && usize::from(id) < GENERATOR_PARAMETERS.len()
    }

    pub(crate) fn sanitized(mut self) -> Self {
        let defaults = Self::default();
        if !Self::can_target(self.target) {
            self.target = defaults.target;
            self.source = ModSource::Off;
        }
        self.amount = if self.amount.is_finite() {
            self.amount.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self.beats = if self.beats.is_finite() {
            self.beats.clamp(0.25, 128.0)
        } else {
            defaults.beats
        };
        self
    }

    /// Cycles swing both ways about the set value; sound and beat push away
    /// from it.
    fn signal(&self, input: &GeneratorInput, seed: u64) -> f32 {
        let cycle = input.beat / f64::from(self.beats);
        let phase = cycle.rem_euclid(1.0) as f32;
        let random = |step: i64| {
            let bits = crate::math::mix64(seed ^ (step as u64).wrapping_mul(0x9E37_79B9));
            (bits >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
        };
        let step = cycle.floor() as i64;
        match self.source {
            ModSource::Off => 0.0,
            ModSource::Sine => (phase * std::f32::consts::TAU).sin(),
            ModSource::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
            ModSource::Ramp => phase * 2.0 - 1.0,
            ModSource::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            ModSource::Steps => random(step),
            ModSource::Drift => {
                let blend = phase * phase * (3.0 - 2.0 * phase);
                random(step) + (random(step + 1) - random(step)) * blend
            }
            ModSource::Beat => input.pulse(),
            ModSource::Bass => input.bands.bass.clamp(0.0, 1.0),
            ModSource::Mid => input.bands.mid.clamp(0.0, 1.0),
            ModSource::High => input.bands.high.clamp(0.0, 1.0),
        }
    }
}

/// The settings as modulated for one frame. The operator's own values stay
/// where they are.
pub(crate) fn modulated(settings: &GeneratorSettings, input: &GeneratorInput) -> GeneratorSettings {
    let mut out = settings.clone();
    for (index, modulator) in settings.modulators.iter().enumerate() {
        if modulator.source == ModSource::Off || !Modulator::can_target(modulator.target) {
            continue;
        }
        let seed = u64::from(settings.seed) ^ (index as u64 + 1) << 40;
        let Some(value) = out.parameter(modulator.target) else {
            continue;
        };
        let moved = value + modulator.signal(input, seed) * modulator.amount;
        // Hue is a circle; everything else stops at its ends.
        let moved = if modulator.target == HUE {
            moved.rem_euclid(1.0)
        } else {
            moved
        };
        out.set_parameter(modulator.target, moved);
    }
    out
}

/// The musical length nearest to a free-running speed, as cycles per beat.
pub(crate) fn snap_to_tempo(cycles_per_second: f32, bpm: f32) -> f32 {
    let per_beat = cycles_per_second.abs() * 60.0 / bpm.clamp(20.0, 400.0);
    if per_beat < 1.0 / 512.0 {
        return 0.0;
    }
    let snapped = 2.0f32.powf(per_beat.log2().round().clamp(-7.0, 1.0));
    snapped.copysign(cycles_per_second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(beat: f64) -> GeneratorInput {
        GeneratorInput {
            beat,
            ..Default::default()
        }
    }

    #[test]
    fn cycles_swing_about_the_set_value_and_repeat() {
        for source in ModSource::ALL {
            assert_eq!(ModSource::from_id(source.id()), Some(source));
            let modulator = Modulator {
                source,
                beats: 4.0,
                ..Default::default()
            };
            for step in 0..400 {
                let value = modulator.signal(&at(f64::from(step) * 0.13), 9);
                assert!((-1.0..=1.0).contains(&value), "{source:?}: {value}");
            }
            if source.has_cycle() && !matches!(source, ModSource::Steps | ModSource::Drift) {
                let (a, b) = (modulator.signal(&at(1.3), 9), modulator.signal(&at(5.3), 9));
                assert!((a - b).abs() < 1e-5, "{source:?}");
            }
        }
    }

    #[test]
    fn modulation_leaves_the_operators_settings_alone() {
        let mut settings = GeneratorSettings {
            twist: 0.5,
            hue: 0.9,
            ..Default::default()
        };
        settings.modulators[0] = Modulator {
            source: ModSource::Beat,
            target: 3,
            amount: 0.25,
            beats: 1.0,
        };
        settings.modulators[1] = Modulator {
            source: ModSource::Beat,
            target: HUE,
            amount: 0.3,
            beats: 1.0,
        };
        let out = modulated(&settings, &at(3.0));
        assert!((out.twist - 0.75).abs() < 1e-6);
        assert!((out.hue - 0.2).abs() < 1e-5, "hue wraps: {}", out.hue);
        assert_eq!(settings.twist, 0.5);
        // The pattern and the switches can't be flickered.
        assert!(!Modulator::can_target(45) && !Modulator::can_target(51));
        assert!(!Modulator::can_target(200));
        let bad = Modulator {
            source: ModSource::Sine,
            target: 45,
            amount: f32::NAN,
            beats: 0.0,
        }
        .sanitized();
        assert_eq!((bad.source, bad.amount), (ModSource::Off, 0.0));
        assert_eq!(bad.beats, 0.25);
    }

    #[test]
    fn speeds_snap_to_powers_of_two_beats() {
        // Half a turn a second at 120 is a quarter turn a beat.
        assert_eq!(snap_to_tempo(0.5, 120.0), 0.25);
        assert_eq!(snap_to_tempo(-0.55, 120.0), -0.25);
        assert_eq!(snap_to_tempo(0.0, 120.0), 0.0);
        assert_eq!(snap_to_tempo(1_000.0, 120.0), 2.0);
    }

    #[test]
    fn sound_of_any_length_becomes_a_bounded_picture() {
        let input = GeneratorInput::default().with_sound(&[0.0; 256], &[0.5; 1024]);
        assert!(input.spectrum.iter().all(|v| *v == 1.0));
        assert!(input.scope.iter().all(|v| *v == 0.5));
        let silent = GeneratorInput::default().with_sound(&[-120.0; 256], &[]);
        assert!(
            silent
                .spectrum
                .iter()
                .chain(&silent.scope)
                .all(|v| *v == 0.0)
        );
        let odd = GeneratorInput::default().with_sound(&[f32::NAN; 10], &[f32::NAN; 3]);
        assert!(odd.spectrum.iter().chain(&odd.scope).all(|v| *v == 0.0));
        for step in 0..100 {
            let demo = GeneratorInput::demo(f64::from(step) * 0.07);
            assert!(demo.spectrum.iter().all(|v| (0.0..=1.0).contains(v)));
            assert!(demo.scope.iter().all(|v| (-1.0..=1.0).contains(v)));
        }
    }
}
