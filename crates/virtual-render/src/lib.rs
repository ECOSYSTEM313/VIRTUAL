//! GPU device ownership, surface management, and render passes.
//!
//! Knows nothing about winit or egui: the surface is created from an opaque
//! `wgpu::SurfaceTarget`, so the windowing layer stays in `virtual-app`.

mod clean_plate;
mod crossing;
mod deck_effect;
mod effect_files;
pub mod effect_manifest;
mod generator;
pub mod gpu;
pub mod graph_plan;
pub mod lut;
pub mod mixer;
pub mod patch;
pub mod program;
pub mod readback;
mod scopes;
mod screen_color;
pub mod triangle;
pub mod upload;

pub use clean_plate::{CleanPlateTaker, Still};
pub use crossing::{CrossingShape, CrossingSide, DeckCrossing, PICTURES};
pub use deck_effect::{
    DECK_EFFECT_PARAMETER_CAPACITY, DECK_PACKAGE_MODULATION_ROUTES, DeckPackageModulationRoute,
    DeckPackageSlot,
};
pub use effect_files::{EffectFileKind, EffectFileStatus};
pub use effect_manifest::{
    EFFECT_MANIFEST_FORMAT, EFFECT_MANIFEST_VERSION, EffectBelowResource, EffectDescriptor,
    EffectFileResource, EffectHistoryResource, EffectManifest, EffectManifestError,
    EffectPackageAbi, EffectPackageRole, EffectPackageTarget, EffectParameterControl,
    EffectParameterOption, EffectParameterSchema, EffectPassSchema, EffectPresetSchema,
    EffectRegistry, EffectResourceSchema, EffectWheelSchema, MAX_EFFECT_PASSES,
    ValidatedEffectPackage, discover_effect_packages, load_effect_package,
};
pub use generator::GeneratorCanvas;
pub use gpu::{Gpu, PresentSurface, SurfaceAcquireStatus, SurfaceAcquisition};
pub use graph_plan::{BuiltInRenderStage, FusedDeckNodes, LoweredPlanError, LoweredRenderPlan};
pub use lut::ColorLut;
pub use mixer::{
    BlendModeGroup, DEFAULT_LAYER_ORDER, DeckEffects, DeckLfos, DeckPackageFrameStats,
    DeckPackageTimingStats, DeckTransform, EFFECT_SLOTS_PER_DECK, EffectGroup, EffectLfo,
    EffectPreset, EffectSlot, EffectTarget, FourDeckCompositor, LayerBlendMode, LfoShaping,
    LfoWaveform, MOD_ROUTES_PER_DECK, MODULATION_SOURCES, MixerBus, MixerParams, MixerUploadError,
    ModulationRoute, SPECTRUM_SOURCE_OFFSET, SourceMode, sanitized_layer_order,
};
pub use patch::{
    PATCH_PACKAGE, PatchInput, PatchNodeSchema, patch_builtin_nodes, patch_node_schema,
    patch_parameters,
};
pub use program::{
    EFFECT_PARAMETER_CAPACITY, EffectParameterValue, MASTER_EFFECT_SLOTS, MASTER_MODULATION_ROUTES,
    MASTER_MODULATION_SOURCES, MasterEffectChain, MasterEffectKind, MasterEffectProcessor,
    MasterEffectSlot, MasterLfo, MasterModulation, MasterModulationRoute, PROGRAM_FORMAT,
    PresentationOptions, ProgramPresenter, ProgramTarget,
};
pub use readback::{ProgramReadback, ReadbackFrame};
pub use scopes::ProgramTap;
pub use screen_color::ScreenColorFinder;
pub use triangle::{Globals, TrianglePass};
pub use upload::{CompressedTexture, UploadError};
