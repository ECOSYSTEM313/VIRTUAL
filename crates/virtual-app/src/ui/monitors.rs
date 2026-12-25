//! The Edit workspace's Source and Program monitors.
use super::{UiState, widgets};

/// One Source monitor transport request, applied after the panel is drawn.
enum SourceControl {
    Toggle,
    Step(i64),
    Seek(f64),
    GoIn,
    GoOut,
    Mark(bool),
}

/// A black 16:9-friendly stage filling the width, with the picture centred.
fn stage(ui: &mut egui::Ui, height: f32, picture: Option<(egui::TextureId, egui::Vec2)>) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 3.0, egui::Color32::BLACK);
    if let Some((texture, size)) = picture.filter(|(_, size)| size.x > 0.0 && size.y > 0.0) {
        let scale = (rect.width() / size.x).min(rect.height() / size.y);
        egui::Image::new((texture, size)).paint_at(
            ui,
            egui::Rect::from_center_size(rect.center(), size * scale),
        );
    }
}

/// The Source monitor's tabs: the source itself, or the selected clip.
fn draw_tabs(ui: &mut egui::Ui, state: &mut UiState) {
    let name = state
        .media_pool
        .selected
        .and_then(|id| state.media_pool.get(id))
        .map(|asset| asset.name.clone());
    let focused = state.audition.focused && state.audition.active();
    let palette = state.theme.palette();
    let editor = &mut state.session_editor;
    ui.horizontal(|ui| {
        if widgets::tab(ui, !editor.clip_tab, "Source")
            .on_hover_text("Audition the selected media and mark its range")
            .clicked()
        {
            editor.clip_tab = false;
        }
        if widgets::tab(ui, editor.clip_tab, "Clip")
            .on_hover_text(
                "Picture, sound, speed and transition of the clip selected on the timeline",
            )
            .clicked()
        {
            editor.clip_tab = true;
            editor.clip_tab_source = state.media_pool.selected;
        }
        if editor.clip_tab {
            return;
        }
        if focused {
            ui.colored_label(palette.accent, "Keyboard")
                .on_hover_text("Space, J/K/L, arrows, I and O act on the source. Click the timeline or press Esc to return.");
        }
        if let Some(name) = name {
            ui.add(egui::Label::new(egui::RichText::new(name).weak()).truncate());
        }
    });
}

