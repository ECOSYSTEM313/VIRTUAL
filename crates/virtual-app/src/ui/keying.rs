//! What Keying Studio needs beyond the controls every effect package gets: a
//! color swatch, the screen color finder and a warning while a matte is on
//! show.

use virtual_media::DeckId;
use virtual_render::{DeckPackageSlot, EffectParameterValue};

use super::theme::ThemePalette;
use super::{UiAction, buttons};

pub(crate) const PACKAGE: &str = "keying-studio";
const COLOR: [&str; 3] = ["key-red", "key-green", "key-blue"];

fn value(slot: &DeckPackageSlot, id: &str) -> Option<f32> {
    let parameter = slot.parameters.iter().find(|value| value.id == id)?;
    Some(parameter.value)
}

fn set(slot: &mut DeckPackageSlot, id: &str, value: f32) {
    match slot.parameters.iter_mut().find(|value| value.id == id) {
        Some(parameter) => parameter.value = value,
        None => slot.parameters.push(EffectParameterValue {
            id: id.to_owned(),
            value,
        }),
    }
}

/// Whether the deck shows something other than its finished key.
pub(super) fn shows_a_stage(slot: &DeckPackageSlot) -> bool {
    slot.package_id == PACKAGE
        && slot.active()
        && value(slot, "view").is_some_and(|view| view.round() != 0.0)
}

/// Puts the finder's answer to use. Returns what to tell the operator.
pub(crate) fn use_screen_color(slot: &mut DeckPackageSlot, color: Option<[f32; 3]>) -> String {
    if slot.package_id != PACKAGE {
        return String::new();
    }
    let Some(color) = color else {
        return "No screen color found along the picture's edges. Set it by hand.".to_owned();
    };
    for (id, value) in COLOR.into_iter().zip(color) {
        set(slot, id, value);
    }
    if value(slot, "method").is_some_and(|method| method.round() > 1.0) {
        set(slot, "method", 0.0);
    }
    String::new()
}

pub(super) fn draw(
    ui: &mut egui::Ui,
    id: DeckId,
    slot: &mut DeckPackageSlot,
    note: &str,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.weak("Screen color");
        let color = COLOR.map(|id| value(slot, id).unwrap_or_default());
        let mut rgb = color.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            for (id, value) in COLOR.into_iter().zip(rgb) {
                set(slot, id, f32::from(value) / 255.0);
            }
        }
        if buttons::midi_button(
            ui,
            &format!("deck.{}.keying.find", id.index()),
            &format!("Deck {} · Find screen color", id.label()),
            |ui| ui.button("Find screen color"),
        )
        .on_hover_text("Take the most common color along the picture's left, right and top edges")
        .clicked()
        {
            actions.push(UiAction::FindScreenColor(id));
        }
        if !note.is_empty() {
            ui.colored_label(palette.warning, note);
        }
    });
    if shows_a_stage(slot) {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                palette.warning,
                "This deck shows a stage of the key, on Program too.",
            );
            if ui.button("Show the result").clicked() {
                set(slot, "view", 0.0);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(values: &[(&str, f32)]) -> DeckPackageSlot {
        let mut slot = DeckPackageSlot {
            package_id: PACKAGE.to_owned(),
            ..DeckPackageSlot::default()
        };
        for (id, value) in values {
            set(&mut slot, id, *value);
        }
        slot
    }

    #[test]
    fn a_found_color_is_used_and_a_missing_one_is_reported() {
        let mut keyed = slot(&[("method", 2.0), ("key-red", 1.0), ("tolerance", 0.3)]);
        assert_eq!(use_screen_color(&mut keyed, Some([0.1, 0.6, 0.2])), "");
        assert_eq!(value(&keyed, "key-red"), Some(0.1));
        assert_eq!(value(&keyed, "key-green"), Some(0.6));
        assert_eq!(value(&keyed, "key-blue"), Some(0.2));
        assert_eq!(value(&keyed, "method"), Some(0.0), "keys by color again");
        assert_eq!(value(&keyed, "tolerance"), Some(0.3));

        let before = keyed.clone();
        assert!(use_screen_color(&mut keyed, None).contains("by hand"));
        assert_eq!(keyed, before);

        // The operator may have moved on before the answer came.
        let mut other = DeckPackageSlot::default();
        assert_eq!(use_screen_color(&mut other, Some([1.0; 3])), "");
        assert_eq!(other, DeckPackageSlot::default());
    }

    #[test]
    fn only_a_visible_stage_is_warned_about() {
        assert!(shows_a_stage(&slot(&[("view", 1.0)])));
        assert!(!shows_a_stage(&slot(&[("view", 0.0)])));
        let mut bypassed = slot(&[("view", 1.0)]);
        bypassed.bypassed = true;
        assert!(!shows_a_stage(&bypassed));
    }
}
