//! The Nodes workspace: a deck's effect as a patch wired by hand.

use std::collections::BTreeMap;
use std::sync::Arc;

use virtual_core::effect_parameter_key;
use virtual_graph::{
    DeckPatch, EffectFiles, NodeId, NodeInstance, PATCH_BELOW, PATCH_EFFECT_PREFIX, PATCH_IN,
    PATCH_OUTPUT, PATCH_PICTURE, PatchError, node_parameter, split_node_parameter,
};
use virtual_media::DeckId;
use virtual_render::{
    DeckPackageSlot, EffectDescriptor, EffectParameterValue, LayerBlendMode, PATCH_PACKAGE,
    PatchNodeSchema, patch_builtin_nodes, patch_node_schema,
};

use super::effect_body::{self, EffectContext};
use super::theme::{ThemePalette, fonts};
use super::{UiAction, UiState, widgets};
use crate::effect_places::{EffectPlace, EffectValues};

const NODE_WIDTH: f32 = 138.0;
const TITLE_HEIGHT: f32 = 24.0;
const ROW_HEIGHT: f32 = 18.0;
const PORT_RADIUS: f32 = 5.0;
const ZOOMS: std::ops::RangeInclusive<f32> = 0.35..=2.0;
const UNDO_STEPS: usize = 100;

#[derive(Default)]
struct Canvas {
    selected: Option<NodeId>,
    /// Canvas position at the window's top left corner, and scale.
    view: Option<(egui::Vec2, f32)>,
    /// The deck's effect as it was before each change of the wiring.
    undo: Vec<DeckPackageSlot>,
    redo: Vec<DeckPackageSlot>,
}

enum Gesture {
    /// A node on its way. It is put down where the pointer lets go, so the
    /// patch changes once.
    Move(NodeId, egui::Vec2),
    /// A wire from this node's result to wherever the pointer is.
    Wire(NodeId),
}

#[derive(Clone, Copy)]
pub(crate) enum NodeKey {
    Undo,
    Redo,
    Remove,
}

#[derive(Default)]
pub(crate) struct NodeEditor {
    canvases: [Canvas; 4],
    gesture: Option<Gesture>,
    /// Where on the canvas the add menu was opened.
    add_at: Option<egui::Pos2>,
    filter: String,
    /// Why the last edit was refused.
    refused: String,
    key: Option<NodeKey>,
    /// The node whose picture the panel shows, for the renderer.
    pub preview: Option<(usize, NodeId)>,
    pub preview_texture: Option<egui::TextureId>,
}

impl UiState {
    /// Undo, redo and delete in the Nodes workspace.
    pub(crate) fn node_key(
        &mut self,
        code: winit::keyboard::KeyCode,
        modifiers: winit::keyboard::ModifiersState,
    ) -> bool {
        use winit::keyboard::KeyCode;
        if self.workspace != super::Workspace::Nodes || self.show_mode {
            return false;
        }
        let command = modifiers.control_key() || modifiers.super_key();
        self.nodes.key = match code {
            KeyCode::KeyZ if command && modifiers.shift_key() => Some(NodeKey::Redo),
            KeyCode::KeyZ if command => Some(NodeKey::Undo),
            KeyCode::Delete | KeyCode::Backspace if modifiers.is_empty() => Some(NodeKey::Remove),
            _ => return false,
        };
        true
    }
}

fn patch_slot(patch: DeckPatch, parameters: Vec<EffectParameterValue>) -> DeckPackageSlot {
    DeckPackageSlot {
        package_id: PATCH_PACKAGE.to_owned(),
        parameters,
        patch: Some(Arc::new(patch)),
        ..DeckPackageSlot::default()
    }
}

/// A patch that looks the same as the single effect in `slot`: its settings,
/// files and modulation move to the effect's node.
pub(super) fn patch_of(slot: &DeckPackageSlot) -> DeckPackageSlot {
    if slot.patch.is_some() {
        return slot.clone();
    }
    let mut patch = DeckPatch::default();
    let mut result = DeckPackageSlot {
        bypassed: slot.bypassed,
        mix: slot.mix,
        ..patch_slot(patch.clone(), Vec::new())
    };
    if slot.package_id.is_empty() {
        return result;
    }
    let kind = format!("{PATCH_EFFECT_PREFIX}{}", slot.package_id);
    let Ok(node) = patch.add(&kind, [280.0, 120.0]) else {
        return result;
    };
    let _ = patch.insert_after(NodeId(1), node);
    if !slot.files.is_empty() {
        patch.files.insert(node, slot.files.clone());
    }
    result.modulation = slot.modulation;
    for parameter in &slot.parameters {
        let id = node_parameter(node, &parameter.id);
        let before = effect_parameter_key(&slot.package_id, &parameter.id);
        for route in &mut result.modulation {
            if route.parameter_key == before {
                route.parameter_key = effect_parameter_key(PATCH_PACKAGE, &id);
            }
        }
        result.parameters.push(EffectParameterValue {
            id,
            value: parameter.value,
        });
    }
    result.patch = Some(Arc::new(patch));
    result
}

/// Patches to start from. Each is built from nodes that are always there; the
/// key is left out where its package is not installed.
const TEMPLATES: [(&str, &str, Template); 5] = [
    (
        "Glow",
        "The picture's own light, softened and laid over it",
        glow,
    ),
    (
        "Picture in picture",
        "The picture made smaller over a soft copy of itself",
        inset,
    ),
    (
        "Key over soft layers",
        "The deck's subject keyed over a blurred view of the decks beneath",
        key_over_soft,
    ),
    (
        "Grade one area",
        "A color treatment inside a soft ellipse, the rest left alone",
        grade_area,
    ),
    (
        "Drifting reveal",
        "The picture appears through moving clouds",
        reveal,
    ),
];

type Template = fn(&mut Builder<'_>);

struct Builder<'a> {
    patch: DeckPatch,
    parameters: Vec<EffectParameterValue>,
    packages: &'a [EffectDescriptor],
}

impl Builder<'_> {
    /// A node with its settings, fed by the nodes named with their inputs.
    fn node(
        &mut self,
        kind: &str,
        position: [f32; 2],
        inputs: &[(&str, NodeId)],
        settings: &[(&str, f32)],
    ) -> NodeId {
        let id = self
            .patch
            .add(kind, position)
            .expect("a template is smaller than a patch can be");
        add_defaults(&mut self.parameters, id, kind, self.packages);
        for (setting, value) in settings {
            let name = node_parameter(id, setting);
            if let Some(parameter) = self.parameters.iter_mut().find(|p| p.id == name) {
                parameter.value = *value;
            }
        }
        for (port, source) in inputs {
            let wired = self.patch.connect(*source, id, port);
            debug_assert_eq!(wired, Ok(()));
        }
        id
    }

    fn finish(&mut self, result: NodeId, position: [f32; 2]) {
        let output = NodeId(2);
        let wired = self.patch.connect(result, output, PATCH_IN);
        debug_assert_eq!(wired, Ok(()));
        self.patch.positions.insert(output, position);
    }
}

