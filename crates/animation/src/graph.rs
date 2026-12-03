use std::{borrow::Cow, collections::HashMap, fmt, ops::Deref};

use concerto_foundation::assets::{
    Asset, CreatableAsset, LoadableAsset,
    asset_server::{AssetLoadContext, AssetServer},
    asset_store::AssetStore,
    handle::{AssetHandle, LiveLeaves},
};
use concerto_name::Name;
use concerto_reflect::{
    EncodeError, JsonLeaf, Reflect, ReflectJson, ReflectedValue, TypeRegistration, TypeRegistry,
    ValueWarning, to_json,
};
use glam::Vec2;
use log::warn;
use petgraph::{
    Direction::{Incoming, Outgoing},
    algo::has_path_connecting,
    graph::{DiGraph, Neighbors, NodeIndex},
    visit::{Dfs, DfsPostOrder, Walker},
};
use uuid::Uuid;

use crate::{
    blackboard::AnimationBlackboard,
    evaluation::{AnimationGraphContext, AnimationGraphEvaluator, DriveContext},
    message::resolve_message_types,
    node::{
        AnimationNode, ErasedAnimationNode, LayerNode, NodeState, PlaceholderNode,
        ReflectAnimationNode, ResultNode, blend_space::BlendSpace2DBuilderContext,
        state_machine::AnimationStateMachineState,
    },
    param::Param,
    player::ActiveNodeState,
    pose::{AnimationFrame, EvaluatedFrame, FramePool, RootMotion, WeightedMotion},
};

type AnimationDirectedGraph = DiGraph<AnimationNodeData, ()>;

static PLACEHOLDER: PlaceholderNode = PlaceholderNode {};

/// One node as a graph holds it.
///
/// A node is `Stored` until built and `Live` once built. One that could not be built becomes a
/// `Placeholder`, which plays as [`PlaceholderNode`] and keeps the value it could not build.
///
/// It reflects as a leaf, so a node can hold another, as a slot's entry does. Its JSON form is
/// `{ "type": <type path>, "value": { ...fields } }`, read and written with the registry.
#[derive(Reflect)]
#[reflect(opaque, Json)]
pub enum AnimationNodeData {
    /// Read from a file, not yet built into the node's type.
    Stored {
        /// The registry key of the node's type.
        type_name: String,
        /// The node's reflected fields.
        value: ReflectedValue,
    },
    /// Built into the node's type, ready to play.
    Live {
        /// The registry key of the node's type.
        type_name: String,
        /// The built node.
        node: Box<dyn ErasedAnimationNode>,
    },
    /// A node that could not be built; it plays as [`PlaceholderNode`].
    Placeholder {
        /// The registry key the node was stored under.
        type_name: String,
        /// The reflected fields that could not be built, kept so a save writes them back.
        value: ReflectedValue,
    },
}

impl AnimationNodeData {
    /// The stored data of a typed node.
    ///
    /// # Panics
    ///
    /// Panics if `node` cannot be encoded through reflection.
    pub fn of<T: AnimationNode>(node: &T) -> Self {
        Self::Stored {
            type_name: std::any::type_name::<T>().to_owned(),
            value: ReflectedValue::encode(node)
                .expect("an animation node encodes through reflection"),
        }
    }

    /// The data of a node that is already built, which plays without [`AnimationGraph::make_live`].
    pub fn from_live(node: Box<dyn ErasedAnimationNode>) -> Self {
        Self::Live {
            type_name: node.as_reflect().type_name().to_owned(),
            node,
        }
    }

    /// The registry key of the node's type.
    pub fn type_name(&self) -> &str {
        match self {
            Self::Stored { type_name, .. }
            | Self::Live { type_name, .. }
            | Self::Placeholder { type_name, .. } => type_name,
        }
    }

    /// The reflected value a save writes.
    ///
    /// # Errors
    ///
    /// Returns an [`EncodeError`] when a live node cannot be encoded through reflection.
    pub fn value(&self) -> Result<Cow<'_, ReflectedValue>, EncodeError> {
        match self {
            Self::Stored { value, .. } | Self::Placeholder { value, .. } => {
                Ok(Cow::Borrowed(value))
            }
            Self::Live { node, .. } => ReflectedValue::encode(node.as_reflect()).map(Cow::Owned),
        }
    }

    /// Builds the node from its stored value, or from a placeholder's kept value, loading handles through `leaves`.
    ///
    /// A node that cannot be built becomes a placeholder. `label` names the node in the warnings
    /// returned, such as `node 3`. A live node is left alone.
    pub fn make_live(
        &mut self,
        registry: &TypeRegistry,
        leaves: &mut LiveLeaves,
        label: &str,
    ) -> Vec<ValueWarning> {
        let (Self::Stored { type_name, value } | Self::Placeholder { type_name, value }) = self
        else {
            return Vec::new();
        };
        let failure = match registry
            .get_by_name(type_name)
            .and_then(|registration| registration.data::<ReflectAnimationNode>().copied())
        {
            Some(data) => {
                let (mut built, node_warnings) = (data.from_value)(value, leaves);
                if node_warnings.is_empty() {
                    let checked = resolve_message_types(built.as_reflect_mut(), registry)
                        .into_iter()
                        .chain(built.make_live(registry, leaves));
                    let warnings = checked
                        .map(|warning| ValueWarning {
                            path: type_name.clone(),
                            reason: format!("{label} {}: {}", warning.path, warning.reason),
                        })
                        .collect();
                    *self = Self::Live {
                        type_name: std::mem::take(type_name),
                        node: built,
                    };
                    return warnings;
                }
                node_warnings
                    .into_iter()
                    .map(|warning| format!("{label} replaced by a placeholder: {warning}"))
                    .collect()
            }
            None => vec![format!(
                "{label} replaced by a placeholder: type is not registered as an animation node"
            )],
        };
        let warnings = failure
            .into_iter()
            .map(|reason: String| ValueWarning {
                path: type_name.clone(),
                reason,
            })
            .collect();
        *self = Self::Placeholder {
            type_name: std::mem::take(type_name),
            value: std::mem::replace(value, ReflectedValue::List(Vec::new())),
        };
        warnings
    }

    /// The node that plays: the live one, the placeholder, or none before the graph is made live.
    pub fn live(&self) -> Option<&dyn ErasedAnimationNode> {
        match self {
            Self::Stored { .. } => None,
            Self::Live { node, .. } => Some(node.as_ref()),
            Self::Placeholder { .. } => Some(&PLACEHOLDER),
        }
    }

    /// The live node to edit in place; none for a stored node or a placeholder.
    pub fn live_mut(&mut self) -> Option<&mut dyn ErasedAnimationNode> {
        match self {
            Self::Live { node, .. } => Some(node.as_mut()),
            Self::Stored { .. } | Self::Placeholder { .. } => None,
        }
    }
}

