//! Generator UI.
//!
//! Generators are a deck *source*, not an effect, so their controls live in
//! their own window per deck rather than in the deck's effect editor. The
//! window opens when a generator becomes a deck's source and closes when the
//! deck switches to anything else; the deck strip keeps a one-line summary
//! with a button to reopen it.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use virtual_generate::{
    FRAME_RATES, Family, GENERATOR_PARAMETERS, GRADIENTS, Generator, GeneratorInput,
    GeneratorSettings, GeneratorStats, LOOKS, ModSource, Modulator, RESOLUTIONS, RecursivePattern,
    is_switch, mutate, starting_look, surprise,
};
use virtual_io::MAX_GENERATOR_LOOKS;
use virtual_media::{DeckId, DeckState, FourDeckMixer};

use super::theme::ThemePalette;
use super::{UiAction, UiState, buttons, widgets};

/// Steps each deck's **Back** remembers.
const BACK_STEPS: usize = 24;
const PREVIEW: [u32; 2] = [144, 81];

/// A look the operator kept, saved with the project.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SavedLook {
    pub id: u64,
    pub name: String,
    pub settings: GeneratorSettings,
}

/// Drawing on the graphics card. This belongs to the computer, not to the
/// show, so projects do not store it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CardDrawing {
    pub available: bool,
    pub wanted: bool,
    /// Why each deck gave up on it, until it is switched on again.
    pub failures: [Option<String>; 4],
}

impl Default for CardDrawing {
    fn default() -> Self {
        Self {
            available: true,
            wanted: true,
            failures: Default::default(),
        }
    }
}

/// Everything the generator windows share.
#[derive(Default)]
pub(crate) struct GeneratorStudio {
    pub looks: Vec<SavedLook>,
    pub card: CardDrawing,
    name: String,
    back: [Vec<GeneratorSettings>; 4],
    family: [Option<Family>; 4],
    keep_settings: bool,
    rolls: u64,
    gallery: Gallery,
}

impl GeneratorStudio {
    pub fn look(&self, id: u64) -> Option<&SavedLook> {
        self.looks.iter().find(|look| look.id == id)
    }

    /// Takes over an opened project's looks.
    pub fn replace_looks(&mut self, looks: Vec<SavedLook>) {
        self.looks = looks;
        self.back = Default::default();
    }

    /// The kept look with exactly these settings, kept now if there is none.
    pub fn look_for(&mut self, settings: &GeneratorSettings) -> Option<u64> {
        if let Some(look) = self.looks.iter().find(|look| look.settings == *settings) {
            return Some(look.id);
        }
        let typed = std::mem::take(&mut self.name);
        let id = self.keep(settings);
        self.name = typed;
        id
    }

    fn keep(&mut self, settings: &GeneratorSettings) -> Option<u64> {
        if self.looks.len() >= MAX_GENERATOR_LOOKS {
            return None;
        }
        // Never a deleted look's id: a cue or a pad may still point at it.
        let mut id = 0;
        while id == 0 || self.look(id).is_some() {
            id = self.roll() >> 8;
        }
        let mut name = std::mem::take(&mut self.name).trim().to_owned();
        if name.is_empty() {
            name = format!("{} {}", settings.pattern.label(), self.looks.len() + 1);
        }
        super::cues::fit(&mut name, 256);
        self.looks.push(SavedLook {
            id,
            name,
            settings: settings.clone(),
        });
        Some(id)
    }

    /// Replaces a deck's settings in one step that **Back** can undo. The
    /// output belongs to the show, so it stays.
    fn change(&mut self, deck: DeckId, settings: &mut GeneratorSettings, next: GeneratorSettings) {
        let next = GeneratorSettings {
            resolution: settings.resolution,
            fps: settings.fps,
            ..next
        };
        if next == *settings {
            return;
        }
        let back = &mut self.back[deck.index()];
        if back.len() == BACK_STEPS {
            back.remove(0);
        }
        back.push(std::mem::replace(settings, next));
    }

    fn step_back(&mut self, deck: DeckId, settings: &mut GeneratorSettings) {
        if let Some(previous) = self.back[deck.index()].pop() {
            *settings = GeneratorSettings {
                resolution: settings.resolution,
                fps: settings.fps,
                ..previous
            };
        }
    }

    /// A different roll of the dice every time, in this session and the next.
    fn roll(&mut self) -> u64 {
        self.rolls += 1;
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos() as u64);
        clock ^ (self.rolls << 48)
    }
}

/// Small pictures of every pattern and ready-made look, drawn once in the
/// background the first time a generator window is open.
#[derive(Default)]
struct Gallery {
    arriving: Option<Receiver<(usize, Vec<u8>)>>,
    pictures: Vec<Option<egui::TextureHandle>>,
}

impl Gallery {
    fn poll(&mut self, ctx: &egui::Context) {
        let count = RecursivePattern::ALL.len() + LOOKS.len();
        if self.pictures.is_empty() {
            self.pictures.resize(count, None);
            let (send, arriving) = channel();
            let started = std::thread::Builder::new()
                .name("generator-previews".into())
                .spawn(move || {
                    for (index, settings) in preview_settings().into_iter().enumerate() {
                        if send.send((index, preview(settings))).is_err() {
                            return;
                        }
                        // The show comes first; previews can take their time.
                        std::thread::sleep(Duration::from_millis(3));
                    }
                });
            self.arriving = started.is_ok().then_some(arriving);
        }
        while let Some(Ok((index, pixels))) = self.arriving.as_ref().map(|from| from.try_recv()) {
            self.install(ctx, index, &pixels);
        }
    }

