//! A deck's effect as a graph of nodes the operator wires up.
//!
//! The patch holds the structure: which nodes there are, where they sit on the
//! canvas, how they are connected and which files they read. Their settings
//! live with the deck's other effect parameters under [`node_parameter`], so
//! that controllers, modulation, snapshots and cues treat them the same way.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    ColorSpace, Edge, FallbackBehavior, NodeContract, NodeId, NodeInstance, PortContract, PortType,
    ProjectGraph, RateDomain, ResolutionPolicy,
};

/// The deck's own picture.
pub const PATCH_PICTURE: &str = "patch.picture";
/// What the audience sees of the decks underneath.
pub const PATCH_BELOW: &str = "patch.below";
/// What the deck shows. Every patch has exactly one.
pub const PATCH_OUTPUT: &str = "patch.output";
/// An effect package: this prefix and the package's id.
pub const PATCH_EFFECT_PREFIX: &str = "effect.";
/// The one output every node but [`PATCH_OUTPUT`] has.
pub const PATCH_OUT: &str = "out";
/// The input a picture passes through.
pub const PATCH_IN: &str = "in";
pub const MAX_PATCH_NODES: usize = 32;

/// Files an effect reads besides the picture it is given.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct EffectFiles {
    /// A still picture, such as a clean plate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<PathBuf>,
    /// A `.cube` color lookup table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lut: Option<PathBuf>,
}

impl EffectFiles {
    pub fn is_empty(&self) -> bool {
        self.picture.is_none() && self.lut.is_none()
    }

