//! The controls of one effect, wherever it runs: its looks, files, color
//! wheels and settings.

use std::path::Path;

use virtual_graph::EffectFiles;
use virtual_render::{
    EffectDescriptor, EffectFileKind, EffectFileStatus, EffectParameterSchema, EffectWheelSchema,
};

use super::deck::package_parameter;
use super::theme::ThemePalette;
use super::{UiAction, buttons, keying, widgets};
use crate::effect_places::{EffectValues, FileStates};

/// What an effect's controls need to know besides its settings.
pub(super) struct EffectContext<'a> {
    pub files: &'a EffectFiles,
    pub file_states: &'a FileStates,
    /// What the last search for a screen color or clean plate came to.
    pub note: &'a str,
    pub palette: ThemePalette,
}

pub(super) fn draw(
    ui: &mut egui::Ui,
    package: &EffectDescriptor,
    values: &mut EffectValues<'_>,
    context: &EffectContext<'_>,
    actions: &mut Vec<UiAction>,
) {
    looks(ui, package, values);
    if package.id == keying::PACKAGE {
        keying::draw(ui, values, context, actions);
    }
    files(ui, package, values, context, actions);
    parameters(
        ui,
        &package.id,
        &package.parameters,
        &package.wheels,
        values,
        context.palette,
        actions,
    );
}

fn looks(ui: &mut egui::Ui, package: &EffectDescriptor, values: &mut EffectValues<'_>) {
    let (key, name) = (values.place.key(), values.place.name());
    ui.horizontal_wrapped(|ui| {
        if !package.presets.is_empty() {
            ui.weak("Looks");
        }
        for preset in &package.presets {
            let mut response = buttons::midi_button(
                ui,
                &format!("{key}.look.{}", preset.label),
                &format!("{name} · Look {}", preset.label),
                |ui| ui.button(&preset.label),
            );
            if !preset.description.is_empty() {
                response = response.on_hover_text(&preset.description);
            }
            if response.clicked() {
                for (id, value) in &preset.values {
                    values.set(id, *value);
                }
            }
        }
        if buttons::midi_button(
            ui,
            &format!("{key}.reset_controls"),
            &format!("{name} · Reset controls"),
            |ui| ui.button("Reset controls"),
        )
        .on_hover_text("Every control back to where this effect starts")
        .clicked()
        {
            for parameter in &package.parameters {
                values.set(&parameter.id, parameter.default);
            }
        }
    });
}

fn files(
    ui: &mut egui::Ui,
    package: &EffectDescriptor,
    values: &EffectValues<'_>,
    context: &EffectContext<'_>,
    actions: &mut Vec<UiAction>,
) {
    let resources = &package.resources;
    for (kind, resource, path) in [
        (
            EffectFileKind::Picture,
            &resources.picture,
            &context.files.picture,
        ),
        (EffectFileKind::Lut, &resources.lut, &context.files.lut),
    ] {
        let Some(resource) = resource else {
            continue;
        };
        ui.horizontal_wrapped(|ui| {
            ui.weak(&resource.label)
                .on_hover_text(&resource.description);
            if let Some(path) = path {
                let name = path.file_name().unwrap_or(path.as_os_str());
                let label = egui::Label::new(name.to_string_lossy()).truncate();
                ui.scope(|ui| {
                    ui.set_max_width(260.0);
                    ui.add(label)
                })
                .inner
                .on_hover_text(path.display().to_string());
            } else {
                ui.weak("none");
            }
            if ui
                .button("Choose…")
                .on_hover_text(&resource.description)
                .clicked()
            {
                actions.push(UiAction::ChooseEffectFile(values.place, kind));
            }
            if let Some(path) = path {
                if ui.button("Clear").on_hover_text("Go without it").clicked() {
                    actions.push(UiAction::ClearEffectFile(values.place, kind));
                }
                match file_state(context.file_states, kind, path) {
                    Some(EffectFileStatus::Failed(error)) => {
                        ui.colored_label(context.palette.danger, error);
                    }
                    Some(EffectFileStatus::Loading) => {
                        ui.weak("loading…");
                    }
                    _ => {}
                }
            }
        });
    }
}

fn file_state<'a>(
    states: &'a FileStates,
    kind: EffectFileKind,
    path: &Path,
) -> Option<&'a EffectFileStatus> {
    states
        .iter()
        .find(|(k, p, _)| *k == kind && p == path)
        .map(|(_, _, status)| status)
}

/// Settings laid out in columns, one block per named group. A color wheel
/// stands above the sliders of the settings it turns.
pub(super) fn parameters(
    ui: &mut egui::Ui,
    package: &str,
    schemas: &[EffectParameterSchema],
    wheels: &[EffectWheelSchema],
    values: &mut EffectValues<'_>,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    let mut groups: Vec<(&str, Vec<&EffectParameterSchema>)> = Vec::new();
    for parameter in schemas {
        let group = parameter.group.trim();
        match groups.last_mut() {
            Some((name, members)) if *name == group || group.is_empty() => members.push(parameter),
            _ => groups.push((group, vec![parameter])),
        }
    }
    if groups.is_empty() {
        return;
    }
    widgets::columns(ui, groups.len(), 250.0, |ui, index| {
        let (name, members) = &groups[index];
        if !name.is_empty() {
            widgets::title(ui, name);
        }
        let wheel = wheels
            .iter()
            .find(|wheel| members.iter().any(|parameter| parameter.id == wheel.level));
        for parameter in members {
            if wheel.is_none_or(|wheel| !wheel.parameters().contains(&parameter.id.as_str())) {
                control(ui, package, parameter, values, actions);
            }
        }
        if let Some(wheel) = wheel {
            let find = |id: &str| members.iter().find(|parameter| parameter.id == id);
            if let Some(level) = find(&wheel.level) {
                control(ui, package, level, values, actions);
            }
            if let [Some(red), Some(green), Some(blue)] =
                [&wheel.red, &wheel.green, &wheel.blue].map(|id| find(id))
            {
                color_wheel(ui, wheel, [red, green, blue], values, palette);
                for channel in [red, green, blue] {
                    control(ui, package, channel, values, actions);
                }
            }
        }
        ui.add_space(4.0);
    });
}

