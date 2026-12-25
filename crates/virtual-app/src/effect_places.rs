//! Where an effect runs, and what is done to it from outside its panel:
//! choosing its files, taking its clean plate, finding its screen color.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use virtual_core::{ControlTarget, effect_parameter_key};
use virtual_graph::{EffectFiles, NodeId, PATCH_EFFECT_PREFIX, node_parameter};
use virtual_media::{DeckId, DeckState};
use virtual_render::{
    CleanPlateTaker, EffectFileKind, EffectFileStatus, EffectParameterValue, PATCH_PACKAGE,
};
use virtual_session::CommandOrigin;

use super::State;
use crate::structural::StructuralSnapshot;
use crate::ui::{UiState, keying};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EffectPlace {
    Deck(DeckId),
    /// A node of a deck's patch.
    Node(DeckId, NodeId),
    Master(usize),
}

impl EffectPlace {
    pub fn deck(self) -> Option<DeckId> {
        match self {
            Self::Deck(deck) | Self::Node(deck, _) => Some(deck),
            Self::Master(_) => None,
        }
    }

    /// What a setting of the effect is called among its slot's.
    pub fn parameter_id(self, id: &str) -> String {
        match self {
            Self::Node(_, node) => node_parameter(node, id),
            _ => id.to_owned(),
        }
    }

    /// What controllers call a setting of the effect.
    pub fn control(self, package: &str, id: &str) -> ControlTarget {
        match self {
            Self::Deck(deck) => ControlTarget::DeckEffectParameter {
                deck: deck.index() as u8,
                parameter_key: effect_parameter_key(package, id),
            },
            Self::Node(deck, _) => ControlTarget::DeckEffectParameter {
                deck: deck.index() as u8,
                parameter_key: effect_parameter_key(PATCH_PACKAGE, &self.parameter_id(id)),
            },
            Self::Master(slot) => ControlTarget::MasterEffectParameter {
                slot: slot as u8,
                parameter_key: effect_parameter_key(package, id),
            },
        }
    }

    /// Stem of its buttons' keys. Never renamed: controllers are mapped to it.
    pub fn key(self) -> String {
        match self {
            Self::Deck(deck) => format!("deck.{}", deck.index()),
            Self::Node(deck, node) => format!("deck.{}.node.{}", deck.index(), node.0),
            Self::Master(slot) => format!("master.slot.{slot}"),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Deck(deck) => format!("Deck {}", deck.label()),
            Self::Node(deck, node) => format!("Deck {} · Node {}", deck.label(), node.0),
            Self::Master(slot) => format!("Master slot {}", slot + 1),
        }
    }
}

/// An effect's settings, whichever slot they are kept in.
pub(crate) struct EffectValues<'a> {
    pub place: EffectPlace,
    pub parameters: &'a mut Vec<EffectParameterValue>,
}

impl EffectValues<'_> {
    pub fn get(&self, id: &str) -> Option<f32> {
        let id = self.place.parameter_id(id);
        let parameter = self.parameters.iter().find(|value| value.id == id)?;
        Some(parameter.value)
    }

    /// The setting itself, there from now on if it was not.
    pub fn entry(&mut self, id: &str, default: f32) -> &mut f32 {
        let id = self.place.parameter_id(id);
        let index = self
            .parameters
            .iter()
            .position(|value| value.id == id)
            .unwrap_or_else(|| {
                self.parameters
                    .push(EffectParameterValue { id, value: default });
                self.parameters.len() - 1
            });
        &mut self.parameters[index].value
    }

    pub fn set(&mut self, id: &str, value: f32) {
        *self.entry(id, value) = value;
    }
}

/// How the files that effects read are doing.
pub(crate) type FileStates = Vec<(EffectFileKind, PathBuf, EffectFileStatus)>;

