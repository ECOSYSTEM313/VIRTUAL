//! Pre-show output, project, device, and diagnostics workspace.

use super::diagnostics::{draw_output_health, draw_pipeline_health, draw_runtime_summary};
use super::theme::ThemePalette;
use super::{PerformanceMetrics, UiAction, UiState, buttons, draw_midi, widgets};

/// Cards fill two columns row by row, so related ones sit side by side.
const CARDS: [&str; 8] = [
    "Output",
    "Projection mapping",
    "Project",
    "Network output (NDI)",
    "MIDI",
    "OSC",
    "Diagnostics",
    "Session recovery and takes",
];

pub(super) fn draw_setup(
    ui: &mut egui::Ui,
    state: &mut UiState,
    actions: &mut Vec<UiAction>,
    metrics: &mut PerformanceMetrics<'_>,
) {
    let palette = state.theme.palette();
    widgets::columns(ui, CARDS.len(), 440.0, |ui, index| {
        widgets::card(ui, CARDS[index], |ui| match index {
            0 => draw_output(ui, state, metrics, palette, actions),
            1 => draw_projection_mapping(ui, state),
            2 => draw_project(ui, state, metrics, palette, actions),
            3 => draw_ndi_output(ui, state, &metrics.ndi, palette),
            4 => draw_midi(ui, state, &mut metrics.midi, actions),
            5 => draw_osc(ui, state, metrics, actions),
            6 => {
                draw_runtime_summary(ui, state, metrics);
                draw_pipeline_health(ui, metrics);
            }
            _ => draw_recovery(ui, state, metrics, actions),
        });
    });
}

fn draw_output(
    ui: &mut egui::Ui,
    state: &mut UiState,
    metrics: &PerformanceMetrics<'_>,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if buttons::midi_toggle(
            ui,
            "setup.output.enabled",
            "Output · Enabled",
            &mut state.output_enabled,
            |ui, value| ui.checkbox(value, "Enabled"),
        )
        .changed()
        {
            actions.push(UiAction::SetOutputEnabled(state.output_enabled));
        }
        let output_enabled = state.output_enabled;
        if buttons::midi_toggle(
            ui,
            "setup.output.fullscreen",
            "Output · Fullscreen",
            &mut state.output_fullscreen,
            |ui, value| ui.add_enabled(output_enabled, egui::Checkbox::new(value, "Fullscreen")),
        )
        .changed()
        {
            actions.push(UiAction::SetOutputFullscreen(state.output_fullscreen));
        }
        let display_label = metrics
            .output_displays
            .iter()
            .find(|display| display.id == state.output_display_id)
            .map_or("No display", |display| display.label.as_str());
        egui::ComboBox::from_id_salt("output-display")
            .selected_text(display_label)
            .show_ui(ui, |ui| {
                for display in metrics.output_displays {
                    if ui
                        .selectable_value(
                            &mut state.output_display_id,
                            display.id.clone(),
                            &display.label,
                        )
                        .changed()
                    {
                        actions.push(UiAction::SetOutputDisplay(display.id.clone()));
                    }
                }
            });
        if buttons::midi_button(
            ui,
            "setup.output.refresh_displays",
            "Output · Refresh displays",
            |ui| ui.button("Refresh displays"),
        )
        .clicked()
        {
            actions.push(UiAction::RefreshDisplays);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Size");
        egui::ComboBox::from_id_salt("composition-resolution")
            .selected_text(format!(
                "{} × {}",
                state.composition_extent[0], state.composition_extent[1]
            ))
            .show_ui(ui, |ui| {
                for (label, extent) in [
                    ("720p", [1280, 720]),
                    ("1080p", [1920, 1080]),
                    ("UHD", [3840, 2160]),
                ] {
                    if ui
                        .selectable_value(
                            &mut state.composition_extent,
                            extent,
                            format!("{label} · {} × {}", extent[0], extent[1]),
                        )
                        .changed()
                    {
                        state.custom_composition_extent = extent;
                        actions.push(UiAction::SetCompositionExtent(extent));
                    }
                }
            });
        ui.label("Custom");
        ui.add(
            egui::DragValue::new(&mut state.custom_composition_extent[0])
                .range(320..=7680)
                .speed(8),
        );
        ui.label("×");
        ui.add(
            egui::DragValue::new(&mut state.custom_composition_extent[1])
                .range(180..=4320)
                .speed(8),
        );
        if buttons::midi_button(
            ui,
            "setup.output.apply_extent",
            "Output · Apply custom size",
            |ui| ui.button("Apply"),
        )
        .clicked()
        {
            actions.push(UiAction::SetCompositionExtent(
                state.custom_composition_extent,
            ));
        }
    });
    ui.horizontal_wrapped(|ui| {
        buttons::midi_toggle(
            ui,
            "setup.output.test_card",
            "Output · Test card",
            &mut state.output_test_card,
            |ui, value| ui.checkbox(value, "Test card"),
        );
        buttons::midi_toggle(
            ui,
            "setup.output.identify",
            "Output · Identify",
            &mut state.output_identify,
            |ui, value| ui.checkbox(value, "Identify"),
        );
    });
    draw_output_health(ui, state, metrics, palette);
}