const PICTURE: NodeId = NodeId(1);

fn mode(mode: LayerBlendMode) -> (&'static str, f32) {
    ("mode", mode.code() as f32)
}

fn glow(b: &mut Builder<'_>) {
    let bright = b.node(
        "patch.mask",
        [240.0, 220.0],
        &[(PATCH_IN, PICTURE), ("second", PICTURE)],
        &[("low", 0.45), ("high", 0.9)],
    );
    let soft = b.node(
        "patch.soften",
        [440.0, 220.0],
        &[(PATCH_IN, bright)],
        &[("radius", 32.0)],
    );
    let blend = b.node(
        "patch.blend",
        [640.0, 120.0],
        &[(PATCH_IN, PICTURE), ("second", soft)],
        &[mode(LayerBlendMode::Screen)],
    );
    b.finish(blend, [840.0, 120.0]);
}

fn inset(b: &mut Builder<'_>) {
    let soft = b.node(
        "patch.soften",
        [240.0, 60.0],
        &[(PATCH_IN, PICTURE)],
        &[("radius", 48.0)],
    );
    let small = b.node(
        "patch.transform",
        [240.0, 180.0],
        &[(PATCH_IN, PICTURE)],
        &[("scale", 0.6)],
    );
    let blend = b.node(
        "patch.blend",
        [440.0, 120.0],
        &[(PATCH_IN, soft), ("second", small)],
        &[],
    );
    b.finish(blend, [640.0, 120.0]);
}

fn key_over_soft(b: &mut Builder<'_>) {
    let below = b.node(PATCH_BELOW, [40.0, 260.0], &[], &[]);
    let soft = b.node(
        "patch.soften",
        [240.0, 260.0],
        &[(PATCH_IN, below)],
        &[("radius", 24.0)],
    );
    let kind = format!("{PATCH_EFFECT_PREFIX}{}", super::keying::PACKAGE);
    let subject = if patch_node_schema(&kind, b.packages).is_some() {
        b.node(&kind, [240.0, 100.0], &[(PATCH_IN, PICTURE)], &[])
    } else {
        PICTURE
    };
    let blend = b.node(
        "patch.blend",
        [440.0, 160.0],
        &[(PATCH_IN, soft), ("second", subject)],
        &[],
    );
    b.finish(blend, [640.0, 160.0]);
}

fn grade_area(b: &mut Builder<'_>) {
    let kind = format!("{PATCH_EFFECT_PREFIX}color-studio");
    let graded = if patch_node_schema(&kind, b.packages).is_some() {
        let settings = [("exposure", 0.6), ("saturation", 1.35)];
        b.node(&kind, [240.0, 180.0], &[(PATCH_IN, PICTURE)], &settings)
    } else {
        b.node("patch.soften", [240.0, 180.0], &[(PATCH_IN, PICTURE)], &[])
    };
    let shape = b.node(
        "patch.shape",
        [240.0, 300.0],
        &[],
        &[("shape", 1.0), ("softness", 0.4)],
    );
    let area = b.node(
        "patch.mask",
        [440.0, 220.0],
        &[(PATCH_IN, graded), ("second", shape)],
        &[],
    );
    let blend = b.node(
        "patch.blend",
        [640.0, 120.0],
        &[(PATCH_IN, PICTURE), ("second", area)],
        &[],
    );
    b.finish(blend, [840.0, 120.0]);
}

fn reveal(b: &mut Builder<'_>) {
    let clouds = b.node("patch.noise", [40.0, 260.0], &[], &[("contrast", 4.0)]);
    let mask = b.node(
        "patch.mask",
        [300.0, 120.0],
        &[(PATCH_IN, PICTURE), ("second", clouds)],
        &[],
    );
    b.finish(mask, [520.0, 120.0]);
}

fn template(index: usize, packages: &[EffectDescriptor]) -> DeckPackageSlot {
    let mut builder = Builder {
        patch: DeckPatch::default(),
        parameters: Vec::new(),
        packages,
    };
    TEMPLATES[index].2(&mut builder);
    patch_slot(builder.patch, builder.parameters)
}

/// Gives a new node the settings it starts with, so that controllers,
/// snapshots and cues know them from the first moment.
fn add_defaults(
    parameters: &mut Vec<EffectParameterValue>,
    node: NodeId,
    kind: &str,
    packages: &[EffectDescriptor],
) {
    if let Some(schema) = patch_node_schema(kind, packages) {
        let values = schema.parameters.iter();
        parameters.extend(values.map(|parameter| EffectParameterValue {
            id: node_parameter(node, &parameter.id),
            value: parameter.default,
        }));
    }
}

/// Settings of nodes that are gone go too.
fn prune(slot: &mut DeckPackageSlot) {
    let Some(patch) = &slot.patch else {
        return;
    };
    slot.parameters.retain(|parameter| {
        split_node_parameter(&parameter.id).is_some_and(|(node, _)| patch.node(node).is_some())
    });
}

/// Back to an earlier wiring. Settings changed since stay changed; those of
/// nodes that come back are what they were.
fn restore(slot: &mut DeckPackageSlot, before: DeckPackageSlot) {
    let same_kind = slot.patch.is_some() == before.patch.is_some();
    if !same_kind || before.patch.is_none() {
        *slot = before;
        return;
    }
    for parameter in before.parameters {
        if slot.parameters.iter().all(|p| p.id != parameter.id) {
            slot.parameters.push(parameter);
        }
    }
    slot.patch = before.patch;
    prune(slot);
}