    pub fn iter(&self) -> impl Iterator<Item = &PathBuf> {
        self.picture.iter().chain(&self.lut)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        self.picture.iter_mut().chain(&mut self.lut)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeckPatch {
    pub graph: ProjectGraph,
    /// Where each node sits on the canvas.
    #[serde(default)]
    pub positions: BTreeMap<NodeId, [f32; 2]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<NodeId, EffectFiles>,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum PatchError {
    #[error("a patch holds at most {MAX_PATCH_NODES} nodes")]
    Full,
    #[error("that wire would feed a node its own result")]
    Loop,
    #[error("the node is not in this patch")]
    Missing,
    #[error("the output cannot be removed")]
    Output,
    #[error("the patch is damaged: {0}")]
    Damaged(String),
}

/// The id of a node's setting among its deck's effect parameters.
pub fn node_parameter(node: NodeId, parameter: &str) -> String {
    format!("n{}-{parameter}", node.0)
}

/// The node and setting an id from [`node_parameter`] stands for.
pub fn split_node_parameter(id: &str) -> Option<(NodeId, &str)> {
    let (node, parameter) = id.strip_prefix('n')?.split_once('-')?;
    Some((NodeId(node.parse().ok()?), parameter))
}

impl Default for DeckPatch {
    /// The deck's picture, straight to the output.
    fn default() -> Self {
        let mut patch = Self {
            graph: ProjectGraph::default(),
            positions: BTreeMap::new(),
            files: BTreeMap::new(),
        };
        patch.put(NodeId(1), PATCH_PICTURE, [40.0, 120.0]);
        patch.put(NodeId(2), PATCH_OUTPUT, [520.0, 120.0]);
        patch.graph.edges.push(Edge::new(1, PATCH_OUT, 2, PATCH_IN));
        patch
    }
}

impl DeckPatch {
    fn put(&mut self, id: NodeId, kind: &str, position: [f32; 2]) {
        self.graph.nodes.push(NodeInstance::new(id.0, kind));
        self.positions.insert(id, position);
    }

    pub fn node(&self, id: NodeId) -> Option<&NodeInstance> {
        self.graph.nodes.iter().find(|node| node.id == id)
    }

    pub fn output(&self) -> Option<NodeId> {
        self.graph
            .nodes
            .iter()
            .find(|node| node.kind == PATCH_OUTPUT)
            .map(|node| node.id)
    }

    /// The node feeding an input.
    pub fn source(&self, node: NodeId, port: &str) -> Option<NodeId> {
        self.graph
            .edges
            .iter()
            .find(|edge| edge.to.node == node && edge.to.port == port)
            .map(|edge| edge.from.node)
    }

    /// Ids are never used twice, so a setting cannot end up on a new node.
    pub fn add(&mut self, kind: &str, position: [f32; 2]) -> Result<NodeId, PatchError> {
        if self.graph.nodes.len() >= MAX_PATCH_NODES {
            return Err(PatchError::Full);
        }
        let highest = self.graph.nodes.iter().map(|node| node.id.0).max();
        let id = NodeId(highest.unwrap_or(0).max(self.graph.revision.0) + 1);
        self.graph.revision.0 = id.0;
        self.put(id, kind, position);
        Ok(id)
    }

    /// Takes a node out and joins what it stood between.
    pub fn remove(&mut self, id: NodeId) -> Result<(), PatchError> {
        let node = self.node(id).ok_or(PatchError::Missing)?;
        if node.kind == PATCH_OUTPUT {
            return Err(PatchError::Output);
        }
        let source = self.source(id, PATCH_IN);
        self.graph.nodes.retain(|node| node.id != id);
        self.graph.edges.retain_mut(|edge| {
            if edge.to.node == id {
                return false;
            }
            if edge.from.node == id {
                let Some(source) = source else {
                    return false;
                };
                edge.from.node = source;
            }
            true
        });
        self.positions.remove(&id);
        self.files.remove(&id);
        Ok(())
    }

    /// Whether `from`'s result reaches `to`.
    fn reaches(&self, from: NodeId, to: NodeId) -> bool {
        let mut seen = BTreeSet::new();
        let mut open = vec![from];
        while let Some(node) = open.pop() {
            if node == to {
                return true;
            }
            if seen.insert(node) {
                let next = self.graph.edges.iter().filter(|e| e.from.node == node);
                open.extend(next.map(|edge| edge.to.node));
            }
        }
        false
    }

    /// Wires a node's result to an input, in place of what was there.
    pub fn connect(&mut self, from: NodeId, to: NodeId, port: &str) -> Result<(), PatchError> {
        let source = self.node(from).ok_or(PatchError::Missing)?;
        if source.kind == PATCH_OUTPUT || self.node(to).is_none() {
            return Err(PatchError::Missing);
        }
        if self.reaches(to, from) {
            return Err(PatchError::Loop);
        }
        self.disconnect(to, port);
        self.graph
            .edges
            .push(Edge::new(from.0, PATCH_OUT, to.0, port));
        Ok(())
    }

    pub fn disconnect(&mut self, to: NodeId, port: &str) {
        self.graph
            .edges
            .retain(|edge| edge.to.node != to || edge.to.port != port);
    }

    /// Puts a node behind another: everything `after` fed is fed by `node`
    /// from now on.
    pub fn insert_after(&mut self, after: NodeId, node: NodeId) -> Result<(), PatchError> {
        if self.reaches(node, after) {
            return Err(PatchError::Loop);
        }
        for edge in &mut self.graph.edges {
            if edge.from.node == after {
                edge.from.node = node;
            }
        }
        self.connect(after, node, PATCH_IN)
    }

    /// Every node whose result can be seen at `node`, itself included.
    pub fn feeding(&self, node: NodeId) -> BTreeSet<NodeId> {
        let mut found = BTreeSet::new();
        let mut open = vec![node];
        while let Some(node) = open.pop() {
            if found.insert(node) {
                let edges = self.graph.edges.iter().filter(|e| e.to.node == node);
                open.extend(edges.map(|edge| edge.from.node));
            }
        }
        found
    }

    /// Checks a patch from a file. Unknown node kinds are fine: they may
    /// belong to a package that is not installed here.
    pub fn validate(&self) -> Result<(), PatchError> {
        let damaged = |what: &str| Err(PatchError::Damaged(what.to_owned()));
        if self.graph.nodes.len() > MAX_PATCH_NODES {
            return Err(PatchError::Full);
        }
        let mut ids = BTreeSet::new();
        for node in &self.graph.nodes {
            if !ids.insert(node.id) || node.kind.len() > 96 || node.kind.is_empty() {
                return damaged("a node is there twice or has no kind");
            }
        }
        let outputs = self.graph.nodes.iter().filter(|n| n.kind == PATCH_OUTPUT);
        if outputs.count() != 1 {
            return damaged("it needs exactly one output");
        }
        if self.positions.values().flatten().any(|v| !v.is_finite()) {
            return damaged("a node has no place");
        }
        let mut inputs = BTreeSet::new();
        for Edge { from, to } in &self.graph.edges {
            if !ids.contains(&from.node) || !ids.contains(&to.node) || from.port != PATCH_OUT {
                return damaged("a wire leads nowhere");
            }
            if !inputs.insert((to.node, &to.port)) {
                return damaged("an input has two wires");
            }
            if self.reaches(to.node, from.node) {
                return Err(PatchError::Loop);
            }
        }
        Ok(())
    }
}

/// The contract of a node that draws one picture from others.
pub fn picture_node_contract(kind: &str, inputs: &[&str]) -> NodeContract {
    let mut ports: Vec<_> = inputs
        .iter()
        .map(|name| PortContract::input(*name, PortType::Texture2d, false))
        .collect();
    if kind != PATCH_OUTPUT {
        ports.push(PortContract::output(PATCH_OUT, PortType::Texture2d));
    }
    NodeContract {
        kind: kind.to_owned(),
        version: 1,
        domain: RateDomain::VideoFrame,
        ports,
        latency_frames: 0,
        deterministic: true,
        stateful: false,
        realtime_safe: true,
        temporal_break: false,
        quality_levels: Vec::new(),
        fallback: FallbackBehavior::Bypass,
        permissions: BTreeSet::new(),
        resolution: ResolutionPolicy::Inherit,
        color_space: ColorSpace::LinearSrgb,
        estimated_gpu_us: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CompileBudget, GraphCompiler, NodeRegistry};

    fn chain() -> (DeckPatch, NodeId, NodeId) {
        let mut patch = DeckPatch::default();
        let first = patch.add("effect.one", [0.0; 2]).unwrap();
        patch.insert_after(NodeId(1), first).unwrap();
        let second = patch.add("effect.two", [0.0; 2]).unwrap();
        patch.insert_after(first, second).unwrap();
        (patch, first, second)
    }

    #[test]
    fn nodes_join_a_chain_and_leave_it_whole() {
        let (mut patch, first, second) = chain();
        let output = patch.output().unwrap();
        assert_eq!(patch.source(output, PATCH_IN), Some(second));
        assert_eq!(patch.source(second, PATCH_IN), Some(first));
        assert_eq!(patch.source(first, PATCH_IN), Some(NodeId(1)));
        patch.remove(first).unwrap();
        assert_eq!(patch.source(second, PATCH_IN), Some(NodeId(1)));
        assert_eq!(patch.remove(output), Err(PatchError::Output));
        patch.validate().unwrap();
        // The removed node's id is spent.
        assert!(patch.add("effect.one", [0.0; 2]).unwrap() > second);
    }

    #[test]
    fn a_wire_cannot_close_a_loop_and_replaces_the_one_before() {
        let (mut patch, first, second) = chain();
        assert_eq!(
            patch.connect(second, first, PATCH_IN),
            Err(PatchError::Loop)
        );
        assert_eq!(patch.connect(first, first, "mask"), Err(PatchError::Loop));
        assert_eq!(patch.source(first, PATCH_IN), Some(NodeId(1)));
        patch.connect(NodeId(1), second, PATCH_IN).unwrap();
        assert_eq!(patch.source(second, PATCH_IN), Some(NodeId(1)));
        patch.validate().unwrap();
        let edge = Edge::new(second.0, PATCH_OUT, first.0, PATCH_IN);
        patch.disconnect(first, PATCH_IN);
        patch.connect(first, second, PATCH_IN).unwrap();
        patch.graph.edges.push(edge);
        assert_eq!(patch.validate(), Err(PatchError::Loop));
    }

    #[test]
    fn a_patch_survives_a_file_and_compiles_with_shared_textures() {
        let (mut patch, first, second) = chain();
        patch.files.insert(
            second,
            EffectFiles {
                lut: Some("looks/night.cube".into()),
                ..EffectFiles::default()
            },
        );
        let third = patch.add("effect.one", [5.0, 6.0]).unwrap();
        patch.insert_after(second, third).unwrap();
        let text = serde_json::to_string(&patch).unwrap();
        assert_eq!(serde_json::from_str::<DeckPatch>(&text).unwrap(), patch);

        let mut registry = NodeRegistry::default();
        for (kind, inputs) in [
            (PATCH_PICTURE, &[][..]),
            (PATCH_OUTPUT, &[PATCH_IN]),
            ("effect.one", &[PATCH_IN]),
            ("effect.two", &[PATCH_IN]),
        ] {
            registry
                .register(picture_node_contract(kind, inputs))
                .unwrap();
        }
        let plan = GraphCompiler::new(&registry, CompileBudget::default())
            .compile(&patch.graph)
            .unwrap();
        let order: Vec<_> = plan.nodes().iter().map(|node| node.id).collect();
        assert_eq!(order, [NodeId(1), first, second, third, NodeId(2)]);
        let slots = plan.resources().iter().map(|r| r.slot).max().unwrap();
        assert_eq!(slots, 1, "a chain needs two textures however long it is");
    }

    #[test]
    fn settings_are_named_after_their_node() {
        let id = node_parameter(NodeId(12), "key-red");
        assert_eq!(id, "n12-key-red");
        assert_eq!(split_node_parameter(&id), Some((NodeId(12), "key-red")));
        assert_eq!(split_node_parameter("noise-amount"), None);
        assert_eq!(split_node_parameter("amount"), None);
    }
}