/// The Source monitor plays the selected pool asset on its own decoder.
fn draw_source(ui: &mut egui::Ui, state: &mut UiState, height: f32) {
    draw_tabs(ui, state);
    let palette = state.theme.palette();
    let fps = state.sequence.fps;
    let editable = !state.session_editor.armed && !state.session_editor.playing;
    let selected = state.media_pool.selected;
    let audition = &mut state.audition;
    let asset = selected.and_then(|id| state.media_pool.get_mut(id));
    let movie = asset
        .as_deref()
        .and_then(crate::audition::SourceAudition::playable)
        .cloned();
    let mut control = None;
    // The auditioned frame when there is one; the poster until it arrives.
    let texture = audition
        .texture
        .as_ref()
        .filter(|_| movie.is_some())
        .or_else(|| asset.as_ref().and_then(|a| a.poster.as_ref()));
    stage(
        ui,
        height,
        texture.map(|texture| (texture.id(), texture.size_vec2())),
    );
    if let Some(error) = &audition.error {
        ui.colored_label(palette.danger, format!("Preview failed: {error}"));
    }
    let Some(asset) = asset else {
        ui.small("Select media in Project to audition it and mark its range");
        return;
    };
    if let Some(problem) = asset.problem() {
        ui.colored_label(palette.warning, format!("Media is {problem}"));
    } else if asset.poster_error.is_some() && movie.is_none() {
        ui.colored_label(
            palette.warning,
            "Poster unavailable · retry in Project media",
        );
    }
    if let Some(movie) = &movie {
        ui.horizontal(|ui| {
            if ui
                .button("|◀")
                .on_hover_text("Go to In (Shift+I)")
                .clicked()
            {
                control = Some(SourceControl::GoIn);
            }
            if ui
                .button("◀")
                .on_hover_text("Back one frame (Left)")
                .clicked()
            {
                control = Some(SourceControl::Step(-1));
            }
            if ui
                .button(if audition.playing { "Pause" } else { "Play" })
                .on_hover_text("Play the source on its own decoder (Space). J/K/L shuttle.")
                .clicked()
            {
                control = Some(SourceControl::Toggle);
            }
            if ui
                .button("▶")
                .on_hover_text("Forward one frame (Right)")
                .clicked()
            {
                control = Some(SourceControl::Step(1));
            }
            if ui
                .button("▶|")
                .on_hover_text("Go to Out (Shift+O)")
                .clicked()
            {
                control = Some(SourceControl::GoOut);
            }
            let rate = movie
                .frame_rate
                .filter(|rate| rate.numerator > 0 && rate.denominator > 0)
                .map_or(f64::from(fps), |rate| {
                    f64::from(rate.numerator) / f64::from(rate.denominator)
                });
            ui.monospace(virtual_core::sequence::timecode(
                audition.frame(movie, fps),
                rate.round().max(1.0) as u32,
            ))
            .on_hover_text(if movie.has_audio {
                "Source position in source frames. Source audio is not played."
            } else {
                "Source position in source frames. No audio stream."
            });
            if audition.playing && audition.rate != 1.0 {
                ui.weak(format!("{:+.0}×", audition.rate));
            }
        });
        if let Some(length) = asset.duration().filter(|length| *length > 0.0) {
            let mut position = audition.position;
            ui.spacing_mut().slider_width = (ui.available_width() - 8.0).max(40.0);
            if ui
                .add(egui::Slider::new(&mut position, 0.0..=length).show_value(false))
                .on_hover_text("Scrub the source")
                .changed()
            {
                control = Some(SourceControl::Seek(position));
            }
        }
    }
    let still = asset.still();
    ui.add_enabled_ui(editable, |ui| {
        ui.horizontal(|ui| {
            if still {
                // A still has no source timeline; Out is how long it is held.
                let mut hold = asset.mark_out.unwrap_or(super::session::STILL_SECONDS);
                ui.label("Hold (s)");
                if ui
                    .add(
                        egui::DragValue::new(&mut hold)
                            .speed(0.1)
                            .range(0.04..=3600.0),
                    )
                    .on_hover_text("Length of the clip Insert and Overwrite place")
                    .changed()
                {
                    asset.mark_out = Some(hold);
                }
                return;
            }
            if movie.is_some() {
                if ui
                    .button("Mark In")
                    .on_hover_text("In at this frame (I)")
                    .clicked()
                {
                    control = Some(SourceControl::Mark(true));
                }
                if ui
                    .button("Mark Out")
                    .on_hover_text("Out after this frame (O)")
                    .clicked()
                {
                    control = Some(SourceControl::Mark(false));
                }
            }
            let length = asset.duration().unwrap_or(21_600.0);
            let (mut start, end) = asset.range();
            let mut end = end.unwrap_or(start);
            if ui
                .add(
                    egui::DragValue::new(&mut start)
                        .prefix("In ")
                        .suffix(" s")
                        .speed(0.1)
                        .range(0.0..=(length - 0.01).max(0.0)),
                )
                .changed()
            {
                asset.mark_in = start;
                // Keep the range non-empty when In passes Out.
                if asset.mark_out.is_some_and(|out| out <= start) {
                    asset.mark_out = None;
                }
            }
            if ui
                .add(
                    egui::DragValue::new(&mut end)
                        .prefix("Out ")
                        .suffix(" s")
                        .speed(0.1)
                        .range(0.0..=length),
                )
                .changed()
                && end > asset.mark_in
            {
                asset.mark_out = Some(end);
            }
            let (start, end) = asset.range();
            if ui.available_width() < 60.0 {
                // A narrow monitor would push the row out of its card.
            } else if let Some(end) = end {
                ui.weak(format!(
                    "{:.2} s{}",
                    end - start,
                    if asset.duration().is_none() {
                        " · unverified"
                    } else {
                        ""
                    }
                ));
            } else {
                ui.weak("Duration unknown · set Out");
            }
        });
    });
    let (start, end) = asset.range();
    let id = asset.id;
    if let (Some(control), Some(movie)) = (control, &movie) {
        audition.focused = true;
        match control {
            SourceControl::Toggle => audition.toggle(movie, fps),
            SourceControl::Step(frames) => audition.step(frames, movie, fps),
            SourceControl::Seek(seconds) => {
                audition.stop();
                audition.seek(seconds, movie, fps);
            }
            SourceControl::GoIn => {
                audition.stop();
                audition.seek(start, movie, fps);
            }
            SourceControl::GoOut => {
                audition.stop();
                audition.seek(end.unwrap_or(f64::MAX), movie, fps);
            }
            SourceControl::Mark(mark_in) => state.mark_source(id, mark_in),
        }
    }
}