    fn install(&mut self, ctx: &egui::Context, index: usize, pixels: &[u8]) {
        let image =
            egui::ColorImage::from_rgba_unmultiplied(PREVIEW.map(|side| side as usize), pixels);
        self.pictures[index] = Some(ctx.load_texture(
            format!("generator-preview-{index}"),
            image,
            egui::TextureOptions::LINEAR,
        ));
        ctx.request_repaint();
    }

    fn pattern(&self, pattern: RecursivePattern) -> Option<&egui::TextureHandle> {
        let index = RecursivePattern::ALL.iter().position(|p| *p == pattern)?;
        self.pictures.get(index)?.as_ref()
    }

    fn look(&self, index: usize) -> Option<&egui::TextureHandle> {
        self.pictures
            .get(RecursivePattern::ALL.len() + index)?
            .as_ref()
    }
}

/// Every pattern as it starts, then every ready-made look.
fn preview_settings() -> Vec<GeneratorSettings> {
    let base = GeneratorSettings {
        resolution: PREVIEW,
        transparent: false,
        ..Default::default()
    };
    let patterns = RecursivePattern::ALL.map(|pattern| starting_look(pattern, &base));
    let looks = LOOKS.iter().map(|look| look.settings(&base));
    patterns.into_iter().chain(looks).collect()
}

/// One picture, after enough made-up music for the pattern to develop.
fn preview(settings: GeneratorSettings) -> Vec<u8> {
    let mut generator = Generator::new(settings);
    let mut pixels = vec![0; (PREVIEW[0] * PREVIEW[1] * 4) as usize];
    for frame in 0..75 {
        let seconds = f64::from(frame) / 30.0;
        generator.render(seconds, GeneratorInput::demo(seconds), &mut pixels);
    }
    pixels
}

/// Pattern picker grouped by family, for the compact source loader.
fn pattern_combo(ui: &mut egui::Ui, id: &str, pattern: &mut RecursivePattern) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(pattern.label())
        .width(170.0)
        .height(420.0)
        .show_ui(ui, |ui| {
            for family in Family::ALL {
                ui.weak(family.label());
                for candidate in RecursivePattern::ALL
                    .into_iter()
                    .filter(|candidate| candidate.family() == family)
                {
                    ui.selectable_value(pattern, candidate, candidate.label())
                        .on_hover_text(candidate.hint());
                }
            }
        });
}

/// Source loader shown beside the video-input controls for the selected
/// deck. Loading opens that deck's generator window.
pub(super) fn draw_generator_source(
    ui: &mut egui::Ui,
    state: &mut UiState,
    deck: DeckId,
    actions: &mut Vec<UiAction>,
) {
    ui.push_id(("generator-source", deck.index()), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Generator");
            pattern_combo(ui, "pattern", &mut state.generator_pattern);
            if buttons::midi_button(
                ui,
                &format!("generator.{}.load", deck.index()),
                &format!("Deck {} · Load generator", deck.label()),
                |ui| {
                    ui.button(format!("Load to deck {}", deck.label()))
                        .on_hover_text(
                            "Replaces this deck's clip or video input with a live generator \
                             and opens its controls",
                        )
                },
            )
            .clicked()
            {
                actions.push(UiAction::ConnectGenerator {
                    deck,
                    settings: starting_look(state.generator_pattern, &GeneratorSettings::default()),
                });
                state.generator_windows[deck.index()] = true;
            }
        });
    });
}

fn stats_line(
    ui: &mut egui::Ui,
    settings: &GeneratorSettings,
    stats: GeneratorStats,
    palette: ThemePalette,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(settings.pattern.family().label());
        if stats.grid != [0, 0] {
            let hint = if stats.graphics_card {
                "Computed for every pixel"
            } else {
                "Computed on this grid and enlarged smoothly to the output"
            };
            ui.label(format!("{}×{} points", stats.grid[0], stats.grid[1]))
                .on_hover_text(hint);
        } else {
            ui.label(format!("{} segments", stats.segments));
            if stats.depth < stats.requested_depth {
                ui.colored_label(
                    palette.warning,
                    format!("depth {}/{}", stats.depth, stats.requested_depth),
                )
                .on_hover_text("Depth lowered to stay inside the 200,000 segment budget");
            } else {
                ui.label(format!("depth {}", stats.depth));
            }
        }
        let [width, height] = settings.resolution;
        let milliseconds = stats.render_micros as f32 / 1000.0;
        let (place, hint) = if stats.graphics_card {
            (
                "graphics card",
                "Time to prepare the last frame, including geometry rebuilds and any wait for \
                 the graphics card, which draws it",
            )
        } else {
            (
                "processor",
                "Time for the last generated frame, including geometry rebuilds",
            )
        };
        ui.weak(format!(
            "{width}×{height} · {milliseconds:.1} ms on the {place}"
        ))
        .on_hover_text(hint);
        if milliseconds > 1000.0 / settings.fps.max(1) as f32 {
            ui.colored_label(palette.warning, "Over frame budget")
                .on_hover_text("Lower depth, line width, resolution or frame rate.");
        }
    });
}

