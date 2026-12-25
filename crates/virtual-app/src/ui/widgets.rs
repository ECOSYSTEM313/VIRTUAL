//! Small shared pieces that give every workspace the same look: cards,
//! section titles, tabs, status dots and label-first parameter rows.

use super::theme::fonts::semibold;

/// A titled surface. Width follows the parent so cards line up in columns.
pub(super) fn card<R>(
    ui: &mut egui::Ui,
    heading: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let visuals = ui.visuals();
    egui::Frame::new()
        .fill(visuals.window_fill)
        .stroke(egui::Stroke::new(
            1.0,
            visuals.widgets.noninteractive.bg_stroke.color,
        ))
        .corner_radius(visuals.widgets.noninteractive.corner_radius)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // `Ui::columns` justifies its children, which would stretch every
            // button to the full width of the card.
            ui.vertical(|ui| {
                if !heading.is_empty() {
                    title(ui, heading);
                    ui.add_space(2.0);
                }
                add(ui)
            })
            .inner
        })
}

/// Section title: small, semibold and quiet.
pub(super) fn title(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let font = semibold(ui.ctx(), small(ui));
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .font(font)
            .extra_letter_spacing(0.4)
            .color(ui.visuals().weak_text_color()),
    )
}

fn small(ui: &egui::Ui) -> f32 {
    egui::TextStyle::Small.resolve(ui.style()).size
}

/// Emphasised text in the semibold face.
pub(super) fn strong(ui: &egui::Ui, text: impl Into<String>) -> egui::RichText {
    let size = egui::TextStyle::Button.resolve(ui.style()).size;
    egui::RichText::new(text).font(semibold(ui.ctx(), size))
}

/// A painted status lamp, optionally with its label.
pub(super) fn lamp(ui: &mut egui::Ui, color: egui::Color32, label: &str) -> egui::Response {
    let height = ui.text_style_height(&egui::TextStyle::Small);
    // Always one line reading dot then label, whatever the parent layout.
    let row = egui::Layout::left_to_right(egui::Align::Center);
    let width = 7.0 + 5.0 + text_width(ui, label);
    ui.allocate_ui_with_layout(egui::vec2(width, height), row, |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(7.0, height), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, color);
        ui.label(
            egui::RichText::new(label)
                .small()
                .color(ui.visuals().weak_text_color()),
        );
    })
    .response
}

fn text_width(ui: &egui::Ui, label: &str) -> f32 {
    let font = egui::TextStyle::Small.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(label.to_owned(), font, egui::Color32::WHITE)
        .size()
        .x
        .ceil()
}

/// A flat tab with an accent underline when selected.
pub(super) fn tab(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let visuals = ui.visuals();
    let color = if selected {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    let accent = visuals.hyperlink_color;
    let text = strong(ui, label).color(color);
    let response = ui.add(
        egui::Button::new(text)
            .frame(false)
            .min_size(egui::vec2(0.0, 26.0)),
    );
    ui.add_space(8.0);
    if selected {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(response.rect.left() + 2.0, response.rect.bottom() - 2.0),
                egui::pos2(response.rect.right() - 2.0, response.rect.bottom()),
            ),
            1.0,
            accent,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(response.rect.left() + 2.0, response.rect.bottom() - 2.0),
                egui::pos2(response.rect.right() - 2.0, response.rect.bottom()),
            ),
            1.0,
            accent.gamma_multiply(0.35),
        );
    }
    response
}

/// Room kept for a slider's numeric field.
const VALUE_WIDTH: f32 = 58.0;

/// `label  slider  value`, filling the row so columns of parameters align.
pub(super) fn slider_row(
    ui: &mut egui::Ui,
    label: &str,
    slider: egui::Slider<'_>,
) -> egui::Response {
    ui.horizontal(|ui| {
        let row = ui.available_width();
        let name = (row * 0.34).clamp(64.0, 132.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        label_cell(ui, label, name);
        ui.spacing_mut().slider_width = (row - name - VALUE_WIDTH - 12.0).max(48.0);
        ui.spacing_mut().interact_size.x = VALUE_WIDTH - 4.0;
        ui.spacing_mut().button_padding.x = 4.0;
        // Clamp edits only: otherwise egui writes the rounded value back every
        // time it draws, which reads as a hand on whatever is being faded or
        // modulated.
        ui.add(slider.max_decimals(3).clamping(egui::SliderClamping::Edits))
    })
    .inner
}

/// A slider whose value is one of a list of names. The name keeps to its own
/// column: a long one must not push the row, and its window, wider.
pub(super) fn named_slider_row(
    ui: &mut egui::Ui,
    label: &str,
    slider: egui::Slider<'_>,
    value: &str,
) -> egui::Response {
    ui.horizontal(|ui| {
        let row = ui.available_width();
        let name = (row * 0.34).clamp(64.0, 132.0);
        let shown = (row * 0.32).clamp(VALUE_WIDTH, 132.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        label_cell(ui, label, name);
        ui.spacing_mut().slider_width = (row - name - shown - 12.0).max(48.0);
        let response = ui.add(slider.show_value(false));
        label_cell(ui, value, shown);
        response
    })
    .inner
}

/// Height of an ordinary button at the current density and text size.
pub(super) fn button_height(ui: &egui::Ui) -> f32 {
    let text = ui.text_style_height(&egui::TextStyle::Button);
    let spacing = ui.spacing();
    (text + 2.0 * spacing.button_padding.y).max(spacing.interact_size.y)
}

/// A fixed-width, truncating label for the first column of a row.
pub(super) fn label_cell(ui: &mut egui::Ui, label: &str, width: f32) {
    let height = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.add(egui::Label::new(label).truncate());
        },
    );
}

/// Lay `count` equal columns out when they fit, or stack them when they don't.
pub(super) fn columns(
    ui: &mut egui::Ui,
    count: usize,
    min_width: f32,
    mut add: impl FnMut(&mut egui::Ui, usize),
) {
    let spacing = ui.spacing().item_spacing.x;
    let width = ui.available_width();
    let fits = (((width + spacing) / (min_width + spacing)) as usize).clamp(1, count);
    if fits == 1 {
        for index in 0..count {
            add(ui, index);
        }
        return;
    }
    ui.columns(fits, |columns| {
        for index in 0..count {
            add(&mut columns[index % fits], index);
        }
    });
}