impl Canvas {
    fn remember(&mut self, slot: &DeckPackageSlot) {
        self.undo.push(slot.clone());
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn travel(&mut self, slot: &mut DeckPackageSlot, forward: bool) {
        let (take, put) = if forward {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(before) = take.pop() {
            put.push(slot.clone());
            restore(slot, before);
        }
        self.keep_selection(slot);
    }

    fn keep_selection(&mut self, slot: &DeckPackageSlot) {
        let there = |id| slot.patch.as_ref().is_some_and(|p| p.node(id).is_some());
        self.selected = self.selected.filter(|id| there(*id));
    }

    /// Changes the patch as one step to undo, or not at all.
    fn edit<T>(
        &mut self,
        slot: &mut DeckPackageSlot,
        change: impl FnOnce(&mut DeckPatch, &mut Vec<EffectParameterValue>) -> Result<T, PatchError>,
    ) -> Result<T, PatchError> {
        let patch = slot.patch.as_ref().ok_or(PatchError::Missing)?;
        let mut patch = DeckPatch::clone(patch);
        let mut parameters = slot.parameters.clone();
        let result = change(&mut patch, &mut parameters)?;
        if slot.patch.as_deref() != Some(&patch) {
            self.remember(slot);
            slot.patch = Some(Arc::new(patch));
            slot.parameters = parameters;
            prune(slot);
            self.keep_selection(slot);
        }
        Ok(result)
    }

    /// A new node, in the wire behind the selected one if it takes a picture.
    fn add(
        &mut self,
        slot: &mut DeckPackageSlot,
        kind: &str,
        at: Option<egui::Pos2>,
        packages: &[EffectDescriptor],
    ) -> Result<(), PatchError> {
        let after = self.selected.filter(|_| at.is_none());
        let takes_picture = patch_node_schema(kind, packages)
            .is_some_and(|schema| schema.inputs.iter().any(|input| input.id == PATCH_IN));
        let id = self.edit(slot, |patch, parameters| {
            let after = after.map(|id| match patch.node(id) {
                // Nothing comes behind the output, so go before it.
                Some(node) if node.kind == PATCH_OUTPUT => patch.source(id, PATCH_IN),
                _ => Some(id),
            });
            let after = after.unwrap_or_else(|| {
                let output = patch.output().filter(|_| at.is_none())?;
                patch.source(output, PATCH_IN)
            });
            let position = match (at, after) {
                (Some(at), _) => [at.x, at.y],
                (None, Some(after)) => {
                    let [x, y] = position(patch, after);
                    [
                        x + NODE_WIDTH + 50.0,
                        y + if takes_picture { 0.0 } else { 110.0 },
                    ]
                }
                (None, None) => [240.0, 240.0],
            };
            let id = patch.add(kind, position)?;
            add_defaults(parameters, id, kind, packages);
            if takes_picture && let Some(after) = after {
                patch.insert_after(after, id)?;
                make_room(patch, id);
            }
            Ok(id)
        })?;
        self.selected = Some(id);
        Ok(())
    }
}

fn position(patch: &DeckPatch, node: NodeId) -> [f32; 2] {
    patch.positions.get(&node).copied().unwrap_or([0.0; 2])
}

/// Moves what lies in a new node's way, and everything it feeds, to the right.
fn make_room(patch: &mut DeckPatch, node: NodeId) {
    let [x, y] = position(patch, node);
    let blocked = patch.positions.iter().any(|(id, [other_x, other_y])| {
        *id != node && (other_x - x).abs() < NODE_WIDTH + 20.0 && (other_y - y).abs() < 70.0
    });
    if !blocked {
        return;
    }
    let ids: Vec<_> = patch.positions.keys().copied().collect();
    for id in ids {
        if id != node && patch.feeding(id).contains(&node) {
            patch.positions.entry(id).or_default()[0] += NODE_WIDTH + 50.0;
        }
    }
}

fn node_name(node: &NodeInstance, schema: Option<&PatchNodeSchema>) -> String {
    if !node.label.is_empty() {
        return node.label.clone();
    }
    schema.map_or_else(
        || {
            let kind = &node.kind;
            kind.strip_prefix(PATCH_EFFECT_PREFIX)
                .unwrap_or(kind)
                .to_owned()
        },
        |schema| schema.name.clone(),
    )
}

pub(super) fn draw_workspace(
    ui: &mut egui::Ui,
    state: &mut UiState,
    deck: DeckId,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) -> DeckId {
    let mut chosen = deck;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for id in DeckId::ALL {
            let runs = state.deck_packages[id.index()].patch.is_some();
            let label = format!("Deck {}{}", id.label(), if runs { " •" } else { "" });
            if widgets::tab(ui, id == deck, &label)
                .on_hover_text(if runs {
                    "Runs a node patch"
                } else {
                    "Runs no node patch"
                })
                .clicked()
            {
                chosen = id;
            }
        }
        ui.separator();
        draw_tools(ui, state, deck);
    });
    // The tools belong to the deck they were drawn for; a new choice shows in
    // the next frame.
    if state.deck_packages[deck.index()].patch.is_none() {
        state.nodes.preview = None;
        draw_beginning(ui, state, deck);
        return chosen;
    }
    apply_key(state, deck);
    let problem = &state.patch_problems[deck.index()];
    if let Some(problem) = problem {
        ui.colored_label(palette.danger, problem);
    }
    if !state.nodes.refused.is_empty() {
        ui.colored_label(palette.warning, &state.nodes.refused);
    }
    let width = (ui.available_width() * 0.36).clamp(230.0, 380.0);
    egui::Panel::right("node-inspector")
        .default_size(width)
        .size_range(200.0..=520.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin {
            left: 10,
            ..egui::Margin::ZERO
        }))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("node-inspector")
                .auto_shrink([false, false])
                .show(ui, |ui| draw_inspector(ui, state, deck, palette, actions));
        });
    draw_canvas(ui, state, deck, palette);
    chosen
}

fn apply_key(state: &mut UiState, deck: DeckId) {
    let editor = &mut state.nodes;
    let canvas = &mut editor.canvases[deck.index()];
    let slot = &mut state.deck_packages[deck.index()];
    match editor.key.take() {
        Some(NodeKey::Undo) => canvas.travel(slot, false),
        Some(NodeKey::Redo) => canvas.travel(slot, true),
        Some(NodeKey::Remove) => {
            if let Some(id) = canvas.selected {
                editor.refused = refusal(canvas.edit(slot, |patch, _| patch.remove(id)));
            }
        }
        None => {}
    }
}

fn refusal<T>(result: Result<T, PatchError>) -> String {
    result.err().map_or_else(String::new, |error| {
        let mut text = error.to_string();
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        text + "."
    })
}