fn draw_project(
    ui: &mut egui::Ui,
    state: &mut UiState,
    metrics: &PerformanceMetrics<'_>,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if metrics.project_dirty {
            widgets::lamp(ui, palette.warning, "Modified");
        } else {
            widgets::lamp(ui, palette.success, "Saved");
        }
        ui.add_sized(
            [ui.available_width().min(320.0), 22.0],
            egui::TextEdit::singleline(&mut state.project_path).hint_text("project.virtual"),
        );
        if buttons::midi_button(ui, "setup.project.open", "Project · Open path", |ui| {
            ui.button("Open")
        })
        .clicked()
        {
            actions.push(UiAction::OpenProject);
        }
        if buttons::midi_button(ui, "setup.project.save", "Project · Save", |ui| {
            ui.button("Save")
        })
        .clicked()
        {
            actions.push(UiAction::SaveProject);
        }
        if ui.button("Open…").clicked() {
            actions.push(UiAction::BrowseOpenProject);
        }
        if ui.button("Save As…").clicked() {
            actions.push(UiAction::SaveProjectAs);
        }
        if metrics.recovery_available
            && buttons::midi_button(
                ui,
                "setup.project.recover_autosave",
                "Project · Recover autosave",
                |ui| ui.button("Recover autosave"),
            )
            .clicked()
        {
            actions.push(UiAction::RecoverProject);
        }
        if !metrics.project_status.is_empty() {
            ui.weak(metrics.project_status);
        }
    });
}

