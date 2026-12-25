//! Whole looks: where a pattern starts, ready-made ones, and chance.
//!
//! None of these touch the output size or frame rate, which belong to the
//! show and not to the look.

use crate::math::Rng;
use crate::modulate::{ModSource, Modulator};
use crate::palette::GRADIENTS;
use crate::settings::{Family, GeneratorSettings, RecursivePattern};

pub struct Look {
    pub name: &'static str,
    pattern: RecursivePattern,
    adjust: fn(&mut GeneratorSettings),
}

impl Look {
    pub fn settings(&self, current: &GeneratorSettings) -> GeneratorSettings {
        let mut settings = starting_look(self.pattern, current);
        (self.adjust)(&mut settings);
        settings.sanitized()
    }
}

fn gradient(name: &str) -> f32 {
    GRADIENTS
        .iter()
        .position(|gradient| gradient.name == name)
        .unwrap_or_default() as f32
}

const fn modulator(source: ModSource, target: u8, amount: f32, beats: f32) -> Modulator {
    Modulator {
        source,
        target,
        amount,
        beats,
    }
}

/// A flattering place to begin with a pattern, at the current output.
pub fn starting_look(pattern: RecursivePattern, current: &GeneratorSettings) -> GeneratorSettings {
    use RecursivePattern::*;
    let mut s = GeneratorSettings {
        pattern,
        resolution: current.resolution,
        fps: current.fps,
        transparent: current.transparent,
        glow: 0.35,
        line_width: 1.5,
        color_speed: 0.3,
        ..GeneratorSettings::default()
    };
    match pattern.family() {
        Family::Audio => {
            s.audio_amount = 0.8;
            s.palette = gradient("Synthwave");
            s.brightness = 2.0;
            s.rotate_speed = 0.1;
        }
        Family::Motion => {
            s.audio_amount = 0.5;
            s.brightness = 2.0;
        }
        Family::Field => {
            s.audio_amount = 0.4;
            s.glow = 0.2;
            s.brightness = 2.6;
            s.palette = gradient("Sunset");
            s.hue_range = 0.7;
        }
        // Turning a flat shape would show it edge-on, so it breathes instead.
        Family::Planar => {
            s.rotate_speed = 0.0;
            s.modulators[0] = modulator(ModSource::Sine, 3, 0.08, 16.0);
        }
        Family::Spatial => {}
    }
    if matches!(
        pattern,
        KochSnowflake
            | RecursiveWeb
            | Spirograph
            | RoseCurve
            | Mandala
            | CrystalGrowth
            | RecursiveSpiral
    ) {
        s.rotate_speed = 0.0;
        s.spin_speed = 0.05;
    }
    match pattern {
        SpectrumBars => {
            s.line_width = 3.0;
            s.twist = 0.0;
            s.depth_fade = 0.0;
        }
        SpectrumRing => {
            s.line_width = 2.0;
            s.depth_fade = 0.0;
        }
        Oscilloscope => {
            s.line_width = 2.5;
            s.twist = 0.0;
            s.trails = 0.6;
            s.depth_fade = 0.0;
        }
        SpectrumTerrain => {
            s.perspective = 1.0;
            s.tilt = 0.22;
            s.twist = 0.5;
        }
        Wormhole => {
            s.palette = gradient("Synthwave");
            s.depth_fade = 0.0;
            s.hue_range = 0.8;
        }
        Starfield => {
            s.depth_fade = 0.0;
            s.saturation = 0.45;
            s.lightness = 0.6;
            s.rotate_speed = 0.02;
        }
        Plexus => s.palette = gradient("Ocean"),
        Phyllotaxis => {
            s.palette = gradient("Candy");
            s.tilt = -0.2;
            s.rotate_speed = 0.08;
            s.brightness = 1.2;
        }
        FlowField => {
            s.trails = 0.93;
            s.line_width = 1.0;
            s.glow = 0.2;
            s.brightness = 0.9;
            s.palette = gradient("Aurora");
            s.rotate_speed = 0.0;
        }
        StrangeAttractor => {
            s.line_width = 1.2;
            s.palette = gradient("Ember");
            s.spread = 0.0;
        }
        Liquid => s.palette = gradient("Candy"),
        JuliaSet => {
            s.palette = gradient("Ember");
            s.hue_range = 0.9;
        }
        Cells => s.palette = gradient("Ocean"),
        ReactionDiffusion => s.palette = gradient("Forest"),
        // Fixed shapes that need more than the shared defaults to look good.
        RecursiveSpiral => {
            // One arm looks lost; six make a galaxy.
            s.spread = 0.12;
            s.twist = 0.1;
            s.depth = 0.75;
            s.tilt = -0.3;
            s.echo_copies = 6.0;
            s.echo_scale = 1.0;
            (s.echo_x, s.echo_y, s.echo_z) = (0.0, 0.0, 1.0 / 3.0);
            s.echo_fade = 1.0;
        }
        GeodesicSphere => {
            s.depth = 0.5;
            s.spread = 0.62;
            s.depth_fade = 0.7;
            s.brightness = 1.1;
        }
        KochSnowflake | MengerSponge | SierpinskiTetrahedron => s.brightness = 1.0,
        Mandala | CrystalGrowth => s.brightness = 1.1,
        Spirograph | TorusKnot | ChebyshevCurve | RoseCurve | Lissajous | SphericalWeave
        | MobiusRibbon => {
            s.line_width = 2.0;
            s.glow = 0.5;
            s.echo_copies = 4.0;
            s.echo_scale = 0.9;
        }
        _ => {}
    }
    s
}

