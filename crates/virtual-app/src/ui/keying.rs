//! What Keying Studio needs beyond the controls every effect package gets: a
//! color swatch, the screen color finder, the clean plate and a warning while a
//! matte is on show.

use virtual_graph::{PATCH_EFFECT_PREFIX, node_parameter};
use virtual_render::DeckPackageSlot;

use super::effect_body::EffectContext;
use super::{UiAction, buttons};
use crate::effect_places::EffectValues;

pub(crate) const PACKAGE: &str = "keying-studio";
/// The `method` that keys against a clean plate.
pub(crate) const CLEAN_PLATE: f32 = 4.0;
const COLOR: [&str; 3] = ["key-red", "key-green", "key-blue"];

/// Whether the deck shows something other than its finished key.
pub(super) fn shows_a_stage(slot: &DeckPackageSlot) -> bool {
    let shows = |id: &str| {
        slot.parameters
            .iter()
            .any(|value| value.id == id && value.value.round() != 0.0)
    };
    slot.active()
        && match &slot.patch {
            None => slot.package_id == PACKAGE && shows("view"),
            Some(patch) => patch.graph.nodes.iter().any(|node| {
                node.kind.strip_prefix(PATCH_EFFECT_PREFIX) == Some(PACKAGE)
                    && shows(&node_parameter(node.id, "view"))
            }),
        }
}

/// Puts the finder's answer to use. Returns what to tell the operator.
pub(crate) fn use_screen_color(values: &mut EffectValues<'_>, color: Option<[f32; 3]>) -> String {
    let Some(color) = color else {
        return "No screen color found along the picture's edges. Set it by hand.".to_owned();
    };
    for (id, value) in COLOR.into_iter().zip(color) {
        values.set(id, value);
    }
    if values
        .get("method")
        .is_some_and(|method| method.round() > 1.0)
    {
        values.set("method", 0.0);
    }
    String::new()
}

pub(super) fn draw(
    ui: &mut egui::Ui,
    values: &mut EffectValues<'_>,
    context: &EffectContext<'_>,
    actions: &mut Vec<UiAction>,
) {
    let place = values.place;
    let (key, name) = (place.key(), place.name());
    ui.horizontal_wrapped(|ui| {
        ui.weak("Screen color");
        let color = COLOR.map(|id| values.get(id).unwrap_or_default());
        let mut rgb = color.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            for (id, value) in COLOR.into_iter().zip(rgb) {
                values.set(id, f32::from(value) / 255.0);
            }
        }
        if buttons::midi_button(
            ui,
            &format!("{key}.keying.find"),
            &format!("{name} · Find screen color"),
            |ui| ui.button("Find screen color"),
        )
        .on_hover_text("Take the most common color along the picture's left, right and top edges")
        .clicked()
        {
            actions.push(UiAction::FindScreenColor(place));
        }
        if buttons::midi_button(
            ui,
            &format!("{key}.keying.plate"),
            &format!("{name} · Take clean plate"),
            |ui| ui.button("Take clean plate"),
        )
        .on_hover_text(
            "Empty the shot first. This keeps a still of the deck and keys everything that differs from it. The camera must not move afterwards.",
        )
        .clicked()
        {
            actions.push(UiAction::TakeCleanPlate(place));
        }
        if !context.note.is_empty() {
            ui.colored_label(context.palette.warning, context.note);
        }
    });
    if values.get("method").map(f32::round) == Some(CLEAN_PLATE) && context.files.picture.is_none()
    {
        ui.colored_label(
            context.palette.warning,
            "This key needs a clean plate. Take one, or choose a picture.",
        );
    }
    if values.get("view").is_some_and(|view| view.round() != 0.0) {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                context.palette.warning,
                "This deck shows a stage of the key, on Program too.",
            );
            if ui.button("Show the result").clicked() {
                values.set("view", 0.0);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect_places::EffectPlace;
    use virtual_media::DeckId;

    fn slot(values: &[(&str, f32)]) -> DeckPackageSlot {
        let mut slot = DeckPackageSlot {
            package_id: PACKAGE.to_owned(),
            ..DeckPackageSlot::default()
        };
        for (id, value) in values {
            view(&mut slot).set(id, *value);
        }
        slot
    }

    fn view(slot: &mut DeckPackageSlot) -> EffectValues<'_> {
        EffectValues {
            place: EffectPlace::Deck(DeckId::A),
            parameters: &mut slot.parameters,
        }
    }

    #[test]
    fn a_found_color_is_used_and_a_missing_one_is_reported() {
        let mut keyed = slot(&[("method", 2.0), ("key-red", 1.0), ("tolerance", 0.3)]);
        let mut values = view(&mut keyed);
        assert_eq!(use_screen_color(&mut values, Some([0.1, 0.6, 0.2])), "");
        assert_eq!(COLOR.map(|id| values.get(id).unwrap()), [0.1, 0.6, 0.2]);
        assert_eq!(values.get("method"), Some(0.0), "keys by color again");
        assert_eq!(values.get("tolerance"), Some(0.3));

        let before = keyed.clone();
        assert!(use_screen_color(&mut view(&mut keyed), None).contains("by hand"));
        assert_eq!(keyed, before);
    }

    #[test]
    fn only_a_visible_stage_is_warned_about() {
        assert!(shows_a_stage(&slot(&[("view", 1.0)])));
        assert!(!shows_a_stage(&slot(&[("view", 0.0)])));
        let mut bypassed = slot(&[("view", 1.0)]);
        bypassed.bypassed = true;
        assert!(!shows_a_stage(&bypassed));
    }

    #[test]
    fn a_stage_inside_a_patch_is_warned_about() {
        let mut patch = virtual_graph::DeckPatch::default();
        let node = patch.add("effect.keying-studio", [0.0; 2]).unwrap();
        let mut keyed = slot(&[]);
        keyed.package_id = virtual_render::PATCH_PACKAGE.to_owned();
        keyed.patch = Some(std::sync::Arc::new(patch));
        assert!(!shows_a_stage(&keyed));
        keyed.parameters.push(virtual_render::EffectParameterValue {
            id: node_parameter(node, "view"),
            value: 1.0,
        });
        assert!(shows_a_stage(&keyed));
    }
}