fn draw_tools(ui: &mut egui::Ui, state: &mut UiState, deck: DeckId) {
    let editor = &mut state.nodes;
    let canvas = &mut editor.canvases[deck.index()];
    let slot = &mut state.deck_packages[deck.index()];
    let running = slot.patch.is_some();
    ui.add_enabled_ui(running, |ui| {
        ui.menu_button("Add node", |ui| {
            if let Some(kind) = add_menu(ui, &mut editor.filter, &state.deck_effect_packages) {
                editor.refused =
                    refusal(canvas.add(slot, &kind, None, &state.deck_effect_packages));
                ui.close();
            }
        })
        .response
        .on_hover_text(
            "Put a node behind the selected one. Right-click the canvas to put one anywhere.",
        );
    });
    ui.menu_button("Templates", |ui| {
        for (index, (name, hint, _)) in TEMPLATES.iter().enumerate() {
            if ui.button(*name).on_hover_text(*hint).clicked() {
                canvas.remember(slot);
                let (bypassed, mix) = (slot.bypassed, slot.mix);
                *slot = DeckPackageSlot {
                    bypassed,
                    mix,
                    ..template(index, &state.deck_effect_packages)
                };
                canvas.selected = None;
                canvas.view = None;
                ui.close();
            }
        }
    })
    .response
    .on_hover_text("Replace this deck's effect with a patch to start from. Undo brings it back.");
    if ui
        .add_enabled(!canvas.undo.is_empty(), egui::Button::new("Undo"))
        .on_hover_text("Undo the last change to the wiring (Cmd/Ctrl+Z)")
        .clicked()
    {
        canvas.travel(slot, false);
    }
    if ui
        .add_enabled(!canvas.redo.is_empty(), egui::Button::new("Redo"))
        .on_hover_text("Cmd/Ctrl+Shift+Z")
        .clicked()
    {
        canvas.travel(slot, true);
    }
    if running
        && ui
            .button("Show all")
            .on_hover_text("Fit every node into view")
            .clicked()
    {
        canvas.view = None;
    }
}

fn draw_beginning(ui: &mut egui::Ui, state: &mut UiState, deck: DeckId) {
    let slot = &mut state.deck_packages[deck.index()];
    let name = state
        .deck_effect_packages
        .iter()
        .find(|package| package.id == slot.package_id)
        .map(|package| package.name.as_str());
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(widgets::strong(
            ui,
            format!("Deck {} runs no node patch", deck.label()),
        ));
        ui.weak("A patch wires several effects, masks, blends and the layers beneath into one treatment of this deck.");
        ui.add_space(8.0);
        let label = match name {
            Some(name) => format!("Start from {name}"),
            None => "Start with the picture".to_owned(),
        };
        let mut start = None;
        if ui.button(label).clicked() {
            start = Some(patch_of(slot));
        }
        if let Some(shelved) = &state.shelved_patches[deck.index()]
            && ui.button("Bring back this deck's last patch").clicked()
        {
            start = Some(shelved.clone());
        }
        ui.add_space(8.0);
        ui.weak("or from a template");
        for (index, (name, hint, _)) in TEMPLATES.iter().enumerate() {
            if ui.button(*name).on_hover_text(*hint).clicked() {
                start = Some(template(index, &state.deck_effect_packages));
            }
        }
        if let Some(start) = start {
            let canvas = &mut state.nodes.canvases[deck.index()];
            canvas.remember(slot);
            canvas.view = None;
            canvas.selected = None;
            *slot = start;
        }
    });
}

/// Every kind of node there is. Returns the one chosen.
fn add_menu(
    ui: &mut egui::Ui,
    filter: &mut String,
    packages: &[EffectDescriptor],
) -> Option<String> {
    ui.set_min_width(220.0);
    ui.add(
        egui::TextEdit::singleline(filter)
            .hint_text("Search nodes")
            .desired_width(210.0),
    );
    let wanted = filter.trim().to_lowercase();
    let mut chosen = None;
    egui::ScrollArea::vertical()
        .max_height(360.0)
        .show(ui, |ui| {
            let mut entry = |ui: &mut egui::Ui, kind: &str, name: &str, hint: &str| {
                if !name.to_lowercase().contains(&wanted) && !hint.to_lowercase().contains(&wanted)
                {
                    return;
                }
                if ui.button(name).on_hover_text(hint).clicked() {
                    chosen = Some(kind.to_owned());
                }
            };
            widgets::title(ui, "Building blocks");
            for node in patch_builtin_nodes() {
                entry(ui, &node.kind, &node.name, &node.description);
            }
            widgets::title(ui, "Effects");
            for package in packages {
                let kind = format!("{PATCH_EFFECT_PREFIX}{}", package.id);
                entry(ui, &kind, &package.name, &package.description);
            }
        });
    if chosen.is_some() {
        filter.clear();
    }
    chosen
}

/// The settings of one node. `framed` puts them in a card under its name.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_node_settings(
    ui: &mut egui::Ui,
    deck: DeckId,
    patch: &DeckPatch,
    node: &NodeInstance,
    parameters: &mut Vec<EffectParameterValue>,
    packages: &[EffectDescriptor],
    context: &EffectContext<'_>,
    framed: bool,
    actions: &mut Vec<UiAction>,
) {
    let Some(schema) = patch_node_schema(&node.kind, packages) else {
        if !framed {
            ui.colored_label(
                context.palette.warning,
                "This effect is not installed here. The picture passes through.",
            );
        }
        return;
    };
    if framed && schema.parameters.is_empty() {
        return;
    }
    let mut body = |ui: &mut egui::Ui| {
        ui.push_id(("node", node.id.0), |ui| {
            let mut values = EffectValues {
                place: EffectPlace::Node(deck, node.id),
                parameters,
            };
            let none = EffectFiles::default();
            let context = EffectContext {
                files: patch.files.get(&node.id).unwrap_or(&none),
                ..*context
            };
            let package = node
                .kind
                .strip_prefix(PATCH_EFFECT_PREFIX)
                .and_then(|id| packages.iter().find(|package| package.id == id));
            // What the node adds to its package's own settings.
            let extra = schema.parameters.len() - package.map_or(0, |p| p.parameters.len());
            effect_body::parameters(
                ui,
                PATCH_PACKAGE,
                &schema.parameters[..extra],
                &[],
                &mut values,
                context.palette,
                actions,
            );
            if let Some(package) = package {
                effect_body::draw(ui, package, &mut values, &context, actions);
            }
        });
    };
    if framed {
        widgets::card(ui, &node_name(node, Some(&schema)), body);
    } else {
        body(ui);
    }
}