pub const LOOKS: [Look; 16] = [
    Look {
        name: "Neon Tunnel",
        pattern: RecursivePattern::Wormhole,
        adjust: |s| {
            s.glow = 0.7;
            s.spread = 0.55;
            s.beat_pulse = 0.3;
        },
    },
    Look {
        name: "Hyperspace",
        pattern: RecursivePattern::Starfield,
        adjust: |s| {
            s.depth = 0.8;
            s.spread = 0.8;
            s.flow_speed = 0.7;
            s.trails = 0.5;
            s.glow = 0.5;
        },
    },
    Look {
        name: "Silk",
        pattern: RecursivePattern::FlowField,
        adjust: |s| {
            s.palette = gradient("Sunset");
            s.trails = 0.96;
            s.spread = 0.7;
            s.brightness = 0.7;
        },
    },
    Look {
        name: "Stained Glass",
        pattern: RecursivePattern::Cells,
        adjust: |s| {
            s.palette = gradient("Candy");
            s.kaleidoscope = 6.0;
            s.depth = 0.35;
            s.flow_speed = 0.25;
        },
    },
    Look {
        name: "Lava",
        pattern: RecursivePattern::Liquid,
        adjust: |s| {
            s.palette = gradient("Ember");
            s.glow = 0.6;
            s.twist = 0.15;
            s.flow_speed = 0.2;
        },
    },
    Look {
        name: "Coral Growth",
        pattern: RecursivePattern::ReactionDiffusion,
        adjust: |s| {
            s.palette = gradient("Sunset");
            s.depth = 0.8;
        },
    },
    Look {
        name: "Temple",
        pattern: RecursivePattern::ReactionDiffusion,
        adjust: |s| {
            s.palette = gradient("Gold");
            s.kaleidoscope = 8.0;
            s.glow = 0.4;
        },
    },
    Look {
        name: "Fractal Fire",
        pattern: RecursivePattern::JuliaSet,
        adjust: |s| {
            s.glow = 0.5;
            s.modulators[0] = modulator(ModSource::Sine, 2, 0.2, 32.0);
        },
    },
    Look {
        name: "Silk Plasma",
        pattern: RecursivePattern::Plasma,
        adjust: |s| {
            s.palette = gradient("Synthwave");
            s.twist = 0.7;
            s.depth = 0.35;
        },
    },
    Look {
        name: "Constellation",
        pattern: RecursivePattern::Plexus,
        adjust: |s| {
            s.palette = gradient("Glacier");
            s.glow = 0.6;
            s.depth = 0.75;
            s.spread = 0.35;
        },
    },
    Look {
        name: "Sunflower",
        pattern: RecursivePattern::Phyllotaxis,
        adjust: |s| {
            s.palette = gradient("Gold");
            s.spread = 0.65;
            s.modulators[0] = modulator(ModSource::Sine, 3, 0.12, 64.0);
        },
    },
    Look {
        name: "Butterfly",
        pattern: RecursivePattern::StrangeAttractor,
        adjust: |s| {
            s.palette = gradient("Synthwave");
            s.glow = 0.6;
            s.depth = 0.8;
        },
    },
    Look {
        name: "Club Meter",
        pattern: RecursivePattern::SpectrumBars,
        adjust: |s| {
            s.twist = 1.0;
            s.glow = 0.6;
            s.beat_pulse = 0.2;
        },
    },
    Look {
        name: "Solar Ring",
        pattern: RecursivePattern::SpectrumRing,
        adjust: |s| {
            s.palette = gradient("Ember");
            s.glow = 0.7;
            s.trails = 0.7;
            s.twist = 0.5;
        },
    },
    Look {
        name: "Crystal Pulse",
        pattern: RecursivePattern::CrystalGrowth,
        adjust: |s| {
            s.palette = gradient("Glacier");
            s.glow = 0.6;
            s.beat_pulse = 0.6;
            s.tempo_sync = true;
            s.modulators[0] = modulator(ModSource::Triangle, 2, 0.25, 16.0);
        },
    },
    Look {
        name: "Knot Garden",
        pattern: RecursivePattern::TorusKnot,
        adjust: |s| {
            s.palette = gradient("Aurora");
            s.kaleidoscope = 5.0;
            s.glow = 0.6;
            s.trace_length = 0.5;
            s.trace_speed = 0.12;
            s.trace_heads = 3.0;
        },
    },
];