impl UiState {
    /// The package that runs at a place.
    pub(crate) fn effect_at(&self, place: EffectPlace) -> Option<&str> {
        match place {
            EffectPlace::Deck(deck) => Some(&self.deck_packages[deck.index()].package_id),
            EffectPlace::Node(deck, node) => self.deck_packages[deck.index()]
                .patch
                .as_ref()?
                .node(node)?
                .kind
                .strip_prefix(PATCH_EFFECT_PREFIX),
            EffectPlace::Master(slot) => Some(&self.master_effects.slots.get(slot)?.package_id),
        }
    }

    pub(crate) fn effect_values(&mut self, place: EffectPlace) -> Option<EffectValues<'_>> {
        let parameters = match place {
            EffectPlace::Deck(deck) | EffectPlace::Node(deck, _) => {
                &mut self.deck_packages[deck.index()].parameters
            }
            EffectPlace::Master(slot) => &mut self.master_effects.slots.get_mut(slot)?.parameters,
        };
        Some(EffectValues { place, parameters })
    }

    pub(crate) fn set_effect_file(
        &mut self,
        place: EffectPlace,
        kind: EffectFileKind,
        path: Option<PathBuf>,
    ) {
        let put = |files: &mut EffectFiles| match kind {
            EffectFileKind::Picture => files.picture = path,
            EffectFileKind::Lut => files.lut = path,
        };
        match place {
            EffectPlace::Deck(deck) => put(&mut self.deck_packages[deck.index()].files),
            EffectPlace::Master(slot) => {
                if let Some(slot) = self.master_effects.slots.get_mut(slot) {
                    put(&mut slot.files);
                }
            }
            EffectPlace::Node(deck, node) => {
                let Some(patch) = &mut self.deck_packages[deck.index()].patch else {
                    return;
                };
                if patch.node(node).is_none() {
                    return;
                }
                let patch = Arc::make_mut(patch);
                let files = patch.files.entry(node).or_default();
                put(files);
                if files.is_empty() {
                    patch.files.remove(&node);
                }
            }
        }
    }

    /// Puts a finished clean plate to use. Returns what to tell the operator.
    fn use_clean_plate(&mut self, place: EffectPlace, plate: Result<PathBuf, String>) -> String {
        // The operator may have moved on before it was written.
        if self.effect_at(place) != Some(keying::PACKAGE) {
            return String::new();
        }
        match plate {
            Ok(path) => {
                self.set_effect_file(place, EffectFileKind::Picture, Some(path));
                if let Some(mut values) = self.effect_values(place) {
                    values.set("method", keying::CLEAN_PLATE);
                }
                String::new()
            }
            Err(error) => format!("The clean plate was not saved: {error}"),
        }
    }

    /// Files that running effects want and cannot read, with the reason.
    pub(crate) fn unread_effect_files(&self) -> Vec<String> {
        self.effect_files
            .iter()
            .filter_map(|(_, path, status)| match status {
                EffectFileStatus::Failed(error) => Some(format!("{}: {error}", path.display())),
                _ => None,
            })
            .collect()
    }
}

/// A clean plate on its way from the deck to its file.
pub(crate) enum PlateJob {
    Taking(EffectPlace, Box<CleanPlateTaker>),
    Writing(EffectPlace, Receiver<Result<PathBuf, String>>),
}

impl State {
    /// Change what the operator could have changed by hand, and journal it
    /// the same way.
    pub(crate) fn change_structure<T>(
        &mut self,
        now: Instant,
        change: impl FnOnce(&mut UiState) -> T,
    ) -> T {
        let before = StructuralSnapshot::capture(&self.ui, &self.mixer);
        let result = change(&mut self.ui);
        let after = StructuralSnapshot::capture(&self.ui, &self.mixer);
        before.apply(&mut self.ui, &mut self.mixer);
        for command in before.commands_to(&after) {
            self.record_show_operation(CommandOrigin::Operator, now, command);
        }
        after.apply(&mut self.ui, &mut self.mixer);
        result
    }

