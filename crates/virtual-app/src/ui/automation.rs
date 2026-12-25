//! Envelope editor for the selected clip: curves drawn over the clip's own
//! length that drive its deck, the crossfader or the master while it plays.

use virtual_core::{
    AutomationKeyframe, ClipAutomation, ClipAutomationLane, CurveType, MAX_AUTOMATION_LANES,
    clip_position, is_automatable,
};

use super::midi::midi_target_label_for_state;
use super::*;

const CANVAS_HEIGHT: f32 = 84.0;
/// How close, in points, a press must be to grab an existing keyframe.
const GRAB: f32 = 9.0;
/// Neighbouring keyframes never cross or coincide.
const GAP: f64 = 0.002;

/// The keyframe the curve menu acts on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SelectedKeyframe {
    address: ClipAddress,
    target: ControlTarget,
    index: usize,
}

/// Values a lane can reach: the span of the control it drives.
fn target_range(target: ControlTarget, state: &UiState) -> [f32; 2] {
    let parameter = match target {
        ControlTarget::EffectParameter { effect, .. } => {
            return match effect {
                0 => [-1.0, 1.0],
                1 | 2 => [0.0, 4.0],
                3 => [0.0, 0.95],
                4 => [0.01, 1.0],
                5 => [0.1, 4.0],
                6 => [0.0, 0.1],
                16 => [0.02, 1.0],
                _ => [0.0, 1.0],
            };
        }
        ControlTarget::DeckEffectParameter {
            deck,
            parameter_key,
        } => state.deck_packages.get(usize::from(deck)).and_then(|slot| {
            parameter(&state.deck_effect_packages, &slot.package_id, parameter_key)
        }),
        ControlTarget::MasterEffectParameter {
            slot,
            parameter_key,
        } => state
            .master_effects
            .slots
            .get(usize::from(slot))
            .and_then(|slot| parameter(&state.effect_packages, &slot.package_id, parameter_key)),
        _ => None,
    };
    parameter.map_or_else(
        || virtual_core::default_output_range(target),
        |parameter| [parameter.minimum, parameter.maximum],
    )
}

fn parameter<'a>(
    packages: &'a [EffectDescriptor],
    package: &str,
    key: u64,
) -> Option<&'a virtual_render::EffectParameterSchema> {
    packages
        .iter()
        .find(|candidate| candidate.id == package)?
        .parameters
        .iter()
        .find(|parameter| effect_parameter_key(package, &parameter.id) == key)
}

/// Everything a clip on `deck` may drive: that deck, the crossfader and master.
fn targets(state: &UiState, deck: DeckId) -> Vec<ControlTarget> {
    let on_deck = |target: &ControlTarget| {
        is_automatable(*target)
            && target
                .deck()
                .is_none_or(|index| usize::from(index) == deck.index())
    };
    let slot = &state.deck_packages[deck.index()];
    let package = state
        .deck_effect_packages
        .iter()
        .find(|package| package.id == slot.package_id);
    super::midi::midi_targets()
        .into_iter()
        .filter(on_deck)
        .chain(package.into_iter().flat_map(|package| {
            package
                .parameters
                .iter()
                .map(|parameter| ControlTarget::DeckEffectParameter {
                    deck: deck.index() as u8,
                    parameter_key: effect_parameter_key(&package.id, &parameter.id),
                })
        }))
        .collect()
}

pub(super) fn draw_automation(
    ui: &mut egui::Ui,
    state: &mut UiState,
    clips: &mut ClipBank,
    address: ClipAddress,
    transport: &DeckTransport,
) {
    let Some(mut automation) = clips.automation(address).cloned() else {
        return;
    };
    let before = automation.clone();
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(automation.lanes.len() < MAX_AUTOMATION_LANES, |ui| {
            egui::ComboBox::from_id_salt("automation-add")
                .selected_text("Add envelope")
                .width(170.0)
                .height(320.0)
                .show_ui(ui, |ui| {
                    for target in targets(state, address.deck) {
                        if automation.lanes.iter().any(|lane| lane.target == target) {
                            continue;
                        }
                        let label = midi_target_label_for_state(target, state);
                        if ui.selectable_label(false, label).clicked() {
                            let [low, high] = target_range(target, state);
                            automation.lane_for(target, low + (high - low) * 0.5);
                        }
                    }
                });
        });
        if automation.is_empty() {
            ui.weak("Curves over the clip's length that move controls as it plays.");
        } else {
            ui.weak("Click to add a point, drag to move it, right-click to remove it.");
        }
    });
    // The playhead only means something while this clip owns its deck.
    let playhead = (clips.active(address.deck) == Some(address.slot))
        .then(|| clip_position(transport.position, transport.in_point, transport.duration));
    let mut remove = None;
    for (index, lane) in automation.lanes.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            if draw_lane(ui, state, address, lane, playhead) {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        automation.remove_lane(index);
        state.automation_keyframe = None;
    }
    if automation != before {
        clips.set_automation(address, automation);
    }
}