fn control(
    ui: &mut egui::Ui,
    package: &str,
    parameter: &EffectParameterSchema,
    values: &mut EffectValues<'_>,
    actions: &mut Vec<UiAction>,
) {
    let target = values.place.control(package, &parameter.id);
    let value = values.entry(&parameter.id, parameter.default);
    package_parameter(ui, parameter, value, target, actions);
}

/// Directions of red, green and blue on a wheel, where a vectorscope has them.
const DIRECTIONS: [f32; 3] = [105.0, 225.0, 345.0];
const WHEEL_RADIUS: f32 = 52.0;

fn directions() -> [egui::Vec2; 3] {
    DIRECTIONS.map(|degrees| {
        let angle = degrees.to_radians();
        egui::vec2(angle.cos(), -angle.sin())
    })
}

/// Where on the unit wheel three channel offsets point.
fn wheel_point(offsets: [f32; 3]) -> egui::Vec2 {
    directions()
        .into_iter()
        .zip(offsets)
        .fold(egui::Vec2::ZERO, |sum, (direction, offset)| {
            sum + direction * offset
        })
        * (2.0 / 3.0)
}

/// The channel offsets a point on the unit wheel stands for. They add up to
/// zero, so the picture is no brighter or darker for them.
fn wheel_offsets(point: egui::Vec2) -> [f32; 3] {
    directions().map(|direction| direction.dot(point))
}

fn color_wheel(
    ui: &mut egui::Ui,
    wheel: &EffectWheelSchema,
    channels: [&EffectParameterSchema; 3],
    values: &mut EffectValues<'_>,
    palette: ThemePalette,
) {
    let reach = channels[0].maximum.max(f32::EPSILON);
    let now = channels.map(|channel| values.get(&channel.id).unwrap_or(channel.default));
    let size = egui::vec2(ui.available_width(), WHEEL_RADIUS * 2.0 + 8.0);
    let (row, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let center = row.center();
    let area = egui::Rect::from_center_size(center, egui::Vec2::splat(WHEEL_RADIUS * 2.0));
    let id = ui.id().with(("color-wheel", wheel.label.as_str()));
    let response = ui
        .interact(area, id, egui::Sense::click_and_drag())
        .on_hover_text(
            "Drag to push the color that way. Hold Shift for fine moves, double-click to center.",
        );
    let mut point = wheel_point(now) / reach;
    if response.double_clicked() {
        for channel in channels {
            values.set(&channel.id, channel.default);
        }
        point = egui::Vec2::ZERO;
    } else if response.dragged() && response.drag_delta() != egui::Vec2::ZERO {
        let fine = if ui.input(|input| input.modifiers.shift) {
            0.2
        } else {
            1.0
        };
        // What all three share is not the wheel's to change.
        let shared = now.iter().sum::<f32>() / 3.0;
        point += response.drag_delta() / WHEEL_RADIUS * fine;
        point /= point.length().max(1.0);
        for (channel, offset) in channels.into_iter().zip(wheel_offsets(point)) {
            let value = shared + offset * reach;
            values.set(&channel.id, value.clamp(channel.minimum, channel.maximum));
        }
    }

    let painter = ui.painter();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, palette.control);
    let steps = 48_u32;
    for step in 0..=steps {
        let angle = step as f32 / steps as f32 * std::f32::consts::TAU;
        let direction = egui::vec2(angle.cos(), -angle.sin());
        let tone = wheel_offsets(direction).map(|value| 128.0 + 100.0 * value);
        let color = egui::Color32::from_rgb(tone[0] as u8, tone[1] as u8, tone[2] as u8);
        let color = color.lerp_to_gamma(palette.control, 0.45);
        mesh.colored_vertex(center + direction * (WHEEL_RADIUS - 1.0), color);
        if step > 0 {
            mesh.add_triangle(0, step, step + 1);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    let edge = if response.hovered() || response.dragged() {
        palette.strong_text
    } else {
        palette.stroke
    };
    painter.circle_stroke(center, WHEEL_RADIUS, egui::Stroke::new(1.0, edge));
    for direction in [egui::vec2(WHEEL_RADIUS, 0.0), egui::vec2(0.0, WHEEL_RADIUS)] {
        painter.line_segment(
            [center - direction, center + direction],
            egui::Stroke::new(1.0, palette.stroke.gamma_multiply(0.5)),
        );
    }
    let dot = center + point / point.length().max(1.0) * (WHEEL_RADIUS - 5.0);
    painter.circle(
        dot,
        5.0,
        palette.background,
        egui::Stroke::new(2.0, palette.strong_text),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wheel_reads_back_what_it_wrote() {
        for point in [
            egui::vec2(0.0, 0.0),
            egui::vec2(0.6, -0.2),
            egui::vec2(-0.3, 0.7),
        ] {
            let offsets = wheel_offsets(point);
            assert!(offsets.iter().sum::<f32>().abs() < 1.0e-5);
            assert!((wheel_point(offsets) - point).length() < 1.0e-5);
            let brighter = offsets.map(|offset| offset + 0.2);
            assert!((wheel_point(brighter) - point).length() < 1.0e-5);
        }
        let [red, green, blue] = wheel_offsets(directions()[0]);
        assert!(red > 0.99 && green < 0.0 && blue < 0.0);
    }
}
