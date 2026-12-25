//! Bounded stateless per-deck effect execution: one package, or a patch of
//! several.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use virtual_core::effect_parameter_key;
use virtual_graph::{DeckPatch, EffectFiles, NodeId};

use crate::effect_files::{EffectFileKind, EffectFileStatus, FileStore};
use crate::patch::{CompiledPatch, Program, Tap, builtin_entries, compile_patch};
use crate::{
    EffectPackageAbi, EffectPackageTarget, EffectParameterSchema, EffectParameterValue,
    EffectResourceSchema, MODULATION_SOURCES, PROGRAM_FORMAT, ValidatedEffectPackage,
    load_effect_package,
};

/// Decks are worked on in more than 8 bits, so that grades and soft edges do
/// not show steps.
pub(crate) const DECK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Settings of the largest patch, with room to spare.
const PATCH_PARAMETER_CAPACITY: usize = 1024;
const PREVIEW_EXTENT: [u32; 2] = [480, 270];
/// Bits of `DeckEffectGlobals::resources`: what is really bound.
pub(crate) const HAS_BELOW: u32 = 1;
pub(crate) const HAS_PICTURE: u32 = 2;
pub(crate) const HAS_LUT: u32 = 4;
const HAS_SECOND: u32 = 8;

pub const DECK_EFFECT_PARAMETER_CAPACITY: usize = 32;
pub const DECK_PACKAGE_MODULATION_ROUTES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeckPackageModulationRoute {
    pub enabled: bool,
    pub source: u8,
    pub parameter_key: u64,
    pub amount: f32,
}

impl Default for DeckPackageModulationRoute {
    fn default() -> Self {
        Self {
            enabled: false,
            source: 0,
            parameter_key: 0,
            amount: 0.5,
        }
    }
}

/// One stateless package stage placed after a deck's built-in processing and
/// before its layer blend.
#[derive(Clone, Debug, PartialEq)]
pub struct DeckPackageSlot {
    pub bypassed: bool,
    pub mix: f32,
    pub package_id: String,
    pub parameters: Vec<EffectParameterValue>,
    pub modulation: [DeckPackageModulationRoute; DECK_PACKAGE_MODULATION_ROUTES],
    /// What the package reads from disk.
    pub files: EffectFiles,
    /// With the package id [`crate::PATCH_PACKAGE`]: the nodes to run. Their
    /// settings are in `parameters`.
    pub patch: Option<Arc<DeckPatch>>,
}

impl Default for DeckPackageSlot {
    fn default() -> Self {
        Self {
            bypassed: false,
            mix: 1.0,
            package_id: String::new(),
            parameters: Vec::new(),
            modulation: [DeckPackageModulationRoute::default(); DECK_PACKAGE_MODULATION_ROUTES],
            files: EffectFiles::default(),
            patch: None,
        }
    }
}

impl DeckPackageSlot {
    pub fn active(&self) -> bool {
        !self.bypassed && self.mix.is_finite() && self.mix > 0.0 && !self.package_id.is_empty()
    }

    pub fn sanitize(&mut self) {
        self.mix = if self.mix.is_finite() {
            self.mix.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.parameters.retain(|parameter| {
            !parameter.id.is_empty() && parameter.id.len() <= 80 && parameter.value.is_finite()
        });
        self.parameters.truncate(if self.patch.is_some() {
            PATCH_PARAMETER_CAPACITY
        } else {
            DECK_EFFECT_PARAMETER_CAPACITY
        });
        for route in &mut self.modulation {
            if usize::from(route.source) >= MODULATION_SOURCES || route.parameter_key == 0 {
                route.enabled = false;
            }
            route.amount = if route.amount.is_finite() {
                route.amount.clamp(-1.0, 1.0)
            } else {
                0.5
            };
        }
    }

    pub fn modulated(
        &self,
        sources: [f32; MODULATION_SOURCES],
        schema: &[EffectParameterSchema],
    ) -> Self {
        let mut slot = self.clone();
        for parameter in schema {
            let key = effect_parameter_key(&slot.package_id, &parameter.id);
            let modulation = slot
                .modulation
                .iter()
                .filter(|route| route.enabled && route.parameter_key == key)
                .filter_map(|route| {
                    sources
                        .get(usize::from(route.source))
                        .map(|source| source * route.amount.clamp(-1.0, 1.0))
                })
                .sum::<f32>();
            if let Some(value) = slot
                .parameters
                .iter_mut()
                .find(|value| value.id == parameter.id)
            {
                value.value = (value.value
                    + modulation * (parameter.maximum - parameter.minimum) * 0.5)
                    .clamp(parameter.minimum, parameter.maximum);
            }
        }
        slot
    }
}

/// `deck-v1` extends the append-only master-v1 physical layout. Shaders that
/// only declare the original fields remain valid, while deck-aware shaders can
/// read placement and extent metadata from the appended fields.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DeckEffectGlobals {
    direction: [f32; 2],
    texel_size: [f32; 2],
    radius: f32,
    mix_amount: f32,
    mode: u32,
    feedback: f32,
    time_seconds: f32,
    parameter_count: u32,
    pass_index: u32,
    pass_count: u32,
    parameters: [f32; DECK_EFFECT_PARAMETER_CAPACITY],
    history_valid: u32,
    deck_index: u32,
    source_extent: [u32; 2],
    composition_extent: [u32; 2],
    resources: u32,
    _padding: u32,
}

