//! Master effect slots, custom package controls and master modulation routing.

use super::deck::{
    LfoFields, algorithm_tiles, draw_lfo_shape, mod_source_combo, modulation_meter,
    package_parameter, package_parameters,
};
use super::*;

pub(super) fn draw_master_effects(
    ui: &mut egui::Ui,
    state: &mut UiState,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    let show_mode = state.show_mode;
    let effect_packages = &state.effect_packages;
    let master_effects = &mut state.master_effects;
    let slot_count = master_effects.slots.len();
    let mut reorder = None;
    for index in 0..slot_count {
        let slot = &mut master_effects.slots[index];
        widgets::card(ui, &format!("Master slot {}", index + 1), |ui| {
            ui.horizontal_wrapped(|ui| {
                if show_mode {
                    let name = if slot.kind == MasterEffectKind::Custom {
                        effect_packages
                            .iter()
                            .find(|package| package.id == slot.package_id)
                            .map_or("Missing package", |package| package.name.as_str())
                    } else {
                        slot.kind.label()
                    };
                    ui.label(widgets::strong(ui, name));
                } else {
                    egui::ComboBox::from_id_salt(format!("master-fx-kind-{index}"))
                        .selected_text(slot.kind.label())
                        .show_ui(ui, |ui| {
                            for kind in MasterEffectKind::ALL {
                                ui.selectable_value(&mut slot.kind, kind, kind.label());
                            }
                        });
                }
                buttons::midi_toggle(
                    ui,
                    &format!("master.slot.{index}.bypass"),
                    &format!("Master slot {} · Bypass", index + 1),
                    &mut slot.bypassed,
                    |ui, value| ui.checkbox(value, "Bypass"),
                );
                if !show_mode {
                    for (key, name, label, hint, target) in [
                        ("up", "Move up", "↑", "Run earlier", index.wrapping_sub(1)),
                        ("down", "Move down", "↓", "Run later", index + 1),
                    ] {
                        if buttons::midi_button(
                            ui,
                            &format!("master.slot.{index}.{key}"),
                            &format!("Master slot {} · {name}", index + 1),
                            |ui| {
                                ui.add_enabled(target < slot_count, egui::Button::new(label))
                                    .on_hover_text(hint)
                            },
                        )
                        .clicked()
                        {
                            reorder = Some((index, target));
                        }
                    }
                }
            });
            if slot.kind == MasterEffectKind::None {
                return;
            }
            ui.scope(|ui| {
                ui.set_max_width(420.0);
                widgets::slider_row(ui, "Wet", egui::Slider::new(&mut slot.mix, 0.0..=1.0));
                if show_mode {
                    return;
                }
                if slot.kind == MasterEffectKind::Blur {
                    widgets::slider_row(
                        ui,
                        "Radius",
                        egui::Slider::new(&mut slot.amount, 0.0..=32.0).suffix(" px"),
                    );
                } else if slot.kind == MasterEffectKind::Feedback {
                    widgets::slider_row(
                        ui,
                        "Persistence",
                        egui::Slider::new(&mut slot.feedback, 0.0..=0.99),
                    );
                }
            });
            if slot.kind == MasterEffectKind::Custom && !show_mode {
                draw_custom_effect(ui, index, slot, effect_packages, palette, actions);
            }
        });
    }
    if let Some((from, to)) = reorder {
        master_effects.slots.swap(from, to);
    }
    if show_mode {
        master_effects.sanitize();
        ui.weak("Effect choice, order and parameters are locked in Show Mode.");
        return;
    }
    if buttons::midi_button(ui, "master.reset_effects", "Master · Reset effects", |ui| {
        ui.button("Reset master effects")
    })
    .clicked()
    {
        *master_effects = MasterEffectChain::default();
    }
    master_effects.sanitize();
    draw_master_modulation(
        ui,
        &mut state.master_modulation,
        master_effects,
        effect_packages,
        palette,
        state.master_mod_sources,
    );
    egui::CollapsingHeader::new("Effect package development")
        .id_salt("effect-package-development")
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Manifest");
                ui.add(
                    egui::TextEdit::singleline(&mut state.effect_manifest_path)
                        .desired_width(320.0),
                );
                for (key, name, label, hint, action) in [
                    (
                        "master.refresh_registry",
                        "Master · Refresh effect registry",
                        "Refresh registry",
                        "Scan the effect folders for new packages",
                        UiAction::RefreshEffectRegistry,
                    ),
                    (
                        "master.watch_manifest",
                        "Master · Watch effect package",
                        "Watch",
                        "Reload this package whenever its files change",
                        UiAction::WatchEffectManifest,
                    ),
                    (
                        "master.reload_manifest",
                        "Master · Reload effect package",
                        "Reload now",
                        "Compile this package again now",
                        UiAction::ReloadEffectManifest,
                    ),
                ] {
                    if buttons::midi_button(ui, key, name, |ui| {
                        ui.button(label).on_hover_text(hint)
                    })
                    .clicked()
                    {
                        actions.push(action);
                    }
                }
            });
            ui.weak(&state.effect_registry_status);
            if state.effect_reload_status.contains("rejected") {
                ui.colored_label(palette.warning, &state.effect_reload_status);
            } else {
                ui.weak(&state.effect_reload_status);
            }
        });
}

