//! The Performance workspace: clip grid above, tabbed inspector below.

use super::clips::{ClipContext, draw_clip_grid, draw_selected_clip};
use super::deck::{DeckControls, Section, draw_section};
use super::master_fx::draw_master_effects;
use super::*;

/// Inspector page. Everything but `Master` belongs to the selected deck.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InspectorTab {
    Clip,
    Deck(Section),
    Master,
}

impl Default for InspectorTab {
    fn default() -> Self {
        Self::Deck(Section::default())
    }
}

const TABS: [(InspectorTab, &str); 5] = [
    (InspectorTab::Deck(Section::Deck), "Deck"),
    (InspectorTab::Clip, "Clip & source"),
    (InspectorTab::Deck(Section::Effects), "Effects"),
    (InspectorTab::Deck(Section::Modulation), "Modulation"),
    (InspectorTab::Master, "Master FX"),
];

/// Modulation is an editor, so Show Mode locks it away.
fn available(tab: InspectorTab, show_mode: bool) -> bool {
    !(show_mode && tab == InspectorTab::Deck(Section::Modulation))
}

/// Everything the Performance pages draw from, gathered once per frame.
pub(super) struct Performance<'a, 'm> {
    pub state: &'a mut UiState,
    pub mixer: &'a mut FourDeckMixer,
    pub clips: &'a mut ClipBank,
    pub launches: &'a LaunchQueue,
    pub transports: &'a mut [DeckTransport; 4],
    pub metrics: &'a PerformanceMetrics<'m>,
    pub midi_map: &'a MidiMapUi,
    pub palette: ThemePalette,
}