/// Where a deck's effect works.
pub(crate) struct DeckStage<'a> {
    pub deck: usize,
    pub source_extent: [u32; 2],
    pub extent: [u32; 2],
    pub time_seconds: f32,
    /// The deck's picture in its place.
    pub input: &'a wgpu::TextureView,
    /// What the audience sees under the deck, if it was drawn.
    pub below: Option<&'a wgpu::TextureView>,
    pub output: &'a wgpu::TextureView,
    pub timestamps: Option<wgpu::RenderPassTimestampWrites<'a>>,
}

/// The pictures one pass reads.
#[derive(Clone, Copy)]
struct PassInputs<'a> {
    first: &'a wgpu::TextureView,
    second: Option<&'a wgpu::TextureView>,
    below: Option<&'a wgpu::TextureView>,
    picture: Option<&'a wgpu::TextureView>,
    lut: Option<&'a wgpu::TextureView>,
}

/// Pipelines of the nodes that are not packages.
struct NodePipelines {
    nodes: Vec<wgpu::RenderPipeline>,
    output: wgpu::RenderPipeline,
    preview: wgpu::RenderPipeline,
}

impl NodePipelines {
    fn new(device: &wgpu::Device, layout: &wgpu::PipelineLayout) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("virtual-patch-nodes"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../shaders/blend.wgsl"),
                    include_str!("../shaders/patch_nodes.wgsl")
                )
                .into(),
            ),
        });
        let build =
            |entry, format| create_pipeline(device, layout, &shader, "vs_main", entry, format);
        Self {
            nodes: builtin_entries()
                .map(|entry| build(entry, DECK_FORMAT))
                .collect(),
            output: build("fs_output", DECK_FORMAT),
            preview: build("fs_preview", PROGRAM_FORMAT),
        }
    }
}

struct CachedPatch {
    /// Keeps the patch alive, so that its address stays its own.
    patch: Arc<DeckPatch>,
    revision: u64,
    extent: [u32; 2],
    /// The newest version that could be compiled.
    compiled: Option<Arc<CompiledPatch>>,
    problem: String,
}

struct PatchPreview {
    deck: usize,
    node: NodeId,
    view: wgpu::TextureView,
}

struct RegisteredDeckPipeline {
    manifest_path: PathBuf,
    pipeline: wgpu::RenderPipeline,
    parameters: Vec<EffectParameterSchema>,
    resources: EffectResourceSchema,
}

struct CompiledDeckPipeline {
    id: String,
    name: String,
    manifest_path: PathBuf,
    pipeline: wgpu::RenderPipeline,
    parameters: Vec<EffectParameterSchema>,
    resources: EffectResourceSchema,
    fingerprint: u64,
}

struct DeckReloadFailure {
    message: String,
    retire_pipeline: bool,
}

struct DeckReloadResult {
    generation: u64,
    path: PathBuf,
    result: Result<CompiledDeckPipeline, DeckReloadFailure>,
}

enum DeckReloadCommand {
    WatchMany {
        generation: u64,
        paths: Vec<PathBuf>,
    },
    Shutdown,
}

struct DeckReloadWorker {
    commands: Sender<DeckReloadCommand>,
    results: Receiver<DeckReloadResult>,
    thread: Option<JoinHandle<()>>,
}

