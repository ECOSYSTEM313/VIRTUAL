//! The clip inspector's picture section: motion and effects of one timeline
//! clip with their keyframes, and how looks and transitions show on the
//! timeline itself.

use virtual_core::CurveType;
use virtual_core::sequence::{SequenceClip, ShowSequence, is_audio};
use virtual_core::sequence_look::{LookGroup, LookParam, LookValue, Transition, TransitionKind};

use super::theme::ThemePalette;
use super::widgets;

const CURVE_HEIGHT: f32 = 92.0;
/// How close, in points, a press must be to grab an existing keyframe.
const GRAB: f32 = 9.0;
/// Room after the slider for one small button.
const SMALL_BUTTON: f32 = 32.0;
/// Shown for every clip; other parameters appear once they are added.
const ALWAYS: [LookParam; 5] = [
    LookParam::Opacity,
    LookParam::Scale,
    LookParam::PositionX,
    LookParam::PositionY,
    LookParam::Rotation,
];

/// What the curve below the parameters shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct LookEditor {
    param: Option<LookParam>,
    /// The keyframe the curve menu acts on, by clip and frame.
    key: Option<(u64, i64)>,
}

/// Draw the picture section. Returns a sequence frame to go to when the
/// operator steps between keyframes.
pub(super) fn draw(
    ui: &mut egui::Ui,
    clip: &mut SequenceClip,
    playhead: u64,
    editor: &mut LookEditor,
    palette: ThemePalette,
) -> Option<u64> {
    let under = (clip.start..clip.end()).contains(&playhead);
    // Away from the clip, show and edit its nearest frame's constants.
    let frame = playhead.clamp(clip.start, clip.end() - 1) as i64 - clip.start as i64;
    let mut go = None;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.menu_button("Add effect", |ui| {
            for group in LookGroup::ALL {
                ui.menu_button(group.label(), |ui| {
                    for param in LookParam::ALL {
                        if param.group() != group
                            || ALWAYS.contains(param)
                            || clip.look.get(*param).is_some()
                        {
                            continue;
                        }
                        if ui.button(param.label()).clicked() {
                            clip.look.entry(*param);
                            ui.close();
                        }
                    }
                });
            }
        })
        .response
        .on_hover_text("Effects run in the deck's Geometry, Color and Stylize stages, in the order set on the deck. The clip's amount replaces the deck's while the clip plays.");
        if ui
            .add_enabled(!clip.look.is_empty(), egui::Button::new("Clear look"))
            .on_hover_text("Remove every picture setting and keyframe from this clip")
            .clicked()
        {
            clip.look = Default::default();
        }
        if !under && clip.look.is_animated() {
            ui.colored_label(
                palette.warning,
                "Move the playhead onto the clip to change animated values.",
            );
        } else {
            ui.weak("◆ animates a setting: changing it then sets a keyframe at the playhead.");
        }
    });

    let mut rows = ALWAYS.to_vec();
    rows.extend(
        LookParam::ALL
            .iter()
            .filter(|param| !ALWAYS.contains(param) && clip.look.get(**param).is_some()),
    );
    widgets::columns(ui, rows.len(), 356.0, |ui, index| {
        let param = rows[index];
        ui.push_id(param, |ui| {
            if let Some(key) = draw_param(ui, clip, param, frame, under, editor) {
                go = Some(clip.start.saturating_add_signed(key));
            }
        });
    });

    // The curve of the parameter last touched, or of the first animated one.
    let animated = |param: &LookParam| {
        clip.look
            .get(*param)
            .is_some_and(|entry| !entry.keys.is_empty())
    };
    let shown = editor
        .param
        .filter(|param| animated(param))
        .or_else(|| rows.iter().copied().find(|param| animated(param)));
    if let Some(entry) = shown.and_then(|param| clip.look.get_mut(param)) {
        let mut selected = editor
            .key
            .filter(|(id, frame)| *id == clip.id && entry.key(*frame).is_some())
            .map(|(_, frame)| frame);
        draw_curve(
            ui,
            entry,
            clip.duration,
            under.then_some(frame),
            &mut selected,
            palette,
        );
        editor.key = selected.map(|frame| (clip.id, frame));
    }
    go
}

