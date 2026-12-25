//! Takes a still of a deck as its key sees it: a clean plate.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use crate::{
    DeckEffects, DeckTransform, FourDeckCompositor, MixerParams, PROGRAM_FORMAT, ProgramReadback,
};

/// Frames averaged into one still, so that its noise does not key.
const FRAMES: u32 = 16;

/// A finished still: RGBA with straight alpha, top row first.
#[derive(Clone, Debug, PartialEq)]
pub struct Still {
    pub extent: [u32; 2],
    pub rgba: Vec<u8>,
}

impl Still {
    /// Slow enough to belong on a thread of its own.
    pub fn write_png(&self, path: &Path) -> std::io::Result<()> {
        let file = BufWriter::new(File::create(path)?);
        let mut encoder = png::Encoder::new(file, self.extent[0], self.extent[1]);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder.set_compression(png::Compression::Fast);
        encoder
            .write_header()
            .and_then(|mut writer| {
                writer.write_image_data(&self.rgba)?;
                writer.finish()
            })
            .map_err(std::io::Error::from)
    }
}

/// Collects frames of one deck, on air or not.
pub struct CleanPlateTaker {
    deck: usize,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: ProgramReadback,
    asked: u32,
    received: u32,
    sums: Vec<u16>,
}

impl CleanPlateTaker {
    /// `extent` is the composition's: a plate lies over the deck pixel by
    /// pixel.
    pub fn new(device: &wgpu::Device, extent: [u32; 2], deck: usize) -> Self {
        let extent = extent.map(|side| side.max(1));
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("virtual-clean-plate"),
            size: wgpu::Extent3d {
                width: extent[0],
                height: extent[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PROGRAM_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            deck: deck.min(3),
            view: texture.create_view(&Default::default()),
            texture,
            readback: ProgramReadback::new(device, extent),
            asked: 0,
            received: 0,
            sums: vec![0; extent[0] as usize * extent[1] as usize * 4],
        }
    }

    pub fn deck(&self) -> usize {
        self.deck
    }

    /// Call once per frame until the still comes back. Submits its own work,
    /// so call it before the frame that draws the mix is recorded.
    pub fn collect(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        compositor: &mut FourDeckCompositor,
        effects: DeckEffects,
        transform: DeckTransform,
        time_seconds: f32,
    ) -> Option<Still> {
        let extent = self.readback.extent();
        if self.asked < FRAMES {
            let mut params = MixerParams {
                levels: std::array::from_fn(|index| f32::from(index == self.deck)),
                output_aspect: extent[0] as f32 / extent[1] as f32,
                time_seconds,
                ..MixerParams::default()
            };
            params.effects[self.deck] = effects;
            params.transforms[self.deck] = transform;
            let mut encoder = device.create_command_encoder(&Default::default());
            compositor.draw(device, queue, &mut encoder, &self.view, params);
            self.asked += u32::from(self.readback.capture(&mut encoder, &self.texture));
            queue.submit([encoder.finish()]);
        }
        let row = extent[0] as usize * 4;
        self.readback.poll(device, |frame| {
            let rows = frame.data.chunks(frame.stride as usize);
            for (sums, values) in self.sums.chunks_mut(row).zip(rows) {
                for (sum, value) in sums.iter_mut().zip(values) {
                    *sum += u16::from(*value);
                }
            }
            self.received += 1;
        });
        (self.received == FRAMES).then(|| {
            let half = FRAMES as u16 / 2;
            let mut rgba: Vec<u8> = self
                .sums
                .iter()
                .map(|sum| ((sum + half) / FRAMES as u16) as u8)
                .collect();
            rgba.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            Still { extent, rgba }
        })
    }
}