fn draw_inspector(
    ui: &mut egui::Ui,
    state: &mut UiState,
    deck: DeckId,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    let editor = &mut state.nodes;
    let canvas = &mut editor.canvases[deck.index()];
    let slot = &mut state.deck_packages[deck.index()];
    let Some(patch) = slot.patch.clone() else {
        return;
    };
    let Some(shown) = canvas.selected.or_else(|| patch.output()) else {
        return;
    };
    editor.preview = Some((deck.index(), shown));
    let Some(node) = patch.node(shown) else {
        return;
    };
    let schema = patch_node_schema(&node.kind, &state.deck_effect_packages);
    let [width, height] = state.composition_extent;
    let aspect = width as f32 / height.max(1) as f32;
    let size = egui::vec2(ui.available_width(), ui.available_width() / aspect);
    let (monitor, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(monitor, 3.0, egui::Color32::BLACK);
    if let Some(texture) = editor.preview_texture {
        egui::Image::new((texture, monitor.size())).paint_at(ui, monitor);
    }
    ui.painter().rect_stroke(
        monitor,
        3.0,
        egui::Stroke::new(1.0, palette.stroke),
        egui::StrokeKind::Inside,
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(widgets::strong(ui, node_name(node, schema.as_deref())));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if node.kind != PATCH_OUTPUT
                && ui
                    .button("Remove")
                    .on_hover_text("Take this node out and join its wires (Delete)")
                    .clicked()
            {
                editor.refused = refusal(canvas.edit(slot, |patch, _| patch.remove(shown)));
            }
        });
    });
    if let Some(schema) = &schema {
        ui.weak(&schema.description);
    }
    if node.kind != PATCH_OUTPUT {
        let mut label = node.label.clone();
        let edit = ui.add(
            egui::TextEdit::singleline(&mut label)
                .hint_text("Name of your own")
                .char_limit(40)
                .desired_width(f32::INFINITY),
        );
        // A name is one step to undo, however many letters it has.
        if edit.gained_focus() {
            canvas.remember(slot);
        }
        if edit.changed()
            && let Some(patch) = &mut slot.patch
        {
            let nodes = &mut Arc::make_mut(patch).graph.nodes;
            if let Some(node) = nodes.iter_mut().find(|node| node.id == shown) {
                node.label = label;
            }
        }
    } else {
        ui.horizontal(|ui| {
            ui.checkbox(&mut slot.bypassed, "Bypass");
            widgets::slider_row(ui, "Wet", egui::Slider::new(&mut slot.mix, 0.0..=1.0));
        });
        ui.weak("Select a node to see its picture and settings.");
    }
    ui.add_space(4.0);
    let context = EffectContext {
        files: &slot.files,
        file_states: &state.effect_files,
        note: &state.keying_notes[deck.index()],
        palette,
    };
    draw_node_settings(
        ui,
        deck,
        &patch,
        node,
        &mut slot.parameters,
        &state.deck_effect_packages,
        &context,
        false,
        actions,
    );
}

/// How the canvas lies in its window.
#[derive(Clone, Copy)]
struct View {
    window: egui::Rect,
    corner: egui::Vec2,
    zoom: f32,
}

impl View {
    fn to_window(self, point: egui::Pos2) -> egui::Pos2 {
        self.window.min + (point.to_vec2() - self.corner) * self.zoom
    }

    fn to_canvas(self, point: egui::Pos2) -> egui::Pos2 {
        ((point - self.window.min) / self.zoom + self.corner).to_pos2()
    }

    /// Everything in view, no larger than life.
    fn fit(window: egui::Rect, patch: &DeckPatch) -> (egui::Vec2, f32) {
        let mut bounds = egui::Rect::NOTHING;
        for node in &patch.graph.nodes {
            let min = egui::Pos2::from(position(patch, node.id));
            bounds.extend_with(min);
            bounds.extend_with(min + egui::vec2(NODE_WIDTH, 80.0));
        }
        let bounds = bounds.expand(30.0);
        let zoom = (window.size() / bounds.size())
            .min_elem()
            .clamp(*ZOOMS.start(), 1.0);
        (bounds.center().to_vec2() - window.size() / zoom / 2.0, zoom)
    }
}

struct NodeBox {
    id: NodeId,
    rect: egui::Rect,
    name: String,
    color: egui::Color32,
    installed: bool,
    inputs: Vec<(String, String, egui::Pos2)>,
    output: Option<egui::Pos2>,
}

fn node_boxes(
    patch: &DeckPatch,
    packages: &[EffectDescriptor],
    gesture: Option<&Gesture>,
    view: View,
    palette: ThemePalette,
    deck: DeckId,
) -> Vec<NodeBox> {
    patch
        .graph
        .nodes
        .iter()
        .map(|node| {
            let schema = patch_node_schema(&node.kind, packages);
            let mut at = egui::Pos2::from(position(patch, node.id));
            if let Some(Gesture::Move(moving, by)) = gesture
                && *moving == node.id
            {
                at += *by;
            }
            // A package that is not here has the wires it was saved with.
            let inputs: Vec<(String, String)> = match &schema {
                Some(schema) => schema
                    .inputs
                    .iter()
                    .map(|input| (input.id.to_owned(), input.label.clone()))
                    .collect(),
                None => patch
                    .graph
                    .edges
                    .iter()
                    .filter(|edge| edge.to.node == node.id)
                    .map(|edge| (edge.to.port.clone(), edge.to.port.clone()))
                    .collect(),
            };
            let height = TITLE_HEIGHT + inputs.len().max(1) as f32 * ROW_HEIGHT + 6.0;
            let rect = egui::Rect::from_min_size(
                view.to_window(at),
                egui::vec2(NODE_WIDTH, height) * view.zoom,
            );
            let row = |index: usize| (TITLE_HEIGHT + ROW_HEIGHT * (index as f32 + 0.5)) * view.zoom;
            NodeBox {
                id: node.id,
                rect,
                name: node_name(node, schema.as_deref()),
                color: match node.kind.as_str() {
                    PATCH_PICTURE | PATCH_OUTPUT | PATCH_BELOW => palette.deck_color(deck),
                    kind if kind.starts_with(PATCH_EFFECT_PREFIX) => palette.accent,
                    _ => palette.secondary,
                },
                installed: schema.is_some(),
                inputs: inputs
                    .into_iter()
                    .enumerate()
                    .map(|(index, (id, label))| {
                        let port = egui::pos2(rect.left(), rect.top() + row(index));
                        (id, label, port)
                    })
                    .collect(),
                output: (node.kind != PATCH_OUTPUT)
                    .then(|| egui::pos2(rect.right(), rect.top() + row(0))),
            }
        })
        .collect()
}

fn wire(from: egui::Pos2, to: egui::Pos2, stroke: egui::Stroke) -> egui::Shape {
    let reach = ((to.x - from.x).abs() * 0.5).clamp(24.0, 120.0);
    let bend = egui::vec2(reach, 0.0);
    egui::epaint::CubicBezierShape::from_points_stroke(
        [from, from + bend, to - bend, to],
        false,
        egui::Color32::TRANSPARENT,
        stroke,
    )
    .into()
}