    pub(crate) fn choose_effect_file(
        &mut self,
        place: EffectPlace,
        kind: EffectFileKind,
        now: Instant,
    ) {
        let dialog = match kind {
            EffectFileKind::Picture => rfd::FileDialog::new().add_filter(
                "Still pictures",
                &["png", "jpg", "jpeg", "tif", "tiff", "webp", "bmp", "exr"],
            ),
            EffectFileKind::Lut => rfd::FileDialog::new().add_filter("Lookup tables", &["cube"]),
        };
        if let Some(path) = dialog.pick_file() {
            self.change_structure(now, |ui| ui.set_effect_file(place, kind, Some(path)));
        }
    }

    pub(crate) fn take_clean_plate(&mut self, place: EffectPlace) {
        let Some(deck) = place.deck() else {
            return;
        };
        let note = &mut self.ui.keying_notes[deck.index()];
        if self.plate_job.is_some() {
            *note = "Another clean plate is being taken.".to_owned();
        } else if matches!(
            self.mixer.deck(deck).state,
            DeckState::Empty | DeckState::Loading { .. } | DeckState::Error { .. }
        ) {
            *note = "This deck has no picture to take a clean plate from.".to_owned();
        } else {
            *note = "Taking the clean plate…".to_owned();
            let taker =
                CleanPlateTaker::new(&self.gpu.device, self.ui.composition_extent, deck.index());
            self.plate_job = Some(PlateJob::Taking(place, Box::new(taker)));
        }
    }