impl Performance<'_, '_> {
    pub fn draw(&mut self, ui: &mut egui::Ui, actions: &mut Vec<UiAction>) {
        draw_clip_grid(
            ui,
            self.state,
            self.mixer,
            self.clips,
            self.launches,
            self.midi_map,
            actions,
        );
        if !available(self.state.inspector, self.state.show_mode) {
            self.state.inspector = InspectorTab::default();
        }
        self.tabs(ui);
        let tab = self.state.inspector;
        egui::ScrollArea::vertical()
            .id_salt(("performance-inspector", tab_index(tab)))
            .auto_shrink([false, false])
            .show(ui, |ui| match tab {
                InspectorTab::Deck(section) if self.state.inspect_all_decks => {
                    self.all_decks(ui, section, actions);
                }
                InspectorTab::Deck(section) => {
                    self.deck(ui, self.mixer.selected(), section, actions);
                }
                InspectorTab::Clip => self.clip(ui, actions),
                InspectorTab::Master => {
                    draw_master_effects(ui, self.state, self.palette, actions);
                }
            });
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let deck = self.mixer.selected();
            let color = self.palette.deck_color(deck);
            let badge = widgets::strong(ui, format!("Deck {}", deck.label())).color(color);
            ui.label(badge);
            ui.separator();
            for (tab, label) in TABS {
                if available(tab, self.state.show_mode)
                    && widgets::tab(ui, self.state.inspector == tab, label).clicked()
                {
                    self.state.inspector = tab;
                }
            }
            if matches!(self.state.inspector, InspectorTab::Deck(_)) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.toggle_value(&mut self.state.inspect_all_decks, "All decks")
                        .on_hover_text(
                            "Show this page for all four decks. Theme → Deck layout arranges them.",
                        );
                });
            }
        });
    }

    fn clip(&mut self, ui: &mut egui::Ui, actions: &mut Vec<UiAction>) {
        draw_selected_clip(
            ui,
            self.state,
            self.mixer,
            self.clips,
            &ClipContext {
                transport: &self.transports[self.mixer.selected().index()],
                cameras: self.metrics.cameras,
                camera_status: self.metrics.camera_status,
                camera_recordings: self.metrics.camera_recordings,
            },
            actions,
        );
    }

    fn deck(
        &mut self,
        ui: &mut egui::Ui,
        id: DeckId,
        section: Section,
        actions: &mut Vec<UiAction>,
    ) {
        let index = id.index();
        let state = &mut *self.state;
        let patch = match state.deck_parameters(index) {
            crate::patches::DeckParameters::Patch(parameters) => Some(parameters),
            crate::patches::DeckParameters::Package(_) => None,
        };
        draw_section(
            ui,
            self.mixer,
            id,
            section,
            DeckControls {
                palette: self.palette,
                midi_map: self.midi_map,
                show_mode: state.show_mode,
                transport: &mut self.transports[index],
                transform: &mut state.transforms[index],
                blend_mode: &mut state.blend_modes[index],
                effects: &mut state.effects[index],
                lfos: &mut state.lfos[index],
                mod_sources: state.mod_sources[index],
                package: &mut state.deck_packages[index],
                packages: &state.deck_effect_packages,
                patch_parameters: patch.as_deref(),
                patch_problem: state.patch_problems[index].as_deref(),
                shelved_patch: &mut state.shelved_patches[index],
                effect_files: &state.effect_files,
                keying_note: &state.keying_notes[index],
                adjustment: &mut state.adjustments[index],
                generator: self.metrics.generator_stats[index],
                generator_window: &mut state.generator_windows[index],
            },
            actions,
        );
    }

    /// The same page for every deck, arranged by the Deck layout preference.
    fn all_decks(&mut self, ui: &mut egui::Ui, section: Section, actions: &mut Vec<UiAction>) {
        let layout = self.state.theme.deck_layout.resolve(ui.available_width());
        let mut strip = |ui: &mut egui::Ui, id: DeckId| {
            let color = self.palette.deck_color(id);
            let name = widgets::strong(ui, format!("Deck {}", id.label())).color(color);
            ui.label(name);
            self.deck(ui, id, section, actions);
        };
        match layout {
            ResolvedDeckLayout::Cascade => {
                egui::ScrollArea::horizontal()
                    .id_salt("deck-cascade")
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            for id in DeckId::ALL {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(CASCADE_STRIP_WIDTH, 10.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(CASCADE_STRIP_WIDTH);
                                        strip(ui, id);
                                    },
                                );
                            }
                        });
                    });
            }
            ResolvedDeckLayout::Grid => {
                ui.columns(2, |columns| {
                    for id in DeckId::ALL {
                        strip(&mut columns[id.index() % 2], id);
                    }
                });
            }
            ResolvedDeckLayout::Stack => {
                for id in DeckId::ALL {
                    strip(ui, id);
                }
            }
        }
    }

    /// Deliver MIDI and OSC presses aimed at buttons on pages that are not
    /// showing. The buttons are laid out far off screen for this one frame, so
    /// a mapping works whichever tab, deck or workspace the operator is on.
    pub fn deliver_hidden_presses(
        &mut self,
        ui: &mut egui::Ui,
        grid_visible: bool,
        program_visible: bool,
        actions: &mut Vec<UiAction>,
    ) {
        if !buttons::presses_pending() {
            return;
        }
        let mut hidden = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("hidden-press-delivery")
                .max_rect(egui::Rect::from_min_size(
                    egui::pos2(-20_000.0, -20_000.0),
                    egui::vec2(1600.0, 1000.0),
                )),
        );
        let ui = &mut hidden;
        ui.set_clip_rect(egui::Rect::NOTHING);
        if !grid_visible {
            draw_clip_grid(
                ui,
                self.state,
                self.mixer,
                self.clips,
                self.launches,
                self.midi_map,
                actions,
            );
        }
        if !program_visible {
            program::draw_program(ui, self.state, self.palette, self.midi_map, actions);
        }
        let shown = self.state.inspector;
        for (tab, _) in TABS {
            if !available(tab, self.state.show_mode) {
                continue;
            }
            let shown = grid_visible && shown == tab;
            match tab {
                InspectorTab::Clip if !shown => self.clip(ui, actions),
                InspectorTab::Master if !shown => {
                    draw_master_effects(ui, self.state, self.palette, actions);
                }
                InspectorTab::Deck(section) => {
                    for id in DeckId::ALL {
                        let shown =
                            shown && (self.state.inspect_all_decks || self.mixer.selected() == id);
                        if !shown {
                            self.deck(ui, id, section, actions);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn tab_index(tab: InspectorTab) -> usize {
    TABS.iter()
        .position(|(candidate, _)| *candidate == tab)
        .unwrap_or_default()
}
