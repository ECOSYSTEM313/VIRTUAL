//! Clip grid: slots, health, launch and thumbnail rendering.

use super::*;

/// Width of a deck's row header: name, bus, mute, solo and level.
const HEADER_WIDTH: f32 = 138.0;
const GAP: f32 = 4.0;

/// What a clip slot shows, resolved before it is painted.
struct Cell<'a> {
    label: String,
    thumbnail: Option<&'a egui::TextureHandle>,
    selected: bool,
    active: bool,
    queued: bool,
    failed: bool,
    empty: bool,
}

/// Paint one slot: the picture fills it and the name sits on a dark strip.
fn clip_cell(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    sense: egui::Sense,
    cell: &Cell<'_>,
    palette: &ThemePalette,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect.expand(1.0));
    let radius = 4.0;
    painter.rect_filled(
        rect,
        radius,
        if cell.empty {
            palette.faint
        } else {
            palette.control
        },
    );
    if let Some(texture) = cell.thumbnail {
        // Crop to the slot's shape rather than letterboxing inside it.
        let source = texture.size_vec2();
        let (picture, slot) = (source.x / source.y.max(1.0), rect.aspect_ratio());
        let visible = if picture > slot {
            egui::vec2(slot / picture, 1.0)
        } else {
            egui::vec2(1.0, picture / slot)
        };
        egui::Image::new((texture.id(), rect.size()))
            .uv(egui::Rect::from_center_size(egui::pos2(0.5, 0.5), visible))
            .corner_radius(radius)
            .paint_at(ui, rect);
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 17.0), rect.max),
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 4,
                se: 4,
            },
            egui::Color32::from_black_alpha(175),
        );
    }
    let color = if cell.failed {
        palette.danger
    } else if cell.thumbnail.is_some() {
        egui::Color32::WHITE
    } else if cell.empty {
        palette.idle
    } else {
        palette.grid_text
    };
    let mut left = rect.left() + 6.0;
    let baseline = if cell.empty {
        rect.center().y
    } else {
        rect.bottom() - 8.5
    };
    let state_color = if cell.queued {
        Some(palette.warning)
    } else if cell.active {
        Some(palette.success)
    } else {
        None
    };
    if let Some(color) = state_color {
        painter.circle_filled(egui::pos2(left + 3.0, baseline), 3.0, color);
        left += 11.0;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(
        cell.label.clone(),
        egui::FontId::proportional(11.0),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - left - 4.0).max(8.0));
    let galley = painter.layout_job(job);
    let x = if cell.empty {
        rect.center().x - galley.size().x * 0.5
    } else {
        left
    };
    painter.galley(
        egui::pos2(x, baseline - galley.size().y * 0.5),
        galley,
        color,
    );
    let (width, edge) = if let Some(color) = state_color {
        (2.0, color)
    } else if cell.failed {
        (1.0, palette.danger)
    } else if cell.selected {
        (1.5, palette.accent)
    } else if response.hovered() {
        (1.0, palette.accent_hover())
    } else {
        (1.0, palette.stroke)
    };
    painter.rect_stroke(
        rect,
        radius,
        egui::Stroke::new(width, edge),
        egui::StrokeKind::Inside,
    );
    if cell.selected && state_color.is_some() {
        painter.rect_stroke(
            rect.shrink(2.0),
            radius - 1.0,
            egui::Stroke::new(1.0, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
    response
}

/// A deck's row header: always on screen, so mute, solo, bus and level of all
/// four decks stay in reach whichever deck the inspector shows.
#[allow(clippy::too_many_arguments)]
fn deck_header(
    ui: &mut egui::Ui,
    height: f32,
    state: &mut UiState,
    mixer: &mut FourDeckMixer,
    deck: DeckId,
    midi_map: &MidiMapUi,
    palette: &ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    let index = deck.index();
    let name = deck.label();
    let color = palette.deck_color(deck);
    let selected = mixer.selected() == deck;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(HEADER_WIDTH, height), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        4.0,
        if selected {
            palette.surface_tint(color, if palette.dark { 0.20 } else { 0.12 })
        } else {
            palette.surface
        },
    );
    ui.painter().rect_filled(
        egui::Rect::from_min_size(rect.min, egui::vec2(3.0, height)),
        egui::CornerRadius {
            nw: 4,
            sw: 4,
            ne: 0,
            se: 0,
        },
        color,
    );
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("deck-header", index))
            .max_rect(rect.shrink2(egui::vec2(8.0, 3.0)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut ui;
    ui.spacing_mut().item_spacing = egui::vec2(3.0, 2.0);
    ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);
    ui.spacing_mut().interact_size.y = 20.0;
    ui.horizontal(|ui| {
        if mappable(
            ui,
            midi_map,
            ControlTarget::DeckSelect(index as u8),
            actions,
            |ui| {
                let text = widgets::strong(ui, name).color(if selected {
                    palette.strong_text
                } else {
                    color
                });
                ui.add(
                    egui::Button::new(text)
                        .fill(if selected {
                            palette.control_tint(color, 0.6)
                        } else {
                            palette.control
                        })
                        .min_size(egui::vec2(24.0, 20.0)),
                )
                .on_hover_text(format!("Show deck {name} in the inspector"))
            },
        )
        .clicked()
        {
            mixer.select(deck);
        }
        let bus = &mut mixer.deck_mut(deck).bus;
        for (side, key, label) in [
            (CrossfadeBus::Left, "bus_a", "A"),
            (CrossfadeBus::Right, "bus_b", "B"),
        ] {
            let locked = state.show_mode;
            let choice = buttons::midi_button(
                ui,
                &format!("deck.{index}.{key}"),
                &format!("Deck {name} · Bus {label}"),
                |ui| {
                    ui.add_enabled(
                        !locked,
                        egui::Button::new(egui::RichText::new(label).small())
                            .selected(*bus == side)
                            .min_size(egui::vec2(18.0, 20.0)),
                    )
                    .on_hover_text(format!("Assign deck {name} to crossfade bus {label}"))
                },
            );
            if choice.clicked() {
                *bus = side;
            }
        }
        let muted = &mut state.bypassed[index];
        if mappable(
            ui,
            midi_map,
            ControlTarget::DeckMute(index as u8),
            actions,
            |ui| {
                small_toggle(ui, *muted, "M", palette.danger, palette).on_hover_text(format!(
                    "{} deck {name} in the program mix. Playback and settings are kept.",
                    if *muted { "Unmute" } else { "Mute" }
                ))
            },
        )
        .clicked()
        {
            *muted = !*muted;
        }
        let solo = &mut state.solo[index];
        if buttons::midi_button(
            ui,
            &format!("deck.{index}.solo"),
            &format!("Deck {name} · Solo"),
            |ui| {
                small_toggle(ui, *solo, "S", palette.warning, palette)
                    .on_hover_text(format!("Solo deck {name}"))
            },
        )
        .clicked()
        {
            *solo = !*solo;
        }
    });
    ui.spacing_mut().slider_width = ui.available_width() - 2.0;
    ui.spacing_mut().interact_size.y = 16.0;
    mappable(
        ui,
        midi_map,
        ControlTarget::DeckLevel(index as u8),
        actions,
        |ui| {
            ui.add(
                egui::Slider::new(&mut mixer.deck_mut(deck).level, 0.0..=1.0)
                    .show_value(false)
                    .clamping(egui::SliderClamping::Always),
            )
            .on_hover_text(format!("Deck {name} level"))
        },
    );
}

fn small_toggle(
    ui: &mut egui::Ui,
    on: bool,
    label: &str,
    color: egui::Color32,
    palette: &ThemePalette,
) -> egui::Response {
    ui.add(
        egui::Button::new(widgets::strong(ui, label).size(11.0))
            .fill(if on {
                palette.control_tint(color, 0.7)
            } else {
                palette.control
            })
            .min_size(egui::vec2(20.0, 20.0)),
    )
}

pub(super) struct ClipContext<'a> {
    pub cameras: &'a [CameraDevice],
    pub camera_status: &'a str,
    pub transport: &'a DeckTransport,
    pub camera_recordings: [CameraRecordingStatus; 4],
}

