//! The master strip: program monitor, crossfader, layer order and output.

use virtual_core::ControlTarget;

use super::buttons::{self, midi_nav_button};
use super::theme::ThemePalette;
use super::{MidiMapUi, UiAction, UiState, draw_layer_order, mappable, widgets};

pub(super) fn draw_program(
    ui: &mut egui::Ui,
    state: &mut UiState,
    palette: ThemePalette,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        widgets::title(ui, "Program");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let [width, height] = state.composition_extent;
            ui.small(format!("{width} × {height}"))
                .on_hover_text("Composition before output mapping and calibration overlays");
            super::scopes::toggle(ui, &mut state.scopes);
        });
    });
    let aspect = state.composition_extent[0] as f32 / state.composition_extent[1].max(1) as f32;
    let width = ui.available_width();
    let (monitor, _) =
        ui.allocate_exact_size(egui::vec2(width, width / aspect), egui::Sense::hover());
    ui.painter().rect_filled(monitor, 3.0, egui::Color32::BLACK);
    if let Some(texture) = state.program_texture {
        egui::Image::new((texture, monitor.size()))
            .corner_radius(3.0)
            .paint_at(ui, monitor);
    }
    let edge = if state.blackout {
        palette.danger
    } else if state.master_freeze {
        palette.warning
    } else {
        palette.stroke
    };
    ui.painter().rect_stroke(
        monitor,
        3.0,
        egui::Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );
    if state.blackout {
        ui.painter().text(
            monitor.center(),
            egui::Align2::CENTER_CENTER,
            "BLACKOUT",
            super::theme::fonts::semibold(ui.ctx(), 15.0),
            palette.danger,
        );
    }

    ui.add_space(4.0);
    widgets::card(ui, "Mix", |ui| {
        ui.horizontal(|ui| {
            for (label, value) in [("Cut A", 0.0), ("Cut B", 1.0)] {
                if value == 1.0 {
                    // The fader takes whatever the two cut buttons leave.
                    ui.spacing_mut().slider_width = (ui.available_width() - 62.0).max(60.0);
                    mappable(ui, midi_map, ControlTarget::Crossfader, actions, |ui| {
                        ui.add(
                            egui::Slider::new(&mut state.crossfader, 0.0..=1.0)
                                .show_value(false)
                                .trailing_fill(false)
                                .clamping(egui::SliderClamping::Always),
                        )
                        .on_hover_text("Crossfade bus A to bus B (Left / Right)")
                    });
                }
                if ui
                    .add(egui::Button::new(label).min_size(egui::vec2(50.0, 0.0)))
                    .on_hover_text("Jump the crossfader to this bus")
                    .clicked()
                {
                    state.crossfader = value;
                }
            }
        });
        ui.horizontal(|ui| {
            buttons::midi_toggle(
                ui,
                "mixer.equal_power",
                "Mixer · Equal power",
                &mut state.equal_power,
                |ui, value| ui.checkbox(value, "Equal power"),
            )
            .on_hover_text("Keep brightness steady through the middle of a crossfade");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if buttons::midi_button(ui, "mixer.center", "Mixer · Center crossfader", |ui| {
                    ui.button("Center")
                        .on_hover_text("Center the crossfader (Home)")
                })
                .clicked()
                {
                    state.crossfader = 0.5;
                }
            });
        });
        mappable(ui, midi_map, ControlTarget::MasterOpacity, actions, |ui| {
            widgets::slider_row(
                ui,
                "Master",
                egui::Slider::new(&mut state.master_opacity, 0.0..=1.0)
                    .clamping(egui::SliderClamping::Always),
            )
        });
    });
    widgets::card(ui, "Layers", |ui| {
        draw_layer_order(ui, state, &palette, midi_map, actions);
    });
    widgets::card(ui, "Output", |ui| {
        ui.horizontal_wrapped(|ui| {
            if midi_nav_button(ui, "toolbar.open_output", "Toolbar · Open output", |ui| {
                ui.button("Open window")
                    .on_hover_text("Reopen or bring forward the program output window (O)")
            })
            .clicked()
            {
                actions.push(UiAction::SetOutputEnabled(true));
            }
            if ui
                .add_enabled(
                    state.output_enabled || state.output_locked,
                    egui::Button::new(if state.output_locked {
                        "Unlock"
                    } else {
                        "Lock"
                    })
                    .selected(state.output_locked),
                )
                .on_hover_text("Prevent closing or disabling the output until unlocked")
                .clicked()
            {
                state.output_locked = !state.output_locked;
            }
            ui.weak(match (state.output_enabled, state.output_locked) {
                (true, true) => "On · locked",
                (true, false) => "On",
                _ => "Off",
            });
        });
    });
}