impl DeckReloadWorker {
    fn new(
        device: wgpu::Device,
        layout: wgpu::PipelineLayout,
        nodes: Arc<OnceLock<NodePipelines>>,
    ) -> Self {
        let (commands_tx, commands_rx) = mpsc::channel();
        let (results_tx, results_rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("virtual-deck-effect-reload".to_owned())
            .spawn(move || {
                nodes.get_or_init(|| NodePipelines::new(&device, &layout));
                deck_reload_loop(device, layout, commands_rx, results_tx);
            })
            .expect("spawn deck effect reload worker");
        Self {
            commands: commands_tx,
            results: results_rx,
            thread: Some(thread),
        }
    }
}

impl Drop for DeckReloadWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(DeckReloadCommand::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) struct DeckEffectRuntime {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    pipelines: HashMap<String, RegisteredDeckPipeline>,
    /// Goes up when the packages change, so that patches are compiled again.
    revision: u64,
    nodes: Arc<OnceLock<NodePipelines>>,
    patches: [Option<CachedPatch>; 4],
    /// Textures between the nodes of a patch, shared by all decks.
    patch_views: Vec<wgpu::TextureView>,
    patch_extent: [u32; 2],
    preview: Option<PatchPreview>,
    files: FileStore,
    /// Settings blocks, one per pass of a draw.
    uniforms: Vec<wgpu::Buffer>,
    uniforms_used: usize,
    watched_paths: HashSet<PathBuf>,
    generation: u64,
    worker: DeckReloadWorker,
    status: String,
    errors: HashMap<PathBuf, (String, bool)>,
}

impl DeckEffectRuntime {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("virtual-deck-effect-layout"),
            entries: &[
                sampler_layout_entry(0),
                texture_layout_entry(1),
                texture_layout_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_layout_entry(4),
                texture_layout_entry(5),
                texture_layout_entry(6),
                texture_layout_entry(7),
                lut_layout_entry(8),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("virtual-deck-effect-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("virtual-deck-effect-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let nodes = Arc::new(OnceLock::new());
        let worker =
            DeckReloadWorker::new(device.clone(), pipeline_layout.clone(), Arc::clone(&nodes));
        Self {
            layout,
            pipeline_layout,
            sampler,
            revision: 0,
            nodes,
            patches: Default::default(),
            patch_views: Vec::new(),
            patch_extent: [0; 2],
            preview: None,
            files: FileStore::new(device, queue),
            uniforms: Vec::new(),
            uniforms_used: 0,
            pipelines: HashMap::new(),
            watched_paths: HashSet::new(),
            generation: 0,
            worker,
            status: "No deck effect packages watched".to_owned(),
            errors: HashMap::new(),
        }
    }

    pub(crate) fn watch_manifests(&mut self, mut paths: Vec<PathBuf>) {
        paths.sort();
        paths.dedup();
        let watched: HashSet<_> = paths.iter().cloned().collect();
        self.pipelines
            .retain(|_, pipeline| watched.contains(&pipeline.manifest_path));
        self.errors.retain(|path, _| watched.contains(path));
        self.watched_paths = watched;
        self.generation = self.generation.wrapping_add(1);
        let _ = self.worker.commands.send(DeckReloadCommand::WatchMany {
            generation: self.generation,
            paths,
        });
        self.status = format!(
            "Watching {} deck package manifest(s)",
            self.watched_paths.len()
        );
    }

    pub(crate) fn poll_reload(&mut self) -> bool {
        let mut changed = false;
        let mut loaded = Vec::new();
        while let Ok(result) = self.worker.results.try_recv() {
            if result.generation != self.generation || !self.watched_paths.contains(&result.path) {
                continue;
            }
            changed = true;
            match result.result {
                Ok(compiled) => {
                    self.errors.remove(&result.path);
                    self.pipelines.retain(|id, pipeline| {
                        pipeline.manifest_path != result.path || id == &compiled.id
                    });
                    self.pipelines.insert(
                        compiled.id.clone(),
                        RegisteredDeckPipeline {
                            manifest_path: compiled.manifest_path,
                            pipeline: compiled.pipeline,
                            parameters: compiled.parameters,
                            resources: compiled.resources,
                        },
                    );
                    loaded.push(format!("{} · {:016x}", compiled.name, compiled.fingerprint));
                }
                Err(error) => {
                    let retained = self
                        .pipelines
                        .values()
                        .any(|pipeline| pipeline.manifest_path == result.path)
                        && !error.retire_pipeline;
                    if error.retire_pipeline {
                        self.pipelines
                            .retain(|_, pipeline| pipeline.manifest_path != result.path);
                    }
                    self.errors.insert(result.path, (error.message, retained));
                }
            }
        }
        if changed {
            self.revision += 1;
        }
        if changed && !self.errors.is_empty() {
            let mut rejected = self
                .errors
                .iter()
                .map(|(path, (message, _))| format!("{} · {message}", path.display()))
                .collect::<Vec<_>>();
            rejected.sort();
            let retained = self.errors.values().any(|(_, retained)| *retained);
            let neutral = self.errors.values().any(|(_, retained)| !retained);
            let fallback = match (retained, neutral) {
                (true, false) => "using last known good",
                (false, true) => "using neutral fallback",
                (true, true) => "using last known good where available; neutral otherwise",
                (false, false) => "reload unchanged",
            };
            self.status = format!(
                "Deck reload rejected · {} · {fallback}",
                rejected.join(" · ")
            );
        } else if changed && !loaded.is_empty() {
            self.status = format!("Loaded deck packages: {}", loaded.join(" · "));
        }
        changed
    }

    pub(crate) fn status(&self) -> &str {
        &self.status
    }

    pub(crate) fn has_reload_errors(&self) -> bool {
        !self.errors.is_empty()
    }

    pub(crate) fn is_loaded(&self, id: &str) -> bool {
        self.pipelines.contains_key(id)
    }

    /// Call once before the passes of a draw. Draws that share an encoder
    /// would also share settings, so each draw is submitted on its own.
    pub(crate) fn begin(&mut self) {
        self.uniforms_used = 0;
        self.files.advance();
    }

    /// Gets a deck's effect ready. False when there is nothing to run: the
    /// package is not loaded, or the patch never made sense.
    pub(crate) fn prepare(
        &mut self,
        deck: usize,
        slot: &DeckPackageSlot,
        extent: [u32; 2],
    ) -> bool {
        let Some(patch) = &slot.patch else {
            let Some(package) = self.pipelines.get(&slot.package_id) else {
                return false;
            };
            self.files
                .want(&used_files(&slot.files, &package.resources));
            return true;
        };
        let current = self.patches[deck].as_ref().is_some_and(|cached| {
            Arc::ptr_eq(&cached.patch, patch)
                && cached.revision == self.revision
                && cached.extent == extent
        });
        if !current {
            let pipelines = &self.pipelines;
            let packages = |id: &str| {
                let package = pipelines.get(id)?;
                Some((package.parameters.clone(), package.resources.clone()))
            };
            let (compiled, problem) = match compile_patch(patch, &packages, extent) {
                Ok(compiled) => (Some(Arc::new(compiled)), String::new()),
                Err(problem) => (
                    self.patches[deck].take().and_then(|cached| cached.compiled),
                    problem,
                ),
            };
            self.patches[deck] = Some(CachedPatch {
                patch: Arc::clone(patch),
                revision: self.revision,
                extent,
                compiled,
                problem,
            });
        }
        let compiled = self.patches[deck].as_ref().and_then(|c| c.compiled.clone());
        let Some(compiled) = compiled else {
            return false;
        };
        for step in &compiled.steps {
            self.files.want(&used_files(&step.files, &step.resources));
        }
        true
    }

    /// Whether the effect reads the layers below. After [`Self::prepare`].
    pub(crate) fn reads_below(&self, deck: usize, slot: &DeckPackageSlot) -> bool {
        if slot.patch.is_none() {
            let Some(package) = self.pipelines.get(&slot.package_id) else {
                return false;
            };
            return package
                .resources
                .layers_below
                .as_ref()
                .is_some_and(|below| {
                    let Some(gate) = &below.while_parameter else {
                        return true;
                    };
                    let value = slot.parameters.iter().find(|value| value.id == *gate);
                    let default = package.parameters.iter().find(|schema| schema.id == *gate);
                    value
                        .map(|value| value.value)
                        .or(default.map(|schema| schema.default))
                        .is_some_and(|value| value.abs() > 0.0001)
                });
        }
        let Some(compiled) = self.patches[deck]
            .as_ref()
            .and_then(|c| c.compiled.as_ref())
        else {
            return false;
        };
        let settings = settings(slot);
        let watched = self.watched_node(deck);
        compiled.output == Some(Tap::Below)
            || watched.is_some_and(|node| compiled.taps.get(&node) == Some(&Tap::Below))
            || compiled
                .steps
                .iter()
                .any(|step| runs(compiled, step.node, watched) && step.reads_below(&settings))
    }

    fn watched_node(&self, deck: usize) -> Option<NodeId> {
        let preview = self.preview.as_ref()?;
        (preview.deck == deck).then_some(preview.node)
    }

    /// Runs what [`Self::prepare`] got ready.
    pub(crate) fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        slot: &DeckPackageSlot,
        stage: DeckStage<'_>,
    ) {
        if slot.patch.is_some() {
            self.run_patch(device, queue, encoder, slot, stage);
            return;
        }
        let Some(package) = self.pipelines.get(&slot.package_id) else {
            return;
        };
        let pipeline = package.pipeline.clone();
        let mut globals = stage_globals(&stage, slot.mix);
        for (index, schema) in package.parameters.iter().enumerate() {
            let value = slot.parameters.iter().find(|value| value.id == schema.id);
            set_parameter(&mut globals, index, schema, value.map(|value| value.value));
        }
        let resources = package.resources.clone();
        let (picture, lut) = self.file_views(&slot.files, &resources);
        let inputs = PassInputs {
            first: stage.input,
            second: None,
            below: stage.below.filter(|_| resources.layers_below.is_some()),
            picture: picture.as_ref(),
            lut: lut.as_ref(),
        };
        self.pass(
            device,
            queue,
            encoder,
            &pipeline,
            stage.output,
            inputs,
            globals,
            stage.timestamps,
        );
    }