fn draw_custom_effect(
    ui: &mut egui::Ui,
    slot_index: usize,
    slot: &mut MasterEffectSlot,
    packages: &[EffectDescriptor],
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    if algorithm_tiles(
        ui,
        &format!("master.slot.{slot_index}.algorithm"),
        &format!("Master slot {} · Algorithm", slot_index + 1),
        &mut slot.package_id,
        packages,
        palette,
        palette.accent,
        false,
        true,
    ) && let Some(package) = packages
        .iter()
        .find(|package| package.id == slot.package_id)
    {
        slot.parameters = package
            .parameters
            .iter()
            .map(|parameter| EffectParameterValue {
                id: parameter.id.clone(),
                value: parameter.default,
            })
            .collect();
    }
    let Some(package) = packages
        .iter()
        .find(|package| package.id == slot.package_id)
    else {
        ui.colored_label(
            palette.warning,
            format!(
                "Package {:?} is unavailable; this slot passes through.",
                slot.package_id
            ),
        );
        return;
    };
    let mut cost = format!("{} render pass(es)", package.pass_count);
    if package.history == EffectHistoryResource::PreviousSlotOutput {
        cost.push_str(" · keeps the previous frame");
    }
    if package.description.is_empty() {
        ui.weak(cost);
    } else {
        ui.weak(&package.description).on_hover_text(cost);
    }
    if !package.presets.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.weak("Looks");
            for preset in &package.presets {
                let response = buttons::midi_button(
                    ui,
                    &format!("master.slot.{slot_index}.look.{}", preset.label),
                    &format!("Master slot {} · Look {}", slot_index + 1, preset.label),
                    |ui| ui.button(&preset.label),
                );
                if response.clicked() {
                    for (parameter_id, preset_value) in &preset.values {
                        if let Some(value) = slot
                            .parameters
                            .iter_mut()
                            .find(|value| value.id == *parameter_id)
                        {
                            value.value = *preset_value;
                        }
                    }
                }
                if !preset.description.is_empty() {
                    response.on_hover_text(&preset.description);
                }
            }
            if buttons::midi_button(
                ui,
                &format!("master.slot.{slot_index}.reset_controls"),
                &format!("Master slot {} · Reset controls", slot_index + 1),
                |ui| ui.button("Reset controls"),
            )
            .clicked()
            {
                for parameter in &package.parameters {
                    if let Some(value) = slot
                        .parameters
                        .iter_mut()
                        .find(|value| value.id == parameter.id)
                    {
                        value.value = parameter.default;
                    }
                }
            }
        });
    }
    let package_id = slot.package_id.clone();
    package_parameters(ui, package, |ui, parameter| {
        let index = slot
            .parameters
            .iter()
            .position(|value| value.id == parameter.id)
            .unwrap_or_else(|| {
                slot.parameters.push(EffectParameterValue {
                    id: parameter.id.clone(),
                    value: parameter.default,
                });
                slot.parameters.len() - 1
            });
        package_parameter(
            ui,
            parameter,
            &mut slot.parameters[index].value,
            ControlTarget::MasterEffectParameter {
                slot: slot_index as u8,
                parameter_key: effect_parameter_key(&package_id, &parameter.id),
            },
            actions,
        );
    });
}