impl JsonLeaf for AnimationNodeData {
    fn to_json(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn from_json(_: &serde_json::Value) -> Result<Self, String> {
        Err("a node's JSON form needs the type registry".to_owned())
    }

    fn to_json_with(&self, registry: &TypeRegistry) -> serde_json::Value {
        let value = match self {
            Self::Live { node, .. } => to_json(node.as_reflect(), registry),
            Self::Stored { type_name, value } => registry
                .get_by_name(type_name)
                .and_then(|registration| registration.data::<ReflectAnimationNode>().copied())
                .map_or(serde_json::Value::Null, |data| {
                    let (built, _) =
                        (data.from_value)(value, &mut LiveLeaves::from_parts(registry, None));
                    to_json(built.as_reflect(), registry)
                }),
            Self::Placeholder { .. } => serde_json::Value::Null,
        };
        serde_json::json!({ "type": self.type_name(), "value": value })
    }

    fn from_json_with(value: &serde_json::Value, registry: &TypeRegistry) -> Result<Self, String> {
        let type_name = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .ok_or("expected an object with the node's type path under \"type\" and its fields under \"value\"")?;
        let registration = registry
            .get_by_name(type_name)
            .filter(|registration| registration.data::<ReflectAnimationNode>().is_some())
            .ok_or_else(|| format!("{type_name} is not registered as an animation node"))?;
        let fields = value.get("value").cloned().unwrap_or_default();
        let value =
            ReflectedValue::from_json(&fields, TypeRegistration::type_id(&registration), registry)?;
        Ok(Self::Stored {
            type_name: registration.type_path().to_owned(),
            value,
        })
    }
}

#[derive(serde::Serialize)]
pub(crate) struct StoredRef<'a> {
    pub(crate) type_name: &'a str,
    pub(crate) value: Cow<'a, ReflectedValue>,
}

#[derive(serde::Deserialize)]
pub(crate) struct Stored {
    pub(crate) type_name: String,
    pub(crate) value: ReflectedValue,
}

impl serde::Serialize for AnimationNodeData {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        StoredRef {
            type_name: self.type_name(),
            value: self.value().map_err(serde::ser::Error::custom)?,
        }
        .serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for AnimationNodeData {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let Stored { type_name, value } = Stored::deserialize(deserializer)?;
        Ok(Self::Stored { type_name, value })
    }
}

impl fmt::Debug for AnimationNodeData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let variant = match self {
            Self::Stored { .. } => "Stored",
            Self::Live { .. } => "Live",
            Self::Placeholder { .. } => "Placeholder",
        };
        f.debug_struct(variant)
            .field("type_name", &self.type_name())
            .field("value", &self.value())
            .finish()
    }
}

impl PartialEq for AnimationNodeData {
    fn eq(&self, other: &Self) -> bool {
        self.type_name() == other.type_name()
            && matches!((self.value(), other.value()), (Ok(mine), Ok(theirs)) if mine == theirs)
    }
}

/// The index of a node in an [`AnimationGraph`]; stable while no node is removed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AnimationNodeIndex(NodeIndex);

impl Deref for AnimationNodeIndex {
    type Target = NodeIndex;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<NodeIndex> for AnimationNodeIndex {
    fn from(value: NodeIndex) -> Self {
        AnimationNodeIndex(value)
    }
}

/// Why [`AnimationGraph::connect`] refused a connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectError {
    /// An index does not name a node of the graph.
    NotANode {
        /// The index that names no node.
        index: AnimationNodeIndex,
    },
    /// The child is the result node, which is no node's input.
    ChildIsResult,
    /// The child is already an input of another node.
    ChildHasParent {
        /// The child that already has a parent.
        child: AnimationNodeIndex,
    },
    /// The child already reaches the parent, so the edge would close a cycle.
    Cycle,
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::NotANode { index } => {
                write!(f, "{} is not a node of the graph", index.index())
            }
            ConnectError::ChildIsResult => {
                write!(f, "the result node cannot be an input of another node")
            }
            ConnectError::ChildHasParent { child } => write!(
                f,
                "node {} is already an input of another node",
                child.index()
            ),
            ConnectError::Cycle => write!(f, "the connection would close a cycle"),
        }
    }
}

impl std::error::Error for ConnectError {}

/// A tree of animation nodes that evaluates to one pose per frame, rooted at a result node.
///
/// Each node's inputs are its children, and a node is the input of at most one other node. A
/// graph is built in code with [`Self::add_node`] and [`AnimationNodeContext`], or loaded as an
/// asset, whose nodes are made live on load.
#[derive(Asset, serde::Serialize, serde::Deserialize)]
pub struct AnimationGraph {
    nodes: AnimationDirectedGraph,
    result_node: AnimationNodeIndex,
    #[serde(skip)]
    load_warnings: Vec<ValueWarning>,
}

impl LoadableAsset for AnimationGraph {
    fn on_load(&mut self, context: &AssetLoadContext) -> anyhow::Result<()> {
        let registry = context.type_registry().read();
        self.make_live(&registry, Some(context.asset_server()))?;
        for warning in &self.load_warnings {
            warn!("animation graph {:?}: {warning}", context.asset_id());
        }
        Ok(())
    }
}