fn draw_recovery(
    ui: &mut egui::Ui,
    state: &mut UiState,
    metrics: &PerformanceMetrics<'_>,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if buttons::midi_button(
            ui,
            "setup.recovery.scan",
            "Recovery · Scan journals",
            |ui| ui.button("Scan journals"),
        )
        .clicked()
        {
            actions.push(UiAction::RefreshSessionRecoveries);
        }
        if !metrics.session_recoveries.is_empty() {
            let selected = state
                .session_recovery_selected
                .min(metrics.session_recoveries.len() - 1);
            state.session_recovery_selected = selected;
            egui::ComboBox::from_id_salt("session-recovery-select")
                .selected_text(metrics.session_recoveries[selected].file_name())
                .show_ui(ui, |ui| {
                    for (index, entry) in metrics.session_recoveries.iter().enumerate() {
                        ui.selectable_value(
                            &mut state.session_recovery_selected,
                            index,
                            entry.file_name(),
                        );
                    }
                });
            if buttons::midi_button(
                ui,
                "setup.recovery.restore_latest",
                "Recovery · Restore latest as branch",
                |ui| ui.button("Restore latest as branch"),
            )
            .clicked()
            {
                actions.push(UiAction::RestoreSessionRecovery(
                    state.session_recovery_selected,
                ));
            }
        }
    });
    if !metrics.project_takes.is_empty() {
        let selected = state
            .project_take_selected
            .min(metrics.project_takes.len() - 1);
        state.project_take_selected = selected;
        ui.horizontal_wrapped(|ui| {
            ui.label("Project take catalog");
            egui::ComboBox::from_id_salt("project-take-select")
                .selected_text(&metrics.project_takes[selected].name)
                .show_ui(ui, |ui| {
                    for (index, take) in metrics.project_takes.iter().enumerate() {
                        ui.selectable_value(
                            &mut state.project_take_selected,
                            index,
                            format!("{} · {}", take.name, take.journal_file),
                        );
                    }
                });
            if buttons::midi_button(ui, "setup.takes.rename", "Takes · Rename metadata", |ui| {
                ui.button("Rename metadata")
            })
            .clicked()
            {
                actions.push(UiAction::RenameProjectTake(state.project_take_selected));
            }
            if buttons::midi_button(ui, "setup.takes.remove", "Takes · Remove metadata", |ui| {
                ui.button("Remove metadata")
            })
            .clicked()
            {
                actions.push(UiAction::RemoveProjectTake(state.project_take_selected));
            }
            if buttons::midi_button(ui, "setup.takes.export", "Takes · Export copy", |ui| {
                ui.button("Export copy")
            })
            .clicked()
            {
                actions.push(UiAction::ExportProjectTake(state.project_take_selected));
            }
            if buttons::midi_button(ui, "setup.takes.archive", "Takes · Archive copy", |ui| {
                ui.button("Archive copy")
            })
            .clicked()
            {
                actions.push(UiAction::ArchiveProjectTake(state.project_take_selected));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Export directory");
            ui.text_edit_singleline(&mut state.take_export_directory);
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Take / branch name");
        ui.text_edit_singleline(&mut state.take_name_input);
        if buttons::midi_button(ui, "setup.takes.start", "Takes · Start named take", |ui| {
            ui.button("Start named take")
        })
        .clicked()
        {
            actions.push(UiAction::StartNamedTake);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Deterministic seed");
        ui.text_edit_singleline(&mut state.random_seed_scope);
        ui.add(egui::DragValue::new(&mut state.random_seed_value));
        if buttons::midi_button(ui, "setup.seed.set", "Session · Set seed", |ui| {
            ui.button("Set seed")
        })
        .clicked()
        {
            actions.push(UiAction::SetRandomSeed);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Timeline marker");
        ui.text_edit_singleline(&mut state.timeline_marker_input);
        if buttons::midi_button(
            ui,
            "setup.marker.add",
            "Session · Add timeline marker",
            |ui| ui.button("Add marker"),
        )
        .clicked()
        {
            actions.push(UiAction::AddTimelineMarker);
        }
    });
    if let Some(entry) = metrics
        .session_recoveries
        .get(state.session_recovery_selected)
    {
        ui.label(format!(
            "{} · {} command(s) · {:.1}s{}{}{}",
            entry.take_name,
            entry.command_count,
            entry.latest_time.monotonic_ns as f64 / 1_000_000_000.0,
            if entry.checkpointed {
                " · checkpoint"
            } else {
                ""
            },
            if entry.ignored_partial_tail {
                " · torn tail ignored"
            } else {
                ""
            },
            if entry.project_linked {
                " · project linked"
            } else {
                " · legacy/unlinked"
            }
        ));
        let maximum = entry.latest_time.monotonic_ns as f64 / 1_000_000_000.0;
        state.session_replay_seconds = state.session_replay_seconds.clamp(0.0, maximum);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Slider::new(&mut state.session_replay_seconds, 0.0..=maximum.max(0.001))
                    .text("timeline seconds"),
            );
            if buttons::midi_button(
                ui,
                "setup.recovery.restore_cursor",
                "Recovery · Restore cursor as branch",
                |ui| ui.button("Restore cursor as branch"),
            )
            .clicked()
            {
                actions.push(UiAction::RestoreSessionRecoveryAt {
                    index: state.session_recovery_selected,
                    monotonic_ns: (state.session_replay_seconds * 1_000_000_000.0).round() as u64,
                });
            }
        });
        if !entry.markers().is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Markers");
                for marker in entry.markers() {
                    let seconds = marker.at.monotonic_ns as f64 / 1_000_000_000.0;
                    if buttons::midi_button(
                        ui,
                        &format!("setup.marker.jump.{}", marker.label),
                        &format!("Recovery · Jump to marker {}", marker.label),
                        |ui| ui.small_button(format!("{} · {:.1}s", marker.label, seconds)),
                    )
                    .clicked()
                    {
                        state.session_replay_seconds = seconds;
                    }
                }
            });
        }
    }
    ui.weak(metrics.session_recovery_status);
    ui.weak(
        "Restore starts a fresh journal and applies recovered mixer, output, effect and modulation state.",
    );
    ui.weak(
        "Load the matching project first so recovered clip launches resolve against the same media slots.",
    );
}