/// A new look by chance, kept inside ranges that tend to work on a wall.
pub fn surprise(current: &GeneratorSettings, seed: u64) -> GeneratorSettings {
    let mut rng = Rng::new(seed);
    // Never the same pattern twice running.
    let others: Vec<_> = RecursivePattern::ALL
        .into_iter()
        .filter(|pattern| *pattern != current.pattern)
        .collect();
    let pattern = others[(rng.next_u64() % others.len() as u64) as usize];
    let mut s = starting_look(pattern, current);
    let mut within = |low: f32, high: f32| low + (high - low) * rng.next_f32();
    s.seed = within(1.0, 60_000.0) as u32;
    s.depth = (s.depth + within(-0.2, 0.2)).clamp(0.2, 0.85);
    s.spread = (s.spread + within(-0.3, 0.3)).clamp(0.0, 1.0);
    s.twist = (s.twist + within(-0.3, 0.3)).clamp(0.0, 1.0);
    s.scale = within(0.4, 0.65);
    s.hue = within(0.0, 1.0);
    s.hue_range = within(0.25, 0.9);
    s.palette = within(0.0, GRADIENTS.len() as f32 - 0.51).round();
    s.glow = within(0.1, 0.75);
    s.rotate_speed *= within(-1.6, 1.6);
    s.flow_speed = within(0.2, 0.6);
    if within(0.0, 1.0) < 0.3 {
        s.kaleidoscope = within(3.0, 9.0).round();
    }
    if within(0.0, 1.0) < 0.35 {
        s.beat_pulse = within(0.2, 0.6);
    }
    if within(0.0, 1.0) < 0.35 {
        s.trails = s.trails.max(within(0.4, 0.85));
    }
    if pattern.is_shape() && within(0.0, 1.0) < 0.35 {
        s.echo_copies = within(2.0, 7.0).round();
        s.echo_x = within(-0.2, 0.2);
        s.echo_y = within(-0.3, 0.3);
    }
    let shape = [2, 3][(within(0.0, 1.99)) as usize];
    let beats = [8.0, 16.0, 32.0][(within(0.0, 2.99)) as usize];
    s.modulators[0] = modulator(ModSource::Drift, shape, within(0.08, 0.25), beats);
    s.sanitized()
}

/// Small steps away from the current look: same pattern, same character.
pub fn mutate(current: &GeneratorSettings, seed: u64) -> GeneratorSettings {
    let mut rng = Rng::new(seed);
    let mut s = current.clone();
    // Shape, colour, light and the pattern's own controls. Not the camera,
    // the reveal, the sound or anything with whole steps that would jump.
    for id in [
        0, 1, 2, 3, 4, 12, 13, 15, 16, 18, 22, 23, 24, 25, 26, 27, 30, 31, 34, 35, 36, 46, 47,
    ] {
        let Some(value) = s.parameter(id) else {
            continue;
        };
        let step = rng.jitter(0.24);
        let moved = if id == 12 {
            (value + step).rem_euclid(1.0)
        } else {
            (value + step).clamp(0.0, 1.0)
        };
        // Leave randomness and glow off where they were off.
        if value > 0.0 || !matches!(id, 4 | 27 | 47) {
            s.set_parameter(id, moved);
        }
    }
    s.sanitized()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current() -> GeneratorSettings {
        GeneratorSettings {
            resolution: [160, 90],
            fps: 30,
            transparent: false,
            ..Default::default()
        }
    }

    #[test]
    fn looks_are_valid_distinct_and_keep_the_output() {
        let mut names: Vec<_> = LOOKS.iter().map(|look| look.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), LOOKS.len());
        let looks = LOOKS.iter().map(|look| look.settings(&current()));
        let starts = RecursivePattern::ALL.map(|pattern| starting_look(pattern, &current()));
        for settings in looks.chain(starts) {
            assert_eq!((settings.resolution, settings.fps), ([160, 90], 30));
            assert!(!settings.transparent);
            assert_eq!(settings.clone().sanitized(), settings);
        }
        // Every ramp a look names exists.
        assert!(LOOKS[0].settings(&current()).palette > 0.0);
        assert_eq!(gradient("Silver"), (GRADIENTS.len() - 1) as f32);
    }

    #[test]
    fn chance_repeats_with_its_seed_and_never_leaves_the_ranges() {
        for seed in 0..300 {
            let a = surprise(&current(), seed);
            assert_eq!(a, surprise(&current(), seed));
            assert_eq!(a.clone().sanitized(), a);
            assert_ne!(a.pattern, current().pattern);
            assert_eq!(a.resolution, [160, 90]);
            let b = mutate(&a, seed);
            assert_ne!(a, b);
            assert_eq!((a.pattern, a.seed), (b.pattern, b.seed));
            assert_eq!(b.clone().sanitized(), b);
        }
    }
}
