//! Always-visible show controls: the top bar, notices and the status bar with
//! its release preflight summary.

use virtual_core::{ClockSource, ControlTarget, Quantization};
use virtual_media::{ClipBank, DeckId};

use super::buttons::{self, midi_button, midi_nav_button};
use super::theme::ThemePalette;
use super::{
    MidiMapUi, PerformanceMetrics, UiAction, UiState, Workspace, mappable, preflight, widgets,
};

pub(super) const TOP_BAR_HEIGHT: f32 = 44.0;
pub(super) const STATUS_BAR_HEIGHT: f32 = 24.0;

pub(super) fn draw_top_bar(
    ui: &mut egui::Ui,
    state: &mut UiState,
    metrics: &PerformanceMetrics<'_>,
    palette: ThemePalette,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    let wide = ui.available_width() >= 1200.0;
    ui.horizontal_centered(|ui| {
        // On a small window the two ends of the bar would meet.
        let tight = ui.available_width() < 1080.0;
        ui.spacing_mut().item_spacing.x = if tight { 3.0 } else { 6.0 };
        let font = super::theme::fonts::semibold(ui.ctx(), 15.0);
        ui.label(
            egui::RichText::new("VIRTUAL")
                .font(font)
                .extra_letter_spacing(1.2)
                .color(palette.strong_text),
        );
        ui.add_space(6.0);
        draw_file_menu(ui, state, metrics, actions);
        ui.add_space(6.0);
        for (workspace, label) in [
            (Workspace::Performance, "Perform"),
            (Workspace::Session, "Edit"),
            (Workspace::Cues, "Cues"),
            (Workspace::Nodes, "Nodes"),
            (Workspace::Audio, "Audio"),
            (Workspace::Setup, "Setup"),
        ] {
            if (!state.show_mode || workspace == Workspace::Performance)
                && widgets::tab(ui, state.workspace == workspace, label).clicked()
            {
                state.workspace = workspace;
            }
        }
        ui.separator();
        draw_tempo(ui, state, metrics, palette, midi_map, actions);

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // Right to left: the emergency control owns the corner.
            if mappable(ui, midi_map, ControlTarget::MasterBlackout, actions, |ui| {
                let text = widgets::strong(ui, "BLACKOUT").color(if state.blackout {
                    egui::Color32::WHITE
                } else {
                    palette.danger
                });
                ui.add(
                    egui::Button::new(text)
                        .fill(if state.blackout {
                            palette.danger
                        } else {
                            palette.control_tint(palette.danger, 0.14)
                        })
                        .stroke(egui::Stroke::new(1.0, palette.danger))
                        .min_size(egui::vec2(84.0, 28.0)),
                )
                .on_hover_text("Emergency program blackout (B)")
            })
            .clicked()
            {
                state.blackout = !state.blackout;
            }
            if mappable(ui, midi_map, ControlTarget::MasterFreeze, actions, |ui| {
                toggle(ui, state.master_freeze, "Freeze", palette.warning, palette)
                    .on_hover_text("Hold the current program frame (Space)")
            })
            .clicked()
            {
                state.master_freeze = !state.master_freeze;
            }
            if midi_button(ui, "toolbar.show_mode", "Toolbar · Show Mode", |ui| {
                toggle(ui, state.show_mode, "Show mode", palette.success, palette)
                    .on_hover_text("Lock setup, media management and structural effect editors")
            })
            .clicked()
            {
                state.show_mode = !state.show_mode;
                if state.show_mode {
                    state.audio_learn = None;
                    state.midi_map_mode = false;
                    state.midi_manager_open = false;
                    actions.push(UiAction::MidiCancelLearn);
                }
            }
            if !state.show_mode {
                ui.separator();
                if midi_nav_button(ui, "toolbar.appearance", "Toolbar · Appearance", |ui| {
                    ui.selectable_label(state.theme.editor_open, "Theme")
                        .on_hover_text("Colours, text size and spacing")
                })
                .clicked()
                {
                    state.theme.editor_open = !state.theme.editor_open;
                }
                if midi_nav_button(ui, "toolbar.midi_manager", "Toolbar · MIDI Manager", |ui| {
                    ui.selectable_label(state.midi_manager_open, "MIDI")
                        .on_hover_text("Open the MIDI Manager window")
                })
                .clicked()
                {
                    state.midi_manager_open = !state.midi_manager_open;
                }
            }
            if wide && metrics.audio_connected {
                ui.separator();
                let audio = metrics.audio_snapshot.analysis;
                // Reversed by the right-to-left layout.
                for (label, value) in [
                    ("Hit", audio.transient),
                    ("High", audio.high),
                    ("Mid", audio.mid),
                    ("Bass", audio.bass),
                    ("Level", audio.rms),
                ] {
                    level_bar(ui, label, value, palette);
                }
            }
        });
    });
}