fn draw_osc(
    ui: &mut egui::Ui,
    state: &mut UiState,
    metrics: &PerformanceMetrics<'_>,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("UDP bind");
        ui.add_enabled(
            !metrics.osc.connected,
            egui::TextEdit::singleline(&mut state.osc_bind_address).desired_width(170.0),
        );
        if metrics.osc.connected {
            if buttons::midi_button(ui, "setup.osc.disconnect", "OSC · Disconnect input", |ui| {
                ui.button("Disconnect")
            })
            .clicked()
            {
                actions.push(UiAction::DisconnectOscInput);
            }
        } else if buttons::midi_button(ui, "setup.osc.listen", "OSC · Listen", |ui| {
            ui.button("Listen")
        })
        .clicked()
        {
            actions.push(UiAction::ConnectOscInput);
        }
        ui.weak(metrics.osc.status);
    });
    ui.weak(format!(
        "packets {} · messages {} · malformed {} · dropped {} · scheduled {} · schedule drops {}",
        metrics.osc.stats.packets,
        metrics.osc.stats.messages,
        metrics.osc.stats.malformed,
        metrics.osc.stats.dropped,
        metrics.osc.pending,
        metrics.osc.schedule_dropped
    ));
    ui.horizontal_wrapped(|ui| {
        ui.label("Feedback target");
        ui.add_enabled(
            !metrics.osc.output_connected,
            egui::TextEdit::singleline(&mut state.osc_feedback_address).desired_width(170.0),
        );
        if metrics.osc.output_connected {
            if buttons::midi_button(ui, "setup.osc.stop_feedback", "OSC · Stop feedback", |ui| {
                ui.button("Stop feedback")
            })
            .clicked()
            {
                actions.push(UiAction::DisconnectOscOutput);
            }
        } else if buttons::midi_button(ui, "setup.osc.send_feedback", "OSC · Send feedback", |ui| {
            ui.button("Send feedback")
        })
        .clicked()
        {
            actions.push(UiAction::ConnectOscOutput);
        }
        ui.weak(metrics.osc.output_status);
    });
    ui.weak(format!(
        "feedback sent {} · dropped {} · errors {}",
        metrics.osc.output_stats.sent,
        metrics.osc.output_stats.dropped,
        metrics.osc.output_stats.errors
    ));
    ui.weak("Routes use /virtual (the older /vjx prefix is still accepted); deck and clip numbers are 1-based.");
}

