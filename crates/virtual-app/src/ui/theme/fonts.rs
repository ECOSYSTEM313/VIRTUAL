//! Interface typeface: Inter (SIL Open Font License, see
//! `assets/fonts/Inter-LICENSE.txt`), in a regular and a semibold weight.
//!
//! egui's bundled faces stay behind it as fallbacks for symbols Inter lacks.

use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontTweak, epaint::text::VariationCoords};

const INTER: &[u8] = include_bytes!("../../../assets/fonts/InterVariable.ttf");
const SEMIBOLD: &str = "semibold";

/// Install the typeface. Call before the context's first frame: egui applies
/// font changes at the start of the next one.
pub fn install(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(SEMIBOLD), true));
    let mut fonts = FontDefinitions::default();
    let fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (name, weight, family) in [
        ("inter", 440.0, FontFamily::Proportional),
        ("inter-semibold", 620.0, FontFamily::Name(SEMIBOLD.into())),
    ] {
        let data = FontData::from_static(INTER).tweak(FontTweak {
            coords: VariationCoords::new([(b"wght", weight)]),
            ..FontTweak::default()
        });
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        let mut faces = vec![name.to_owned()];
        faces.extend(fallbacks.iter().cloned());
        fonts.families.insert(family, faces);
    }
    // Timecode and values stay monospaced, but symbols come from Inter.
    if let Some(faces) = fonts.families.get_mut(&FontFamily::Monospace) {
        faces.push("inter".to_owned());
    }
    ctx.set_fonts(fonts);
}

/// The semibold face, or the regular one when [`install`] has not run: naming
/// a family egui does not know is a panic.
pub fn semibold(ctx: &egui::Context, size: f32) -> egui::FontId {
    let family = FontFamily::Name(SEMIBOLD.into());
    let installed = ctx.data(|data| data.get_temp(egui::Id::new(SEMIBOLD)) == Some(true));
    egui::FontId::new(
        size,
        if installed {
            family
        } else {
            FontFamily::Proportional
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every symbol the interface sources use must exist in the installed
    /// faces; a missing one draws as an empty box.
    #[test]
    fn every_symbol_in_the_interface_has_a_glyph() {
        fn sources(folder: &std::path::Path, text: &mut String) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    sources(&path, text);
                } else if path.extension().is_some_and(|kind| kind == "rs") {
                    text.push_str(&std::fs::read_to_string(path).unwrap());
                }
            }
        }
        let mut text = String::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut text,
        );
        let mut symbols: Vec<char> = text.chars().filter(|c| !c.is_ascii()).collect();
        symbols.sort_unstable();
        symbols.dedup();

        let ctx = egui::Context::default();
        install(&ctx);
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        // Monospace falls back to all of these faces, and `has_glyph` reports
        // any symbol sharing a face with the replacement glyph as missing, so
        // it cannot be asked directly.
        for font in [egui::FontId::proportional(13.0), semibold(&ctx, 13.0)] {
            let missing: String = symbols
                .iter()
                .filter(|symbol| !ctx.fonts_mut(|fonts| fonts.has_glyph(&font, **symbol)))
                .collect();
            assert_eq!(missing, "", "no glyph in {:?}", font.family);
        }
    }
}