/// Returns whether the operator removed the lane.
fn draw_lane(
    ui: &mut egui::Ui,
    state: &mut UiState,
    address: ClipAddress,
    lane: &mut ClipAutomationLane,
    playhead: Option<f64>,
) -> bool {
    let range = target_range(lane.target, state);
    let mut selected = state
        .automation_keyframe
        .filter(|key| key.address == address && key.target == lane.target)
        .map(|key| key.index)
        .filter(|index| *index < lane.keyframes.len());
    let had_selection = selected.is_some();
    let mut remove = false;
    ui.horizontal(|ui| {
        ui.checkbox(&mut lane.enabled, "")
            .on_hover_text("Play this envelope");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            remove = ui
                .small_button("×")
                .on_hover_text("Remove this envelope")
                .clicked();
            ui.menu_button("Shape", |ui| draw_shapes(ui, lane, range, &mut selected));
            if let Some(key) = selected.and_then(|index| lane.keyframes.get_mut(index)) {
                egui::ComboBox::from_id_salt("automation-curve")
                    .selected_text(key.interpolation.label())
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        for curve in CurveType::ALL {
                            ui.selectable_value(&mut key.interpolation, curve, curve.label());
                        }
                    })
                    .response
                    .on_hover_text("How the selected point reaches the next one");
                ui.add(
                    egui::DragValue::new(&mut key.value)
                        .range(range[0]..=range[1])
                        .speed((range[1] - range[0]) * 0.005)
                        .max_decimals(3),
                );
            }
            let label = midi_target_label_for_state(lane.target, state);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(label).truncate());
            });
        });
    });
    draw_canvas(ui, state, address, lane, range, playhead, &mut selected);
    if selected.is_some() || had_selection {
        state.automation_keyframe = selected.map(|index| SelectedKeyframe {
            address,
            target: lane.target,
            index,
        });
    }
    remove
}

fn draw_shapes(
    ui: &mut egui::Ui,
    lane: &mut ClipAutomationLane,
    [low, high]: [f32; 2],
    selected: &mut Option<usize>,
) {
    let line = |points: &[(f64, f32)]| -> Vec<AutomationKeyframe> {
        points
            .iter()
            .map(|(position, value)| AutomationKeyframe::new(*position, *value))
            .collect()
    };
    for (label, points) in [
        ("Ramp up", line(&[(0.0, low), (1.0, high)])),
        ("Ramp down", line(&[(0.0, high), (1.0, low)])),
        ("Triangle", line(&[(0.0, low), (0.5, high), (1.0, low)])),
    ] {
        if ui.button(label).clicked() {
            lane.keyframes = points;
            *selected = None;
            ui.close();
        }
    }
    ui.separator();
    for steps in [4_usize, 8, 16] {
        if ui
            .button(format!("Gate · {steps} steps"))
            .on_hover_text("Alternate between the highest and lowest value")
            .clicked()
        {
            let values: Vec<f32> = (0..steps)
                .map(|step| if step % 2 == 0 { high } else { low })
                .collect();
            lane.set_steps(&values);
            *selected = None;
            ui.close();
        }
    }
}

/// Maps between clip position / value and the canvas.
struct Plot {
    rect: egui::Rect,
    range: [f32; 2],
}

impl Plot {
    fn point(&self, position: f64, value: f32) -> egui::Pos2 {
        let span = (self.range[1] - self.range[0]).max(f32::EPSILON);
        egui::pos2(
            self.rect.left() + position as f32 * self.rect.width(),
            self.rect.bottom()
                - ((value - self.range[0]) / span).clamp(0.0, 1.0) * self.rect.height(),
        )
    }

    fn position(&self, pointer: egui::Pos2) -> f64 {
        f64::from(((pointer.x - self.rect.left()) / self.rect.width()).clamp(0.0, 1.0))
    }

