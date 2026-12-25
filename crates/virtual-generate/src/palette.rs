//! Colour ramps an operator can pick instead of a hue sweep.

/// A cyclic ramp: the last stop blends back into the first, so drifting
/// through it never jumps.
pub struct Gradient {
    pub name: &'static str,
    /// Evenly spaced sRGB stops. Empty for the hue sweep.
    pub stops: &'static [[u8; 3]],
}

/// Append only: projects and mappings store the position in this list.
pub const GRADIENTS: [Gradient; 12] = [
    Gradient {
        name: "Hue",
        stops: &[],
    },
    Gradient {
        name: "Sunset",
        stops: &[[38, 12, 92], [168, 24, 122], [255, 84, 60], [255, 196, 92]],
    },
    Gradient {
        name: "Ocean",
        stops: &[[4, 30, 92], [0, 112, 190], [32, 214, 210], [214, 255, 240]],
    },
    Gradient {
        name: "Ember",
        stops: &[[60, 0, 8], [210, 28, 6], [255, 130, 12], [255, 232, 140]],
    },
    Gradient {
        name: "Aurora",
        stops: &[
            [16, 24, 88],
            [12, 180, 130],
            [120, 255, 120],
            [150, 70, 220],
        ],
    },
    Gradient {
        name: "Acid",
        stops: &[[10, 60, 0], [120, 255, 0], [250, 255, 30], [0, 200, 120]],
    },
    Gradient {
        name: "Candy",
        stops: &[
            [255, 70, 160],
            [255, 160, 200],
            [120, 220, 255],
            [150, 110, 255],
        ],
    },
    Gradient {
        name: "Synthwave",
        stops: &[[30, 0, 90], [255, 0, 150], [0, 220, 255], [110, 30, 255]],
    },
    Gradient {
        name: "Gold",
        stops: &[[50, 22, 4], [186, 110, 20], [255, 206, 90], [255, 246, 210]],
    },
    Gradient {
        name: "Glacier",
        stops: &[
            [14, 30, 60],
            [80, 140, 200],
            [190, 230, 255],
            [120, 130, 220],
        ],
    },
    Gradient {
        name: "Forest",
        stops: &[[6, 40, 30], [30, 130, 60], [170, 200, 70], [240, 180, 80]],
    },
    Gradient {
        name: "Silver",
        stops: &[
            [30, 32, 38],
            [120, 126, 138],
            [240, 244, 250],
            [150, 156, 168],
        ],
    },
];

impl Gradient {
    /// Colour at `position`, which wraps every whole number.
    pub fn sample(&self, position: f32) -> [f32; 3] {
        if self.stops.is_empty() {
            return crate::hsl_to_rgb(position.rem_euclid(1.0), 0.75, 0.55);
        }
        let count = self.stops.len();
        let at = position.rem_euclid(1.0) * count as f32;
        let first = (at as usize).min(count - 1);
        let blend = at - first as f32;
        let (a, b) = (self.stops[first], self.stops[(first + 1) % count]);
        std::array::from_fn(|channel| {
            let (a, b) = (f32::from(a[channel]), f32::from(b[channel]));
            (a + (b - a) * blend) / 255.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ramp_is_seamless_and_in_range() {
        for gradient in &GRADIENTS {
            for step in 0..=64 {
                let color = gradient.sample(step as f32 / 64.0);
                assert!(color.iter().all(|c| (0.0..=1.0).contains(c)));
            }
            let (end, start) = (gradient.sample(0.99999), gradient.sample(1.0));
            for (a, b) in end.iter().zip(start) {
                assert!((a - b).abs() < 1e-3, "{} jumps", gradient.name);
            }
        }
    }
}