/// Deck-strip summary for a generator source: what is running and a
/// toggle for its window. No parameters are edited here.
pub(super) fn draw_generator_summary(
    ui: &mut egui::Ui,
    deck: DeckId,
    settings: &GeneratorSettings,
    stats: GeneratorStats,
    palette: ThemePalette,
    window_open: &mut bool,
) {
    ui.horizontal_wrapped(|ui| {
        widgets::lamp(ui, palette.success, "Generator");
        ui.strong(settings.pattern.label());
        if buttons::midi_nav_button(
            ui,
            &format!("generator.{}.window", deck.index()),
            &format!("Deck {} · Generator window", deck.label()),
            |ui| {
                ui.selectable_label(*window_open, "Generator controls…")
                    .on_hover_text("Show or hide this deck's generator window")
            },
        )
        .clicked()
        {
            *window_open = !*window_open;
        }
    });
    stats_line(ui, settings, stats, palette);
}

/// One window per generator deck. Call once per frame at top level.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_generator_windows(
    ctx: &egui::Context,
    state: &mut UiState,
    mixer: &mut FourDeckMixer,
    stats: [GeneratorStats; 4],
    audio_connected: bool,
    palette: ThemePalette,
    midi_map: &super::MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    for deck in DeckId::ALL {
        let index = deck.index();
        let is_generator = matches!(mixer.deck(deck).state, DeckState::Generator(_));
        // Selecting a generator as the source (from the loader, OSC/MIDI or a
        // project load) opens its window; switching away closes it.
        if is_generator && !state.generator_seen[index] {
            state.generator_windows[index] = true;
        }
        state.generator_seen[index] = is_generator;
        if !is_generator {
            state.generator_windows[index] = false;
            state.generator_studio.back[index].clear();
            continue;
        }
        if !state.generator_windows[index] {
            continue;
        }
        let DeckState::Generator(settings) = &mut mixer.deck_mut(deck).state else {
            continue;
        };
        state.generator_studio.gallery.poll(ctx);
        let mut open = true;
        let screen = ctx.content_rect();
        egui::Window::new(
            egui::RichText::new(format!("Generator · Deck {}", deck.label()))
                .strong()
                .color(palette.deck_color(deck)),
        )
        .id(egui::Id::new(("generator-window", index)))
        .open(&mut open)
        .default_pos([
            (screen.right() - 800.0 - index as f32 * 28.0).max(8.0),
            52.0 + index as f32 * 28.0,
        ])
        .default_size([760.0, (screen.height() - 140.0).clamp(360.0, 820.0)])
        .min_width(520.0)
        .max_width((screen.width() - 16.0).max(520.0))
        .resizable(true)
        .vscroll(true)
        .show(ctx, |ui| {
            Panel {
                deck,
                settings,
                studio: &mut state.generator_studio,
                stats: stats[index],
                audio_connected,
                palette,
                show_mode: state.show_mode,
                midi_map,
                actions,
            }
            .draw(ui);
        });
        state.generator_windows[index] = open;
    }
}

fn parameter_hint(id: u8) -> Option<&'static str> {
    Some(match id {
        5 => "Turns 3D patterns around. Flat scenes sway instead, and tunnels roll",
        7 => "Turns the picture about its centre",
        11 => "Above zero, the reveal replays from trunk to tips",
        13 => "How much of the palette the pattern spans",
        14 => "How fast colours drift through the palette",
        21 => "How strongly the live sound bends and colours the pattern",
        22..=25 => "Polynomial degree of each axis; mix blends toward a plain Lissajous",
        26..=29 => "Even surface order, cross-term bulge, slice count and axis",
        30 | 31 => "Rotational symmetry and superellipse exponent",
        32..=38 => {
            "Repeats the whole object, each copy rotated, scaled, offset and faded from the last"
        }
        39..=42 => "Draws moving heads along each path; length 1 shows the full wireframe",
        43 => "Projects 3D patterns onto the flat XY plane",
        44 => "The picture layers over lower decks; off draws on black",
        45 => "Steps through every pattern; useful for a MIDI knob",
        46 => "How fast the scene evolves; 0 holds it still",
        47 => "Light that bleeds out of bright parts",
        48 => "Mirrored wedges around the centre; 1 is off",
        50 => "Swells and brightens on every beat",
        51 => {
            "Snaps rotation, spin, growth, tracing and flow to musical lengths at the show's tempo"
        }
        _ => return None,
    })
}