/// One parameter: animate, value, keyframe navigation, remove. Returns a
/// keyframe to go to.
fn draw_param(
    ui: &mut egui::Ui,
    clip: &mut SequenceClip,
    param: LookParam,
    frame: i64,
    under: bool,
    editor: &mut LookEditor,
) -> Option<i64> {
    let entry = clip.look.get(param).cloned();
    let animated = entry.as_ref().is_some_and(|entry| !entry.keys.is_empty());
    let mut go = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if ui
            .add_enabled(under, egui::Button::new("◆").small().selected(animated))
            .on_hover_text(if animated {
                "Stop animating: remove the keyframes and hold this value"
            } else {
                "Animate with keyframes, starting at the playhead"
            })
            .on_disabled_hover_text("Move the playhead onto the clip first")
            .clicked()
        {
            clip.look.set_animated(param, frame, !animated);
            editor.param = Some(param);
        }
        let mut value = entry
            .as_ref()
            .map_or(param.neutral(), |entry| entry.at(frame));
        // An animated row steps between keyframes, and any set one resets.
        let buttons = if animated { 4.0 } else { 1.0 };
        let width = (ui.available_width() - buttons * SMALL_BUTTON).max(120.0);
        let height = ui.spacing().interact_size.y;
        let changed = ui
            .allocate_ui(egui::vec2(width, height), |ui| {
                ui.set_width(width);
                ui.add_enabled_ui(under || !animated, |ui| slider(ui, param, &mut value))
                    .inner
            })
            .inner;
        if changed {
            clip.look.set(param, frame, value);
            // A constant that changes nothing need not be stored.
            if !animated && ALWAYS.contains(&param) && value == param.neutral() {
                clip.look.remove(param);
            }
            editor.param = Some(param);
        }
        if let Some(entry) = entry.filter(|_| animated) {
            let mut step = |ui: &mut egui::Ui, label: &str, hint: &str, target: Option<i64>| {
                if ui
                    .add_enabled(target.is_some(), egui::Button::new(label).small())
                    .on_hover_text(hint)
                    .clicked()
                {
                    go = target;
                }
            };
            // Keyframes trimmed off either end are kept but cannot be visited.
            let inside = |key: &i64| (0..clip.duration as i64).contains(key);
            step(
                ui,
                "◀",
                "Previous keyframe",
                entry.neighbour(frame, false).filter(inside),
            );
            let here = entry.key(frame).is_some();
            if ui
                .add_enabled(
                    under,
                    egui::Button::new(if here { "−" } else { "+" }).small(),
                )
                .on_hover_text(if here {
                    "Remove the keyframe at the playhead"
                } else {
                    "Add a keyframe at the playhead"
                })
                .clicked()
                && let Some(stored) = clip.look.get_mut(param)
            {
                if here {
                    stored.remove_key(frame);
                } else {
                    stored.set_key(frame, value);
                }
                editor.param = Some(param);
            }
            step(
                ui,
                "▶",
                "Next keyframe",
                entry.neighbour(frame, true).filter(inside),
            );
            if go.is_some() {
                editor.param = Some(param);
            }
        }
        if clip.look.get(param).is_some()
            && ui
                .add(egui::Button::new("×").small())
                .on_hover_text(if ALWAYS.contains(&param) {
                    "Reset"
                } else {
                    "Remove this effect"
                })
                .clicked()
        {
            clip.look.remove(param);
        }
    });
    go
}

/// Returns whether the operator moved the slider.
fn slider(ui: &mut egui::Ui, param: LookParam, value: &mut f32) -> bool {
    let unit = if param == LookParam::Rotation {
        360.0
    } else {
        1.0
    };
    let [low, high] = param.range().map(|limit| limit * unit);
    // A slider writes back the value it shows, rounded. Between keyframes
    // that differs from the curve's, and must not count as an edit.
    let before = (*value * unit * 1000.0).round() / 1000.0;
    let mut shown = before;
    let slider = egui::Slider::new(&mut shown, low..=high)
        .logarithmic(param == LookParam::Scale)
        .suffix(if unit == 1.0 { "" } else { "°" });
    widgets::slider_row(ui, param.label(), slider);
    let changed = shown != before;
    if changed {
        *value = shown / unit;
    }
    changed
}