fn draw_master_modulation(
    ui: &mut egui::Ui,
    modulation: &mut MasterModulation,
    effects: &MasterEffectChain,
    packages: &[EffectDescriptor],
    palette: ThemePalette,
    live_sources: [f32; MASTER_MODULATION_SOURCES],
) {
    let active_routes = modulation
        .routes
        .iter()
        .filter(|route| route.enabled)
        .count();
    egui::CollapsingHeader::new(format!(
        "Master modulation matrix · {active_routes}/{} routes",
        modulation.routes.len()
    ))
    .id_salt("master-modulation-matrix")
    .default_open(false)
    .show(ui, |ui| {
        widgets::columns(ui, modulation.lfos.len(), 330.0, |ui, index| {
            let lfo = &mut modulation.lfos[index];
            widgets::card(ui, "", |ui| {
                ui.horizontal(|ui| {
                    buttons::midi_toggle(
                        ui,
                        &format!("master.lfo.{index}.enabled"),
                        &format!("Master LFO {} · On", index + 1),
                        &mut lfo.enabled,
                        |ui, value| ui.checkbox(value, format!("LFO {}", index + 1)),
                    );
                    if buttons::midi_button(
                        ui,
                        &format!("master.lfo.{index}.reset"),
                        &format!("Master LFO {} · Reset", index + 1),
                        |ui| ui.small_button("Reset"),
                    )
                    .clicked()
                    {
                        *lfo = MasterLfo {
                            enabled: lfo.enabled,
                            ..MasterLfo::default()
                        };
                    }
                });
                draw_lfo_shape(
                    ui,
                    egui::Id::new(("master-lfo", index)),
                    &format!("master.lfo.{index}"),
                    &format!("Master LFO {}", index + 1),
                    palette.accent,
                    lfo.enabled,
                    live_sources[index],
                    LfoFields {
                        waveform: &mut lfo.waveform,
                        tempo_sync: &mut lfo.tempo_sync,
                        rate_hz: &mut lfo.rate_hz,
                        beats_per_cycle: &mut lfo.beats_per_cycle,
                        depth: &mut lfo.depth,
                        phase: &mut lfo.phase,
                        offset: &mut lfo.offset,
                        unipolar: &mut lfo.unipolar,
                        invert: &mut lfo.invert,
                    },
                );
            });
        });

        ui.horizontal(|ui| {
            ui.strong("Routes");
            if buttons::midi_button(
                ui,
                "master.routes.mute_all",
                "Master · Mute all mod routes",
                |ui| ui.button("Mute all"),
            )
            .clicked()
            {
                for route in &mut modulation.routes {
                    route.enabled = false;
                }
            }
            if buttons::midi_button(
                ui,
                "master.routes.clear",
                "Master · Clear mod routes",
                |ui| ui.button("Clear routes"),
            )
            .clicked()
            {
                modulation.routes.fill(Default::default());
            }
        });
        for (index, route) in modulation.routes.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                buttons::midi_toggle(
                    ui,
                    &format!("master.route.{index}.enabled"),
                    &format!("Master route {} · On", index + 1),
                    &mut route.enabled,
                    |ui, value| ui.checkbox(value, format!("{}", index + 1)),
                );
                mod_source_combo(ui, ("master-mod-source", index), &mut route.source);
                egui::ComboBox::from_id_salt(("master-mod-target", index))
                    .selected_text(master_mod_target_label(route, effects, packages))
                    .show_ui(ui, |ui| {
                        for (slot_index, slot) in effects.slots.iter().enumerate() {
                            if slot.kind != MasterEffectKind::Custom {
                                continue;
                            }
                            let Some(package) = packages
                                .iter()
                                .find(|package| package.id == slot.package_id)
                            else {
                                continue;
                            };
                            for parameter in &package.parameters {
                                let key = effect_parameter_key(&package.id, &parameter.id);
                                if ui
                                    .selectable_label(
                                        usize::from(route.target_slot) == slot_index
                                            && route.parameter_key == key,
                                        format!("Slot {} · {}", slot_index + 1, parameter.label),
                                    )
                                    .clicked()
                                {
                                    route.target_slot = slot_index as u8;
                                    route.parameter_key = key;
                                }
                            }
                        }
                    });
                ui.add(
                    egui::Slider::new(&mut route.amount, -1.0..=1.0)
                        .text("amount")
                        .show_value(true),
                );
                if buttons::midi_button(
                    ui,
                    &format!("master.route.{index}.invert"),
                    &format!("Master route {} · Invert", index + 1),
                    |ui| ui.small_button("±").on_hover_text("Invert this route"),
                )
                .clicked()
                {
                    route.amount = -route.amount;
                }
                let live = live_sources
                    .get(usize::from(route.source))
                    .copied()
                    .unwrap_or_default()
                    * route.amount;
                modulation_meter(
                    ui,
                    if route.enabled { live } else { 0.0 },
                    palette.accent,
                    70.0,
                );
            });
        }
        ui.weak("Sources: three master LFOs, audio analysis, beat and bar phase, and the eight spectrum bands.");
    });
}

pub(super) fn master_mod_target_label(
    route: &virtual_render::MasterModulationRoute,
    effects: &MasterEffectChain,
    packages: &[EffectDescriptor],
) -> String {
    let slot_index = usize::from(route.target_slot);
    let Some(slot) = effects.slots.get(slot_index) else {
        return "Choose target".to_owned();
    };
    if slot.kind != MasterEffectKind::Custom {
        return "Missing target".to_owned();
    }
    let Some(package) = packages
        .iter()
        .find(|package| package.id == slot.package_id)
    else {
        return "Missing target".to_owned();
    };
    package
        .parameters
        .iter()
        .find(|parameter| effect_parameter_key(&package.id, &parameter.id) == route.parameter_key)
        .map_or_else(
            || "Choose target".to_owned(),
            |parameter| format!("Slot {} · {}", slot_index + 1, parameter.label),
        )
}