/// "flow speed" → "Flow speed".
fn parameter_name(id: u8) -> String {
    let name = GENERATOR_PARAMETERS[usize::from(id)].name;
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// A picture with its name under it.
fn tile(
    ui: &mut egui::Ui,
    picture: Option<&egui::TextureHandle>,
    name: &str,
    selected: bool,
    accent: egui::Color32,
) -> egui::Response {
    let picture_size = egui::vec2(112.0, 63.0);
    let text = ui.text_style_height(&egui::TextStyle::Small);
    let size = picture_size + egui::vec2(0.0, text + 7.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, name)
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.visuals();
    let frame = egui::Rect::from_min_size(rect.min, picture_size);
    let painter = ui.painter();
    painter.rect_filled(frame, 4.0, egui::Color32::BLACK);
    if let Some(picture) = picture {
        egui::Image::new(picture)
            .corner_radius(4.0)
            .paint_at(ui, frame);
    }
    let stroke = if selected {
        egui::Stroke::new(2.0, accent)
    } else if response.hovered() || response.has_focus() {
        egui::Stroke::new(1.0, visuals.strong_text_color())
    } else {
        egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color)
    };
    painter.rect_stroke(frame, 4.0, stroke, egui::StrokeKind::Inside);
    let color = if selected {
        visuals.strong_text_color()
    } else {
        visuals.text_color()
    };
    let mut label = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        egui::TextStyle::Small.resolve(ui.style()),
        color,
    );
    label.wrap = egui::text::TextWrapping::truncate_at_width(picture_size.x);
    let label = painter.layout_job(label);
    painter.galley(
        egui::pos2(
            frame.center().x - label.size().x / 2.0,
            frame.bottom() + 4.0,
        ),
        label,
        color,
    );
    response
}

/// A colour ramp as a button.
fn swatch(ui: &mut egui::Ui, index: usize, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(46.0, 20.0), egui::Sense::click());
    let gradient = &GRADIENTS[index];
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            selected,
            gradient.name,
        )
    });
    if ui.is_rect_visible(rect) {
        let mut mesh = egui::Mesh::default();
        let steps = 16u32;
        for step in 0..=steps {
            let along = step as f32 / steps as f32;
            // Stop short of the wrap, so a ramp ends on its own last colour.
            let color = gradient
                .sample(along * 0.92)
                .map(|channel| (channel * 255.0) as u8);
            let color = egui::Color32::from_rgb(color[0], color[1], color[2]);
            let x = egui::lerp(rect.left()..=rect.right(), along);
            mesh.colored_vertex(egui::pos2(x, rect.top()), color);
            mesh.colored_vertex(egui::pos2(x, rect.bottom()), color);
            if step > 0 {
                let last = step * 2;
                mesh.add_triangle(last - 2, last - 1, last);
                mesh.add_triangle(last - 1, last, last + 1);
            }
        }
        let visuals = ui.visuals();
        let stroke = if selected {
            egui::Stroke::new(2.0, visuals.strong_text_color())
        } else if response.hovered() {
            egui::Stroke::new(1.0, visuals.strong_text_color())
        } else {
            egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color)
        };
        ui.painter().add(mesh);
        ui.painter()
            .rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Outside);
    }
    response.on_hover_text(gradient.name)
}

/// The body of one deck's window.
struct Panel<'a> {
    deck: DeckId,
    settings: &'a mut GeneratorSettings,
    studio: &'a mut GeneratorStudio,
    stats: GeneratorStats,
    audio_connected: bool,
    palette: ThemePalette,
    show_mode: bool,
    midi_map: &'a super::MidiMapUi,
    actions: &'a mut Vec<UiAction>,
}