impl CreatableAsset for AnimationGraph {
    fn new_asset() -> Self {
        Self::new()
    }
}

impl AnimationGraph {
    /// A graph holding only its result node, which plays the rest pose.
    pub fn new() -> Self {
        let mut nodes = AnimationDirectedGraph::new();
        let result_node = nodes.add_node(AnimationNodeData::of(&ResultNode {}));

        Self {
            nodes,
            result_node: result_node.into(),
            load_warnings: Vec::new(),
        }
    }

    /// Builds every node not yet live from its stored value, loading handles through `server`.
    ///
    /// A node that cannot be built becomes a placeholder and leaves a warning in the graph's
    /// load warnings.
    ///
    /// # Errors
    ///
    /// Returns an error when the graph's result node is not one of its nodes.
    pub fn make_live(
        &mut self,
        registry: &TypeRegistry,
        server: Option<&AssetServer>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.nodes.node_weight(*self.result_node).is_some(),
            "animation graph result node {} is not a node of the graph",
            self.result_node.index()
        );

        let mut leaves = LiveLeaves::from_parts(registry, server);
        let mut warnings = Vec::new();

        for (index, node) in self.nodes.node_weights_mut().enumerate() {
            warnings.extend(node.make_live(registry, &mut leaves, &format!("node {index}")));
        }

        self.load_warnings = warnings;
        Ok(())
    }

    /// Whether every node is live or a placeholder; the player skips a graph that is not.
    pub fn is_live(&self) -> bool {
        self.nodes.node_weights().all(|node| node.live().is_some())
    }

    /// Every node, in node order.
    pub fn nodes(&self) -> impl Iterator<Item = &AnimationNodeData> {
        self.nodes.node_weights()
    }

    /// The nodes that play, in node order; a node not yet made live is left out.
    pub fn live_nodes(&self) -> impl Iterator<Item = &dyn ErasedAnimationNode> {
        self.nodes
            .node_weights()
            .filter_map(AnimationNodeData::live)
    }

    /// What the last [`AnimationGraph::make_live`] could not apply.
    pub fn load_warnings(&self) -> &[ValueWarning] {
        &self.load_warnings
    }

    /// A graph whose result node plays `node`.
    pub fn from_node<T: AnimationNode>(node: T) -> Self {
        let mut graph = Self::new();
        let result_node_index = graph.result_node().index();
        graph.add_node(node, result_node_index);
        graph
    }

    /// Adds `node` as the next input of `output_node` and returns the new node's context.
    pub fn add_node<T: AnimationNode>(
        &mut self,
        node: T,
        output_node: AnimationNodeIndex,
    ) -> AnimationNodeContext<'_> {
        self.add_stored_node(AnimationNodeData::of(&node), output_node)
    }

    pub(crate) fn add_stored_node(
        &mut self,
        node: AnimationNodeData,
        output_node: AnimationNodeIndex,
    ) -> AnimationNodeContext<'_> {
        let added_node = self.nodes.add_node(node);
        self.nodes.add_edge(*output_node, added_node, ());

        AnimationNodeContext {
            graph: self,
            node_index: added_node.into(),
        }
    }

    /// The context of the result node, to add its input to.
    pub fn result_node(&mut self) -> AnimationNodeContext<'_> {
        let result_node = self.result_node;
        AnimationNodeContext {
            graph: self,
            node_index: result_node,
        }
    }

    /// The nodes the result node reaches, depth first, each node before its inputs.
    pub fn iter(&self) -> impl Iterator<Item = AnimationNodeIndex> + '_ {
        Dfs::new(&self.nodes, *self.result_node)
            .iter(&self.nodes)
            .map(|node_index| node_index.into())
    }

    /// The nodes the result node reaches, depth first, each node after its inputs: the order
    /// the graph evaluates in.
    pub fn iter_post_order(&self) -> impl Iterator<Item = AnimationNodeIndex> + '_ {
        DfsPostOrder::new(&self.nodes, *self.result_node)
            .iter(&self.nodes)
            .map(|node_index| node_index.into())
    }

    /// The node at `node_index` if it is live or a placeholder; `None` if it is still stored or
    /// there is no such node.
    pub fn live_node(&self, node_index: AnimationNodeIndex) -> Option<&dyn ErasedAnimationNode> {
        self.nodes
            .node_weight(*node_index)
            .and_then(AnimationNodeData::live)
    }

    pub(crate) fn get_node_inputs(&self, node_index: AnimationNodeIndex) -> Neighbors<'_, (), u32> {
        self.nodes.neighbors_directed(*node_index, Outgoing)
    }

    /// Every node's index, in node order, whether or not the result node reaches it.
    pub fn node_indices(&self) -> impl Iterator<Item = AnimationNodeIndex> + '_ {
        self.nodes.node_indices().map(AnimationNodeIndex::from)
    }

    /// The node at `index`.
    pub fn node(&self, index: AnimationNodeIndex) -> Option<&AnimationNodeData> {
        self.nodes.node_weight(*index)
    }

    /// The node at `index`, to edit in place.
    pub fn node_mut(&mut self, index: AnimationNodeIndex) -> Option<&mut AnimationNodeData> {
        self.nodes.node_weight_mut(*index)
    }

    /// The index of the result node.
    pub fn result_index(&self) -> AnimationNodeIndex {
        self.result_node
    }

    /// The inputs of the node at `index` in slot order, the order they were added and the order the node evaluates them in.
    pub fn inputs(&self, index: AnimationNodeIndex) -> Vec<AnimationNodeIndex> {
        let mut inputs: Vec<AnimationNodeIndex> = self
            .get_node_inputs(index)
            .map(AnimationNodeIndex::from)
            .collect();
        inputs.reverse();
        inputs
    }

    /// Adds a node that is no node's input yet.
    pub fn insert_node(&mut self, data: AnimationNodeData) -> AnimationNodeIndex {
        self.nodes.add_node(data).into()
    }

    /// Appends `child` as the next input of `parent`.
    ///
    /// # Errors
    ///
    /// Returns a [`ConnectError`] when either index is not a node of the graph, when `child`
    /// is the result node or already has a parent, or when the edge would close a cycle.
    pub fn connect(
        &mut self,
        parent: AnimationNodeIndex,
        child: AnimationNodeIndex,
    ) -> Result<(), ConnectError> {
        for index in [parent, child] {
            if self.nodes.node_weight(*index).is_none() {
                return Err(ConnectError::NotANode { index });
            }
        }
        if child == self.result_node {
            return Err(ConnectError::ChildIsResult);
        }
        if self
            .nodes
            .neighbors_directed(*child, Incoming)
            .next()
            .is_some()
        {
            return Err(ConnectError::ChildHasParent { child });
        }
        if has_path_connecting(&self.nodes, *child, *parent, None) {
            return Err(ConnectError::Cycle);
        }
        self.nodes.add_edge(*parent, *child, ());
        Ok(())
    }
}