    fn file_views(
        &self,
        files: &EffectFiles,
        resources: &EffectResourceSchema,
    ) -> (Option<wgpu::TextureView>, Option<wgpu::TextureView>) {
        let picture = files
            .picture
            .as_ref()
            .filter(|_| resources.picture.is_some());
        let lut = files.lut.as_ref().filter(|_| resources.lut.is_some());
        (
            self.files.view(EffectFileKind::Picture, picture).cloned(),
            self.files.view(EffectFileKind::Lut, lut).cloned(),
        )
    }

    fn run_patch(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        slot: &DeckPackageSlot,
        stage: DeckStage<'_>,
    ) {
        let cached = self.patches[stage.deck].as_ref();
        let Some(compiled) = cached.and_then(|cached| cached.compiled.clone()) else {
            return;
        };
        if self.patch_extent != stage.extent {
            self.patch_views.clear();
            self.patch_extent = stage.extent;
        }
        let watched = self.watched_node(stage.deck);
        let steps: Vec<_> = compiled
            .steps
            .iter()
            .filter(|step| runs(&compiled, step.node, watched))
            .collect();
        let textures = steps.iter().map(|step| step.slot + 1).max().unwrap_or(0);
        while self.patch_views.len() < textures {
            self.patch_views.push(color_target(
                device,
                "virtual-patch-node",
                stage.extent,
                DECK_FORMAT,
            ));
        }
        let nodes = Arc::clone(&self.nodes);
        let nodes = nodes.get_or_init(|| NodePipelines::new(device, &self.pipeline_layout));
        let views = self.patch_views.clone();
        let nothing = self.files.no_picture.clone();
        let below = stage.below.unwrap_or(&nothing);
        let view = |tap: Tap| match tap {
            Tap::Picture => stage.input,
            Tap::Below => below,
            Tap::Slot(slot) => &views[slot],
        };
        let settings = settings(slot);
        // One pair of timestamps spans the whole patch.
        let (mut begin, end) = stage.timestamps.as_ref().map_or((None, None), |writes| {
            (
                Some(wgpu::RenderPassTimestampWrites {
                    end_of_pass_write_index: None,
                    ..writes.clone()
                }),
                Some(wgpu::RenderPassTimestampWrites {
                    beginning_of_pass_write_index: None,
                    ..writes.clone()
                }),
            )
        });
        if watched.is_some_and(|node| compiled.taps.get(&node) == Some(&Tap::Picture)) {
            self.draw_preview(device, queue, encoder, nodes, stage.input, &stage);
        } else if watched.is_some_and(|node| compiled.taps.get(&node) == Some(&Tap::Below)) {
            self.draw_preview(device, queue, encoder, nodes, below, &stage);
        }
        for step in &steps {
            let wet = step.wet.as_ref().and_then(|id| settings.get(id.as_str()));
            let mut globals = stage_globals(&stage, wet.copied().unwrap_or(1.0));
            for (index, (id, schema)) in step.parameters.iter().enumerate() {
                let value = settings.get(id.as_str()).copied();
                set_parameter(&mut globals, index, schema, value);
            }
            let first = step.first.map_or(&nothing, view);
            let (picture, lut) = self.file_views(&step.files, &step.resources);
            let inputs = PassInputs {
                first,
                second: step.second.map(view),
                below: step.below.map(view).or(stage
                    .below
                    .filter(|_| step.resources.layers_below.is_some())),
                picture: step.image.map(view).or(picture.as_ref()),
                lut: lut.as_ref(),
            };
            let pipeline = match &step.program {
                Program::Builtin(index) => nodes.nodes[*index].clone(),
                Program::Effect(id) => match self.pipelines.get(id) {
                    Some(package) => package.pipeline.clone(),
                    // Packages only change between draws, and then the patch
                    // is compiled again without this one.
                    None => continue,
                },
            };
            let target = &views[step.slot];
            self.pass(
                device,
                queue,
                encoder,
                &pipeline,
                target,
                inputs,
                globals,
                begin.take(),
            );
            if watched == Some(step.node) {
                self.draw_preview(device, queue, encoder, nodes, target, &stage);
            }
        }
        let globals = stage_globals(&stage, slot.mix);
        let inputs = PassInputs {
            first: stage.input,
            second: compiled.output.map(view),
            below: None,
            picture: None,
            lut: None,
        };
        let timestamps = match begin {
            // Nothing ran before: this pass has both ends.
            Some(_) => stage.timestamps.clone(),
            None => end,
        };
        self.pass(
            device,
            queue,
            encoder,
            &nodes.output,
            stage.output,
            inputs,
            globals,
            timestamps,
        );
        let output = self.patches[stage.deck]
            .as_ref()
            .and_then(|cached| cached.patch.output());
        if watched.is_some() && watched == output {
            self.draw_preview(device, queue, encoder, nodes, stage.output, &stage);
        }
    }

