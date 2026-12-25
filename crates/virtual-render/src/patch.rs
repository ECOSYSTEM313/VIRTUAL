//! Deck patches: what their nodes are, and how a patch becomes passes.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

use virtual_graph::{
    CompileBudget, DeckPatch, EffectFiles, GraphCompiler, NodeId, NodeRegistry, PATCH_BELOW,
    PATCH_EFFECT_PREFIX, PATCH_IN, PATCH_OUTPUT, PATCH_PICTURE, node_parameter,
    picture_node_contract,
};

use crate::{
    EffectDescriptor, EffectParameterControl, EffectParameterOption, EffectParameterSchema,
    EffectResourceSchema, LayerBlendMode,
};

/// The package id of a deck that runs a patch. Its settings are saved and
/// controlled like a package's.
pub const PATCH_PACKAGE: &str = "node-patch";
/// How much of an effect node is heard: dry at 0, all effect at 1.
const WET: &str = "-mix";
/// The inputs of an effect node besides its picture.
const BELOW_PORT: &str = "below";
const IMAGE_PORT: &str = "image";

#[derive(Clone, Debug, PartialEq)]
pub struct PatchInput {
    pub id: &'static str,
    pub label: String,
}

/// What a kind of node offers.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchNodeSchema {
    pub kind: String,
    pub name: String,
    pub description: String,
    pub inputs: Vec<PatchInput>,
    pub parameters: Vec<EffectParameterSchema>,
    /// Files the node reads.
    pub resources: EffectResourceSchema,
}

fn slider(id: &str, label: &str, range: [f32; 2], default: f32) -> EffectParameterSchema {
    EffectParameterSchema {
        id: id.to_owned(),
        label: label.to_owned(),
        minimum: range[0],
        maximum: range[1],
        default,
        group: String::new(),
        control: EffectParameterControl::Slider,
        options: Vec::new(),
    }
}

fn toggle(id: &str, label: &str) -> EffectParameterSchema {
    EffectParameterSchema {
        control: EffectParameterControl::Toggle,
        ..slider(id, label, [0.0, 1.0], 0.0)
    }
}

fn options(id: &str, label: &str, names: &[&str]) -> EffectParameterSchema {
    EffectParameterSchema {
        control: EffectParameterControl::Choice,
        options: names
            .iter()
            .enumerate()
            .map(|(index, name)| EffectParameterOption {
                label: (*name).to_owned(),
                value: index as f32,
            })
            .collect(),
        ..slider(id, label, [0.0, names.len() as f32 - 1.0], 0.0)
    }
}

struct Builtin {
    /// Entry point in `patch_nodes.wgsl`; the ends of a patch have none.
    entry: Option<&'static str>,
    schema: PatchNodeSchema,
}