fn draw_file_menu(
    ui: &mut egui::Ui,
    state: &mut UiState,
    metrics: &PerformanceMetrics<'_>,
    actions: &mut Vec<UiAction>,
) {
    let command = if cfg!(target_os = "macos") {
        ["⌘O", "⌘S", "⇧⌘S"]
    } else {
        ["Ctrl+O", "Ctrl+S", "Ctrl+Shift+S"]
    };
    let editable = !state.show_mode;
    ui.menu_button("File", |ui| {
        ui.set_min_width(190.0);
        menu_item(
            ui,
            actions,
            editable,
            "Open…",
            command[0],
            UiAction::BrowseOpenProject,
        );
        ui.add_enabled_ui(
            editable && !state.recent_projects.paths().is_empty(),
            |ui| {
                ui.menu_button("Open recent", |ui| {
                    for path in state.recent_projects.paths() {
                        let name = path.file_stem().unwrap_or(path.as_os_str());
                        if ui
                            .button(name.to_string_lossy())
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            actions.push(UiAction::OpenRecentProject(path.clone()));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Clear list").clicked() {
                        state.recent_projects.clear();
                        ui.close();
                    }
                });
            },
        );
        ui.separator();
        menu_item(ui, actions, true, "Save", command[1], UiAction::SaveProject);
        menu_item(
            ui,
            actions,
            editable,
            "Save As…",
            command[2],
            UiAction::SaveProjectAs,
        );
        if state.pack_progress.is_some() {
            menu_item(
                ui,
                actions,
                true,
                "Stop packing",
                "",
                UiAction::CancelShowPack,
            );
        } else {
            menu_item(ui, actions, editable, "Pack show…", "", UiAction::PackShow);
            menu_item(
                ui,
                actions,
                editable,
                "Check show pack…",
                "",
                UiAction::CheckShowPack,
            );
        }
        if metrics.recovery_available {
            menu_item(
                ui,
                actions,
                editable,
                "Recover autosave",
                "",
                UiAction::RecoverProject,
            );
        }
    });
}

fn menu_item(
    ui: &mut egui::Ui,
    actions: &mut Vec<UiAction>,
    enabled: bool,
    label: &str,
    keys: &str,
    action: UiAction,
) {
    let button = egui::Button::new(label).shortcut_text(keys);
    if ui.add_enabled(enabled, button).clicked() {
        actions.push(action);
        ui.close();
    }
}

fn toggle(
    ui: &mut egui::Ui,
    on: bool,
    label: &str,
    color: egui::Color32,
    palette: ThemePalette,
) -> egui::Response {
    let text = widgets::strong(ui, label);
    ui.add(
        egui::Button::new(text)
            .fill(if on {
                palette.control_tint(color, 0.45)
            } else {
                palette.control
            })
            .stroke(egui::Stroke::new(
                1.0,
                if on { color } else { palette.stroke },
            ))
            .min_size(egui::vec2(0.0, 28.0)),
    )
}

/// Slim vertical meter; its name is in the tooltip.
fn level_bar(ui: &mut egui::Ui, label: &str, value: f32, palette: ThemePalette) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(6.0, 24.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, palette.extreme);
    let value = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut lit = rect;
    lit.set_top(rect.bottom() - rect.height() * value);
    ui.painter().rect_filled(
        lit,
        2.0,
        if value > 0.92 {
            palette.danger
        } else {
            palette.success
        },
    );
    response.on_hover_text(format!("Audio input · {label} {:.0}%", value * 100.0));
}