    fn draw_preview(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        nodes: &NodePipelines,
        picture: &wgpu::TextureView,
        stage: &DeckStage<'_>,
    ) {
        let Some(target) = self.preview.as_ref().map(|preview| preview.view.clone()) else {
            return;
        };
        let inputs = PassInputs {
            first: picture,
            second: None,
            below: None,
            picture: None,
            lut: None,
        };
        self.pass(
            device,
            queue,
            encoder,
            &nodes.preview,
            &target,
            inputs,
            stage_globals(stage, 1.0),
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn pass(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        target: &wgpu::TextureView,
        inputs: PassInputs<'_>,
        mut globals: DeckEffectGlobals,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        for (bound, bit) in [
            (inputs.below, HAS_BELOW),
            (inputs.picture, HAS_PICTURE),
            (inputs.lut, HAS_LUT),
            (inputs.second, HAS_SECOND),
        ] {
            if bound.is_some() {
                globals.resources |= bit;
            }
        }
        if self.uniforms_used == self.uniforms.len() {
            self.uniforms
                .push(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("virtual-deck-effect-globals"),
                    size: size_of::<DeckEffectGlobals>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
        }
        let uniform = &self.uniforms[self.uniforms_used];
        self.uniforms_used += 1;
        queue.write_buffer(uniform, 0, bytemuck::bytes_of(&globals));
        let second = inputs.second.unwrap_or(inputs.first);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("virtual-deck-effect-bind-group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                texture_entry(1, inputs.first),
                texture_entry(2, second),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
                texture_entry(4, inputs.first),
                texture_entry(5, inputs.first),
                texture_entry(6, inputs.below.unwrap_or(&self.files.no_picture)),
                texture_entry(7, inputs.picture.unwrap_or(&self.files.no_picture)),
                texture_entry(8, inputs.lut.unwrap_or(&self.files.no_lut)),
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("virtual-deck-effect-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Draws one node's picture to [`Self::preview_view`] whenever its deck's
    /// patch runs.
    pub(crate) fn set_preview(&mut self, device: &wgpu::Device, node: Option<(usize, NodeId)>) {
        let view = self.preview.take().map(|preview| preview.view);
        self.preview = node.map(|(deck, node)| PatchPreview {
            deck,
            node,
            view: view.unwrap_or_else(|| {
                color_target(
                    device,
                    "virtual-patch-preview",
                    PREVIEW_EXTENT,
                    PROGRAM_FORMAT,
                )
            }),
        });
    }

    pub(crate) fn preview_view(&self) -> Option<&wgpu::TextureView> {
        self.preview.as_ref().map(|preview| &preview.view)
    }

    pub(crate) fn previews(&self, deck: usize) -> bool {
        self.watched_node(deck).is_some()
    }

    /// Why a deck's newest patch is not the one that runs.
    pub(crate) fn patch_problem(&self, deck: usize) -> Option<&str> {
        let cached = self.patches.get(deck)?.as_ref()?;
        (!cached.problem.is_empty()).then_some(&cached.problem)
    }

    pub(crate) fn file_status(
        &self,
        kind: EffectFileKind,
        path: &Path,
    ) -> Option<&EffectFileStatus> {
        self.files.status(kind, path)
    }

    pub(crate) fn finish_loading_files(&mut self) {
        self.files.finish_loading();
    }
}

/// Whether a step runs: it reaches the output or the node being looked at.
fn runs(patch: &CompiledPatch, step: NodeId, watched: Option<NodeId>) -> bool {
    patch.live.contains(&step)
        || watched
            .and_then(|node| patch.feeding.get(&node))
            .is_some_and(|feeding| feeding.contains(&step))
}

fn settings(slot: &DeckPackageSlot) -> HashMap<&str, f32> {
    let values = slot.parameters.iter();
    values
        .filter(|value| value.value.is_finite())
        .map(|value| (value.id.as_str(), value.value))
        .collect()
}

/// Files stay with a slot when its package changes; only the ones the package
/// reads are loaded.
pub(crate) fn used_files(files: &EffectFiles, resources: &EffectResourceSchema) -> EffectFiles {
    EffectFiles {
        picture: files
            .picture
            .clone()
            .filter(|_| resources.picture.is_some()),
        lut: files.lut.clone().filter(|_| resources.lut.is_some()),
    }
}

fn stage_globals(stage: &DeckStage<'_>, mix: f32) -> DeckEffectGlobals {
    DeckEffectGlobals {
        direction: [0.0; 2],
        texel_size: stage.extent.map(|side| 1.0 / side.max(1) as f32),
        radius: 0.0,
        mix_amount: if mix.is_finite() {
            mix.clamp(0.0, 1.0)
        } else {
            1.0
        },
        mode: 2,
        feedback: 0.0,
        time_seconds: stage.time_seconds,
        parameter_count: 0,
        pass_index: 0,
        pass_count: 1,
        parameters: [0.0; DECK_EFFECT_PARAMETER_CAPACITY],
        history_valid: 0,
        deck_index: stage.deck as u32,
        source_extent: stage.source_extent,
        composition_extent: stage.extent,
        resources: 0,
        _padding: 0,
    }
}

fn set_parameter(
    globals: &mut DeckEffectGlobals,
    index: usize,
    schema: &EffectParameterSchema,
    value: Option<f32>,
) {
    let Some(parameter) = globals.parameters.get_mut(index) else {
        return;
    };
    *parameter = value
        .filter(|value| value.is_finite())
        .unwrap_or(schema.default)
        .clamp(schema.minimum, schema.maximum);
    globals.parameter_count = index as u32 + 1;
}

pub(crate) fn color_target(
    device: &wgpu::Device,
    label: &str,
    [width, height]: [u32; 2],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: if format.is_srgb() {
                &[wgpu::TextureFormat::Rgba8Unorm]
            } else {
                &[]
            },
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn deck_reload_loop(
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    commands: Receiver<DeckReloadCommand>,
    results: Sender<DeckReloadResult>,
) {
    let mut generation = 0;
    let mut watched = Vec::new();
    let mut fingerprints = HashMap::new();
    loop {
        match commands.recv_timeout(Duration::from_millis(500)) {
            Ok(DeckReloadCommand::WatchMany {
                generation: next_generation,
                paths,
            }) => {
                generation = next_generation;
                watched = paths;
                fingerprints.clear();
            }
            Ok(DeckReloadCommand::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        for path in &watched {
            let fingerprint = unchecked_package_fingerprint(path);
            if fingerprints.get(path) == Some(&fingerprint) {
                continue;
            }
            fingerprints.insert(path.clone(), fingerprint);
            let result = compile_deck_effect_package(&device, &layout, path);
            let _ = results.send(DeckReloadResult {
                generation,
                path: path.clone(),
                result,
            });
        }
    }
}

fn compile_deck_effect_package(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    manifest_path: &Path,
) -> Result<CompiledDeckPipeline, DeckReloadFailure> {
    let package = load_effect_package(manifest_path).map_err(|error| DeckReloadFailure {
        message: error.to_string(),
        retire_pipeline: false,
    })?;
    let compatible = package.manifest.resolved_abi() == EffectPackageAbi::DeckV1
        && package
            .manifest
            .resolved_targets()
            .contains(&EffectPackageTarget::Deck);
    if !compatible {
        return Err(DeckReloadFailure {
            message: "package does not target the deck-v1 shader runtime".to_owned(),
            retire_pipeline: true,
        });
    }
    compile_validated_deck_effect(device, layout, package).map_err(|message| DeckReloadFailure {
        message,
        retire_pipeline: false,
    })
}

fn compile_validated_deck_effect(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    package: ValidatedEffectPackage,
) -> Result<CompiledDeckPipeline, String> {
    let fragment_entry = package.manifest.pass_entries()[0].to_owned();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(&package.manifest.name),
        source: wgpu::ShaderSource::Wgsl(package.shader_source.clone().into()),
    });
    let pipeline = create_pipeline(
        device,
        layout,
        &shader,
        &package.manifest.vertex_entry,
        &fragment_entry,
        DECK_FORMAT,
    );
    if let Some(error) = pollster::block_on(scope.pop()) {
        return Err(format!("GPU deck pipeline validation failed: {error}"));
    }
    Ok(CompiledDeckPipeline {
        id: package.manifest.id,
        name: package.manifest.name,
        manifest_path: package.manifest_path,
        pipeline,
        parameters: package.manifest.parameters,
        resources: package.manifest.resources,
        fingerprint: package.fingerprint,
    })
}

fn create_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vertex_entry: &str,
    fragment_entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("virtual-deck-effect-pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex_entry),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn unchecked_package_fingerprint(manifest_path: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    manifest_path.hash(&mut hasher);
    let manifest_source = fs::read(manifest_path);
    manifest_source
        .as_ref()
        .map_or(0, Vec::len)
        .hash(&mut hasher);
    if let Ok(bytes) = manifest_source
        && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(shader) = value.get("shader").and_then(serde_json::Value::as_str)
    {
        let shader_path = manifest_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(shader);
        shader_path.hash(&mut hasher);
        if let Ok(shader) = fs::read(shader_path) {
            shader.len().hash(&mut hasher);
            shader.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn sampler_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn texture_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

pub(crate) fn lut_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
        ..texture_layout_entry(binding)
    }
}

fn texture_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_v1_keeps_master_v1_offsets_append_only() {
        assert_eq!(std::mem::offset_of!(DeckEffectGlobals, parameters), 48);
        assert_eq!(std::mem::offset_of!(DeckEffectGlobals, history_valid), 176);
        assert_eq!(std::mem::offset_of!(DeckEffectGlobals, deck_index), 180);
        assert_eq!(std::mem::offset_of!(DeckEffectGlobals, source_extent), 184);
        assert_eq!(
            std::mem::offset_of!(DeckEffectGlobals, composition_extent),
            192
        );
        assert_eq!(std::mem::offset_of!(DeckEffectGlobals, resources), 200);
        assert_eq!(size_of::<DeckEffectGlobals>(), 208);
    }

    #[test]
    fn package_modulation_uses_stable_keys_and_declared_ranges() {
        let schema = EffectParameterSchema {
            id: "amount".to_owned(),
            label: "Amount".to_owned(),
            minimum: -2.0,
            maximum: 2.0,
            default: 0.0,
            group: String::new(),
            control: crate::EffectParameterControl::Slider,
            options: Vec::new(),
        };
        let mut slot = DeckPackageSlot {
            package_id: "test-package".to_owned(),
            parameters: vec![EffectParameterValue {
                id: "amount".to_owned(),
                value: 0.25,
            }],
            ..DeckPackageSlot::default()
        };
        slot.modulation[0] = DeckPackageModulationRoute {
            enabled: true,
            source: 3,
            parameter_key: effect_parameter_key("test-package", "amount"),
            amount: 0.5,
        };
        let mut sources = [0.0; MODULATION_SOURCES];
        sources[3] = 1.0;

        let modulated = slot.modulated(sources, &[schema]);

        assert_eq!(modulated.parameters[0].value, 1.25);
        assert_eq!(slot.parameters[0].value, 0.25);
    }
}