/// The input a wire let go at `pointer` belongs to: the port itself, or any
/// free input of the node under it.
fn wire_target(
    boxes: &[NodeBox],
    patch: &DeckPatch,
    from: NodeId,
    pointer: egui::Pos2,
) -> Option<(NodeId, String)> {
    let ports = boxes
        .iter()
        .flat_map(|node| node.inputs.iter().map(move |input| (node.id, input)));
    let near = ports
        .map(|(node, (id, _, port))| (port.distance(pointer), node, id))
        .filter(|(distance, ..)| *distance < 16.0)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, node, id)) = near {
        return Some((node, id.clone()));
    }
    let node = boxes
        .iter()
        .rev()
        .find(|node| node.id != from && node.rect.contains(pointer))?;
    let free = node
        .inputs
        .iter()
        .find(|(id, ..)| patch.source(node.id, id).is_none());
    let (id, ..) = free.or_else(|| node.inputs.first())?;
    Some((node.id, id.clone()))
}

/// What the canvas's nodes and ports derive their ids from.
fn canvas_id(deck: DeckId) -> egui::Id {
    egui::Id::new(("node-canvas", deck.index()))
}

fn draw_canvas(ui: &mut egui::Ui, state: &mut UiState, deck: DeckId, palette: ThemePalette) {
    let window = ui.available_rect_before_wrap();
    if window.width() < 40.0 || window.height() < 40.0 {
        return;
    }
    let editor = &mut state.nodes;
    let canvas = &mut editor.canvases[deck.index()];
    let slot = &mut state.deck_packages[deck.index()];
    let packages = &state.deck_effect_packages;
    let Some(patch) = slot.patch.clone() else {
        return;
    };
    let background = ui.allocate_rect(window, egui::Sense::click_and_drag());
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(window).id_salt("nodes"));
    let ui = &mut ui;
    ui.set_clip_rect(window.intersect(ui.clip_rect()));

    let (mut corner, mut zoom) = canvas.view.unwrap_or_else(|| View::fit(window, &patch));
    if background.dragged() {
        corner -= background.drag_delta() / zoom;
    }
    if let Some(pointer) = ui.ctx().pointer_hover_pos()
        && window.contains(pointer)
        && ui.ctx().layer_id_at(pointer) == Some(ui.layer_id())
    {
        let (scroll, factor) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
        if factor != 1.0 {
            let next = (zoom * factor).clamp(*ZOOMS.start(), *ZOOMS.end());
            // The point under the pointer stays there.
            corner += (pointer - window.min) * (1.0 / zoom - 1.0 / next);
            zoom = next;
        } else {
            corner -= scroll / zoom;
        }
    }
    canvas.view = Some((corner, zoom));
    let view = View {
        window,
        corner,
        zoom,
    };
    draw_grid(ui, view, palette);

    if background.clicked() {
        canvas.selected = None;
    }
    if background.secondary_clicked() {
        editor.add_at = background
            .interact_pointer_pos()
            .map(|pointer| view.to_canvas(pointer));
    }
    let mut chosen = None;
    background.context_menu(|ui| {
        widgets::title(ui, "Add node");
        chosen = add_menu(ui, &mut editor.filter, packages);
        if chosen.is_some() {
            ui.close();
        }
    });
    if let Some(kind) = chosen {
        editor.refused = refusal(canvas.add(slot, &kind, editor.add_at, packages));
        return;
    }

    let boxes = node_boxes(
        &patch,
        packages,
        editor.gesture.as_ref(),
        view,
        palette,
        deck,
    );
    let live = patch
        .output()
        .map(|output| patch.feeding(output))
        .unwrap_or_default();

    // What the pointer does to nodes and ports. Ports lie over their node.
    let mut edit: Option<Result<(), PatchError>> = None;
    let salt = canvas_id(deck);
    for node in &boxes {
        let sense = egui::Sense::click_and_drag();
        let hit = ui.interact(node.rect, salt.with(node.id.0), sense);
        if hit.clicked() || hit.drag_started() || hit.secondary_clicked() {
            canvas.selected = Some(node.id);
        }
        if hit.dragged() {
            let before = match editor.gesture {
                Some(Gesture::Move(id, by)) if id == node.id => by,
                _ => egui::Vec2::ZERO,
            };
            editor.gesture = Some(Gesture::Move(node.id, before + hit.drag_delta() / zoom));
        }
        if hit.drag_stopped()
            && let Some(Gesture::Move(id, by)) = editor.gesture
            && id == node.id
        {
            editor.gesture = None;
            edit = Some(canvas.edit(slot, |patch, _| {
                let [x, y] = position(patch, id);
                patch.positions.insert(id, [x + by.x, y + by.y]);
                Ok(())
            }));
        }
        hit.context_menu(|ui| {
            let removable = patch.output() != Some(node.id);
            if ui
                .add_enabled(removable, egui::Button::new("Remove"))
                .clicked()
            {
                edit = Some(canvas.edit(slot, |patch, _| patch.remove(node.id)));
                ui.close();
            }
            if ui
                .add_enabled(removable, egui::Button::new("Duplicate"))
                .on_hover_text("A second node with the same settings, not wired yet")
                .clicked()
            {
                edit = Some(duplicate(canvas, slot, node.id));
                ui.close();
            }
            if ui.button("Cut its wires").clicked() {
                edit = Some(canvas.edit(slot, |patch, _| {
                    patch
                        .graph
                        .edges
                        .retain(|edge| edge.from.node != node.id && edge.to.node != node.id);
                    Ok(())
                }));
                ui.close();
            }
        });
    }
    let grab = |port: egui::Pos2| egui::Rect::from_center_size(port, egui::Vec2::splat(16.0));
    for node in &boxes {
        if let Some(port) = node.output {
            let id = salt.with((node.id.0, "out"));
            let hit = ui
                .interact(grab(port), id, egui::Sense::drag())
                .on_hover_text("Drag to an input");
            if hit.drag_started() {
                editor.gesture = Some(Gesture::Wire(node.id));
            }
        }
        for (input, label, port) in &node.inputs {
            let id = salt.with((node.id.0, input.as_str()));
            let hit = ui
                .interact(grab(*port), id, egui::Sense::drag())
                .on_hover_text(format!("{label}. Drag its wire away to disconnect it."));
            // Picking up a wire at its end takes it off.
            if hit.drag_started()
                && let Some(source) = patch.source(node.id, input)
            {
                edit = Some(canvas.edit(slot, |patch, _| {
                    patch.disconnect(node.id, input);
                    Ok(())
                }));
                editor.gesture = Some(Gesture::Wire(source));
            }
        }
    }
    let pointer = ui.ctx().pointer_latest_pos();
    let mut loose = None;
    if let Some(Gesture::Wire(from)) = editor.gesture {
        let target = pointer.and_then(|pointer| wire_target(&boxes, &patch, from, pointer));
        if ui.input(|input| input.pointer.any_down()) {
            loose = pointer.map(|pointer| (from, pointer, target));
        } else {
            editor.gesture = None;
            if let Some((node, port)) = target {
                edit = Some(canvas.edit(slot, |patch, _| patch.connect(from, node, &port)));
            }
        }
    }
    if let Some(edit) = edit {
        editor.refused = refusal(edit);
    }

    let painter = ui.painter();
    let ends: BTreeMap<_, _> = boxes.iter().map(|node| (node.id, node)).collect();
    for edge in &patch.graph.edges {
        let (Some(from), Some(to)) = (ends.get(&edge.from.node), ends.get(&edge.to.node)) else {
            continue;
        };
        let input = to.inputs.iter().find(|(id, ..)| *id == edge.to.port);
        if let (Some(start), Some((_, _, end))) = (from.output, input) {
            let color = if live.contains(&edge.to.node) {
                from.color
            } else {
                palette.idle
            };
            painter.add(wire(
                start,
                *end,
                egui::Stroke::new(2.0 * zoom.max(0.7), color),
            ));
        }
    }
    for node in &boxes {
        draw_node(
            painter,
            node,
            canvas.selected == Some(node.id),
            live.contains(&node.id),
            &patch,
            zoom,
            palette,
        );
    }
    if let Some((from, pointer, target)) = loose
        && let Some(start) = ends.get(&from).and_then(|node| node.output)
    {
        let end = target
            .and_then(|(node, port)| {
                let inputs = &ends.get(&node)?.inputs;
                inputs
                    .iter()
                    .find(|(id, ..)| *id == port)
                    .map(|input| input.2)
            })
            .unwrap_or(pointer);
        painter.add(wire(
            start,
            end,
            egui::Stroke::new(2.0, palette.strong_text),
        ));
    }
}