/// Maps between clip frames / values and the curve's canvas.
struct Plot {
    rect: egui::Rect,
    range: [f32; 2],
    last: f32,
}

impl Plot {
    fn new(rect: egui::Rect, entry: &LookValue, duration: u64) -> Self {
        // Position and scale have wide ranges and are mostly used near the
        // middle, so the plot covers what the curve uses, with room to pull.
        let [low, high] = entry.param.range();
        let values = || entry.keys.iter().map(|key| key.value);
        let least = values().fold(entry.param.neutral(), f32::min);
        let most = values().fold(entry.param.neutral(), f32::max);
        let room = ((most - least) * 0.25).max((high - low) * 0.1);
        Self {
            rect,
            range: [(least - room).max(low), (most + room).min(high)],
            last: (duration.max(2) - 1) as f32,
        }
    }

    fn point(&self, frame: f32, value: f32) -> egui::Pos2 {
        let span = (self.range[1] - self.range[0]).max(f32::EPSILON);
        egui::pos2(
            self.rect.left() + frame / self.last * self.rect.width(),
            self.rect.bottom() - (value - self.range[0]) / span * self.rect.height(),
        )
    }

    fn frame(&self, pointer: egui::Pos2) -> i64 {
        let along = ((pointer.x - self.rect.left()) / self.rect.width()).clamp(0.0, 1.0);
        (along * self.last).round() as i64
    }

    fn value(&self, pointer: egui::Pos2) -> f32 {
        let up = ((self.rect.bottom() - pointer.y) / self.rect.height()).clamp(0.0, 1.0);
        self.range[0] + up * (self.range[1] - self.range[0])
    }

    fn nearest(&self, entry: &LookValue, pointer: egui::Pos2) -> Option<i64> {
        entry
            .keys
            .iter()
            .filter(|key| (0..=self.last as i64).contains(&key.frame))
            .map(|key| {
                let distance = self.point(key.frame as f32, key.value).distance(pointer);
                (key.frame, distance)
            })
            .filter(|(_, distance)| *distance <= GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(frame, _)| frame)
    }

    /// The keyframe under the pointer, or a new one there.
    fn grab(&self, entry: &mut LookValue, pointer: egui::Pos2) -> Option<i64> {
        self.nearest(entry, pointer).or_else(|| {
            let frame = self.frame(pointer);
            entry.set_key(frame, self.value(pointer)).then_some(frame)
        })
    }
}

