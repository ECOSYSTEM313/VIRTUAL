//! What a deck's effect can be asked to do, whether it is a package or a
//! patch of the operator's own.

use std::cell::RefCell;
use std::ops::Deref;
use std::sync::Arc;

use virtual_core::effect_parameter_key;
use virtual_graph::DeckPatch;
use virtual_render::{EffectParameterSchema, patch_parameters};

use crate::ui::UiState;

/// A patch's settings as last worked out, per deck: they are asked for every
/// frame and change only with the wiring.
#[derive(Default)]
pub(crate) struct PatchSchemas(RefCell<[Option<Cached>; 4]>);

struct Cached {
    patch: Arc<DeckPatch>,
    parameters: Arc<[EffectParameterSchema]>,
}

impl PatchSchemas {
    /// The installed packages changed, and what patches made of them with
    /// them.
    pub fn forget(&self) {
        *self.0.borrow_mut() = Default::default();
    }
}

/// The settings a deck's effect has.
pub(crate) enum DeckParameters<'a> {
    Package(&'a [EffectParameterSchema]),
    Patch(Arc<[EffectParameterSchema]>),
}

impl Deref for DeckParameters<'_> {
    type Target = [EffectParameterSchema];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Package(parameters) => parameters,
            Self::Patch(parameters) => parameters,
        }
    }
}

impl UiState {
    /// The settings of whatever effect a deck runs. Empty when it runs none,
    /// or one that is not installed.
    pub(crate) fn deck_parameters(&self, deck: usize) -> DeckParameters<'_> {
        let Some(slot) = self.deck_packages.get(deck) else {
            return DeckParameters::Package(&[]);
        };
        let Some(patch) = &slot.patch else {
            return DeckParameters::Package(
                self.deck_effect_packages
                    .iter()
                    .find(|package| package.id == slot.package_id)
                    .map_or(&[], |package| &package.parameters),
            );
        };
        let cache = &mut self.patch_schemas.0.borrow_mut()[deck];
        if let Some(cached) = cache
            && (Arc::ptr_eq(&cached.patch, patch) || cached.patch.graph == patch.graph)
        {
            return DeckParameters::Patch(Arc::clone(&cached.parameters));
        }
        let parameters: Arc<[EffectParameterSchema]> =
            patch_parameters(patch, &self.deck_effect_packages).into();
        *cache = Some(Cached {
            patch: Arc::clone(patch),
            parameters: Arc::clone(&parameters),
        });
        DeckParameters::Patch(parameters)
    }

    /// The setting of a deck's effect that a controller key stands for.
    pub(crate) fn deck_parameter(&self, deck: usize, key: u64) -> Option<EffectParameterSchema> {
        let package = &self.deck_packages.get(deck)?.package_id;
        self.deck_parameters(deck)
            .iter()
            .find(|parameter| effect_parameter_key(package, &parameter.id) == key)
            .cloned()
    }
}