impl Default for AnimationGraph {
    fn default() -> Self {
        Self::new()
    }
}

/// A node of a graph being built, to add inputs to; see [`AnimationGraph::add_node`].
pub struct AnimationNodeContext<'a> {
    pub(crate) graph: &'a mut AnimationGraph,
    pub(crate) node_index: AnimationNodeIndex,
}

impl<'a> AnimationNodeContext<'a> {
    /// The node's index in the graph.
    pub fn index(&self) -> AnimationNodeIndex {
        self.node_index
    }

    /// Adds `node` as an input and returns the input's context, so a chain of single inputs reads flat.
    pub fn input<T: AnimationNode>(self, node: T) -> AnimationNodeContext<'a> {
        self.graph.add_node(node, self.node_index)
    }

    /// Adds `node` as an input with no inputs of its own.
    pub fn add_input<T: AnimationNode>(&mut self, node: T) -> &mut Self {
        self.add_input_with(node, |_| {})
    }

    /// Adds `node` as an input and hands its context to `f`.
    pub fn add_input_with<T: AnimationNode>(
        &mut self,
        node: T,
        f: impl FnOnce(AnimationNodeContext<'_>),
    ) -> &mut Self {
        f(self.graph.add_node(node, self.node_index));
        self
    }

    /// Adds a 2D blend space driven by `param` as an input, its points and their inputs added through `f`.
    pub fn add_blend_space_2d_input_with(
        &mut self,
        param: impl Into<Param<Vec2>>,
        f: impl FnOnce(&mut BlendSpace2DBuilderContext<'_>),
    ) -> &mut Self {
        let mut builder_context = BlendSpace2DBuilderContext {
            graph: self.graph,
            output_node_index: self.node_index,
            points: Vec::new(),
            nodes: Vec::new(),
            input: crate::node::blend_space::BlendInput {
                param: param.into(),
            },
        };

        f(&mut builder_context);

        builder_context.build();

        self
    }

    /// Adds `node` as an input, with `base` and then `overlay` as its two inputs.
    pub fn add_layer_input<B: AnimationNode, O: AnimationNode>(
        &mut self,
        node: LayerNode,
        base: B,
        overlay: O,
    ) -> &mut Self {
        self.add_layer_input_with(
            node,
            |mut layer| {
                layer.add_input(base);
            },
            |mut layer| {
                layer.add_input(overlay);
            },
        )
    }

    /// Adds `node` as an input, its base through `base` and then its overlay through `overlay`.
    ///
    /// # Panics
    ///
    /// Panics if `base` or `overlay` does not add exactly one input.
    pub fn add_layer_input_with(
        &mut self,
        node: LayerNode,
        base: impl FnOnce(AnimationNodeContext<'_>),
        overlay: impl FnOnce(AnimationNodeContext<'_>),
    ) -> &mut Self {
        let layer = self.graph.add_node(node, self.node_index).index();
        self.add_layer_side(layer, "base", base);
        self.add_layer_side(layer, "overlay", overlay);
        self
    }

    fn add_layer_side(
        &mut self,
        layer: AnimationNodeIndex,
        closure: &str,
        f: impl FnOnce(AnimationNodeContext<'_>),
    ) {
        let before = self.graph.get_node_inputs(layer).count();
        f(AnimationNodeContext {
            graph: self.graph,
            node_index: layer,
        });
        let added = self.graph.get_node_inputs(layer).count() - before;
        assert!(
            added == 1,
            "add_layer_input_with: the {closure} closure added {added} inputs to the layer node, and must add exactly one"
        );
    }
}

/// One step of the path to a playing node from a player's graph: a node of the graph the step is in and, when the next step is in a state's graph, that state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodePathStep {
    /// The node, in the graph this step is in.
    pub node: AnimationNodeIndex,
    /// The state of the node's state machine whose graph the next step is in, if any.
    pub state: Option<Name>,
}

/// One playing node as [`AnimationGraphState::for_each_node`] visits it; the last step of `path` is the node itself.
pub struct NodeVisit<'a> {
    /// The steps from the player's graph to the node; the last is the node itself.
    pub path: &'a [NodePathStep],
    /// The weight its parent gives the node among its inputs, from 0 to 1; not multiplied down
    /// the path.
    pub weight: f32,
    /// The node being visited.
    pub node: &'a dyn ErasedAnimationNode,
    /// The node's state in the player being walked.
    pub state: &'a NodeState,
}

/// The per-player state of one graph: its handle and its nodes' states.
#[derive(Default)]
pub struct AnimationGraphState {
    graph_handle: Option<AssetHandle<AnimationGraph>>,
    graph_state: HashMap<AnimationNodeIndex, ActiveNodeState>,
    warned_stateless: bool,
}

impl AnimationGraphState {
    pub(crate) fn set_node_weight(&mut self, node_index: &AnimationNodeIndex, weight: f32) {
        if let Some(active_anim) = self.graph_state.get_mut(node_index) {
            active_anim.weight = weight;
        }
    }

    pub(crate) fn get_active_node_state_mut(
        &mut self,
        node_index: &AnimationNodeIndex,
    ) -> Option<&mut ActiveNodeState> {
        self.graph_state.get_mut(node_index)
    }

    pub(crate) fn reset_node(
        &mut self,
        node_index: &AnimationNodeIndex,
        graphs: &AssetStore<AnimationGraph>,
    ) {
        let Some(node) = self
            .get_animation_graph(graphs)
            .and_then(|graph| graph.live_node(*node_index))
        else {
            return;
        };
        if let Some(active) = self.graph_state.get_mut(node_index) {
            node.reset(&mut active.node_state);
        }
    }

    pub(crate) fn for_each_state<N: AnimationNode>(
        &self,
        graphs: &AssetStore<AnimationGraph>,
        blackboard: &AnimationBlackboard,
        mut f: impl FnMut(&N, &N::State, &AnimationBlackboard),
    ) {
        self.visit_states(graphs, blackboard, &mut f);
    }

    fn visit_states<N: AnimationNode>(
        &self,
        graphs: &AssetStore<AnimationGraph>,
        blackboard: &AnimationBlackboard,
        f: &mut dyn FnMut(&N, &N::State, &AnimationBlackboard),
    ) {
        let Some(graph) = self
            .graph_handle
            .as_ref()
            .and_then(|handle| graphs.get(handle))
        else {
            return;
        };

        for (node_index, node_state) in self.graph_state.iter() {
            let Some(live) = graph.live_node(*node_index) else {
                continue;
            };
            live.inner_states(&node_state.node_state, &mut |_, inner| {
                inner.visit_states(graphs, blackboard, f)
            });
            let Some(node) = live.as_reflect().downcast_ref::<N>() else {
                continue;
            };
            let Some(state) = node_state.node_state.downcast_ref::<N::State>() else {
                continue;
            };
            f(node, state, blackboard);
        }
    }

    /// Calls `f` with each playing node in node order, with its path from this graph, its weight and what it reports.
    ///
    /// The nodes of the graphs a node plays inside itself come right after it.
    pub fn for_each_node(
        &self,
        graphs: &AssetStore<AnimationGraph>,
        mut f: impl FnMut(&NodeVisit<'_>),
    ) {
        self.visit_nodes(graphs, &mut Vec::new(), &mut f);
    }

    fn visit_nodes(
        &self,
        graphs: &AssetStore<AnimationGraph>,
        path: &mut Vec<NodePathStep>,
        f: &mut dyn FnMut(&NodeVisit<'_>),
    ) {
        let Some(graph) = self.get_animation_graph(graphs) else {
            return;
        };
        for node in graph.node_indices() {
            let (Some(live), Some(active)) = (graph.live_node(node), self.graph_state.get(&node))
            else {
                continue;
            };
            path.push(NodePathStep { node, state: None });
            f(&NodeVisit {
                path,
                weight: active.weight,
                node: live,
                state: &active.node_state,
            });
            live.inner_states(&active.node_state, &mut |state, inner| {
                if let Some(step) = path.last_mut() {
                    step.state = state;
                }
                inner.visit_nodes(graphs, path, f);
            });
            path.pop();
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn for_each_state_mut<N: AnimationNode>(
        &mut self,
        graphs: &AssetStore<AnimationGraph>,
        blackboard: &AnimationBlackboard,
        mut f: impl FnMut(&N, &mut N::State, &AnimationBlackboard),
    ) {
        self.visit_states_mut(graphs, blackboard, &mut f);
    }

    #[cfg(any(test, feature = "test-support"))]
    fn visit_states_mut<N: AnimationNode>(
        &mut self,
        graphs: &AssetStore<AnimationGraph>,
        blackboard: &AnimationBlackboard,
        f: &mut dyn FnMut(&N, &mut N::State, &AnimationBlackboard),
    ) {
        let Some(graph) = self
            .graph_handle
            .as_ref()
            .and_then(|handle| graphs.get(handle))
        else {
            return;
        };

        for (node_index, node_state) in self.graph_state.iter_mut() {
            let Some(live) = graph.live_node(*node_index) else {
                continue;
            };
            live.inner_states_mut(&mut node_state.node_state, &mut |inner| {
                inner.visit_states_mut(graphs, blackboard, f)
            });
            let Some(node) = live.as_reflect().downcast_ref::<N>() else {
                continue;
            };
            let Some(state) = node_state.node_state.downcast_mut::<N::State>() else {
                continue;
            };
            f(node, state, blackboard);
        }
    }

    pub(crate) fn initialize(
        &mut self,
        animation_graph: AssetHandle<AnimationGraph>,
        graphs: &AssetStore<AnimationGraph>,
        creation_context: &AnimationGraphContext,
    ) {
        self.graph_state.clear();
        self.warned_stateless = false;
        let Some(graph) = graphs.get(&animation_graph) else {
            self.graph_handle = None;
            return;
        };

        if !graph.is_live() {
            self.graph_handle = None;
            return;
        }

        self.graph_handle = Some(animation_graph);

        for node_index in graph.iter() {
            let Some(anim_node) = graph.live_node(node_index) else {
                continue;
            };

            let Some(node_state) = anim_node.create_state(creation_context) else {
                continue;
            };
            self.graph_state.insert(
                node_index,
                ActiveNodeState {
                    node_state,
                    weight: 1.0,
                },
            );
        }
    }

    pub(crate) fn stateless_node<'a>(
        &self,
        graphs: &'a AssetStore<AnimationGraph>,
    ) -> Option<&'a str> {
        let graph = self.get_animation_graph(graphs)?;
        graph.iter().find_map(|node_index| {
            let node = graph.nodes.node_weight(*node_index)?;
            let live = node.live()?;
            let Some(node_state) = self.graph_state.get(&node_index) else {
                return Some(node.type_name());
            };
            let mut found = None;
            live.inner_states(&node_state.node_state, &mut |_, inner| {
                if found.is_none() {
                    found = inner.stateless_node(graphs);
                }
            });
            found
        })
    }

    pub(crate) fn reset(&mut self, graphs: &AssetStore<AnimationGraph>) {
        let Some(graph) = self.get_animation_graph(graphs) else {
            return;
        };

        self.graph_state
            .iter_mut()
            .for_each(|(node_index, node_state)| {
                if let Some(node) = graph.live_node(*node_index) {
                    node.reset(&mut node_state.node_state);
                }
            });
    }

    pub(crate) fn update(
        &mut self,
        delta_time: f32,
        graphs: &AssetStore<AnimationGraph>,
        context: &mut AnimationGraphContext<'_>,
    ) {
        let Some(graph) = self.get_animation_graph(graphs) else {
            return;
        };
        let weights = self.drive_weights(
            graph,
            &DriveContext {
                delta_time,
                weight: context.weight,
                graph: context,
                raised: Vec::new(),
            },
        );

        self.graph_state
            .iter_mut()
            .for_each(|(node_index, node_state)| {
                let Some(node) = graph.live_node(*node_index) else {
                    return;
                };

                let mut walk = context.scaled(weights[node_index.index()]);
                node_state.update(node, delta_time, &mut walk);
                for message in walk.into_raised() {
                    context.pass_up(message);
                }
            });
    }

    pub(crate) fn in_state(&self, graphs: &AssetStore<AnimationGraph>, name: &Name) -> bool {
        let Some(graph) = self.get_animation_graph(graphs) else {
            return false;
        };
        self.graph_state.iter().any(|(node_index, node_state)| {
            let Some(node) = graph.live_node(*node_index) else {
                return false;
            };
            let state = node.state_as_any(&node_state.node_state);
            if let Some(machine) = state.downcast_ref::<AnimationStateMachineState>() {
                return machine.current_state_name().as_ref() == Some(name)
                    || machine
                        .current_graph()
                        .is_some_and(|current| current.in_state(graphs, name));
            }
            let mut found = false;
            node.inner_states(&node_state.node_state, &mut |_, inner| {
                found |= inner.in_state(graphs, name);
            });
            found
        })
    }

    pub(crate) fn root_motion(
        &mut self,
        graphs: &AssetStore<AnimationGraph>,
        context: &AnimationGraphContext<'_>,
        bone_ids: &[Uuid],
    ) -> RootMotion {
        let Some(graph) = self.get_animation_graph(graphs) else {
            return RootMotion::IDENTITY;
        };

        let mut stack: Vec<WeightedMotion> = Vec::new();

        for node_index in graph.iter_post_order() {
            let input_count = graph.get_node_inputs(node_index).count();
            let stack_start = stack.len().saturating_sub(input_count);
            let mut pushed = WeightedMotion {
                motion: RootMotion::IDENTITY,
                weight: 1.0,
            };

            if let Some(node) = graph.live_node(node_index)
                && let Some(node_state) = self.get_active_node_state_mut(&node_index)
            {
                pushed.motion = node.root_motion(
                    &mut node_state.node_state,
                    context,
                    bone_ids,
                    &stack[stack_start..],
                );
                pushed.weight = node_state.weight;
            }

            stack.truncate(stack_start);
            stack.push(pushed);
        }

        stack.pop().map_or(RootMotion::IDENTITY, |last| last.motion)
    }

    pub(crate) fn evaluate(
        &mut self,
        graphs: &AssetStore<AnimationGraph>,
        context: &AnimationGraphContext<'_>,
        bone_ids: &[Uuid],
        pool: &mut FramePool,
        output_frame: &mut AnimationFrame,
    ) -> bool {
        self.walk(
            graphs,
            pool,
            output_frame,
            |_, node, state, inputs, pool, output| {
                node.evaluate(state, context, bone_ids, inputs, pool, output);
            },
        )
    }

    pub(crate) fn drive(
        &mut self,
        graphs: &AssetStore<AnimationGraph>,
        context: &mut DriveContext<'_>,
        bone_ids: &[Uuid],
        pool: &mut FramePool,
        output_frame: &mut AnimationFrame,
    ) -> bool {
        let Some(graph) = self.get_animation_graph(graphs) else {
            return false;
        };
        let weights = self.drive_weights(graph, context);
        self.walk(
            graphs,
            pool,
            output_frame,
            |node_index, node, state, inputs, pool, output| {
                let mut node_context = context.scaled(weights[node_index.index()]);
                node.drive(state, &mut node_context, bone_ids, inputs, pool, output);
                context.pass_up(node_context);
            },
        )
    }

    fn drive_weights(&self, graph: &AnimationGraph, context: &DriveContext<'_>) -> Vec<f32> {
        let mut weights = vec![0.0; graph.nodes.node_count()];
        weights[graph.result_node.index()] = 1.0;
        let mut shares = Vec::new();
        for node_index in graph.iter() {
            let (Some(node), Some(active)) = (
                graph.live_node(node_index),
                self.graph_state.get(&node_index),
            ) else {
                continue;
            };
            let weight = weights[node_index.index()];
            let inputs = graph.inputs(node_index);
            shares.clear();
            shares.extend(inputs.iter().map(|input| {
                self.graph_state
                    .get(input)
                    .map_or(1.0, |input| input.weight)
            }));
            node.drive_shares(&active.node_state, &context.scaled(weight), &mut shares);
            for (input, share) in inputs.iter().zip(&shares) {
                weights[input.index()] += weight * share;
            }
        }
        weights
    }

    fn walk(
        &mut self,
        graphs: &AssetStore<AnimationGraph>,
        pool: &mut FramePool,
        output_frame: &mut AnimationFrame,
        mut visit: impl FnMut(
            AnimationNodeIndex,
            &dyn ErasedAnimationNode,
            &mut NodeState,
            &[EvaluatedFrame],
            &mut FramePool,
            &mut AnimationFrame,
        ),
    ) -> bool {
        let Some(graph) = self.get_animation_graph(graphs) else {
            return false;
        };

        let mut graph_evaluator = AnimationGraphEvaluator::new();

        let mut stateless = false;

        for node_index in graph.iter_post_order() {
            let input_count = graph.get_node_inputs(node_index).count();
            let stack_start = graph_evaluator.stack_len().saturating_sub(input_count);
            let mut node_output = pool.acquire();
            let mut weight = 1.0;

            if let Some(node) = graph.live_node(node_index) {
                if let Some(node_state) = self.get_active_node_state_mut(&node_index) {
                    visit(
                        node_index,
                        node,
                        &mut node_state.node_state,
                        graph_evaluator.view_stack(stack_start),
                        pool,
                        &mut node_output,
                    );
                    weight = node_state.weight;
                } else {
                    stateless = true;
                    if !self.warned_stateless {
                        warn!(
                            "No node state found for node {} ({}), which plays the rest pose; make sure the animation player has been correctly initialized",
                            node_index.index(),
                            graph
                                .node(node_index)
                                .map_or("unknown", AnimationNodeData::type_name)
                        );
                    }
                }
            }

            for evaluated in graph_evaluator.evaluation_stack.drain(stack_start..) {
                pool.release(evaluated.frame);
            }

            graph_evaluator.push_evaluation(EvaluatedFrame {
                frame: node_output,
                weight,
            });
        }

        self.warned_stateless |= stateless;

        let mut result = graph_evaluator
            .pop_evaluation()
            .map(|evaluated| evaluated.frame)
            .unwrap_or_else(|| pool.acquire());

        std::mem::swap(output_frame, &mut result);
        pool.release(result);
        true
    }

    pub(crate) fn get_animation_graph<'a>(
        &self,
        graphs: &'a AssetStore<AnimationGraph>,
    ) -> Option<&'a AnimationGraph> {
        self.graph_handle
            .as_ref()
            .and_then(move |handle| graphs.get(handle))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct GraphId(usize);

impl Deref for GraphId {
    type Target = usize;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<usize> for GraphId {
    fn from(value: usize) -> Self {
        Self(value)
    }
}

pub(crate) struct AnimationGraphStates {
    states: Vec<AnimationGraphState>,
}

impl AnimationGraphStates {
    pub(crate) fn new(states: Vec<AnimationGraphState>) -> Self {
        Self { states }
    }

    pub(crate) fn get(&self, id: GraphId) -> Option<&AnimationGraphState> {
        self.states.get(*id)
    }

    pub(crate) fn get_mut(&mut self, id: GraphId) -> Option<&mut AnimationGraphState> {
        self.states.get_mut(*id)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &AnimationGraphState> {
        self.states.iter()
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut AnimationGraphState> {
        self.states.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use concerto_ecs::resource::{Res, Resource};
    use concerto_foundation::assets::{AssetId, asset_store::AssetStore, handle::AssetHandle};
    use concerto_mesh::Skeleton;
    use concerto_reflect::{Reflect, TypeRegistry};
    use glam::{Mat4, Vec3};
    use uuid::Uuid;

    use super::{AnimationGraph, AnimationGraphState};
    use crate::{
        blackboard::AnimationBlackboard,
        clip::{AnimationChanelOutput, AnimationChannel, AnimationClip},
        evaluation::AnimationGraphContext,
        mask::{BoneMask, BoneMaskBranch},
        node::{
            AnimationClipNode, AnimationNode, BlendNode, EditorAnimationNode, LayerNode,
            LayerSpace, ReflectAnimationNode,
        },
        plugin::register_animation_types,
        pose::{AnimationFrame, EvaluatedFrame, FramePool, JointPose},
        testing::{Walks, made_live},
    };

    const HIP: Uuid = Uuid::from_u128(1);
    const ARM: Uuid = Uuid::from_u128(2);
    const BASE_X: f32 = 1.0;
    const OVERLAY_X: f32 = 2.0;

    fn skeleton() -> Skeleton {
        Skeleton::new(
            vec![Mat4::IDENTITY; 2],
            vec![None, Some(0)],
            vec!["hip".into(), "arm".into()],
            vec![JointPose::IDENTITY; 2],
            vec![HIP, ARM],
        )
        .unwrap()
    }

    fn held_at(x: f32) -> AnimationClip {
        let mut clip = AnimationClip::default();
        for bone in [HIP, ARM] {
            clip.add_channel(
                bone,
                AnimationChannel::new(
                    vec![0.0, 1.0],
                    AnimationChanelOutput::from_translation([[x, 0.0, 0.0]; 2].into_iter()),
                ),
            );
        }
        clip
    }

    struct Layered {
        walks: Walks,
        base: AssetHandle<AnimationClip>,
        overlay: AssetHandle<AnimationClip>,
        mask: AssetHandle<BoneMask>,
    }

    impl Layered {
        fn new() -> Self {
            let mut walks = Walks::new(AssetStore::new(), AssetStore::new());
            let base = AssetId::from_path("layer_order_base");
            let overlay = AssetId::from_path("layer_order_overlay");
            let mask = AssetId::from_path("layer_order_arm");
            walks.clips_mut().insert(base, held_at(BASE_X));
            walks.clips_mut().insert(overlay, held_at(OVERLAY_X));
            walks.masks_mut().insert(
                mask,
                BoneMask::new().with_branch(BoneMaskBranch::new("arm")),
            );
            Self {
                walks,
                base: AssetHandle::weak(base),
                overlay: AssetHandle::weak(overlay),
                mask: AssetHandle::weak(mask),
            }
        }

        fn graph(&self) -> AnimationGraph {
            let mut graph = AnimationGraph::new();
            graph.result_node().add_layer_input(
                LayerNode::new(self.mask.clone()).with_space(LayerSpace::Local),
                AnimationClipNode::new(self.base.clone()),
                AnimationClipNode::new(self.overlay.clone()),
            );
            graph
        }

        fn evaluate(&mut self, graph: AnimationGraph) -> Vec<f32> {
            let id = AssetId::from_path("layer_order_graph");
            self.walks.graphs_mut().insert(id, made_live(graph));
            let walks = &self.walks;
            let blackboard = AnimationBlackboard::default();
            let skeleton = skeleton();
            let mut state = AnimationGraphState::default();
            walks.create(&blackboard, |context| {
                state.initialize(AssetHandle::weak(id), walks.graphs(), context)
            });
            let mut pool = FramePool::new(skeleton.bone_count());
            pool.set_rest(&skeleton.rest_pose);
            let mut output = pool.acquire();
            let evaluated = walks.evaluate_with(&blackboard, None, Some(&skeleton), |context| {
                state.evaluate(
                    walks.graphs(),
                    context,
                    &skeleton.bone_ids,
                    &mut pool,
                    &mut output,
                )
            });
            assert!(evaluated, "the graph evaluated");
            output
                .joints()
                .iter()
                .map(|joint| joint.translation.x)
                .collect()
        }
    }

    fn assert_base_then_overlay(x: &[f32]) {
        assert_eq!(x.len(), 2);
        assert!(
            (x[0] - BASE_X).abs() < 1e-6,
            "the unmasked hip is the base's, got {}",
            x[0]
        );
        assert!(
            (x[1] - OVERLAY_X).abs() < 1e-6,
            "the masked arm is the overlay's, got {}",
            x[1]
        );
    }

    #[test]
    fn add_layer_input_hands_the_layer_its_base_first_and_its_overlay_second_and_a_load_keeps_them()
    {
        let mut layered = Layered::new();
        let built = layered.graph();
        let bytes = bincode::serialize(&layered.graph()).unwrap();
        let loaded: AnimationGraph = bincode::deserialize(&bytes).unwrap();

        assert_base_then_overlay(&layered.evaluate(built));
        assert_base_then_overlay(&layered.evaluate(loaded));
    }

    const REST_X: f32 = 3.0;

    #[derive(Resource)]
    struct NeverRegistered;

    #[derive(Default, Reflect)]
    #[reflect(AnimationNode)]
    struct NeverCreated {}

    impl AnimationNode for NeverCreated {
        type State = ();
        type CreateInput = Res<'static, NeverRegistered>;
        type UpdateInput = ();
        type EvaluateInput = ();
        type DriveInput = ();

        fn create_state(&self, _: &Res<NeverRegistered>, _context: &AnimationGraphContext<'_>) {}

        fn update(&self, _: &mut (), _: f32, _: &(), _: &mut AnimationGraphContext<'_>) {}

        fn evaluate(
            &self,
            _: &mut (),
            _: &(),
            _: &AnimationGraphContext<'_>,
            _: &[Uuid],
            _: &[EvaluatedFrame],
            _: &mut FramePool,
            _: &mut AnimationFrame,
        ) {
        }

        fn reset(&self, _: &mut ()) {}
    }

    impl EditorAnimationNode for NeverCreated {}

    fn live_with_never_created(mut graph: AnimationGraph) -> AnimationGraph {
        let mut registry = TypeRegistry::default();
        register_animation_types(&mut registry);
        registry.register::<NeverCreated>();
        graph.make_live(&registry, None).unwrap();
        graph
    }

    impl Layered {
        fn hip_over_rest(
            &mut self,
            initialized_on: AnimationGraph,
            swapped_for: Option<AnimationGraph>,
        ) -> f32 {
            let id = AssetId::from_path("stateless_graph");
            self.walks
                .graphs_mut()
                .insert(id, live_with_never_created(initialized_on));
            let blackboard = AnimationBlackboard::default();
            let skeleton = skeleton();
            let mut state = AnimationGraphState::default();
            self.walks.create(&blackboard, |context| {
                state.initialize(AssetHandle::weak(id), self.walks.graphs(), context)
            });
            if let Some(graph) = swapped_for {
                self.walks
                    .graphs_mut()
                    .insert(id, live_with_never_created(graph));
            }
            let walks = &self.walks;
            let rest = vec![
                JointPose {
                    translation: Vec3::X * REST_X,
                    ..JointPose::IDENTITY
                };
                2
            ];
            let mut pool = FramePool::new(skeleton.bone_count());
            pool.set_rest(&rest);
            let mut output = pool.acquire();
            let mut hip = 0.0;
            for _ in 0..2 {
                let evaluated =
                    walks.evaluate_with(&blackboard, None, Some(&skeleton), |context| {
                        state.evaluate(
                            walks.graphs(),
                            context,
                            &skeleton.bone_ids,
                            &mut pool,
                            &mut output,
                        )
                    });
                assert!(evaluated, "the graph evaluated");
                hip = output.joints()[0].translation.x;
            }
            hip
        }
    }

    #[test]
    fn a_node_with_no_state_gives_its_parent_the_rest_pose() {
        let mut layered = Layered::new();
        let mut never_created = AnimationGraph::new();
        never_created
            .result_node()
            .add_input_with(BlendNode {}, |mut blend| {
                blend
                    .add_input(AnimationClipNode::new(layered.base.clone()))
                    .add_input(NeverCreated {});
            });
        let one_clip = AnimationGraph::from_node(AnimationClipNode::new(layered.base.clone()));
        let mut two_clips = AnimationGraph::new();
        two_clips
            .result_node()
            .add_input_with(BlendNode {}, |mut blend| {
                blend
                    .add_input(AnimationClipNode::new(layered.base.clone()))
                    .add_input(AnimationClipNode::new(layered.overlay.clone()));
            });

        let beside_a_clip = layered.hip_over_rest(never_created, None);
        let after_a_swap = layered.hip_over_rest(one_clip, Some(two_clips));

        assert!(
            (beside_a_clip - (BASE_X + REST_X) / 2.0).abs() < 1e-6,
            "the blend mixes the clip with the rest pose of the node that has no state, got {beside_a_clip}"
        );
        assert!(
            (after_a_swap - REST_X).abs() < 1e-6,
            "a graph swapped under the states of a smaller one gives the rest pose, got {after_a_swap}"
        );
    }
}
