//! Waveform, RGB parade, vectorscope and histogram of the picture going out,
//! or of the timeline preview while editing off air.

use super::theme::ThemePalette;
use super::{UiState, Workspace, widgets};

/// Widest picture measured. More would not show in a scope this size.
const SAMPLE_WIDTH: usize = 320;
const TRACE_HEIGHT: usize = 180;
const VECTOR_SIZE: usize = 220;
/// Half the vectorscope's width in color difference units; 100% bars reach 0.5.
const VECTOR_REACH: f32 = 0.55;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ScopeKind {
    #[default]
    Waveform,
    Parade,
    Vector,
    Histogram,
}

const KINDS: [(ScopeKind, &str, &str); 4] = [
    (
        ScopeKind::Waveform,
        "Waveform",
        "Brightness from left to right across the picture",
    ),
    (
        ScopeKind::Parade,
        "Parade",
        "Red, green and blue side by side. Level traces mean neutral color.",
    ),
    (
        ScopeKind::Vector,
        "Vectorscope",
        "Hue as direction, saturation as distance from the middle. The line is where skin of every tone lies.",
    ),
    (
        ScopeKind::Histogram,
        "Histogram",
        "How much of the picture has each brightness",
    ),
];

/// A small copy of a picture: encoded RGB, top row first.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sample {
    width: usize,
    rgb: Vec<[u8; 3]>,
}

impl Sample {
    /// Takes every so many pixels of an RGBA picture.
    pub fn new(rgba: &[u8], [width, height]: [u32; 2], stride: usize) -> Self {
        let (width, height) = (width as usize, height as usize);
        let step = width.div_ceil(SAMPLE_WIDTH).max(1);
        let mut rgb = Vec::with_capacity((width / step + 1) * (height / step + 1));
        for y in (0..height).step_by(step) {
            for x in (0..width).step_by(step) {
                let at = y * stride + x * 4;
                rgb.push([rgba[at], rgba[at + 1], rgba[at + 2]]);
            }
        }
        Self {
            width: width.div_ceil(step),
            rgb,
        }
    }

    fn rows(&self) -> usize {
        self.rgb.len() / self.width.max(1)
    }

    /// Shares of the picture that lost all detail to black and to white.
    fn clipped(&self) -> [f32; 2] {
        let share = |lost: fn(&[u8; 3]) -> bool| {
            self.rgb.iter().filter(|pixel| lost(pixel)).count() as f32
                / self.rgb.len().max(1) as f32
        };
        [
            share(|pixel| pixel.iter().all(|value| *value <= 1)),
            share(|pixel| pixel.contains(&255)),
        ]
    }
}

