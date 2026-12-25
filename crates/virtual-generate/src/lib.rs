//! Procedural deck sources: 2D and 3D line geometry, moving scenes that
//! follow the music, and full-frame fields.
//!
//! [`generate`] turns a pattern and its parameters into renderer-neutral
//! line segments. [`Generator`] owns one deck's animation state and
//! describes each frame as a [`Picture`], which it can draw on the processor
//! or hand to a painter that uses the graphics card.

mod field;
mod finish;
mod geometry;
mod looks;
mod math;
mod modulate;
mod motion;
mod painter;
mod palette;
mod parallel;
mod patterns;
mod picture;
mod render;
mod settings;
mod turtle;

pub use field::{CELL_TABLE, Cells, FieldPicture, Julia, Liquid, Plasma, Reaction, Shade, Stain};
pub use geometry::{
    AudioBands, Geometry, GeometryBuffers, GeometryParams, Palette, Segment, generate,
};
pub use looks::{LOOKS, Look, mutate, starting_look, surprise};
pub use math::{Mat3, Rng, Vec3, hsl_to_rgb};
pub use modulate::{GeneratorInput, MODULATORS, ModSource, Modulator, SCOPE_POINTS, SPECTRUM_BINS};
pub use palette::{GRADIENTS, Gradient};
pub use picture::{
    CAMERA_DISTANCE, Camera, Drawing, Lines, MAX_STEPS_PER_LINE, PALETTE_ENTRIES, Painted, Picture,
    Trace,
};
pub use render::{Generator, GeneratorStats};
pub use settings::{
    ColorMode, Dimension, FRAME_RATES, Family, GeneratorSettings, RESOLUTIONS, RecursivePattern,
};
pub use turtle::{Frame, MAX_SEGMENTS, Turtle};

mod parameters;
pub use parameters::{GENERATOR_PARAMETERS, GeneratorParameter, is_switch};
