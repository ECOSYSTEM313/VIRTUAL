//! Finds the color of a green or blue screen in a deck's picture.

use crate::{
    DeckEffects, FourDeckCompositor, MixerParams, PROGRAM_FORMAT, ProgramReadback, SourceMode,
};

/// Plenty to judge a backdrop by, and quick to read back.
const EXTENT: [u32; 2] = [256, 144];
/// The frame's rim, as a share of its sides, where the backdrop shows. The
/// bottom is left out: that is where people stand.
const RIM: f32 = 0.15;
/// Colors closer to gray than this are not a screen.
const LEAST_CHROMA: f32 = 0.06;
/// Cells of the color wheel per axis.
const CELLS: usize = 32;

/// Looks at one deck at a time, whether or not it is on air.
pub struct ScreenColorFinder {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: ProgramReadback,
    waiting: Option<usize>,
}

impl ScreenColorFinder {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("virtual-screen-color"),
            size: wgpu::Extent3d {
                width: EXTENT[0],
                height: EXTENT[1],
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
            view: texture.create_view(&Default::default()),
            texture,
            readback: ProgramReadback::new(device, EXTENT),
            waiting: None,
        }
    }

    /// Draws `deck` as its key will see it, after its own effects, and starts
    /// reading it back. Submits its own work, so call it before the frame that
    /// draws the mix is recorded. Does nothing while an answer is pending.
    pub fn look(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        compositor: &mut FourDeckCompositor,
        deck: usize,
        effects: DeckEffects,
        time_seconds: f32,
    ) {
        if self.waiting.is_some() || deck >= 4 {
            return;
        }
        let mut params = MixerParams {
            levels: std::array::from_fn(|index| f32::from(index == deck)),
            output_aspect: EXTENT[0] as f32 / EXTENT[1] as f32,
            time_seconds,
            ..MixerParams::default()
        };
        params.transforms[deck].source_mode = SourceMode::Stretch;
        params.effects[deck] = DeckEffects {
            luma_key: 0.0,
            ..effects
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        compositor.draw(device, queue, &mut encoder, &self.view, params);
        let captured = self.readback.capture(&mut encoder, &self.texture);
        queue.submit([encoder.finish()]);
        self.waiting = captured.then_some(deck);
    }

    /// The deck looked at and its screen color, once, when it has been read.
    /// The color is `None` when the frame's edges show no single color.
    pub fn poll(&mut self, device: &wgpu::Device) -> Option<(usize, Option<[f32; 3]>)> {
        let deck = self.waiting?;
        let mut found = None;
        self.readback.poll(device, |frame| {
            found = Some(screen_color(frame.data, frame.extent, frame.stride));
        });
        let color = found?;
        self.waiting = None;
        Some((deck, color))
    }
}

/// The most common strong color along the left, right and top edges, as the
/// encoded values a color picker shows. `None` if no color stands out.
fn screen_color(rgba: &[u8], extent: [u32; 2], stride: u32) -> Option<[f32; 3]> {
    let [width, height] = extent.map(|side| side as usize);
    let (side, top) = (
        (width as f32 * RIM).ceil() as usize,
        (height as f32 * RIM).ceil() as usize,
    );
    let mut colors = Vec::new();
    let mut looked_at = 0_usize;
    for y in 0..height {
        for x in 0..width {
            if y >= top && x >= side && x + side < width {
                continue;
            }
            looked_at += 1;
            let at = y * stride as usize + x * 4;
            let color = [0, 1, 2].map(|channel| f32::from(rgba[at + channel]) / 255.0);
            let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
            let chroma = [(color[2] - luma) / 1.8556, (color[0] - luma) / 1.5748];
            if chroma[0].hypot(chroma[1]) >= LEAST_CHROMA {
                let cell =
                    chroma.map(|axis| (((axis + 0.5) * CELLS as f32) as usize).min(CELLS - 1));
                colors.push((cell, color));
            }
        }
    }
    let mut counts = [[0_usize; CELLS]; CELLS];
    for ([blue, red], _) in &colors {
        counts[*blue][*red] += 1;
    }
    // A cell counts with its neighbors, so a screen on a border is not split.
    let near = |centre: usize| centre.saturating_sub(1)..=(centre + 1).min(CELLS - 1);
    let around = |blue: usize, red: usize| -> usize {
        near(blue)
            .map(|b| counts[b][near(red)].iter().sum::<usize>())
            .sum()
    };
    let (blue, red) = (0..CELLS)
        .flat_map(|blue| (0..CELLS).map(move |red| (blue, red)))
        .max_by_key(|&(blue, red)| (around(blue, red), counts[blue][red]))?;
    let screen: Vec<_> = colors
        .iter()
        .filter(|([b, r], _)| near(blue).contains(b) && near(red).contains(r))
        .map(|(_, color)| color)
        .collect();
    if screen.len() * 4 < looked_at {
        return None;
    }
    Some(std::array::from_fn(|channel| {
        screen.iter().map(|color| color[channel]).sum::<f32>() / screen.len() as f32
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(color: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        (0..EXTENT[1])
            .flat_map(|y| (0..EXTENT[0]).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let [r, g, b] = color(x, y);
                [r, g, b, 255]
            })
            .collect()
    }

    fn find(color: impl Fn(u32, u32) -> [u8; 3]) -> Option<[f32; 3]> {
        screen_color(&picture(color), EXTENT, EXTENT[0] * 4)
    }

    #[test]
    fn an_unevenly_lit_screen_is_found_behind_a_person_and_a_light_stand() {
        let found = find(|x, y| match (x, y) {
            (0..=14, _) => [25, 25, 25],
            (90..=170, 40..) => [200, 140, 120],
            _ => [40, 150 + (x / 8) as u8, 60 + (y / 16) as u8],
        })
        .unwrap();
        assert!((found[0] - 40.0 / 255.0).abs() < 0.02, "{found:?}");
        assert!((0.58..0.74).contains(&found[1]), "{found:?}");
        assert!((0.22..0.28).contains(&found[2]), "{found:?}");
    }

    #[test]
    fn gray_or_many_colored_edges_are_not_a_screen() {
        assert_eq!(find(|x, _| [(x / 2) as u8 + 60; 3]), None);
        assert_eq!(
            find(|x, y| {
                let hue = f64::from(x * 7 + y * 13) / 40.0;
                [0.0, 2.1, 4.2].map(|turn| ((hue + turn).sin() * 120.0 + 128.0) as u8)
            }),
            None
        );
    }
}