fn luma([red, green, blue]: [f32; 3]) -> f32 {
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// Color differences of encoded RGB, as Rec. 709 has them.
fn chroma(rgb: [f32; 3]) -> [f32; 2] {
    let luma = luma(rgb);
    [(rgb[2] - luma) / 1.8556, (rgb[0] - luma) / 1.5748]
}

fn unit(pixel: [u8; 3]) -> [f32; 3] {
    pixel.map(|value| f32::from(value) / 255.0)
}

/// How brightly a cell glows that `count` pixels fell into. `full` is a
/// count that is clearly there.
fn glow(count: u32, full: f32) -> f32 {
    1.0 - (-(count as f32) / full).exp()
}

/// What a trace measures of a color, and the color it is drawn in.
type Channel = (fn([f32; 3]) -> f32, [f32; 3]);

/// One trace per channel asked for, side by side.
fn traces(sample: &Sample, channels: &[Channel]) -> egui::ColorImage {
    let width = sample.width.max(1);
    let mut counts = vec![0_u32; width * TRACE_HEIGHT * channels.len()];
    for (index, pixel) in sample.rgb.iter().enumerate() {
        for (channel, (value, _)) in channels.iter().enumerate() {
            let level = value(unit(*pixel)).clamp(0.0, 1.0);
            let row = ((1.0 - level) * (TRACE_HEIGHT - 1) as f32).round() as usize;
            let column = channel * width + index % width;
            counts[row * width * channels.len() + column] += 1;
        }
    }
    let full = (sample.rows() as f32 / 45.0).max(1.0);
    let row = width * channels.len();
    let pixels = counts
        .iter()
        .enumerate()
        .map(|(index, count)| {
            let tint = channels[index % row / width].1;
            shade(tint, glow(*count, full))
        })
        .collect();
    egui::ColorImage::new([row, TRACE_HEIGHT], pixels)
}

fn shade(tint: [f32; 3], glow: f32) -> egui::Color32 {
    let [red, green, blue] = tint.map(|value| (value * glow * 255.0) as u8);
    egui::Color32::from_rgb(red, green, blue)
}

/// Where a color lies on the vectorscope, each axis from 0 to 1.
fn vector_point(rgb: [f32; 3]) -> egui::Vec2 {
    let [blue, red] = chroma(rgb).map(|axis| (axis / VECTOR_REACH).clamp(-1.0, 1.0));
    egui::vec2(0.5 + blue / 2.0, 0.5 - red / 2.0)
}

fn vectors(sample: &Sample) -> egui::ColorImage {
    let mut counts = vec![0_u32; VECTOR_SIZE * VECTOR_SIZE];
    let last = (VECTOR_SIZE - 1) as f32;
    for pixel in &sample.rgb {
        let point = vector_point(unit(*pixel)) * last;
        counts[point.y.round() as usize * VECTOR_SIZE + point.x.round() as usize] += 1;
    }
    let full = (sample.rgb.len() as f32 / 20_000.0).max(1.0);
    let pixels = counts
        .iter()
        .enumerate()
        .map(|(index, count)| {
            let axis = |at: usize| (at as f32 / last * 2.0 - 1.0) * VECTOR_REACH;
            let (blue, red) = (axis(index % VECTOR_SIZE), -axis(index / VECTOR_SIZE));
            // The cell's own color, light enough to see.
            let luma = 0.65;
            let tint = [
                luma + 1.5748 * red,
                luma - 0.1873 * blue - 0.4681 * red,
                luma + 1.8556 * blue,
            ];
            shade(tint.map(|value| value.clamp(0.1, 1.0)), glow(*count, full))
        })
        .collect();
    egui::ColorImage::new([VECTOR_SIZE; 2], pixels)
}

fn histogram(sample: &Sample) -> egui::ColorImage {
    let mut counts = [[0_u32; 256]; 3];
    for pixel in &sample.rgb {
        for (channel, value) in pixel.iter().enumerate() {
            counts[channel][usize::from(*value)] += 1;
        }
    }
    // Pure black and white would dwarf everything between them.
    let highest = counts
        .iter()
        .flat_map(|channel| &channel[1..255])
        .max()
        .copied()
        .unwrap_or(0)
        .max(1) as f32;
    let heights = counts.map(|channel| {
        channel.map(|count| {
            ((count as f32 / highest).min(1.0).sqrt() * TRACE_HEIGHT as f32).round() as usize
        })
    });
    let pixels = (0..TRACE_HEIGHT)
        .flat_map(|row| (0..256).map(move |level| (TRACE_HEIGHT - row, level)))
        .map(|(height, level)| {
            let tone = [0, 1, 2].map(|channel: usize| {
                if heights[channel][level] >= height {
                    190
                } else {
                    0
                }
            });
            egui::Color32::from_rgb(tone[0], tone[1], tone[2])
        })
        .collect();
    egui::ColorImage::new([256, TRACE_HEIGHT], pixels)
}

#[derive(Default)]
pub(crate) struct Scopes {
    pub open: bool,
    kind: ScopeKind,
    program: Sample,
    /// The timeline preview's last picture.
    preview: Sample,
    /// Counts pictures, to draw each once.
    arrived: u64,
    drawn: Option<(u64, ScopeKind, bool)>,
    texture: Option<egui::TextureHandle>,
}

impl Scopes {
    pub fn show_program(&mut self, sample: Sample) {
        self.program = sample;
        self.arrived += 1;
    }

    pub fn show_preview(&mut self, sample: Sample) {
        self.preview = sample;
        self.arrived += 1;
    }

    fn image(&self, sample: &Sample) -> egui::ColorImage {
        match self.kind {
            ScopeKind::Waveform => traces(sample, &[(luma, [0.62, 1.0, 0.74])]),
            ScopeKind::Parade => traces(
                sample,
                &[
                    (|rgb| rgb[0], [1.0, 0.34, 0.32]),
                    (|rgb| rgb[1], [0.35, 1.0, 0.42]),
                    (|rgb| rgb[2], [0.42, 0.58, 1.0]),
                ],
            ),
            ScopeKind::Vector => vectors(sample),
            ScopeKind::Histogram => histogram(sample),
        }
    }
}

/// A switch for the scopes window, wherever a picture is judged.
pub(super) fn toggle(ui: &mut egui::Ui, scopes: &mut Scopes) {
    super::buttons::midi_toggle(
        ui,
        "view.scopes",
        "View · Scopes",
        &mut scopes.open,
        |ui, open| ui.toggle_value(open, "Scopes"),
    )
    .on_hover_text("Waveform, RGB parade, vectorscope and histogram");
}

pub(super) fn draw_window(ctx: &egui::Context, state: &mut UiState, palette: ThemePalette) {
    // Off air, the timeline's monitor shows the preview and so do the scopes.
    let preview = state.workspace == Workspace::Session && !state.session_editor.armed;
    let scopes = &mut state.scopes;
    if !scopes.open {
        return;
    }
    let mut open = true;
    egui::Window::new("Scopes")
        .open(&mut open)
        .default_size([400.0, 290.0])
        .min_size([240.0, 180.0])
        .default_pos(egui::pos2(24.0, 300.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (kind, name, hint) in KINDS {
                    if widgets::tab(ui, scopes.kind == kind, name)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        scopes.kind = kind;
                    }
                }
            });
            let sample = if preview {
                &scopes.preview
            } else {
                &scopes.program
            };
            ui.horizontal(|ui| {
                ui.weak(if preview {
                    "Timeline preview"
                } else {
                    "Program"
                });
                let [black, white] = sample.clipped().map(|share| share * 100.0);
                let tone = |share: f32| {
                    if share >= 1.0 {
                        palette.warning
                    } else {
                        palette.muted_text
                    }
                };
                ui.colored_label(tone(white), format!("Clipped {white:.1}%"))
                    .on_hover_text("Pixels with a channel at full value");
                ui.colored_label(tone(black), format!("Black {black:.1}%"))
                    .on_hover_text("Pixels with nothing in them");
            });
            let wanted = (scopes.arrived, scopes.kind, preview);
            if scopes.drawn != Some(wanted) && !sample.rgb.is_empty() {
                let image = scopes.image(sample);
                match &mut scopes.texture {
                    Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                    None => {
                        scopes.texture =
                            Some(ctx.load_texture("scopes", image, egui::TextureOptions::LINEAR));
                    }
                }
                scopes.drawn = Some(wanted);
            }
            let size = ui.available_size().max(egui::vec2(200.0, 120.0));
            let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect_filled(area, 3.0, egui::Color32::BLACK);
            let plot = match scopes.kind {
                ScopeKind::Vector => egui::Rect::from_center_size(
                    area.center(),
                    egui::Vec2::splat(area.width().min(area.height()) - 8.0),
                ),
                _ => egui::Rect::from_min_max(
                    area.min + egui::vec2(30.0, 8.0),
                    area.max - egui::vec2(8.0, 8.0),
                ),
            };
            if let Some(texture) = &scopes.texture {
                egui::Image::new((texture.id(), plot.size())).paint_at(ui, plot);
            }
            graticule(ui.painter(), scopes.kind, plot);
        });
    scopes.open = open;
}

