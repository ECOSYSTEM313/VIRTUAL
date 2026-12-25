//! One frame of a generator, described but not yet drawn.
//!
//! The generator works out a [`Picture`]; a painter turns it into pixels. The
//! painter in this crate uses the processor. Another one, on the graphics
//! card, draws the same description and must follow the same rules, so that a
//! show looks alike on both.

use crate::field::FieldPicture;
use crate::geometry::Segment;
use crate::math::{Mat3, Vec3};

pub const PALETTE_ENTRIES: usize = 256;
/// Per-line sample cap so a degenerate projection can't stall a frame.
pub const MAX_STEPS_PER_LINE: f32 = 8192.0;
/// Camera distance in fitted-radius units for the perspective divide.
pub const CAMERA_DISTANCE: f32 = 2.6;

pub struct Picture<'a> {
    pub extent: [u32; 2],
    /// Nothing the painter remembers belongs to this picture.
    pub fresh: bool,
    /// Share of the light already there that stays, 0 without trails.
    pub keep: f32,
    /// Scales this frame's light, so trails do not brighten the picture.
    pub exposure: f32,
    /// Colours for 0‥1, already at full intensity.
    pub palette: &'a [[f32; 3]; PALETTE_ENTRIES],
    pub drawing: Drawing<'a>,
    /// Mirrored wedges; 1 leaves the picture alone.
    pub wedges: u32,
    pub glow: f32,
    pub transparent: bool,
}

pub enum Drawing<'a> {
    Lines(Lines<'a>),
    Field(FieldPicture),
}

/// Line segments, added up like light.
pub struct Lines<'a> {
    pub segments: &'a [Segment],
    /// Changes whenever `segments` does.
    pub revision: u64,
    /// How many to draw, from the first.
    pub revealed: usize,
    pub camera: Camera,
    pub trace: Trace,
    /// Brightness of each echo.
    pub echoes: [f32; 24],
    /// In pixels.
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub turn: Mat3,
    pub center: Vec3,
    /// Points are normalised by the fitted radius before projection.
    pub inverse_radius: f32,
    pub pixels_per_unit: f32,
    pub perspective: f32,
    pub depth_fade: f32,
}

impl Camera {
    /// Where a point lands in pixels, and its brightness.
    pub(crate) fn project(&self, half: [f32; 2], point: Vec3) -> ([f32; 2], f32) {
        let q = self
            .turn
            .transform((point - self.center) * self.inverse_radius);
        let divide = CAMERA_DISTANCE / (CAMERA_DISTANCE - q.z).max(0.2);
        let s = 1.0 + (divide - 1.0) * self.perspective;
        let fade = 1.0 - self.depth_fade * (1.0 - ((q.z + 1.0) * 0.5).clamp(0.0, 1.0));
        (
            [
                half[0] + q.x * s * self.pixels_per_unit,
                half[1] - q.y * s * self.pixels_per_unit,
            ],
            fade,
        )
    }
}

/// Moving heads that light only part of each path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    /// 1 shows whole paths, 0 nothing.
    pub length: f32,
    pub heads: u32,
    pub spread: f32,
    pub phase: f32,
}

/// What a painter found out while drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Painted {
    pub drawn: u32,
    /// Some lines had to be left out.
    pub cut: bool,
    /// Grid a field was computed on; zero for everything drawn with lines.
    pub grid: [u16; 2],
    pub graphics_card: bool,
}