    /// Draws on its own, so it has to run before the frame that draws the mix
    /// is recorded.
    pub(crate) fn poll_clean_plate(&mut self, now: Instant) {
        self.plate_job = match self.plate_job.take() {
            None => None,
            Some(PlateJob::Taking(place, mut taker)) => {
                let deck = taker.deck();
                let still = taker.collect(
                    &self.gpu.device,
                    &self.gpu.queue,
                    &mut self.compositor,
                    self.ui.effects[deck],
                    self.ui.transforms[deck],
                    self.performance_started.elapsed().as_secs_f32(),
                );
                Some(match still {
                    None => PlateJob::Taking(place, taker),
                    Some(still) => {
                        // A new name each time: saved shows and snapshots may
                        // still use the plate before.
                        let stamp = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis();
                        let path = self.workspace.join("plates").join(format!(
                            "virtual-{stamp}-deck-{}.png",
                            DeckId::ALL[deck].label()
                        ));
                        let (sender, receiver) = std::sync::mpsc::channel();
                        std::thread::spawn(move || {
                            let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
                            let written = folder.and_then(|()| still.write_png(&path));
                            let _ = sender.send(match written {
                                Ok(()) => Ok(path),
                                Err(error) => Err(format!("{}: {error}", path.display())),
                            });
                        });
                        PlateJob::Writing(place, receiver)
                    }
                })
            }
            Some(PlateJob::Writing(place, receiver)) => match receiver.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    Some(PlateJob::Writing(place, receiver))
                }
                written => {
                    let plate = written.unwrap_or_else(|_| Err("the writer stopped".to_owned()));
                    let note = self.change_structure(now, |ui| ui.use_clean_plate(place, plate));
                    if let Some(deck) = place.deck() {
                        self.ui.keying_notes[deck.index()] = note;
                    }
                    None
                }
            },
        };
    }

    /// Has the picture of the node being looked at drawn, and shown in the
    /// Nodes workspace.
    pub(crate) fn sync_patch_preview(&mut self) {
        let shown = self.compositor.patch_preview().is_some();
        self.compositor
            .set_patch_preview(&self.gpu.device, self.ui.nodes.preview);
        let Some(view) = self.compositor.patch_preview_ui() else {
            return;
        };
        if let Some(id) = self.ui.nodes.preview_texture {
            if !shown {
                self.egui_renderer.update_egui_texture_from_wgpu_texture(
                    &self.gpu.device,
                    &view,
                    wgpu::FilterMode::Linear,
                    id,
                );
            }
        } else {
            self.ui.nodes.preview_texture = Some(self.egui_renderer.register_native_texture(
                &self.gpu.device,
                &view,
                wgpu::FilterMode::Linear,
            ));
        }
    }

    /// Tells the panels how the files of running effects are doing.
    pub(crate) fn sync_effect_files(&mut self) {
        let mut states = FileStates::new();
        let named = |files: &EffectFiles| {
            let picture = files.picture.clone();
            let lut = files.lut.clone();
            picture
                .map(|path| (EffectFileKind::Picture, path))
                .into_iter()
                .chain(lut.map(|path| (EffectFileKind::Lut, path)))
        };
        for slot in self.ui.deck_packages.iter().filter(|slot| slot.active()) {
            let nodes = slot.patch.iter().flat_map(|patch| patch.files.values());
            for (kind, path) in nodes.chain([&slot.files]).flat_map(named) {
                if let Some(status) = self.compositor.effect_file_status(kind, &path) {
                    states.push((kind, path, status.clone()));
                }
            }
        }
        for slot in self.ui.master_effects.slots.iter().filter(|s| s.active()) {
            for (kind, path) in named(&slot.files) {
                if let Some(status) = self.master_effect_processor.effect_file_status(kind, &path) {
                    states.push((kind, path, status.clone()));
                }
            }
        }
        self.ui.effect_files = states;
        self.ui.patch_problems = std::array::from_fn(|deck| {
            self.ui.deck_packages[deck]
                .patch
                .as_ref()
                .and_then(|_| self.compositor.patch_problem(deck))
                .map(str::to_owned)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use virtual_graph::DeckPatch;
    use virtual_render::DeckPackageSlot;

    fn keyed() -> (UiState, EffectPlace) {
        let mut ui = UiState::default();
        let mut patch = DeckPatch::default();
        let node = patch
            .add(&format!("effect.{}", keying::PACKAGE), [0.0; 2])
            .unwrap();
        ui.deck_packages[1] = DeckPackageSlot {
            package_id: PATCH_PACKAGE.to_owned(),
            patch: Some(Arc::new(patch)),
            ..DeckPackageSlot::default()
        };
        ui.deck_packages[0].package_id = keying::PACKAGE.to_owned();
        (ui, EffectPlace::Node(DeckId::B, node))
    }

    #[test]
    fn a_clean_plate_goes_to_the_key_it_was_taken_for() {
        let (mut ui, node) = keyed();
        for place in [EffectPlace::Deck(DeckId::A), node] {
            assert_eq!(ui.use_clean_plate(place, Ok("plate.png".into())), "");
            let values = ui.effect_values(place).unwrap();
            assert_eq!(values.get("method"), Some(keying::CLEAN_PLATE));
        }
        let plate = Some(PathBuf::from("plate.png"));
        assert_eq!(ui.deck_packages[0].files.picture, plate);
        let EffectPlace::Node(_, id) = node else {
            unreachable!()
        };
        let patch = ui.deck_packages[1].patch.clone().unwrap();
        assert_eq!(patch.files[&id].picture, plate);
        assert_eq!(
            ui.deck_packages[1].parameters[0].id,
            node_parameter(id, "method")
        );
        ui.set_effect_file(node, EffectFileKind::Picture, None);
        let patch = ui.deck_packages[1].patch.as_ref().unwrap();
        assert!(patch.files.is_empty());
    }

    #[test]
    fn a_plate_nobody_waits_for_changes_nothing() {
        let (mut ui, node) = keyed();
        ui.deck_packages[0].package_id = "color-studio".to_owned();
        ui.deck_packages[1].patch = Some(Arc::default());
        let before = ui.deck_packages.clone();
        for place in [EffectPlace::Deck(DeckId::A), node] {
            ui.use_clean_plate(place, Ok("plate.png".into()));
            ui.set_effect_file(node, EffectFileKind::Lut, Some("a.cube".into()));
        }
        assert_eq!(ui.deck_packages, before);
    }

    #[test]
    fn a_failed_plate_is_reported_and_the_key_left_alone() {
        let (mut ui, _) = keyed();
        let before = ui.deck_packages.clone();
        let note = ui.use_clean_plate(EffectPlace::Deck(DeckId::A), Err("disk full".to_owned()));
        assert!(note.contains("disk full"));
        assert_eq!(ui.deck_packages, before);
    }
}