fn graticule(painter: &egui::Painter, kind: ScopeKind, plot: egui::Rect) {
    let line = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(38));
    let ink = egui::Color32::from_white_alpha(130);
    let font = egui::FontId::proportional(9.5);
    match kind {
        ScopeKind::Waveform | ScopeKind::Parade => {
            for level in [0, 25, 50, 75, 100] {
                let y = plot.bottom() - plot.height() * level as f32 / 100.0;
                painter.hline(plot.x_range(), y, line);
                painter.text(
                    egui::pos2(plot.left() - 5.0, y),
                    egui::Align2::RIGHT_CENTER,
                    level.to_string(),
                    font.clone(),
                    ink,
                );
            }
        }
        ScopeKind::Histogram => {
            for quarter in 1..4 {
                let x = plot.left() + plot.width() * quarter as f32 / 4.0;
                painter.vline(x, plot.y_range(), line);
            }
        }
        ScopeKind::Vector => {
            let at = |rgb: [f32; 3]| plot.min + vector_point(rgb) * plot.size();
            painter.circle_stroke(plot.center(), plot.width() * 0.5, line);
            painter.hline(plot.x_range(), plot.center().y, line);
            painter.vline(plot.center().x, plot.y_range(), line);
            // Where 75% color bars belong.
            for (name, rgb) in [
                ("R", [0.75, 0.0, 0.0]),
                ("Y", [0.75, 0.75, 0.0]),
                ("G", [0.0, 0.75, 0.0]),
                ("C", [0.0, 0.75, 0.75]),
                ("B", [0.0, 0.0, 0.75]),
                ("M", [0.75, 0.0, 0.75]),
            ] {
                let target = egui::Rect::from_center_size(at(rgb), egui::Vec2::splat(9.0));
                painter.rect_stroke(
                    target,
                    0.0,
                    egui::Stroke::new(1.0, ink),
                    egui::StrokeKind::Middle,
                );
                painter.text(
                    target.right_center() + egui::vec2(3.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    name,
                    font.clone(),
                    ink,
                );
            }
            // Skin, light or dark, lies along one hue.
            let angle = 123.0_f32.to_radians();
            let reach = egui::vec2(angle.cos(), -angle.sin()) * plot.width() * 0.45;
            painter.line_segment(
                [plot.center(), plot.center() + reach],
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha(80)),
            );
        }
    }
}