pub(super) fn draw_clip_grid(
    ui: &mut egui::Ui,
    state: &mut UiState,
    mixer: &mut FourDeckMixer,
    clips: &mut ClipBank,
    launches: &LaunchQueue,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    let palette = state.theme.palette();
    let width = ((ui.available_width() - HEADER_WIDTH) / CLIPS_PER_DECK as f32 - GAP).max(56.0);
    // Close to 16:9, within what a short window can spare.
    let cell = egui::vec2(
        width.floor(),
        (width * 9.0 / 16.0)
            .clamp(48.0, (ui.available_height() * 0.13).clamp(48.0, 92.0))
            .floor(),
    );
    let scene_height = widgets::button_height(ui).max(24.0);
    egui::ScrollArea::horizontal()
        .id_salt("clip-grid-scroll")
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(HEADER_WIDTH, scene_height),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_size(egui::vec2(HEADER_WIDTH, scene_height));
                        widgets::title(ui, "Scenes");
                    },
                );
                for slot in 0..CLIPS_PER_DECK {
                    let scene = mappable(
                        ui,
                        midi_map,
                        ControlTarget::SceneLaunch(slot as u8),
                        actions,
                        |ui| {
                            ui.add_sized(
                                egui::vec2(cell.x, scene_height),
                                egui::Button::new(
                                    egui::RichText::new(format!("▶ {}", slot + 1))
                                        .color(palette.grid_text),
                                )
                                .fill(palette.control),
                            )
                        },
                    );
                    if scene
                        .on_hover_text(format!(
                            "Launch column {} on every deck at the next quantized boundary ({})",
                            slot + 1,
                            slot + 1
                        ))
                        .clicked()
                    {
                        actions.push(UiAction::LaunchScene(slot));
                    }
                }
            });
            for deck in DeckId::ALL {
                ui.horizontal(|ui| {
                    deck_header(ui, cell.y, state, mixer, deck, midi_map, &palette, actions);
                    for slot in 0..CLIPS_PER_DECK {
                        let address = ClipAddress { deck, slot };
                        let selected = clips.selected(deck) == slot && mixer.selected() == deck;
                        let active = clips.active(deck) == Some(slot);
                        let queued = launches.queued(address);
                        let slot_state = clips
                            .slot(address)
                            .cloned()
                            .expect("valid clip-grid address");
                        let first_frame_ready = state
                            .preloaded_frame(address, clips.path(address))
                            .is_some();
                        let loaded = slot_state.movie.is_some()
                            || slot_state.pending_path.is_some()
                            || slot_state.error.is_some();
                        let label = if let Some(movie) = &slot_state.movie {
                            std::path::Path::new(&movie.display_name)
                                .file_stem()
                                .and_then(|name| name.to_str())
                                .unwrap_or(&movie.display_name)
                                .to_owned()
                        } else if let Some(path) = &slot_state.pending_path {
                            let name = path
                                .file_stem()
                                .and_then(|name| name.to_str())
                                .unwrap_or("Media");
                            if slot_state.error.is_some() {
                                format!("Missing · {name}")
                            } else {
                                format!("{name}…")
                            }
                        } else {
                            format!("{}{}", deck.label(), slot + 1)
                        };
                        let picture = Cell {
                            label,
                            thumbnail: state.thumbnail(address, clips.path(address)),
                            selected,
                            active,
                            queued,
                            failed: slot_state.error.is_some(),
                            empty: !loaded,
                        };
                        let draggable = !state.show_mode && !midi_map.active && loaded;
                        let response = mappable(
                            ui,
                            midi_map,
                            ControlTarget::ClipLaunch {
                                deck: deck.index() as u8,
                                slot: slot as u8,
                            },
                            actions,
                            |ui| {
                                // A plain click still launches: a drag only starts
                                // past egui's drag threshold.
                                let sense = if draggable {
                                    egui::Sense::click_and_drag()
                                } else {
                                    egui::Sense::click()
                                };
                                clip_cell(ui, cell, sense, &picture, &palette)
                            },
                        );
                        if draggable {
                            response.dnd_set_drag_payload(address);
                            if response.dragged()
                                && let Some(pointer) = ui.ctx().pointer_interact_pos()
                            {
                                let ghost = egui::Rect::from_center_size(pointer, cell * 0.8);
                                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                                    egui::Order::Tooltip,
                                    egui::Id::new("clip-drag-ghost"),
                                ));
                                match picture.thumbnail {
                                    Some(texture) => {
                                        painter.image(
                                            texture.id(),
                                            ghost,
                                            egui::Rect::from_min_max(
                                                egui::Pos2::ZERO,
                                                egui::pos2(1.0, 1.0),
                                            ),
                                            egui::Color32::from_white_alpha(190),
                                        );
                                    }
                                    None => {
                                        painter.rect_filled(ghost, 4.0, palette.control);
                                    }
                                }
                            }
                        }
                        drop_targets::register(
                            ui,
                            response.rect,
                            drop_targets::DropTarget::Clip(address),
                        );
                        let response = if draggable {
                            response.on_hover_cursor(egui::CursorIcon::Grab)
                        } else {
                            response
                        };
                        if let Some(source) = response.dnd_hover_payload::<ClipAddress>()
                            && *source != address
                        {
                            ui.painter().rect_stroke(
                                response.rect.expand(2.0),
                                6.0,
                                egui::Stroke::new(2.0, palette.accent),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if let Some(source) = response.dnd_release_payload::<ClipAddress>()
                            && *source != address
                        {
                            actions.push(UiAction::MoveClip {
                                from: *source,
                                to: address,
                            });
                        }
                        if response.clicked() {
                            clips.select(address);
                            mixer.select(deck);
                            if clips.movie(address).is_some() {
                                actions.push(UiAction::Launch(address));
                            }
                        }
                        response
                            .on_hover_text(if let Some(movie) = clips.movie(address) {
                                let mut details = format!(
                                    "{}\n{}×{} · {}",
                                    movie.display_name,
                                    movie.visible_extent[0],
                                    movie.visible_extent[1],
                                    movie.codec
                                );
                                if movie.decode_path == virtual_media::DecodePath::FfmpegVideo {
                                    details.push_str(&format!(
                                        "\n{} keyframe(s) indexed{}",
                                        movie.keyframes.len(),
                                        if movie.keyframes.is_complete() {
                                            ""
                                        } else {
                                            " · capped"
                                        }
                                    ));
                                }
                                if let Some(error) =
                                    state.thumbnail_failure(address, clips.path(address))
                                {
                                    details.push_str(&format!("\nThumbnail unavailable: {error}"));
                                } else if first_frame_ready {
                                    details.push_str("\nFirst frame ready for immediate launch");
                                } else {
                                    details.push_str("\nFirst frame is still preloading");
                                }
                                if !state.show_mode {
                                    details.push_str(
                                        "\nDrag onto another slot to move; occupied slots swap",
                                    );
                                }
                                details
                            } else if let Some(error) = &slot_state.error {
                                format!(
                                    "{}\n{error}",
                                    slot_state.pending_path.as_deref().map_or_else(
                                        || "Missing media".to_owned(),
                                        |path| path.display().to_string()
                                    )
                                )
                            } else if let Some(path) = &slot_state.pending_path {
                                format!("Restoring {}", path.display())
                            } else {
                                "Empty slot · drop a movie or folder here".to_owned()
                            })
                            .context_menu(|ui| {
                                if state.show_mode {
                                    ui.weak("Show Mode locks media management");
                                    return;
                                }
                                if clips.path(address).is_some()
                                    && ui.button("Relink media…").clicked()
                                {
                                    actions.push(UiAction::BrowseRelink(address));
                                    ui.close();
                                }
                                if clips.path(address).is_some()
                                    && ui.button("Delete clip").clicked()
                                {
                                    actions.push(UiAction::ClearSlot(address));
                                    ui.close();
                                }
                            });
                    }
                });
            }
        });
}