/// The nodes that are not effect packages. Parameters are in the order the
/// shader reads them.
fn builtins() -> &'static [Builtin] {
    static NODES: OnceLock<Vec<Builtin>> = OnceLock::new();
    NODES.get_or_init(|| {
        const UNIT: [f32; 2] = [0.0, 1.0];
        let node =
            |entry, kind: &str, name: &str, description: &str, inputs: &[_], parameters| Builtin {
                entry,
                schema: PatchNodeSchema {
                    kind: kind.to_owned(),
                    name: name.to_owned(),
                    description: description.to_owned(),
                    inputs: inputs
                        .iter()
                        .map(|(id, label): &(&'static str, &str)| PatchInput {
                            id,
                            label: (*label).to_owned(),
                        })
                        .collect(),
                    parameters,
                    resources: EffectResourceSchema::default(),
                },
            };
        let modes = LayerBlendMode::ALL.map(LayerBlendMode::label);
        vec![
            node(
                None,
                PATCH_PICTURE,
                "Picture",
                "What the deck plays, in its place and after its built-in effects",
                &[],
                Vec::new(),
            ),
            node(
                None,
                PATCH_BELOW,
                "Layers below",
                "What the audience sees of the decks under this one",
                &[],
                Vec::new(),
            ),
            node(
                None,
                PATCH_OUTPUT,
                "Output",
                "What the deck shows",
                &[(PATCH_IN, "Result")],
                Vec::new(),
            ),
            node(
                Some("fs_blend"),
                "patch.blend",
                "Blend",
                "Lays one picture over another with any blend mode",
                &[(PATCH_IN, "Back"), ("second", "Front")],
                vec![
                    options("mode", "Mode", &modes),
                    slider("amount", "Amount", UNIT, 1.0),
                ],
            ),
            node(
                Some("fs_mask"),
                "patch.mask",
                "Mask",
                "Cuts a picture out with the brightness or opacity of another",
                &[(PATCH_IN, "Picture"), ("second", "Mask")],
                vec![
                    options(
                        "channel",
                        "Use",
                        &["Brightness", "Opacity", "Red", "Green", "Blue"],
                    ),
                    toggle("invert", "Invert"),
                    slider("low", "Black point", UNIT, 0.0),
                    slider("high", "White point", UNIT, 1.0),
                    slider("amount", "Amount", UNIT, 1.0),
                ],
            ),
            node(
                Some("fs_transform"),
                "patch.transform",
                "Transform",
                "Moves, sizes and turns a picture",
                &[(PATCH_IN, "Picture")],
                vec![
                    slider("x", "X", [-2.0, 2.0], 0.0),
                    slider("y", "Y", [-2.0, 2.0], 0.0),
                    slider("scale", "Size", [0.05, 4.0], 1.0),
                    slider("rotation", "Rotation", [-1.0, 1.0], 0.0),
                    options("edge", "Outside", &["Empty", "Repeat", "Mirror", "Stretch"]),
                ],
            ),
            node(
                Some("fs_soften"),
                "patch.soften",
                "Soften",
                "Blurs a picture or the edge of a mask",
                &[(PATCH_IN, "Picture")],
                vec![slider("radius", "Radius", [0.0, 80.0], 12.0)],
            ),
            node(
                Some("fs_color"),
                "patch.color",
                "Color",
                "One flat color",
                &[],
                vec![
                    slider("red", "Red", UNIT, 0.5),
                    slider("green", "Green", UNIT, 0.5),
                    slider("blue", "Blue", UNIT, 0.5),
                    slider("opacity", "Opacity", UNIT, 1.0),
                ],
            ),
            node(
                Some("fs_gradient"),
                "patch.gradient",
                "Gradient",
                "From one color to another, along a line or outward",
                &[],
                vec![
                    options("shape", "Shape", &["Straight", "Round"]),
                    slider("angle", "Angle", [-1.0, 1.0], 0.25),
                    slider("x", "Center X", UNIT, 0.5),
                    slider("y", "Center Y", UNIT, 0.5),
                    slider("size", "Length", [0.01, 3.0], 1.0),
                    slider("start-red", "Start red", UNIT, 0.0),
                    slider("start-green", "Start green", UNIT, 0.0),
                    slider("start-blue", "Start blue", UNIT, 0.0),
                    slider("end-red", "End red", UNIT, 1.0),
                    slider("end-green", "End green", UNIT, 1.0),
                    slider("end-blue", "End blue", UNIT, 1.0),
                ],
            ),
            node(
                Some("fs_noise"),
                "patch.noise",
                "Noise",
                "Drifting clouds, for texture or as a mask",
                &[],
                vec![
                    slider("size", "Size", [0.01, 1.0], 0.2),
                    slider("detail", "Detail", [1.0, 6.0], 4.0),
                    slider("speed", "Speed", [0.0, 4.0], 0.3),
                    slider("contrast", "Contrast", [0.0, 8.0], 2.0),
                    slider("brightness", "Brightness", [-0.5, 0.5], 0.0),
                    slider("seed", "Variation", [0.0, 100.0], 0.0),
                ],
            ),
            node(
                Some("fs_shape"),
                "patch.shape",
                "Shape",
                "A white rectangle or ellipse, for masks and flat graphics",
                &[],
                vec![
                    options("shape", "Shape", &["Rectangle", "Ellipse"]),
                    slider("x", "Center X", UNIT, 0.5),
                    slider("y", "Center Y", UNIT, 0.5),
                    slider("width", "Width", [0.0, 1.5], 0.5),
                    slider("height", "Height", [0.0, 1.5], 0.5),
                    slider("rotation", "Rotation", [-1.0, 1.0], 0.0),
                    slider("softness", "Softness", UNIT, 0.02),
                    toggle("invert", "Invert"),
                ],
            ),
        ]
    })
}

/// Entry points of the built-in nodes, in the order of their programs.
pub(crate) fn builtin_entries() -> impl Iterator<Item = &'static str> {
    builtins().iter().filter_map(|node| node.entry)
}