#[cfg(test)]
pub(super) fn show_example(state: &mut UiState, kind: ScopeKind, rgba: &[u8], extent: [u32; 2]) {
    state.scopes.open = true;
    state.scopes.kind = kind;
    let sample = Sample::new(rgba, extent, extent[0] as usize * 4);
    state.scopes.show_program(sample);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(rgb: [u8; 3]) -> Sample {
        let rgba: Vec<u8> = (0..640 * 90)
            .flat_map(|_| [rgb[0], rgb[1], rgb[2], 255])
            .collect();
        Sample::new(&rgba, [640, 90], 640 * 4)
    }

    /// The brightest pixel of an image, as column and row.
    fn peak(image: &egui::ColorImage) -> (usize, usize) {
        let brightness = |color: &egui::Color32| {
            u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b())
        };
        let pixels = image.pixels.iter().enumerate();
        let (index, _) = pixels.max_by_key(|(_, color)| brightness(color)).unwrap();
        (index % image.size[0], index / image.size[0])
    }

    #[test]
    fn a_sample_keeps_the_shape_and_ignores_row_padding() {
        let sample = flat([1, 2, 3]);
        assert_eq!((sample.width, sample.rows()), (320, 45));
        let mut padded = vec![9; 2 * 12];
        padded[..4].copy_from_slice(&[10, 20, 30, 255]);
        padded[12..16].copy_from_slice(&[40, 50, 60, 255]);
        let sample = Sample::new(&padded, [1, 2], 12);
        assert_eq!(sample.rgb, [[10, 20, 30], [40, 50, 60]]);
    }

    #[test]
    fn a_waveform_puts_white_on_top_and_black_at_the_bottom() {
        let row = |rgb| peak(&traces(&flat(rgb), &[(luma, [1.0; 3])])).1;
        assert_eq!(row([255; 3]), 0);
        assert_eq!(row([0; 3]), TRACE_HEIGHT - 1);
        assert!(row([128; 3]).abs_diff(TRACE_HEIGHT / 2) <= 1);
    }

    #[test]
    fn a_parade_shows_each_channel_in_its_own_third() {
        let channels: [Channel; 3] = [
            (|rgb| rgb[0], [1.0, 0.0, 0.0]),
            (|rgb| rgb[1], [0.0, 1.0, 0.0]),
            (|rgb| rgb[2], [0.0, 0.0, 1.0]),
        ];
        let image = traces(&flat([255, 0, 128]), &channels);
        let lit = |column: usize| {
            (0..TRACE_HEIGHT).find(|row| {
                image.pixels[row * image.size[0] + column] != egui::Color32::from_rgb(0, 0, 0)
            })
        };
        assert_eq!(lit(10), Some(0));
        assert_eq!(lit(330), Some(TRACE_HEIGHT - 1));
        assert!(lit(650).unwrap().abs_diff(TRACE_HEIGHT / 2) <= 1);
    }

    #[test]
    fn a_vectorscope_centers_gray_and_puts_colors_in_their_targets() {
        let middle = VECTOR_SIZE / 2;
        let (x, y) = peak(&vectors(&flat([90; 3])));
        assert!(x.abs_diff(middle) <= 1 && y.abs_diff(middle) <= 1);
        // Red is up and a little left; blue is right and a little down.
        let red = vector_point([0.75, 0.0, 0.0]);
        assert!(red.x < 0.5 && red.y < 0.2);
        let blue = vector_point([0.0, 0.0, 0.75]);
        assert!(blue.x > 0.8 && blue.y > 0.5);
    }

    #[test]
    fn clipping_is_counted() {
        assert_eq!(flat([255, 10, 10]).clipped(), [0.0, 1.0]);
        assert_eq!(flat([0; 3]).clipped(), [1.0, 0.0]);
        assert_eq!(flat([20, 90, 200]).clipped(), [0.0, 0.0]);
        assert_eq!(Sample::default().clipped(), [0.0, 0.0]);
    }
}