fn draw_tempo(
    ui: &mut egui::Ui,
    state: &mut UiState,
    metrics: &PerformanceMetrics<'_>,
    palette: ThemePalette,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    // While an external clock drives the show the tempo is read-only:
    // anything typed here would be overwritten by the next pulse.
    let external = state.midi_clock_source == ClockSource::MidiInput && metrics.midi.clock.locked;
    // Below this the right-hand controls need the room; the hidden buttons
    // still answer to their controller mappings.
    let compact = ui.ctx().content_rect().width() < 1180.0;
    let bar = metrics.tempo.bar_phase(metrics.now_seconds);
    let beats = metrics.tempo.beats_per_bar().clamp(1, 8);
    // On the smallest window one lamp stands for the bar.
    let tiny = ui.ctx().content_rect().width() < 1080.0;
    let shown = if tiny { 1 } else { beats };
    let (lamps, response) =
        ui.allocate_exact_size(egui::vec2(shown as f32 * 9.0, 12.0), egui::Sense::hover());
    let current = (bar * f64::from(beats)) as u32;
    for beat in 0..shown {
        let lit = if tiny { current == 0 } else { current == beat };
        ui.painter().circle_filled(
            egui::pos2(lamps.left() + 4.0 + beat as f32 * 9.0, lamps.center().y),
            3.0,
            match (lit, beat) {
                (true, 0) => palette.accent,
                (true, _) => palette.text,
                _ => palette.control,
            },
        );
    }
    response.on_hover_text(match state.midi_clock_source {
        ClockSource::Internal => "Beat · internal clock".to_owned(),
        ClockSource::MidiInput => format!(
            "Beat · MIDI clock · {}",
            metrics
                .midi
                .clock
                .following
                .unwrap_or("waiting for a clock")
        ),
        ClockSource::AbletonLink => format!("Beat · Ableton Link · {} peer(s)", state.link_peers),
    });
    ui.add_enabled(
        !external,
        egui::DragValue::new(&mut state.bpm)
            .range(20.0..=400.0)
            .speed(0.25)
            .fixed_decimals(1)
            .suffix(" BPM"),
    );
    if mappable(ui, midi_map, ControlTarget::TapTempo, actions, |ui| {
        ui.add_enabled(!external, egui::Button::new("Tap"))
            .on_hover_text("Tap along with the beat")
    })
    .clicked()
    {
        actions.push(UiAction::TapTempo);
    }
    for (key, name, label, hint, action) in [
        (
            "tempo.half",
            "Tempo · Half",
            "÷2",
            "Half tempo",
            UiAction::HalfTempo,
        ),
        (
            "tempo.double",
            "Tempo · Double",
            "×2",
            "Double tempo",
            UiAction::DoubleTempo,
        ),
    ] {
        let clicked = if compact {
            buttons::pressed(key, name) && !external
        } else {
            midi_button(ui, key, name, |ui| {
                ui.add_enabled(!external, egui::Button::new(label))
                    .on_hover_text(hint)
            })
            .clicked()
        };
        if clicked {
            actions.push(action);
        }
    }
    const CHOICES: [(Quantization, &str, &str, &str); 3] = [
        (
            Quantization::Immediate,
            "tempo.quantize.immediate",
            "Quantize · Immediate",
            "Now",
        ),
        (
            Quantization::Beat,
            "tempo.quantize.beat",
            "Quantize · Next beat",
            "Next beat",
        ),
        (
            Quantization::Bar,
            "tempo.quantize.bar",
            "Quantize · Next bar",
            "Next bar",
        ),
    ];
    let current = CHOICES
        .iter()
        .find(|choice| choice.0 == state.quantization)
        .map_or("Now", |choice| choice.3);
    egui::ComboBox::from_id_salt("launch-quantize")
        .width(if tiny { 60.0 } else { 84.0 })
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (choice, key, name, label) in CHOICES {
                buttons::midi_select(ui, key, name, &mut state.quantization, choice, label);
            }
        })
        .response
        .on_hover_text("When launched clips and scenes start");
    // Stay mappable while the picker is closed.
    for (choice, key, name, _) in CHOICES {
        if buttons::pressed(key, name) {
            state.quantization = choice;
        }
    }
}

/// The clip the armed timeline has on a deck, and the next to start there
/// with the seconds until it does.
fn timeline_on_deck(state: &UiState, deck: u8) -> (Option<String>, Option<(String, f64)>) {
    let sequence = &state.sequence;
    let frame = state.session_editor.frame;
    let now = sequence
        .playable_on_deck(deck, frame)
        .map(|clip| clip.name.clone());
    let next = sequence
        .clips
        .iter()
        .filter(|clip| {
            clip.start > frame
                && sequence
                    .playable_on_deck(deck, clip.start)
                    .is_some_and(|playing| playing.id == clip.id)
        })
        .min_by_key(|clip| clip.start)
        .map(|clip| {
            (
                clip.name.clone(),
                sequence.rate().seconds(clip.start - frame),
            )
        });
    (now, next)
}