impl<'a> Panel<'a> {
    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading(self.settings.pattern.label());
            ui.weak(self.settings.pattern.hint());
        });
        stats_line(ui, self.settings, self.stats, self.palette);
        if self.settings.pattern.family() == Family::Audio {
            if !self.audio_connected {
                ui.colored_label(
                    self.palette.warning,
                    "This pattern draws sound. Connect an audio input to see it move.",
                );
            } else if self.settings.audio_amount == 0.0 {
                ui.colored_label(
                    self.palette.warning,
                    "This pattern draws sound. Raise Audio amount to see it move.",
                );
            }
        }
        ui.add_space(4.0);
        self.chance(ui);
        ui.add_space(6.0);
        self.looks(ui);
        ui.add_space(6.0);
        self.patterns(ui);
        ui.add_space(6.0);

        let field = self.settings.pattern.is_field();
        type Section<'a> = (&'static str, fn(&mut Panel<'a>, &mut egui::Ui));
        let mut sections: Vec<Section<'a>> = vec![
            ("Shape", Panel::shape),
            ("Movement", Panel::movement),
            ("Colour", Panel::color),
            ("Finish", Panel::light),
            ("Sound and beat", Panel::sound),
            ("Modulators", Panel::modulators),
        ];
        if !field {
            sections.push(("Echoes", Panel::echoes));
            sections.push(("Line tracing", Panel::tracing));
        }
        sections.push(("Output", Panel::output));
        // Two independent stacks, so a tall card leaves no hole beside it.
        let wide = ui.available_width() >= 620.0;
        let columns = if wide { 2 } else { 1 };
        ui.columns(columns, |columns| {
            for (index, (heading, draw)) in sections.into_iter().enumerate() {
                let ui = if wide {
                    &mut columns[index % 2]
                } else {
                    &mut columns[0]
                };
                widgets::card(ui, heading, |ui| draw(self, ui));
                ui.add_space(6.0);
            }
        });
        let sanitized = self.settings.clone().sanitized();
        if sanitized != *self.settings {
            *self.settings = sanitized;
        }
    }

    fn key(&self, name: &str) -> String {
        format!("generator.{}.{name}", self.deck.index())
    }

    fn label(&self, name: &str) -> String {
        format!("Deck {} · Generator {name}", self.deck.label())
    }

    fn button(&self, ui: &mut egui::Ui, key: &str, text: &str, hint: &str) -> bool {
        buttons::midi_button(ui, &self.key(key), &self.label(text), |ui| {
            let button = ui.button(text);
            if hint.is_empty() {
                button
            } else {
                button.on_hover_text(hint)
            }
        })
        .clicked()
    }

    fn change(&mut self, next: GeneratorSettings) {
        self.studio.change(self.deck, self.settings, next);
    }

    fn chance(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if self.button(
                ui,
                "surprise",
                "Surprise me",
                "A new pattern and look by chance",
            ) {
                let seed = self.studio.roll();
                self.change(surprise(self.settings, seed));
            }
            if self.button(
                ui,
                "mutate",
                "Mutate",
                "Small steps away from this look: same pattern, same character",
            ) {
                let seed = self.studio.roll();
                self.change(mutate(self.settings, seed));
            }
            let steps = self.studio.back[self.deck.index()].len();
            if buttons::midi_button(ui, &self.key("back"), &self.label("Back"), |ui| {
                ui.add_enabled(steps > 0, egui::Button::new("Back"))
                    .on_hover_text(format!("Return to the look before ({steps} kept)"))
            })
            .clicked()
            {
                self.studio.step_back(self.deck, self.settings);
            }
            if self.button(
                ui,
                "starting_look",
                "Starting look",
                "Put every control where this pattern begins",
            ) {
                self.change(starting_look(self.settings.pattern, self.settings));
            }
            if self.button(ui, "new_seed", "New seed", "Another shape of the same kind") {
                self.settings.seed = self
                    .settings
                    .seed
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223);
            }
            ui.add(egui::DragValue::new(&mut self.settings.seed).prefix("Seed "))
                .on_hover_text("The same seed always gives the same shape");
        });
    }

    fn looks(&mut self, ui: &mut egui::Ui) {
        widgets::title(ui, "Looks");
        let accent = self.palette.deck_color(self.deck);
        egui::ScrollArea::horizontal()
            .id_salt("looks")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (index, look) in LOOKS.iter().enumerate() {
                        let clicked = buttons::midi_button(
                            ui,
                            &self.key(&format!("look.{}", look.name)),
                            &self.label(look.name),
                            |ui| {
                                tile(
                                    ui,
                                    self.studio.gallery.look(index),
                                    look.name,
                                    false,
                                    accent,
                                )
                            },
                        )
                        .clicked();
                        if clicked {
                            self.change(look.settings(self.settings));
                        }
                    }
                });
            });
        if self.studio.looks.is_empty() && self.show_mode {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let mut chosen = None;
            let mut removed = None;
            for look in &self.studio.looks {
                let active = GeneratorSettings {
                    resolution: self.settings.resolution,
                    fps: self.settings.fps,
                    ..look.settings.clone()
                } == *self.settings;
                let response = buttons::midi_button(
                    ui,
                    &self.key(&format!("saved.{}", look.id)),
                    &self.label(&look.name),
                    |ui| {
                        ui.selectable_label(active, &look.name)
                            .on_hover_text(format!(
                                "{} · right-click for more",
                                look.settings.pattern.label()
                            ))
                    },
                );
                if response.clicked() {
                    chosen = Some(look.settings.clone());
                }
                if !self.show_mode && !self.midi_map.active {
                    response.context_menu(|ui| {
                        if ui.button("Replace with this look").clicked() {
                            removed = Some((look.id, true));
                            ui.close();
                        }
                        if ui.button("Delete").clicked() {
                            removed = Some((look.id, false));
                            ui.close();
                        }
                    });
                }
            }
            if let Some(settings) = chosen {
                self.change(settings);
            }
            match removed {
                Some((id, true)) => {
                    if let Some(look) = self.studio.looks.iter_mut().find(|look| look.id == id) {
                        look.settings = self.settings.clone();
                    }
                }
                Some((id, false)) => self.studio.looks.retain(|look| look.id != id),
                None => {}
            }
            if self.show_mode {
                return;
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.studio.name)
                    .hint_text("Name")
                    .desired_width(110.0),
            );
            let room = self.studio.looks.len() < MAX_GENERATOR_LOOKS;
            if ui
                .add_enabled(room, egui::Button::new("Keep this look"))
                .on_hover_text("Saves these settings in the project, for any deck and for cues")
                .clicked()
            {
                self.studio.keep(self.settings);
            }
        });
    }

    fn patterns(&mut self, ui: &mut egui::Ui) {
        let slot = self.deck.index();
        let family = self.studio.family[slot].unwrap_or(self.settings.pattern.family());
        ui.horizontal_wrapped(|ui| {
            for other in Family::ALL {
                if widgets::tab(ui, other == family, other.label()).clicked() {
                    self.studio.family[slot] = Some(other);
                }
            }
            ui.checkbox(&mut self.studio.keep_settings, "Keep settings")
                .on_hover_text(
                    "Off, a click brings the pattern's starting look, as pictured. On, only the \
                     pattern changes. Mapped controllers always keep the settings.",
                );
        });
        let accent = self.palette.deck_color(self.deck);
        ui.horizontal_wrapped(|ui| {
            for pattern in RecursivePattern::ALL {
                let key = self.key(&format!("pattern.{}", pattern.id()));
                let label = self.label(pattern.label());
                if pattern.family() != family {
                    // Its picture is on another tab, but a mapped pad works.
                    if buttons::pressed(&key, &label) {
                        self.choose(pattern, true);
                    }
                    continue;
                }
                let response = buttons::midi_button(ui, &key, &label, |ui| {
                    tile(
                        ui,
                        self.studio.gallery.pattern(pattern),
                        pattern.label(),
                        self.settings.pattern == pattern,
                        accent,
                    )
                    .on_hover_text(pattern.hint())
                });
                if response.clicked() {
                    let by_hand = response.clicked_by(egui::PointerButton::Primary);
                    self.choose(pattern, self.studio.keep_settings || !by_hand);
                }
            }
        });
    }

    fn choose(&mut self, pattern: RecursivePattern, keep_settings: bool) {
        if keep_settings {
            let mut next = self.settings.clone();
            next.choose_pattern(pattern);
            self.change(next);
        } else {
            self.change(starting_look(pattern, self.settings));
        }
        // The gallery follows the pattern again.
        self.studio.family[self.deck.index()] = None;
    }

    fn sliders(&mut self, ui: &mut egui::Ui, ids: impl IntoIterator<Item = u8>) {
        for id in ids {
            self.slider(ui, id);
        }
    }

    fn slider(&mut self, ui: &mut egui::Ui, id: u8) {
        let p = &GENERATOR_PARAMETERS[usize::from(id)];
        let span = p.max - p.min;
        let mut value = p.min + self.settings.parameter(id).unwrap_or_default() * span;
        let name = parameter_name(id);
        let target = virtual_core::ControlTarget::GeneratorParameter {
            deck: self.deck.index() as u8,
            parameter: id,
        };
        let response = super::mappable(ui, self.midi_map, target, self.actions, |ui| {
            if is_switch(id) {
                let mut on = value >= 0.5;
                let response = ui.checkbox(&mut on, &name);
                value = f32::from(on);
                return response;
            }
            let last = (RecursivePattern::ALL.len() - 1) as f32;
            let range = if id == 45 { 0.0..=last } else { p.min..=p.max };
            if id == 45 {
                value *= last;
            }
            let mut slider = egui::Slider::new(&mut value, range);
            match id {
                // Depth renders in whole levels (3–11).
                0 if self.settings.pattern.is_shape() => slider = slider.step_by(0.125),
                8 => slider = slider.logarithmic(true),
                26 => slider = slider.step_by(2.0),
                22..=24 | 28..=30 | 32 | 39 | 48 => slider = slider.step_by(1.0),
                45 | 49 => slider = slider.step_by(1.0),
                _ => {}
            }
            let response = match id {
                45 => widgets::named_slider_row(ui, &name, slider, self.settings.pattern.label()),
                49 => {
                    let index = (self.settings.palette.round() as usize).min(GRADIENTS.len() - 1);
                    widgets::named_slider_row(ui, &name, slider, GRADIENTS[index].name)
                }
                _ => widgets::slider_row(ui, &name, slider),
            };
            if id == 45 {
                value /= last;
            }
            response
        });
        // Say so when what is on screen is not where the slider stands.
        let moved = self
            .settings
            .modulators
            .iter()
            .any(|modulator| modulator.source != ModSource::Off && modulator.target == id);
        if moved {
            ui.painter().circle_filled(
                egui::pos2(response.rect.left() - 6.0, response.rect.center().y),
                2.5,
                self.palette.accent,
            );
        }
        let response = match (parameter_hint(id), moved) {
            (Some(hint), true) => response.on_hover_text(format!("{hint}\nMoved by a modulator")),
            (Some(hint), false) => response.on_hover_text(hint),
            (None, true) => response.on_hover_text("Moved by a modulator"),
            (None, false) => response,
        };
        if response.changed() {
            self.settings.set_parameter(id, (value - p.min) / span);
        }
    }

    fn shape(&mut self, ui: &mut egui::Ui) {
        use RecursivePattern::*;
        let pattern = self.settings.pattern;
        self.sliders(ui, 0..=3);
        // Fields and most scenes have nothing for chance to disturb.
        if pattern.is_shape() || matches!(pattern, FlowField | SpectrumTerrain) {
            self.slider(ui, 4);
        }
        match pattern {
            ChebyshevCurve => self.sliders(ui, 22..=25),
            PolynomialContours => self.sliders(ui, 26..=29),
            Supershape => self.sliders(ui, 28..=31),
            Wormhole => self.slider(ui, 30),
            _ => {}
        }
        if pattern.dimension() == virtual_generate::Dimension::Spatial {
            self.slider(ui, 43);
        }
        self.slider(ui, 45);
    }

    fn movement(&mut self, ui: &mut egui::Ui) {
        let pattern = self.settings.pattern;
        if !pattern.is_shape() {
            self.slider(ui, 46);
        }
        if pattern.is_field() {
            self.sliders(ui, [7, 8, 10, 11]);
        } else {
            self.sliders(ui, 5..=11);
        }
        self.slider(ui, 51);
        ui.horizontal_wrapped(|ui| {
            for (name, rotate, spin, grow) in [
                ("Orbit", 0.15, 0.0, 0.0),
                ("Spin", 0.0, 0.15, 0.0),
                ("Grow", 0.0, 0.0, 0.25),
            ] {
                if self.button(ui, &format!("motion.{name}"), name, "") {
                    self.settings.rotate_speed = rotate;
                    self.settings.spin_speed = spin;
                    self.settings.grow_speed = grow;
                }
            }
            if self.button(ui, "stop_motion", "Stop motion", "") {
                self.settings.rotate_speed = 0.0;
                self.settings.spin_speed = 0.0;
                self.settings.grow_speed = 0.0;
                self.settings.trace_speed = 0.0;
                self.settings.flow_speed = 0.0;
            }
            if self.button(ui, "reset_camera", "Reset camera", "") {
                self.settings.tilt = 0.0;
                self.settings.zoom = 1.0;
                self.settings.perspective = 0.5;
            }
        });
    }

    fn color(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let current = self.settings.palette.round() as usize;
            for (index, gradient) in GRADIENTS.iter().enumerate() {
                if buttons::midi_button(
                    ui,
                    &self.key(&format!("palette.{}", gradient.name)),
                    &self.label(gradient.name),
                    |ui| swatch(ui, index, index == current),
                )
                .clicked()
                {
                    self.settings.palette = index as f32;
                }
            }
        });
        self.slider(ui, 49);
        self.sliders(ui, 12..=17);
        ui.horizontal_wrapped(|ui| {
            for (name, hue, range, saturation) in [
                ("Neon", 0.75, 0.45, 0.9),
                ("Fire", 0.0, 0.15, 0.95),
                ("Ice", 0.48, 0.18, 0.7),
                ("Mono", 0.0, 0.0, 0.0),
            ] {
                if self.button(ui, &format!("color.{name}"), name, "") {
                    self.settings.palette = 0.0;
                    self.settings.hue = hue;
                    self.settings.hue_range = range;
                    self.settings.saturation = saturation;
                    self.settings.color_speed = 0.0;
                }
            }
        });
    }

    fn light(&mut self, ui: &mut egui::Ui) {
        self.sliders(ui, [47, 20, 48]);
        if !self.settings.pattern.is_field() {
            self.sliders(ui, [18, 19]);
        }
        self.slider(ui, 44);
    }

    fn sound(&mut self, ui: &mut egui::Ui) {
        self.sliders(ui, [21, 50]);
        ui.weak(if self.settings.pattern.audio_shapes_geometry() {
            "Sound moves this pattern and shifts its colour."
        } else {
            "Sound shifts this pattern's colour and lightness."
        });
    }

    fn modulators(&mut self, ui: &mut egui::Ui) {
        for (index, modulator) in self.settings.modulators.iter_mut().enumerate() {
            ui.push_id(("modulator", index), |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("source")
                        .width(112.0)
                        .selected_text(modulator.source.label())
                        .show_ui(ui, |ui| {
                            for source in ModSource::ALL {
                                ui.selectable_value(&mut modulator.source, source, source.label());
                            }
                        });
                    ui.add_enabled_ui(modulator.source != ModSource::Off, |ui| {
                        ui.weak("moves");
                        egui::ComboBox::from_id_salt("target")
                            .width((ui.available_width() - 8.0).max(80.0))
                            .selected_text(parameter_name(modulator.target))
                            .truncate()
                            .show_ui(ui, |ui| {
                                for parameter in GENERATOR_PARAMETERS {
                                    if Modulator::can_target(parameter.id) {
                                        ui.selectable_value(
                                            &mut modulator.target,
                                            parameter.id,
                                            parameter_name(parameter.id),
                                        );
                                    }
                                }
                            });
                    });
                });
                if modulator.source == ModSource::Off {
                    return;
                }
                widgets::slider_row(
                    ui,
                    "Amount",
                    egui::Slider::new(&mut modulator.amount, -1.0..=1.0),
                )
                .on_hover_text("How far it moves, as a part of the control's whole range");
                if modulator.source.has_cycle() {
                    widgets::slider_row(
                        ui,
                        "Beats",
                        egui::Slider::new(&mut modulator.beats, 0.25..=128.0).logarithmic(true),
                    )
                    .on_hover_text("Length of one cycle at the show's tempo");
                }
            });
        }
    }

    fn echoes(&mut self, ui: &mut egui::Ui) {
        self.sliders(ui, 32..=38);
    }

    fn tracing(&mut self, ui: &mut egui::Ui) {
        self.sliders(ui, 39..=42);
        ui.horizontal_wrapped(|ui| {
            if self.button(
                ui,
                "traced_sculpture",
                "Traced sculpture",
                "Eight echoes with three moving heads and trails",
            ) {
                self.settings.echo_copies = 8.0;
                self.settings.echo_scale = 0.9;
                self.settings.trace_heads = 3.0;
                self.settings.trace_length = 0.35;
                self.settings.trace_speed = 0.15;
                self.settings.trace_spread = 1.0;
                self.settings.trails = 0.65;
            }
            if self.button(ui, "full_wireframe", "Full wireframe", "Turns tracing off") {
                self.settings.trace_length = 1.0;
                self.settings.trace_speed = 0.0;
            }
        });
    }

    fn card(&mut self, ui: &mut egui::Ui) {
        let card = &mut self.studio.card;
        if !card.available {
            ui.weak("Drawn on the processor: this computer has no graphics card to use.");
            return;
        }
        buttons::midi_toggle(
            ui,
            "generator.graphics_card",
            "Generators · Graphics card",
            &mut card.wanted,
            |ui, value| {
                ui.checkbox(value, "Draw on the graphics card")
                    .on_hover_text(
                        "For all decks, on this computer. Off, the processor draws: slower, but \
                         it leaves the graphics card to video and effects.",
                    )
            },
        );
        if let Some(problem) = card.failures[self.deck.index()]
            .as_ref()
            .filter(|_| card.wanted && !self.stats.graphics_card)
        {
            ui.colored_label(
                self.palette.warning,
                "The graphics card could not draw this deck, so the processor does. Switch off \
                 and on to try again.",
            )
            .on_hover_text(problem);
        }
    }

    fn output(&mut self, ui: &mut egui::Ui) {
        self.card(ui);
        if self.show_mode {
            ui.weak("Resolution, frame rate and reset are locked in Show Mode.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (name, extent) in RESOLUTIONS {
                let key = self.key(&format!("resolution.{}x{}", extent[0], extent[1]));
                let label = self.label(name);
                buttons::midi_select(
                    ui,
                    &key,
                    &label,
                    &mut self.settings.resolution,
                    extent,
                    name,
                );
            }
        });
        ui.horizontal_wrapped(|ui| {
            for fps in FRAME_RATES {
                let text = format!("{fps} fps");
                let (key, label) = (self.key(&format!("fps.{fps}")), self.label(&text));
                buttons::midi_select(ui, &key, &label, &mut self.settings.fps, fps, text);
            }
        });
        if self.button(
            ui,
            "reset_all",
            "Reset all controls",
            "Plain defaults, without the pattern's starting look",
        ) {
            self.settings.resolution = GeneratorSettings::default().resolution;
            self.settings.fps = GeneratorSettings::default().fps;
            self.change(GeneratorSettings {
                pattern: self.settings.pattern,
                seed: self.settings.seed,
                ..GeneratorSettings::default()
            });
        }
    }
}