fn effect_schema(
    id: &str,
    name: &str,
    description: &str,
    parameters: &[EffectParameterSchema],
    resources: &EffectResourceSchema,
) -> PatchNodeSchema {
    let mut inputs = vec![PatchInput {
        id: PATCH_IN,
        label: "Picture".to_owned(),
    }];
    if resources.layers_below.is_some() {
        inputs.push(PatchInput {
            id: BELOW_PORT,
            label: "Background".to_owned(),
        });
    }
    if let Some(picture) = &resources.picture {
        inputs.push(PatchInput {
            id: IMAGE_PORT,
            label: picture.label.clone(),
        });
    }
    let mut all = vec![slider(WET, "Mix", [0.0, 1.0], 1.0)];
    all.extend(parameters.iter().cloned());
    PatchNodeSchema {
        kind: format!("{PATCH_EFFECT_PREFIX}{id}"),
        name: name.to_owned(),
        description: description.to_owned(),
        inputs,
        parameters: all,
        resources: resources.clone(),
    }
}

/// What a node offers, or `None` for a package that is not installed.
pub fn patch_node_schema(
    kind: &str,
    effects: &[EffectDescriptor],
) -> Option<Cow<'static, PatchNodeSchema>> {
    if let Some(node) = builtins().iter().find(|node| node.schema.kind == kind) {
        return Some(Cow::Borrowed(&node.schema));
    }
    let id = kind.strip_prefix(PATCH_EFFECT_PREFIX)?;
    let effect = effects.iter().find(|effect| effect.id == id)?;
    Some(Cow::Owned(effect_schema(
        &effect.id,
        &effect.name,
        &effect.description,
        &effect.parameters,
        &effect.resources,
    )))
}

/// The built-in nodes an operator can add.
pub fn patch_builtin_nodes() -> impl Iterator<Item = &'static PatchNodeSchema> {
    builtins()
        .iter()
        .map(|node| &node.schema)
        .filter(|schema| schema.kind != PATCH_OUTPUT)
}

/// Every setting of a patch under the id it has among the deck's effect
/// parameters, with its node's name in front of its label.
pub fn patch_parameters(
    patch: &DeckPatch,
    effects: &[EffectDescriptor],
) -> Vec<EffectParameterSchema> {
    let mut all = Vec::new();
    for node in &patch.graph.nodes {
        let Some(schema) = patch_node_schema(&node.kind, effects) else {
            continue;
        };
        let name = if node.label.is_empty() {
            &schema.name
        } else {
            &node.label
        };
        all.extend(
            schema
                .parameters
                .iter()
                .map(|parameter| EffectParameterSchema {
                    id: node_parameter(node.id, &parameter.id),
                    label: format!("{name} · {}", parameter.label),
                    group: name.clone(),
                    ..parameter.clone()
                }),
        );
    }
    all
}

/// The settings and resources of an installed package.
pub(crate) type PackageSchema = (Vec<EffectParameterSchema>, EffectResourceSchema);

/// Where a pass takes a picture from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tap {
    Picture,
    Below,
    Slot(usize),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Program {
    /// Index into [`builtin_entries`].
    Builtin(usize),
    Effect(String),
}

/// One pass of a patch.
#[derive(Debug)]
pub(crate) struct Step {
    pub node: NodeId,
    pub program: Program,
    /// The node's settings: the id among the deck's parameters, the default
    /// and the range, in the order the shader reads them.
    pub parameters: Vec<(String, EffectParameterSchema)>,
    pub wet: Option<String>,
    pub first: Option<Tap>,
    pub second: Option<Tap>,
    pub below: Option<Tap>,
    pub image: Option<Tap>,
    pub resources: EffectResourceSchema,
    pub files: EffectFiles,
    pub slot: usize,
}

impl Step {
    /// The deck's layers below are read, by wire or because nothing else is
    /// wired to an effect that wants them.
    pub fn reads_below(&self, settings: &HashMap<&str, f32>) -> bool {
        [self.first, self.second, self.below, self.image].contains(&Some(Tap::Below))
            || self.below.is_none()
                && self.resources.layers_below.as_ref().is_some_and(|below| {
                    match &below.while_parameter {
                        Some(gate) => self
                            .parameters
                            .iter()
                            .find(|(_, schema)| schema.id == *gate)
                            .is_some_and(|(id, schema)| {
                                settings
                                    .get(id.as_str())
                                    .copied()
                                    .unwrap_or(schema.default)
                                    .abs()
                                    > 0.0001
                            }),
                        None => true,
                    }
                })
    }
}

