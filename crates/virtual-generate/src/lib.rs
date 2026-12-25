//! Procedural deck sources: 2D and 3D line geometry, moving scenes that
//! follow the music, and full-frame fields.
//!
//! [`generate`] turns a pattern and its parameters into renderer-neutral
//! line segments. [`Generator`] owns one deck's animation state and
//! rasterizes those segments into RGBA8 frames for the deck pipeline.

mod field;
mod finish;
mod geometry;
mod looks;
mod math;
mod modulate;
mod motion;
mod palette;
mod parallel;
mod patterns;
mod render;
mod settings;
mod turtle;

pub use geometry::{
    AudioBands, Geometry, GeometryBuffers, GeometryParams, Palette, Segment, generate,
};
pub use looks::{LOOKS, Look, mutate, starting_look, surprise};
pub use math::{Mat3, Rng, Vec3, hsl_to_rgb};
pub use modulate::{GeneratorInput, MODULATORS, ModSource, Modulator, SCOPE_POINTS, SPECTRUM_BINS};
pub use palette::{GRADIENTS, Gradient};
pub use render::{Generator, GeneratorStats};
pub use settings::{
    ColorMode, Dimension, FRAME_RATES, Family, GeneratorSettings, RESOLUTIONS, RecursivePattern,
};
pub use turtle::{Frame, MAX_SEGMENTS, Turtle};

mod parameters;
pub use parameters::{GENERATOR_PARAMETERS, GeneratorParameter, is_switch};