fn draw_curve(
    ui: &mut egui::Ui,
    entry: &mut LookValue,
    duration: u64,
    playhead: Option<i64>,
    selected: &mut Option<i64>,
    palette: ThemePalette,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(widgets::strong(ui, entry.param.label()));
        if let Some(frame) = *selected
            && let Some(key) = entry.keys.iter_mut().find(|key| key.frame == frame)
        {
            ui.weak(format!("keyframe at {frame}"));
            egui::ComboBox::from_id_salt("look-curve")
                .selected_text(key.curve.label())
                .width(96.0)
                .show_ui(ui, |ui| {
                    for curve in CurveType::ALL {
                        ui.selectable_value(&mut key.curve, curve, curve.label());
                    }
                })
                .response
                .on_hover_text("How this keyframe reaches the next one");
        } else {
            ui.weak("Click to add a keyframe, drag to move it, right-click to remove it.");
        }
    });
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), CURVE_HEIGHT),
        egui::Sense::click_and_drag(),
    );
    // The value scale is held while dragging, or it would run away from the
    // pointer as the keyframe stretches it.
    let held = ui.id().with("look-plot-range");
    let mut plot = Plot::new(rect.shrink(8.0), entry, duration);
    if response.dragged()
        && let Some(range) = ui.data(|data| data.get_temp::<[f32; 2]>(held))
    {
        plot.range = range;
    } else {
        ui.data_mut(|data| data.insert_temp(held, plot.range));
    }
    // egui may run a frame twice; grabbing again would leave a second point
    // where the drag began.
    if response.drag_started_by(egui::PointerButton::Primary)
        && ui.ctx().current_pass_index() == 0
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        *selected = plot.grab(entry, origin);
    } else if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        *selected = plot.grab(entry, pointer);
    } else if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && let Some(frame) = plot.nearest(entry, pointer)
    {
        entry.remove_key(frame);
        *selected = None;
    }
    if response.dragged_by(egui::PointerButton::Primary)
        && let (Some(frame), Some(pointer)) = (*selected, response.interact_pointer_pos())
    {
        *selected = Some(entry.move_key(frame, plot.frame(pointer), plot.value(pointer)));
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    let grid = egui::Stroke::new(1.0, palette.stroke.gamma_multiply(0.6));
    painter.hline(
        rect.x_range(),
        plot.point(0.0, entry.param.neutral()).y,
        grid,
    );
    // The curve has a value per frame; draw each, or one per point when the
    // clip has more frames than that.
    let stride = (plot.last / plot.rect.width().max(1.0)).ceil().max(1.0) as usize;
    let curve: Vec<egui::Pos2> = (0..plot.last as i64)
        .step_by(stride)
        .chain([plot.last as i64])
        .map(|frame| plot.point(frame as f32, entry.at(frame)))
        .collect();
    painter.add(egui::Shape::line(
        curve,
        egui::Stroke::new(1.5, palette.accent),
    ));
    let hovered = response
        .hover_pos()
        .and_then(|pointer| plot.nearest(entry, pointer));
    for key in &entry.keys {
        let active = *selected == Some(key.frame);
        let size = if active || hovered == Some(key.frame) {
            6.0
        } else {
            4.5
        };
        diamond(
            &painter,
            plot.point(key.frame as f32, key.value),
            size,
            palette.accent,
            if active {
                palette.strong_text
            } else {
                palette.accent
            },
        );
    }
    if let Some(frame) = playhead {
        let x = plot.point(frame as f32, plot.range[0]).x;
        painter.vline(x, rect.y_range(), egui::Stroke::new(1.0, palette.text));
    }
    if let Some(pointer) = response.hover_pos() {
        painter.text(
            rect.right_top() + egui::vec2(-6.0, 4.0),
            egui::Align2::RIGHT_TOP,
            format!("{} · {:.2}", plot.frame(pointer), plot.value(pointer)),
            egui::TextStyle::Small.resolve(ui.style()),
            palette.muted_text,
        );
    }
}

fn diamond(
    painter: &egui::Painter,
    center: egui::Pos2,
    size: f32,
    fill: egui::Color32,
    outline: egui::Color32,
) {
    painter.add(egui::Shape::convex_polygon(
        [(0.0, -size), (size, 0.0), (0.0, size), (-size, 0.0)]
            .map(|(x, y)| center + egui::vec2(x, y))
            .to_vec(),
        fill,
        egui::Stroke::new(1.0, outline),
    ));
}

/// Fades, the opacity curve and keyframes, drawn over a clip's tile.
pub(super) fn paint_on_tile(
    painter: &egui::Painter,
    tile: egui::Rect,
    visible: egui::Rect,
    sequence: &ShowSequence,
    clip: &SequenceClip,
    palette: ThemePalette,
    live: bool,
) {
    let painter = painter.with_clip_rect(tile.intersect(visible));
    let line = palette
        .strong_text
        .gamma_multiply(if live { 0.75 } else { 0.35 });
    let x_of = |frame: f32| tile.left() + frame / clip.duration as f32 * tile.width();
    // The corner a fade takes out of the clip.
    let (fade_in, fade_out) = sequence.fades(clip);
    for (length, outer) in [(fade_in, 0.0), (fade_out, clip.duration as f32)] {
        if length == 0 {
            continue;
        }
        let length = length.min(clip.duration) as f32;
        let inner = x_of((outer - length).abs());
        let outer = x_of(outer);
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(outer, tile.top()),
                egui::pos2(inner, tile.top()),
                egui::pos2(outer, tile.bottom()),
            ],
            palette.background.gamma_multiply(0.65),
            egui::Stroke::NONE,
        ));
        painter.line_segment(
            [
                egui::pos2(inner, tile.top()),
                egui::pos2(outer, tile.bottom()),
            ],
            egui::Stroke::new(1.0, line),
        );
    }
    if is_audio(clip.track) {
        return;
    }
    if let Some(opacity) = clip.look.get(LookParam::Opacity) {
        // One point per frame, or per three points of width when that is
        // coarser, over what is visible.
        let span = tile.intersect(visible);
        let frame_at = |x: f32| ((x - tile.left()) / tile.width() * clip.duration as f32) as i64;
        let (first, last) = (frame_at(span.left()), frame_at(span.right()) + 1);
        let stride = (clip.duration as f32 / tile.width() * 3.0).ceil().max(1.0) as usize;
        let points = (first..=last + stride as i64)
            .step_by(stride)
            .map(|frame| {
                let level = opacity.at(frame.min(clip.duration as i64 - 1));
                egui::pos2(
                    x_of(frame as f32 + 0.5),
                    tile.bottom() - 3.0 - level * (tile.height() - 6.0),
                )
            })
            .collect();
        painter.add(egui::Shape::line(points, egui::Stroke::new(1.0, line)));
    }
    let mut frames: Vec<i64> = clip
        .look
        .params
        .iter()
        .flat_map(|entry| entry.keys.iter().map(|key| key.frame))
        .filter(|frame| (0..clip.duration as i64).contains(frame))
        .collect();
    frames.sort_unstable();
    frames.dedup();
    for frame in frames {
        // The middle of the frame, where its picture is.
        let center = egui::pos2(x_of(frame as f32 + 0.5), tile.bottom() - 6.0);
        diamond(&painter, center, 3.5, palette.accent, palette.background);
    }
}