    fn value(&self, pointer: egui::Pos2) -> f32 {
        let height = ((self.rect.bottom() - pointer.y) / self.rect.height()).clamp(0.0, 1.0);
        self.range[0] + height * (self.range[1] - self.range[0])
    }

    fn nearest(&self, lane: &ClipAutomationLane, pointer: egui::Pos2) -> Option<usize> {
        lane.keyframes
            .iter()
            .map(|key| self.point(key.position, key.value).distance(pointer))
            .enumerate()
            .filter(|(_, distance)| *distance <= GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// The keyframe under the pointer, or a new one there.
    fn grab(&self, lane: &mut ClipAutomationLane, pointer: egui::Pos2) -> Option<usize> {
        if let Some(index) = self.nearest(lane, pointer) {
            return Some(index);
        }
        let position = self.position(pointer);
        lane.set_keyframe(AutomationKeyframe::new(position, self.value(pointer)));
        lane.keyframes
            .iter()
            .position(|key| (key.position - position).abs() < GAP)
    }
}

/// Move one keyframe, held between its neighbours so its index stays valid.
fn move_keyframe(lane: &mut ClipAutomationLane, index: usize, position: f64, value: f32) {
    let low = index
        .checked_sub(1)
        .and_then(|previous| lane.keyframes.get(previous))
        .map_or(0.0, |key| key.position + GAP);
    let high = lane
        .keyframes
        .get(index + 1)
        .map_or(1.0, |key| key.position - GAP);
    if let Some(key) = lane.keyframes.get_mut(index) {
        // Too tight to move sideways: keep the position, still take the value.
        if low <= high {
            key.position = position.clamp(low, high);
        }
        key.value = value;
    }
}

fn draw_canvas(
    ui: &mut egui::Ui,
    state: &UiState,
    address: ClipAddress,
    lane: &mut ClipAutomationLane,
    range: [f32; 2],
    playhead: Option<f64>,
    selected: &mut Option<usize>,
) {
    let palette = state.theme.palette();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), CANVAS_HEIGHT),
        egui::Sense::click_and_drag(),
    );
    let plot = Plot {
        rect: rect.shrink(6.0),
        range,
    };
    // egui may run a frame twice; grabbing again would leave a second point
    // where the drag began.
    if response.drag_started_by(egui::PointerButton::Primary)
        && ui.ctx().current_pass_index() == 0
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        *selected = plot.grab(lane, origin);
    } else if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        *selected = plot.grab(lane, pointer);
    } else if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && let Some(index) = plot.nearest(lane, pointer)
    {
        lane.remove_keyframe(index);
        *selected = None;
    }
    if response.dragged_by(egui::PointerButton::Primary)
        && let (Some(index), Some(pointer)) = (*selected, response.interact_pointer_pos())
    {
        move_keyframe(lane, index, plot.position(pointer), plot.value(pointer));
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    let grid = egui::Stroke::new(1.0, palette.stroke.gamma_multiply(0.6));
    for quarter in 1..4 {
        let x = plot.point(f64::from(quarter) * 0.25, range[0]).x;
        painter.vline(x, rect.y_range(), grid);
    }
    let color = if lane.enabled {
        palette.deck_color(address.deck)
    } else {
        palette.muted_text
    };
    // One sample per two points shows every curve type, holds included.
    let samples = (plot.rect.width() / 2.0).max(2.0) as usize;
    let curve: Vec<egui::Pos2> = (0..=samples)
        .filter_map(|sample| {
            let position = sample as f64 / samples as f64;
            Some(plot.point(position, lane.value_at(position)?))
        })
        .collect();
    painter.add(egui::Shape::line(curve, egui::Stroke::new(1.5, color)));
    let hovered = response
        .hover_pos()
        .and_then(|pointer| plot.nearest(lane, pointer));
    for (index, key) in lane.keyframes.iter().enumerate() {
        let center = plot.point(key.position, key.value);
        let active = *selected == Some(index);
        let radius = if active || hovered == Some(index) {
            5.0
        } else {
            3.5
        };
        painter.circle_filled(center, radius, color);
        if active {
            painter.circle_stroke(center, radius, egui::Stroke::new(1.5, palette.strong_text));
        }
    }
    if let Some(position) = playhead {
        let x = plot.point(position, range[0]).x;
        painter.vline(x, rect.y_range(), egui::Stroke::new(1.0, palette.text));
    }
    if let Some(pointer) = response.hover_pos() {
        painter.text(
            rect.right_top() + egui::vec2(-6.0, 4.0),
            egui::Align2::RIGHT_TOP,
            format!("{:.2}", plot.value(pointer)),
            egui::TextStyle::Small.resolve(ui.style()),
            palette.muted_text,
        );
    }
}