fn duplicate(
    canvas: &mut Canvas,
    slot: &mut DeckPackageSlot,
    of: NodeId,
) -> Result<(), PatchError> {
    let id = canvas.edit(slot, |patch, parameters| {
        let node = patch.node(of).ok_or(PatchError::Missing)?;
        let (kind, label) = (node.kind.clone(), node.label.clone());
        let [x, y] = position(patch, of);
        let id = patch.add(&kind, [x + 24.0, y + 90.0])?;
        if let Some(node) = patch.graph.nodes.iter_mut().find(|node| node.id == id) {
            node.label = label;
        }
        if let Some(files) = patch.files.get(&of).cloned() {
            patch.files.insert(id, files);
        }
        let copies: Vec<_> = parameters
            .iter()
            .filter_map(|parameter| {
                let (node, name) = split_node_parameter(&parameter.id)?;
                (node == of).then(|| EffectParameterValue {
                    id: node_parameter(id, name),
                    value: parameter.value,
                })
            })
            .collect();
        parameters.extend(copies);
        Ok(id)
    })?;
    canvas.selected = Some(id);
    Ok(())
}

fn draw_grid(ui: &egui::Ui, view: View, palette: ThemePalette) {
    let painter = ui.painter();
    painter.rect_filled(view.window, 4.0, palette.extreme);
    let step = 40.0 * view.zoom;
    let color = palette.stroke.gamma_multiply(0.35);
    let offset = |corner: f32| (-corner * view.zoom).rem_euclid(step);
    let mut x = view.window.left() + offset(view.corner.x);
    while x < view.window.right() {
        let mut y = view.window.top() + offset(view.corner.y);
        while y < view.window.bottom() {
            painter.circle_filled(egui::pos2(x, y), 1.0, color);
            y += step;
        }
        x += step;
    }
}

fn draw_node(
    painter: &egui::Painter,
    node: &NodeBox,
    selected: bool,
    live: bool,
    patch: &DeckPatch,
    zoom: f32,
    palette: ThemePalette,
) {
    let fade = if live { 1.0 } else { 0.55 };
    let rounding = 5.0 * zoom;
    painter.rect_filled(node.rect, rounding, palette.surface);
    let title = egui::Rect::from_min_size(
        node.rect.min,
        egui::vec2(node.rect.width(), TITLE_HEIGHT * zoom),
    );
    painter.rect_filled(
        title,
        egui::CornerRadius {
            nw: rounding as u8,
            ne: rounding as u8,
            sw: 0,
            se: 0,
        },
        palette.surface_tint(node.color, 0.35 * fade),
    );
    let text = |at: egui::Pos2, words: &str, font: egui::FontId, color: egui::Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(words.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(node.rect.width() - 18.0 * zoom);
        let galley = painter.layout_job(job);
        let at = at - egui::vec2(0.0, galley.size().y / 2.0);
        painter.galley(at, galley, color);
    };
    text(
        egui::pos2(title.left() + 9.0 * zoom, title.center().y),
        &node.name,
        fonts::semibold(painter.ctx(), 12.0 * zoom),
        if node.installed {
            palette.strong_text.gamma_multiply(fade)
        } else {
            palette.warning
        },
    );
    let (edge, width) = if selected {
        (palette.strong_text, 2.0)
    } else {
        (node.color.gamma_multiply(fade * 0.8), 1.0)
    };
    painter.rect_stroke(
        node.rect,
        rounding,
        egui::Stroke::new(width, edge),
        egui::StrokeKind::Outside,
    );
    let ring = egui::Stroke::new(1.5, palette.background);
    let radius = PORT_RADIUS * zoom.max(0.7);
    for (id, label, port) in &node.inputs {
        let wired = patch.source(node.id, id).is_some();
        let fill = if wired { node.color } else { palette.control };
        painter.circle(*port, radius, fill, ring);
        text(
            *port + egui::vec2(9.0 * zoom, 0.0),
            label,
            egui::FontId::proportional(11.0 * zoom),
            palette.muted_text.gamma_multiply(fade),
        );
    }
    if let Some(port) = node.output {
        painter.circle(port, radius, node.color, ring);
    }
    if !live {
        painter.text(
            egui::pos2(
                node.rect.right() - 8.0 * zoom,
                node.rect.bottom() - 9.0 * zoom,
            ),
            egui::Align2::RIGHT_CENTER,
            "not used",
            egui::FontId::proportional(10.0 * zoom),
            palette.muted_text,
        );
    }
}

/// Where a node, or with a port that port, was last drawn.
#[cfg(test)]
pub(super) fn drawn_at(
    ctx: &egui::Context,
    deck: DeckId,
    node: NodeId,
    port: Option<&str>,
) -> egui::Pos2 {
    let id = match port {
        Some(port) => canvas_id(deck).with((node.0, port)),
        None => canvas_id(deck).with(node.0),
    };
    ctx.read_response(id).unwrap().rect.center()
}