/// A transition as a band across the cut, its shape saying what it does.
pub(super) fn paint_transition(
    painter: &egui::Painter,
    band: egui::Rect,
    cut: f32,
    transition: &Transition<'_>,
    palette: ThemePalette,
) {
    let line = egui::Stroke::new(1.5, palette.strong_text);
    painter.rect_filled(band, 2.0, palette.surface.gamma_multiply(0.85));
    painter.rect_stroke(
        band,
        2.0,
        egui::Stroke::new(1.0, palette.strong_text.gamma_multiply(0.6)),
        egui::StrokeKind::Inside,
    );
    let inner = band.shrink(3.0);
    if inner.width() < 4.0 {
        return;
    }
    let label = match transition.kind {
        TransitionKind::Dissolve => {
            painter.line_segment([inner.left_bottom(), inner.right_top()], line);
            painter.line_segment([inner.left_top(), inner.right_bottom()], line);
            if is_audio(transition.to.track) {
                "Cross-fade"
            } else {
                "Dissolve"
            }
        }
        TransitionKind::Dip => {
            let bottom = egui::pos2(cut, inner.bottom());
            painter.line_segment([inner.left_top(), bottom], line);
            painter.line_segment([bottom, inner.right_top()], line);
            "Dip"
        }
        kind => {
            painter.line_segment([inner.left_bottom(), inner.right_top()], line);
            kind.label()
        }
    };
    if band.width() > 64.0 {
        let center = band.center();
        let text = painter.layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(10.0),
            palette.text,
        );
        let plate = egui::Rect::from_center_size(center, text.size() + egui::vec2(6.0, 2.0));
        painter.rect_filled(plate, 2.0, palette.surface);
        painter.galley(plate.min + egui::vec2(3.0, 1.0), text, palette.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> SequenceClip {
        serde_json::from_value(serde_json::json!({
            "id": 1, "track": 0, "asset": 1, "name": "shot",
            "start": 100, "duration": 61, "source_in": 0
        }))
        .unwrap()
    }

    /// Draw the section for one frame with these pointer events.
    fn frame(
        ctx: &egui::Context,
        clip: &mut SequenceClip,
        editor: &mut LookEditor,
        playhead: u64,
        events: Vec<egui::Event>,
    ) -> (Option<u64>, f32) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut result = (None, 0.0);
        let palette = super::super::UiState::default().theme.palette();
        let _ = ctx.run_ui(input, |ui| {
            let go = draw(ui, clip, playhead, editor, palette);
            result = (go.or(result.0), ui.min_rect().bottom());
        });
        result
    }

    #[test]
    fn the_curve_adds_drags_and_removes_keyframes_under_the_pointer() {
        let ctx = egui::Context::default();
        let mut clip = clip();
        let mut editor = LookEditor::default();
        clip.look.set_animated(LookParam::Opacity, 0, true);
        let draw = |clip: &mut SequenceClip, editor: &mut LookEditor, events| {
            frame(&ctx, clip, editor, 130, events)
        };
        draw(&mut clip, &mut editor, Vec::new());
        let (_, bottom) = draw(&mut clip, &mut editor, Vec::new());
        // The curve is the last thing drawn, across the full width.
        let middle = bottom - CURVE_HEIGHT / 2.0;
        let press = |pos, button, pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let left = egui::PointerButton::Primary;
        let at = egui::pos2(400.0, middle);
        draw(&mut clip, &mut editor, vec![egui::Event::PointerMoved(at)]);
        draw(&mut clip, &mut editor, press(at, left, true));
        let away = egui::pos2(500.0, bottom - 10.0);
        for pos in [egui::pos2(450.0, middle + 20.0), away] {
            draw(&mut clip, &mut editor, vec![egui::Event::PointerMoved(pos)]);
        }
        draw(&mut clip, &mut editor, press(away, left, false));
        let keys = &clip.look.get(LookParam::Opacity).unwrap().keys;
        assert_eq!(keys.len(), 2, "one press adds one keyframe: {keys:?}");
        assert!((34..=42).contains(&keys[1].frame), "{keys:?}");
        assert!(keys[1].value < 0.95, "{keys:?}");
        assert_eq!(editor.key, Some((1, keys[1].frame)));
        // Right-click removes it.
        let right = egui::PointerButton::Secondary;
        let palette_point = {
            let entry = clip.look.get(LookParam::Opacity).unwrap();
            let rect = egui::Rect::from_min_max(
                egui::pos2(8.0, bottom - CURVE_HEIGHT),
                egui::pos2(792.0, bottom),
            );
            let plot = Plot::new(rect.shrink(8.0), entry, clip.duration);
            plot.point(entry.keys[1].frame as f32, entry.keys[1].value)
        };
        draw(
            &mut clip,
            &mut editor,
            vec![egui::Event::PointerMoved(palette_point)],
        );
        draw(&mut clip, &mut editor, press(palette_point, right, true));
        draw(&mut clip, &mut editor, press(palette_point, right, false));
        assert_eq!(clip.look.get(LookParam::Opacity).unwrap().keys.len(), 1);
    }

    #[test]
    fn the_section_stays_inside_a_narrow_monitor() {
        let ctx = egui::Context::default();
        let mut clip = clip();
        let entry = clip.look.entry(LookParam::VortexDistort);
        entry.set_key(0, 0.0);
        entry.set_key(30, 0.123_4);
        let palette = super::super::UiState::default().theme.palette();
        // The Source monitor's inner width in the smallest supported window.
        let limit = 340.0;
        for key in [None, Some((1, 30))] {
            let mut editor = LookEditor { param: None, key };
            let mut width = 0.0;
            for _ in 0..3 {
                let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.set_max_width(limit);
                    draw(ui, &mut clip, 130, &mut editor, palette);
                    width = ui.min_rect().width();
                });
            }
            assert!(width <= limit + 1.0, "{width} wide with {key:?} selected");
        }
    }

    #[test]
    fn drawing_never_changes_a_clip_wherever_the_playhead_is() {
        let ctx = egui::Context::default();
        let mut clip = clip();
        for (index, param) in LookParam::ALL.iter().enumerate() {
            clip.look.entry(*param);
            if index % 2 == 0 {
                // A slope that no slider's rounding lands on.
                let [low, high] = param.range();
                let entry = clip.look.entry(*param);
                entry.set_key(index as i64 - 5, low + (high - low) * 0.123_456);
                entry.set_key(53, low + (high - low) * 0.876_543);
            }
        }
        let before = clip.clone();
        for playhead in [0, 100, 130, 160, 161, 9_000] {
            let result = frame(
                &ctx,
                &mut clip,
                &mut LookEditor::default(),
                playhead,
                Vec::new(),
            );
            assert_eq!(result.0, None);
            assert_eq!(clip, before, "drawn with the playhead at {playhead}");
        }
        // Constants from a file need not be round either.
        for entry in &mut clip.look.params {
            let [low, high] = entry.param.range();
            entry.keys.clear();
            entry.value = low + (high - low) / 3.0;
        }
        let before = clip.clone();
        frame(&ctx, &mut clip, &mut LookEditor::default(), 130, Vec::new());
        assert_eq!(clip, before);
    }
}