/// Shown in the clip card so an automated clip is recognisable at a glance.
pub(super) fn summary(automation: &ClipAutomation) -> Option<String> {
    let active = automation
        .lanes
        .iter()
        .filter(|lane| lane.is_active())
        .count();
    (active > 0).then(|| format!("{active} envelope(s) playing with this clip"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane() -> ClipAutomationLane {
        ClipAutomationLane::flat(ControlTarget::DeckLevel(0), 0.5)
    }

    #[test]
    fn a_press_grabs_a_nearby_point_and_adds_one_elsewhere() {
        let plot = Plot {
            rect: egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(200.0, 80.0)),
            range: [0.0, 1.0],
        };
        let mut lane = lane();
        assert_eq!(plot.grab(&mut lane, egui::pos2(103.0, 92.0)), Some(0));
        assert_eq!(lane.keyframes.len(), 2);
        assert_eq!(plot.grab(&mut lane, egui::pos2(200.0, 50.0)), Some(1));
        assert_eq!(lane.keyframes.len(), 3);
        assert!((lane.keyframes[1].position - 0.5).abs() < 1.0e-6);
        assert_eq!(lane.keyframes[1].value, 1.0);
    }

    #[test]
    fn dragging_a_point_past_its_neighbour_keeps_the_order() {
        let mut lane = lane();
        lane.set_keyframe(AutomationKeyframe::new(0.5, 0.2));
        move_keyframe(&mut lane, 1, 5.0, 0.9);
        assert!(lane.keyframes[1].position < lane.keyframes[2].position);
        assert_eq!(lane.keyframes[1].value, 0.9);
        move_keyframe(&mut lane, 1, -5.0, 0.1);
        assert!(lane.keyframes[1].position > lane.keyframes[0].position);
        assert_eq!(lane.clone().sanitized(), lane);
    }

    #[test]
    fn a_clip_is_offered_its_own_deck_and_the_mix_but_no_triggers() {
        let state = UiState::default();
        let offered = targets(&state, DeckId::ALL[1]);
        assert!(offered.contains(&ControlTarget::DeckLevel(1)));
        assert!(offered.contains(&ControlTarget::Crossfader));
        assert!(!offered.contains(&ControlTarget::DeckLevel(0)));
        assert!(!offered.contains(&ControlTarget::DeckRestart(1)));
        assert!(!offered.contains(&ControlTarget::SceneLaunch(0)));
    }

    #[test]
    fn the_pointer_adds_drags_and_removes_points_on_the_canvas() {
        use egui::{Event, PointerButton, pos2, vec2};
        let ctx = egui::Context::default();
        let state = UiState::default();
        let address = ClipAddress {
            deck: DeckId::ALL[0],
            slot: 0,
        };
        let mut lane = lane();
        let mut selected = None;
        let mut frame = |events: Vec<Event>, lane: &mut ClipAutomationLane| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(400.0, 200.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                draw_canvas(ui, &state, address, lane, [0.0, 1.0], None, &mut selected);
            });
        };
        let button = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        };
        let (start, end) = (pos2(200.0, 20.0), pos2(300.0, 70.0));
        frame(vec![], &mut lane);
        frame(vec![Event::PointerMoved(start)], &mut lane);
        frame(vec![button(start, PointerButton::Primary, true)], &mut lane);
        frame(vec![Event::PointerMoved(end)], &mut lane);
        frame(vec![Event::PointerMoved(end)], &mut lane);
        frame(vec![button(end, PointerButton::Primary, false)], &mut lane);
        // One gesture, one point, resting where it was dropped.
        assert_eq!(lane.keyframes.len(), 3);
        let dropped = lane.keyframes[1];
        assert!((dropped.position - 0.75).abs() < 0.03, "{dropped:?}");
        assert!(dropped.value < 0.2, "{dropped:?}");
        frame(vec![button(end, PointerButton::Secondary, true)], &mut lane);
        frame(
            vec![button(end, PointerButton::Secondary, false)],
            &mut lane,
        );
        assert_eq!(lane.keyframes.len(), 2);
    }
}