/// Whether [`draw_notices`] has anything to say.
pub(super) fn has_notices(state: &UiState) -> bool {
    state.save_status.error.is_some()
        || state.session_editor.armed
        || state.master_freeze
        || state.midi_map_mode
        || state.audio_learn.is_some()
}

/// Conditions that change what the controls do, on their own strip.
pub(super) fn draw_notices(
    ui: &mut egui::Ui,
    state: &mut UiState,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if let Some((path, error)) = &state.save_status.error {
            ui.colored_label(
                palette.danger,
                format!("Save failed · {}: {error}", path.display()),
            );
            if midi_button(
                ui,
                "toolbar.dismiss_save_error",
                "Toolbar · Dismiss save error",
                |ui| ui.button("Dismiss"),
            )
            .clicked()
            {
                state.save_status.error = None;
            }
        }
        if state.session_editor.armed {
            ui.colored_label(palette.warning, "The timeline is driving Program");
            for deck in DeckId::ALL {
                let (now, next) = timeline_on_deck(state, deck.index() as u8);
                let text = format!("{} {}", deck.label(), now.as_deref().unwrap_or("–"));
                let shown = ui.add(
                    egui::Label::new(
                        egui::RichText::new(text)
                            .small()
                            .color(palette.deck_color(deck)),
                    )
                    .truncate(),
                );
                if let Some((name, seconds)) = next {
                    ui.small(format!("→ {name} in {seconds:.1} s"));
                }
                shown.on_hover_text("What the timeline has on this deck, and what comes next");
            }
            if ui.button("Release timeline").clicked() {
                state.session_editor.armed = false;
                state.session_editor.playing = false;
            }
        }
        if state.master_freeze {
            ui.colored_label(
                palette.warning,
                "Program frozen · changes are staged until you release Freeze",
            );
        }
        if let Some(learn) = state.audio_learn {
            ui.colored_label(
                palette.success,
                format!(
                    "Mapping {} · click any highlighted control to drive it from this band",
                    virtual_core::audio_map_source_label(learn.source)
                ),
            );
            if ui.button("Cancel").clicked() {
                super::audio::cancel_learn(state);
            }
        } else if state.midi_map_mode {
            ui.colored_label(
                palette.accent,
                "MIDI map · click a control, then move a knob · right-click clears",
            );
            if ui.button("Done").clicked() {
                state.midi_map_mode = false;
                actions.push(UiAction::MidiCancelLearn);
            }
        }
    });
}

pub(super) fn draw_status_bar(
    ui: &mut egui::Ui,
    state: &mut UiState,
    clips: &ClipBank,
    metrics: &PerformanceMetrics<'_>,
    palette: ThemePalette,
) {
    let output_ready = preflight::output_ready(state, metrics);
    let open = preflight::problems(state, clips, metrics);
    let ready = open.is_empty();

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let summary = if ready {
            "Ready for show".to_owned()
        } else {
            open.join(" · ")
        };
        let color = if ready {
            palette.success
        } else {
            palette.warning
        };
        if widgets::lamp(ui, color, &summary)
            .interact(egui::Sense::click())
            .on_hover_text("Show check · click for every check and the crew's checklist")
            .clicked()
        {
            state.preflight.open = !state.preflight.open;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.small(format!("{:.0} fps", state.fps.fps()))
                .on_hover_text(format!("{}\n{}", metrics.gpu_info, metrics.runtime_status));
            ui.separator();
            // Lit while at least one NDI receiver watches; red when it failed.
            for (label, on, failed) in [
                (
                    "NDI",
                    metrics.ndi.connections > 0,
                    metrics.ndi.error.is_some(),
                ),
                ("OSC", metrics.osc.connected, false),
                ("MIDI", metrics.midi.any_connected(), false),
                (
                    "Audio",
                    metrics.audio_connected,
                    metrics.audio_snapshot.callback_errors > 0,
                ),
                (
                    "Output",
                    state.output_enabled,
                    state.output_enabled && !output_ready,
                ),
            ] {
                let color = if failed {
                    palette.danger
                } else if on {
                    palette.success
                } else {
                    palette.idle
                };
                widgets::lamp(ui, color, label);
            }
            if let Some((done, total)) = state.pack_progress {
                ui.small(format!("{:.0}%", done as f64 / total.max(1) as f64 * 100.0));
            }
            if !metrics.project_status.is_empty() {
                ui.separator();
                ui.add(
                    egui::Label::new(egui::RichText::new(metrics.project_status).small().weak())
                        .truncate(),
                )
                .on_hover_text(metrics.project_status);
            }
        });
    });
}