#[cfg(test)]
impl GeneratorStudio {
    /// Installs every preview at once, drawn a single time for all screens.
    pub(super) fn finish_previews(&mut self, ctx: &egui::Context) {
        static DRAWN: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
        let drawn = DRAWN.get_or_init(|| {
            let settings = preview_settings();
            std::thread::scope(|scope| {
                let threads: Vec<_> = settings
                    .chunks(settings.len().div_ceil(6))
                    .map(|part| {
                        let draw = move || part.iter().cloned().map(preview).collect::<Vec<_>>();
                        scope.spawn(draw)
                    })
                    .collect();
                threads
                    .into_iter()
                    .flat_map(|thread| thread.join().unwrap())
                    .collect()
            })
        });
        self.gallery.pictures = vec![None; drawn.len()];
        for (index, pixels) in drawn.iter().enumerate() {
            self.gallery.install(ctx, index, pixels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_undoes_whole_steps_and_leaves_the_output_alone() {
        let mut studio = GeneratorStudio::default();
        let deck = DeckId::ALL[1];
        let first = GeneratorSettings {
            fps: 30,
            ..Default::default()
        };
        let mut settings = first.clone();
        for step in 0..BACK_STEPS as u64 + 5 {
            let next = surprise(&settings, step);
            studio.change(deck, &mut settings, next);
        }
        let last = settings.clone();
        studio.change(deck, &mut settings, last);
        assert_eq!(studio.back[1].len(), BACK_STEPS, "no step for no change");
        settings.fps = 50;
        while !studio.back[1].is_empty() {
            studio.step_back(deck, &mut settings);
        }
        assert_eq!(settings.fps, 50);
        let mut single = first.clone();
        studio.change(deck, &mut single, mutate(&first, 1));
        assert_ne!(single, first);
        studio.step_back(deck, &mut single);
        assert_eq!(single, first);
        studio.step_back(deck, &mut single);
        assert_eq!(single, first, "nothing left to undo");
    }

    #[test]
    fn kept_looks_get_names_and_ids_that_are_not_reused() {
        let mut studio = GeneratorStudio::default();
        let settings = GeneratorSettings::default();
        studio.keep(&settings);
        studio.name = "  Opener ".to_owned();
        studio.keep(&settings);
        assert_eq!(studio.looks[0].name, "Fractal Tree 1");
        assert_eq!(studio.looks[1].name, "Opener");
        let deleted = studio.looks.remove(1).id;
        studio.keep(&settings);
        assert!(studio.look(deleted).is_none());
        for _ in 0..MAX_GENERATOR_LOOKS {
            studio.keep(&settings);
        }
        assert_eq!(studio.looks.len(), MAX_GENERATOR_LOOKS);
        studio.replace_looks(Vec::new());
        assert!(studio.looks.is_empty());
    }
}