/// A patch as a list of passes over a few shared textures.
#[derive(Debug)]
pub(crate) struct CompiledPatch {
    pub steps: Vec<Step>,
    /// The result; without one the deck shows nothing.
    pub output: Option<Tap>,
    /// Nodes that reach the output. The others only run to be looked at.
    pub live: BTreeSet<NodeId>,
    pub feeding: BTreeMap<NodeId, BTreeSet<NodeId>>,
    /// Where each node's picture can be found, the output's included.
    pub taps: BTreeMap<NodeId, Tap>,
}

/// Turns a patch into passes. Nodes whose package is not in `packages` are
/// left out and what they stood between is joined.
pub(crate) fn compile_patch(
    patch: &DeckPatch,
    packages: &dyn Fn(&str) -> Option<PackageSchema>,
    extent: [u32; 2],
) -> Result<CompiledPatch, String> {
    patch.validate().map_err(|error| error.to_string())?;
    let mut patch = patch.clone();
    let mut schemas: BTreeMap<String, PatchNodeSchema> = BTreeMap::new();
    for node in patch.graph.nodes.clone() {
        if schemas.contains_key(&node.kind) {
            continue;
        }
        let schema = patch_node_schema(&node.kind, &[])
            .map(Cow::into_owned)
            .or_else(|| {
                let id = node.kind.strip_prefix(PATCH_EFFECT_PREFIX)?;
                let (parameters, resources) = packages(id)?;
                Some(effect_schema(id, id, "", &parameters, &resources))
            });
        match schema {
            Some(schema) => {
                schemas.insert(node.kind.clone(), schema);
            }
            None => {
                let _ = patch.remove(node.id);
            }
        }
    }
    let known: BTreeSet<_> = patch.graph.nodes.iter().map(|node| node.id).collect();
    // A package that changed may have dropped an input.
    let kinds: HashMap<_, _> = patch
        .graph
        .nodes
        .iter()
        .map(|node| (node.id, node.kind.clone()))
        .collect();
    patch.graph.edges.retain(|edge| {
        known.contains(&edge.from.node)
            && kinds.get(&edge.to.node).is_some_and(|kind| {
                schemas[kind]
                    .inputs
                    .iter()
                    .any(|input| input.id == edge.to.port)
            })
    });
    let mut registry = NodeRegistry::default();
    for (kind, schema) in &schemas {
        let inputs: Vec<_> = schema.inputs.iter().map(|input| input.id).collect();
        registry
            .register(picture_node_contract(kind, &inputs))
            .map_err(|error| error.to_string())?;
    }
    let budget = CompileBudget {
        composition_extent: extent.map(|side| side.max(1)),
        maximum_gpu_us: u64::MAX,
        maximum_texture_bytes: 2 << 30,
    };
    let plan = GraphCompiler::new(&registry, budget)
        .compile(&patch.graph)
        .map_err(|error| error.to_string())?;
    let slots: HashMap<_, _> = plan
        .resources()
        .iter()
        .map(|resource| (resource.producer, resource.slot as usize))
        .collect();
    let mut taps = BTreeMap::new();
    let mut steps = Vec::new();
    for node in plan.nodes() {
        let tap = |port: &str| taps.get(&patch.source(node.id, port)?).copied();
        match node.kind.as_str() {
            PATCH_PICTURE => {
                taps.insert(node.id, Tap::Picture);
                continue;
            }
            PATCH_BELOW => {
                taps.insert(node.id, Tap::Below);
                continue;
            }
            PATCH_OUTPUT => {
                if let Some(tap) = tap(PATCH_IN) {
                    taps.insert(node.id, tap);
                }
                continue;
            }
            _ => {}
        }
        let schema = &schemas[&node.kind];
        let program = match node.kind.strip_prefix(PATCH_EFFECT_PREFIX) {
            Some(id) => Program::Effect(id.to_owned()),
            None => Program::Builtin(
                builtins()
                    .iter()
                    .filter(|builtin| builtin.entry.is_some())
                    .position(|builtin| builtin.schema.kind == node.kind)
                    .ok_or("a node cannot be drawn")?,
            ),
        };
        let effect = matches!(program, Program::Effect(_));
        let slot = slots[&node.id];
        steps.push(Step {
            node: node.id,
            program,
            parameters: schema
                .parameters
                .iter()
                .filter(|parameter| parameter.id != WET)
                .map(|parameter| (node_parameter(node.id, &parameter.id), parameter.clone()))
                .collect(),
            wet: effect.then(|| node_parameter(node.id, WET)),
            first: tap(PATCH_IN),
            second: tap("second"),
            below: tap(BELOW_PORT),
            image: tap(IMAGE_PORT),
            resources: schema.resources.clone(),
            files: patch.files.get(&node.id).cloned().unwrap_or_default(),
            slot,
        });
        taps.insert(node.id, Tap::Slot(slot));
    }
    let output = patch.output().ok_or("a patch needs an output")?;
    let feeding: BTreeMap<_, _> = known.iter().map(|id| (*id, patch.feeding(*id))).collect();
    Ok(CompiledPatch {
        steps,
        output: taps.get(&output).copied(),
        live: feeding[&output].clone(),
        feeding,
        taps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> String {
        [
            include_str!("../shaders/blend.wgsl"),
            include_str!("../shaders/patch_nodes.wgsl"),
        ]
        .concat()
    }

    #[test]
    fn every_built_in_node_has_its_shader() {
        let module = naga::front::wgsl::parse_str(&source()).expect("patch nodes parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("patch nodes validate");
        for entry in builtin_entries().chain(["fs_output", "fs_preview"]) {
            assert!(
                module.entry_points.iter().any(|point| point.name == entry),
                "{entry}"
            );
        }
        for node in builtins() {
            let parameters = &node.schema.parameters;
            assert!(parameters.len() <= crate::DECK_EFFECT_PARAMETER_CAPACITY);
            for parameter in parameters {
                assert!((parameter.minimum..=parameter.maximum).contains(&parameter.default));
            }
        }
        for (index, mode) in LayerBlendMode::ALL.into_iter().enumerate() {
            assert_eq!(mode.code() as usize, index, "the blend node counts on it");
        }
    }

    #[test]
    fn a_missing_package_is_joined_over_and_idle_nodes_are_told_apart() {
        let mut patch = DeckPatch::default();
        let lost = patch.add("effect.not-here", [0.0; 2]).unwrap();
        patch.insert_after(NodeId(1), lost).unwrap();
        let soft = patch.add("patch.soften", [0.0; 2]).unwrap();
        patch.insert_after(lost, soft).unwrap();
        let idle = patch.add("patch.noise", [0.0; 2]).unwrap();
        let compiled = compile_patch(&patch, &|_| None, [64, 64]).unwrap();
        assert_eq!(compiled.steps.len(), 2);
        let step = compiled.steps.iter().find(|s| s.node == soft).unwrap();
        assert_eq!(step.first, Some(Tap::Picture));
        assert_eq!(step.parameters[0].0, format!("n{}-radius", soft.0));
        assert_eq!(compiled.output, Some(Tap::Slot(step.slot)));
        assert!(compiled.live.contains(&soft) && !compiled.live.contains(&idle));
        assert_eq!(patch_parameters(&patch, &[]).len(), 1 + 6);
    }

    #[test]
    fn layers_below_are_only_drawn_when_a_node_uses_them() {
        let resources = EffectResourceSchema {
            layers_below: Some(crate::EffectBelowResource {
                while_parameter: Some("wrap".to_owned()),
            }),
            ..EffectResourceSchema::default()
        };
        let packages = |_: &str| {
            Some((
                vec![slider("wrap", "Wrap", [0.0, 1.0], 0.0)],
                resources.clone(),
            ))
        };
        let mut patch = DeckPatch::default();
        let key = patch.add("effect.key", [0.0; 2]).unwrap();
        patch.insert_after(NodeId(1), key).unwrap();
        let compiled = compile_patch(&patch, &packages, [64, 64]).unwrap();
        assert!(!compiled.steps[0].reads_below(&HashMap::new()));
        let id = node_parameter(key, "wrap");
        assert!(compiled.steps[0].reads_below(&HashMap::from([(id.as_str(), 0.5)])));
        let color = patch.add("patch.color", [0.0; 2]).unwrap();
        patch.connect(color, key, BELOW_PORT).unwrap();
        let compiled = compile_patch(&patch, &packages, [64, 64]).unwrap();
        let step = compiled.steps.iter().find(|step| step.node == key).unwrap();
        assert!(!step.reads_below(&HashMap::from([(id.as_str(), 0.5)])));
    }
}