fn draw_projection_mapping(ui: &mut egui::Ui, state: &mut UiState) {
    ui.add_enabled_ui(!state.output_locked, |ui| {
                let mut candidate = state.output_projection;
                ui.checkbox(&mut candidate.enabled, "Map the external output");
                ui.weak("Drag corners to align the projector. The operator preview stays unchanged.");
                let width = ui.available_width().min(360.0);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(width, width * 9.0 / 16.0), egui::Sense::hover());
                // Inset handles so points at the edge remain easy to grab.
                let canvas = rect.shrink(10.0);
                let point = |p: [f32; 2]| egui::pos2(canvas.left() + p[0] * canvas.width(), canvas.top() + p[1] * canvas.height());
                ui.painter().rect_filled(canvas, 0.0, egui::Color32::BLACK);
                let labels = ["TL", "TR", "BR", "BL"];
                for (index, label) in labels.iter().enumerate() {
                    let pos = point(candidate.corners[index]);
                    let response = ui.interact(egui::Rect::from_center_size(pos, egui::vec2(20.0,20.0)), ui.id().with(("projection-corner",index)), egui::Sense::drag());
                    if response.dragged() && let Some(pointer) = response.interact_pointer_pos() {
                        candidate.corners[index] = [((pointer.x-canvas.left())/canvas.width()).clamp(0.0,1.0), ((pointer.y-canvas.top())/canvas.height()).clamp(0.0,1.0)];
                    }
                    ui.painter().circle_filled(pos, 5.0, ui.visuals().hyperlink_color);
                    let inward = (canvas.center() - pos).normalized() * 16.0;
                    ui.painter().text(pos + inward, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.0), egui::Color32::WHITE);
                }
                for i in 0..4 {
                    ui.painter().line_segment([point(candidate.corners[i]), point(candidate.corners[(i+1)%4])], egui::Stroke::new(1.5,ui.visuals().hyperlink_color));
                }
                for mask in candidate.masks {
                    if mask[2] > mask[0] && mask[3] > mask[1] {
                        ui.painter().rect_filled(egui::Rect::from_min_max(point([mask[0],mask[1]]), point([mask[2],mask[3]])), 0.0, egui::Color32::from_rgba_unmultiplied(255,40,40,100));
                    }
                }
                egui::CollapsingHeader::new("Exact corner coordinates").show(ui, |ui| {
                    for (index, label) in labels.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(*label);
                            for (axis, value) in candidate.corners[index].iter_mut().enumerate() {
                                ui.add(egui::DragValue::new(value).range(0.0..=1.0).speed(0.001).prefix(if axis==0 { "X " } else { "Y " }));
                            }
                        });
                    }
                });
                ui.label("Source crop · left / top / right / bottom");
                ui.horizontal(|ui| {
                    for value in &mut candidate.source {
                        ui.add(egui::DragValue::new(value).range(0.0..=1.0).speed(0.001));
                    }
                });
                egui::CollapsingHeader::new("Blackout masks").show(ui, |ui| {
                    ui.weak("Projector coordinates: left / top / right / bottom. Zero width or height disables a mask. Masks apply while Map the external output is on.");
                    for (index, mask) in candidate.masks.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(format!("Mask {}", index+1));
                            for value in mask.iter_mut() {
                                ui.add(egui::DragValue::new(value).range(0.0..=1.0).speed(0.001));
                            }
                            if ui.small_button("Clear").clicked() { *mask = [0.0;4]; }
                        });
                    }
                });
                if ui.button("Reset calibration").clicked() {
                    candidate = virtual_core::ProjectionMapping { enabled: candidate.enabled, ..Default::default() };
                }
                if candidate.is_valid() {
                    state.output_projection = candidate;
                } else {
                    ui.colored_label(ui.visuals().warn_fg_color, "Keep corners clockwise without crossing, and crop/mask edges ordered. Last valid calibration retained.");
                }
                ui.weak("Calibration is saved in the project. Use Test card while aligning; Lock output protects calibration.");
            });
}

/// NDI network output of the program frame.
fn draw_ndi_output(
    ui: &mut egui::Ui,
    state: &mut UiState,
    status: &crate::ndi::NdiStatus,
    palette: super::theme::ThemePalette,
) {
    ui.horizontal_wrapped(|ui| {
        buttons::midi_toggle(
            ui,
            "setup.ndi.enabled",
            "Output · NDI",
            &mut state.ndi_enabled,
            |ui, value| ui.checkbox(value, "Send program over NDI"),
        )
        .on_hover_text(
            "Publishes the program frame to OBS, Resolume, TouchDesigner, vMix and other \
                 NDI receivers on the local network. Requires the free NDI runtime (NDI Tools).",
        );
        ui.label("Source name");
        ui.add(
            egui::TextEdit::singleline(&mut state.ndi_name)
                .desired_width(180.0)
                .hint_text(crate::ndi::DEFAULT_SOURCE_NAME),
        )
        .on_hover_text("Receivers list this as MACHINE (name). Changing it restarts the sender.");
    });
    if let Some(error) = &status.error {
        ui.colored_label(palette.danger, error);
    } else if status.running {
        ui.label(format!(
            "Sending “{}” · {} receiver{} · {} sent · {} dropped",
            status.source_name,
            status.connections,
            if status.connections == 1 { "" } else { "s" },
            status.sent,
            status.dropped
        ));
        if status.connections == 0 {
            ui.weak("Idle until a receiver connects: no frames are read back until then.");
        }
    } else if state.ndi_enabled {
        ui.weak("Starting NDI…");
    } else {
        ui.weak("Off. Frames are sent at the composition resolution with synthesized timecode.");
    }
}