/// A patch for screen tests.
#[cfg(test)]
pub(super) fn show_example(state: &mut UiState) {
    state.deck_packages[0] = template(3, &state.deck_effect_packages);
    state.nodes.canvases[0].selected = Some(NodeId(3));
}

#[cfg(test)]
mod tests {
    use super::*;
    use virtual_render::DeckPackageModulationRoute;

    fn packages() -> Vec<EffectDescriptor> {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let roots = crate::effects::effect_resource_roots(&root);
        let registry = crate::effects::discover_effect_registry(&roots);
        crate::effects::partition_effect_packages(registry.effects).1
    }

    fn patch(slot: &DeckPackageSlot) -> &DeckPatch {
        slot.patch.as_deref().unwrap()
    }

    #[test]
    fn a_single_effect_becomes_a_patch_with_all_it_had() {
        let mut slot = DeckPackageSlot {
            package_id: "color-studio".to_owned(),
            mix: 0.4,
            parameters: vec![EffectParameterValue {
                id: "exposure".to_owned(),
                value: 1.5,
            }],
            files: EffectFiles {
                lut: Some("night.cube".into()),
                ..EffectFiles::default()
            },
            ..DeckPackageSlot::default()
        };
        slot.modulation[2] = DeckPackageModulationRoute {
            enabled: true,
            source: 3,
            parameter_key: effect_parameter_key("color-studio", "exposure"),
            amount: 0.7,
        };
        let turned = patch_of(&slot);
        patch(&turned).validate().unwrap();
        let node = patch(&turned).source(NodeId(2), PATCH_IN).unwrap();
        assert_eq!(turned.mix, 0.4);
        assert_eq!(turned.parameters[0].id, node_parameter(node, "exposure"));
        assert_eq!(turned.parameters[0].value, 1.5);
        assert_eq!(patch(&turned).files[&node], slot.files);
        assert_eq!(
            turned.modulation[2].parameter_key,
            effect_parameter_key(PATCH_PACKAGE, &node_parameter(node, "exposure"))
        );
        assert_eq!(patch_of(&turned), turned, "a patch stays what it is");
    }

    #[test]
    fn templates_are_whole_and_everything_in_them_is_used() {
        let packages = packages();
        for available in [&packages[..], &[]] {
            for (index, (name, ..)) in TEMPLATES.iter().enumerate() {
                let slot = template(index, available);
                let patch = patch(&slot);
                patch.validate().unwrap();
                let live = patch.feeding(patch.output().unwrap());
                assert_eq!(live.len(), patch.graph.nodes.len(), "{name}");
                for node in &patch.graph.nodes {
                    let schema = patch_node_schema(&node.kind, available).unwrap();
                    for edge in patch.graph.edges.iter().filter(|e| e.to.node == node.id) {
                        let known = schema.inputs.iter().any(|input| input.id == edge.to.port);
                        assert!(known, "{name}: {} has no {}", node.kind, edge.to.port);
                    }
                }
            }
        }
    }

    #[test]
    fn template_settings_exist() {
        let packages = packages();
        let area = template(3, &packages);
        let set = |id: &str, value| {
            let mut parameters = area.parameters.iter();
            parameters.any(|parameter| parameter.id.ends_with(id) && parameter.value == value)
        };
        assert!(set("-exposure", 0.6) && set("-saturation", 1.35) && set("-softness", 0.4));
    }

    #[test]
    fn nodes_join_behind_the_selected_one_and_undo_returns_their_settings() {
        let packages = packages();
        let mut canvas = Canvas::default();
        let mut slot = patch_of(&DeckPackageSlot::default());
        canvas
            .add(&mut slot, "patch.soften", None, &packages)
            .unwrap();
        let soften = canvas.selected.unwrap();
        assert_eq!(patch(&slot).source(NodeId(2), PATCH_IN), Some(soften));
        canvas
            .add(&mut slot, "effect.color-studio", None, &packages)
            .unwrap();
        let color = canvas.selected.unwrap();
        assert_eq!(patch(&slot).source(color, PATCH_IN), Some(soften));

        // Another picture is only put on the canvas.
        canvas
            .add(&mut slot, "patch.noise", None, &packages)
            .unwrap();
        assert_eq!(patch(&slot).source(NodeId(2), PATCH_IN), Some(color));

        let radius = node_parameter(soften, "radius");
        let value = |slot: &DeckPackageSlot, id: &str| {
            let mut parameters = slot.parameters.iter();
            parameters.find(|p| p.id == id).map(|p| p.value)
        };
        let set = |slot: &mut DeckPackageSlot, id: &str, value| {
            let mut parameters = slot.parameters.iter_mut();
            parameters.find(|p| p.id == id).unwrap().value = value;
        };
        set(&mut slot, &radius, 33.0);
        canvas
            .edit(&mut slot, |patch, _| patch.remove(soften))
            .unwrap();
        assert_eq!(value(&slot, &radius), None);
        let exposure = node_parameter(color, "exposure");
        set(&mut slot, &exposure, 2.0);
        canvas.travel(&mut slot, false);
        assert_eq!(value(&slot, &radius), Some(33.0));
        assert_eq!(value(&slot, &exposure), Some(2.0), "not the wiring's");
        assert_eq!(patch(&slot).source(color, PATCH_IN), Some(soften));
        canvas.travel(&mut slot, true);
        assert!(patch(&slot).node(soften).is_none());
        for _ in 0..4 {
            canvas.travel(&mut slot, false);
        }
        assert_eq!(patch(&slot), &DeckPatch::default());
    }

    #[test]
    fn a_refused_edit_changes_nothing_and_says_why() {
        let mut canvas = Canvas::default();
        let mut slot = template(0, &[]);
        let before = slot.clone();
        let result = canvas.edit(&mut slot, |patch, _| {
            let blend = patch.source(NodeId(2), PATCH_IN).unwrap();
            let soft = patch.source(blend, "second").unwrap();
            patch.connect(blend, soft, PATCH_IN)
        });
        assert_eq!(
            refusal(result),
            "That wire would feed a node its own result."
        );
        assert_eq!(slot, before);
        assert!(canvas.undo.is_empty());
    }

    #[test]
    fn duplicates_have_settings_of_their_own() {
        let mut canvas = Canvas::default();
        let mut slot = template(0, &[]);
        let count = slot.parameters.len();
        duplicate(&mut canvas, &mut slot, NodeId(4)).unwrap();
        let copy = canvas.selected.unwrap();
        assert_eq!(slot.parameters.len(), count + 1);
        let last = slot.parameters.last().unwrap();
        assert_eq!(last.id, node_parameter(copy, "radius"));
        assert_eq!(last.value, 32.0);
        assert!(patch(&slot).source(copy, PATCH_IN).is_none());
    }
}
