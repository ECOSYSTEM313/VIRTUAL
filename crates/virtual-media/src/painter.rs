//! Lets a deck's worker draw a generator somewhere else than on the
//! processor. This crate knows nothing about graphics APIs: the painter is
//! handed in, and its pictures pass through as opaque handles.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use virtual_generate::{Painted, Picture};

use crate::frame::RgbaFrame;

/// A picture that already is on the graphics card. The renderer that made it
/// knows what the handle holds, and may reuse it once every clone is gone.
#[derive(Clone)]
pub struct TextureFrame {
    pub extent: [u32; 2],
    pub texture: Arc<dyn Any + Send + Sync>,
    /// The same picture in memory, present only while it is being recorded.
    pub pixels: Option<RgbaFrame>,
}

impl fmt::Debug for TextureFrame {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TextureFrame")
            .field("extent", &self.extent)
            .field("pixels", &self.pixels)
            .finish_non_exhaustive()
    }
}

/// Two frames are equal when they are the same texture.
impl PartialEq for TextureFrame {
    fn eq(&self, other: &Self) -> bool {
        self.extent == other.extent && Arc::ptr_eq(&self.texture, &other.texture)
    }
}

impl Eq for TextureFrame {}

/// Draws one deck's generator pictures. It sees every frame in order and
/// keeps what they build on: trails, and fields that grow.
pub trait GeneratorPainter: Send {
    /// Draws `picture`, and copies it into `pixels` too if there are any
    /// (tightly packed RGBA8). After an error the worker drops this painter
    /// and goes on without it.
    fn paint(
        &mut self,
        picture: &Picture,
        pixels: Option<&mut [u8]>,
    ) -> Result<(Arc<dyn Any + Send + Sync>, Painted), String>;
}

/// Makes a painter on the worker's own thread, the first time it needs one.
pub type PainterFactory = Arc<dyn Fn() -> Result<Box<dyn GeneratorPainter>, String> + Send + Sync>;