/// The selected slot: playback settings, live inputs and recording.
pub(super) fn draw_selected_clip(
    ui: &mut egui::Ui,
    state: &mut UiState,
    mixer: &mut FourDeckMixer,
    clips: &mut ClipBank,
    context: &ClipContext<'_>,
    actions: &mut Vec<UiAction>,
) {
    let deck = mixer.selected();
    let address = ClipAddress {
        deck,
        slot: clips.selected(deck),
    };
    widgets::columns(ui, 2, 320.0, |ui, card| {
        if card == 0 {
            let heading = format!("Clip {}{}", deck.label(), address.slot + 1);
            widgets::card(ui, &heading, |ui| {
                draw_playback(ui, state, clips, address, actions);
            });
        } else {
            widgets::card(
                ui,
                &format!("Live source for deck {}", deck.label()),
                |ui| {
                    draw_live_source(ui, state, mixer, clips, address, context, actions);
                },
            );
        }
    });
    if state.show_mode {
        if let Some(summary) = clips
            .automation(address)
            .and_then(super::automation::summary)
        {
            ui.weak(summary);
        }
    } else if clips.path(address).is_some() {
        widgets::card(ui, "Clip envelopes", |ui| {
            super::automation::draw_automation(ui, state, clips, address, context.transport);
        });
    }
}