/// Session Source is an isolated audition player; Program is the live composition.
pub(super) fn draw_session(ui: &mut egui::Ui, state: &mut UiState) {
    let room = ui.available_height();
    // Around the picture: the card's margins and title, then the Source
    // monitor's transport, scrub and mark rows or Program's timecode.
    // Counting short would make the panel outgrow its size, frame by frame.
    let gap = ui.spacing().item_spacing.y;
    let row = widgets::button_height(ui) + gap;
    let title = ui.spacing().interact_size.y + gap;
    let below = room - 20.0 - title;
    let height = (below - 3.0 * row - gap).clamp(60.0, 640.0);
    let program_height = (below - row).clamp(60.0, 720.0);
    // Choosing media means looking at it.
    if state.session_editor.clip_tab_source != state.media_pool.selected {
        state.session_editor.clip_tab = false;
    }
    let clip_tab = state.session_editor.clip_tab;
    ui.columns(2, |columns| {
        let source = widgets::card(&mut columns[0], "", |ui| {
            if clip_tab {
                draw_tabs(ui, state);
                egui::ScrollArea::vertical()
                    .id_salt("edit-clip-scroll")
                    .auto_shrink([false, false])
                    .max_height(below)
                    .show(ui, |ui| super::session::draw_inspector(ui, state));
            } else {
                draw_source(ui, state, height);
            }
        })
        .response
        .rect;
        // A click picks which monitor the transport keys drive.
        let pressed = columns[0].input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.interact_pos())
                .flatten()
        });
        if let Some(position) = pressed {
            // The Clip tab leaves the transport keys with the timeline.
            state.audition.focused = !clip_tab && source.contains(position);
        }
        if state.audition.focused && state.audition.active() {
            columns[0].painter().rect_stroke(
                source,
                2.0,
                (1.5, state.theme.palette().accent),
                egui::StrokeKind::Inside,
            );
        }
        widgets::card(&mut columns[1], "", |ui| {
            // Armed, Program is the live mix. Otherwise it is an isolated
            // render of the sequence at the playhead.
            let live = state.session_editor.armed;
            ui.horizontal(|ui| {
                widgets::title(ui, "Program");
                let (color, label, hint) = if live {
                    (
                        state.theme.palette().danger,
                        "Live",
                        "The timeline is driving the decks and the output",
                    )
                } else {
                    (
                        state.theme.palette().idle,
                        "Preview",
                        "Isolated render of the playhead frame with the current mixer look. Master effects and modulation are not applied, and the live decks are untouched.",
                    )
                };
                widgets::lamp(ui, color, label).on_hover_text(hint);
                super::scopes::toggle(ui, &mut state.scopes);
            });
            let picture = if live {
                state.program_texture.map(|texture| {
                    let [width, height] = state.composition_extent;
                    (texture, egui::vec2(width as f32, height as f32))
                })
            } else {
                state
                    .sequence_preview
                    .texture
                    .as_ref()
                    .map(|texture| (texture.id(), texture.size_vec2()))
            };
            stage(ui, program_height, picture);
            ui.monospace(state.sequence.timecode(state.session_editor.frame));
            if !live && let Some(error) = &state.sequence_preview.error {
                ui.colored_label(state.theme.palette().warning, error);
            }
        });
    });
}