fn draw_playback(
    ui: &mut egui::Ui,
    state: &mut UiState,
    clips: &mut ClipBank,
    address: ClipAddress,
    actions: &mut Vec<UiAction>,
) {
    let palette = state.theme.palette();
    let occupied = clips.slot(address).is_some_and(|slot| {
        slot.movie.is_some() || slot.pending_path.is_some() || slot.error.is_some()
    });
    if let Some(movie) = clips.movie(address) {
        ui.add(egui::Label::new(widgets::strong(ui, &movie.display_name)).truncate());
    } else if let Some(path) = clips.path(address) {
        let failed = clips
            .slot(address)
            .and_then(|slot| slot.error.as_deref())
            .is_some();
        ui.colored_label(
            if failed {
                palette.danger
            } else {
                palette.muted_text
            },
            path.display().to_string(),
        );
        if failed {
            ui.weak("Trim, launch and beat-length settings are kept when you relink.");
        }
    } else {
        ui.weak("Empty slot. Drop a movie, image or folder on the grid.");
    }
    ui.horizontal_wrapped(|ui| {
        if clips.path(address).is_some()
            && ui
                .add_enabled(!state.show_mode, egui::Button::new("Relink…"))
                .on_hover_text("Point this slot at another file")
                .clicked()
        {
            actions.push(UiAction::BrowseRelink(address));
        }
        if buttons::midi_button(
            ui,
            "clips.delete_selected",
            "Clips · Delete selected clip",
            |ui| {
                ui.add_enabled(
                    occupied && !state.show_mode,
                    egui::Button::new("Delete clip"),
                )
            },
        )
        .on_hover_text("Empty this slot (Delete)")
        .on_disabled_hover_text(if state.show_mode {
            "Exit Show Mode to manage clips"
        } else {
            "This slot is already empty"
        })
        .clicked()
        {
            actions.push(UiAction::ClearSlot(address));
        }
    });
    if state.show_mode {
        return;
    }
    let Some(movie) = clips.movie(address) else {
        return;
    };
    let media_duration = movie.duration.map(virtual_core::MediaTime::as_seconds);
    let mut playback = clips.playback(address).unwrap_or_default();
    let mut changed = false;
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Launch");
        changed |= buttons::midi_select(
            ui,
            "clips.selected.launch_restart",
            "Selected clip · Launch restarts at In",
            &mut playback.launch_mode,
            ClipLaunchMode::Restart,
            "Restart at In",
        )
        .changed();
        changed |= buttons::midi_select(
            ui,
            "clips.selected.launch_resume",
            "Selected clip · Launch resumes",
            &mut playback.launch_mode,
            ClipLaunchMode::Resume,
            "Resume last position",
        )
        .changed();
    });
    let maximum = media_duration.unwrap_or(86_400.0).max(0.001);
    ui.horizontal(|ui| {
        changed |= ui
            .add(
                egui::DragValue::new(&mut playback.in_point)
                    .range(0.0..=maximum)
                    .speed(0.05)
                    .suffix(" s")
                    .prefix("In "),
            )
            .changed();
        let mut out_enabled = playback.out_point.is_some();
        if buttons::midi_toggle(
            ui,
            "clips.selected.out_point",
            "Selected clip · Out point",
            &mut out_enabled,
            |ui, value| ui.checkbox(value, "Out"),
        )
        .changed()
        {
            playback.out_point = out_enabled.then_some(maximum);
            changed = true;
        }
        if let Some(out_point) = &mut playback.out_point {
            changed |= ui
                .add(
                    egui::DragValue::new(out_point)
                        .range(0.001..=maximum)
                        .speed(0.05)
                        .suffix(" s"),
                )
                .changed();
        }
    });
    ui.horizontal(|ui| {
        let mut beat_enabled = playback.beat_duration.is_some();
        if buttons::midi_toggle(
            ui,
            "clips.selected.beat_duration",
            "Selected clip · BPM-relative duration",
            &mut beat_enabled,
            |ui, value| ui.checkbox(value, "BPM-relative duration"),
        )
        .changed()
        {
            playback.beat_duration = beat_enabled.then_some(4.0);
            changed = true;
        }
        if let Some(beats) = &mut playback.beat_duration {
            changed |= ui
                .add(
                    egui::DragValue::new(beats)
                        .range(0.0625..=256.0)
                        .speed(0.25)
                        .suffix(" beats"),
                )
                .changed();
        }
        if let Some(beats) = playback.beat_duration {
            ui.weak(format!(
                "{:.3} s at {:.1} BPM",
                beats * 60.0 / state.bpm,
                state.bpm
            ));
        }
    });
    let (start, end) = playback.range(media_duration, state.bpm);
    ui.weak(match end {
        Some(end) => format!("Effective range {start:.3}–{end:.3} s"),
        None => format!("Effective range starts at {start:.3} s"),
    });
    if changed {
        clips.set_playback(address, playback);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_live_source(
    ui: &mut egui::Ui,
    state: &mut UiState,
    mixer: &FourDeckMixer,
    clips: &ClipBank,
    address: ClipAddress,
    context: &ClipContext<'_>,
    actions: &mut Vec<UiAction>,
) {
    let palette = state.theme.palette();
    let deck = address.deck;
    let recording = context.camera_recordings[deck.index()];
    let selected_occupied = clips.slot(address).is_some_and(|slot| {
        slot.movie.is_some() || slot.pending_path.is_some() || slot.error.is_some()
    });
    super::video_input::draw_video_input(
        ui,
        state,
        deck,
        context.cameras,
        context.camera_status,
        actions,
    );
    ui.separator();
    super::generator::draw_generator_source(ui, state, deck, actions);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if recording.address.is_some() {
            let label = if recording.finalizing {
                "Finalizing…".to_owned()
            } else {
                format!("■ Stop · {:.1}s", recording.elapsed_seconds)
            };
            if buttons::midi_button(
                ui,
                &format!("deck.{}.record", deck.index()),
                &format!("Deck {} · Record / stop clip", deck.label()),
                |ui| ui.add_enabled(!recording.finalizing, egui::Button::new(label)),
            )
            .clicked()
            {
                actions.push(UiAction::StopCameraRecording(deck));
            }
            if recording.dropped_frames > 0 {
                ui.colored_label(
                    palette.warning,
                    format!("{} dropped", recording.dropped_frames),
                );
            }
        } else {
            let live = matches!(
                mixer.deck(deck).state,
                DeckState::Live(_) | DeckState::Generator(_)
            );
            let can_record = live && !selected_occupied;
            if buttons::midi_button(
                ui,
                &format!("deck.{}.record", deck.index()),
                &format!("Deck {} · Record / stop clip", deck.label()),
                |ui| {
                    ui.add_enabled(
                        can_record,
                        egui::Button::new("● Record clip")
                            .fill(palette.control_tint(palette.danger, 0.28)),
                    )
                    .on_hover_text(if !live {
                        "Connect this deck to a video input or generator first"
                    } else if selected_occupied {
                        "Select an empty clip slot to record into"
                    } else {
                        "Record this deck's live source into the selected clip slot"
                    })
                },
            )
            .clicked()
            {
                actions.push(UiAction::StartCameraRecording(address));
            }
        }
        if let DeckState::Live(config) = &mixer.deck(deck).state
            && let (Some([width, height]), Some(fps)) = (config.requested_extent, config.requested_fps)
        {
            let megabytes = f64::from(width) * f64::from(height) * 4.0 * f64::from(fps) / f64::from(config.fps_denominator.max(1)) / 1_000_000.0;
            ui.weak(format!("Raw recording ≈ {megabytes:.0} MB/s · {:.1} GB/min", megabytes * 60.0 / 1000.0))
                .on_hover_text("Storage estimate from the requested camera format. Actual capture rate may differ.");
        }
    });
}
