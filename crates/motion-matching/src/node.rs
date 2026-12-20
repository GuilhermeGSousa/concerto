use concerto_animation::{
    clip::AnimationClip,
    evaluation::AnimationGraphContext,
    node::{AnimationNode, EditorAnimationNode, ReflectAnimationNode},
    param::Param,
    pose::{AnimationFrame, EvaluatedFrame, FramePool, RootMotion, WeightedMotion},
};
use concerto_ecs::Res;
use concerto_foundation::assets::{asset_store::AssetStore, handle::AssetHandle};
use concerto_mesh::skeleton::Skeleton;
use concerto_name::{name, Name};
use concerto_reflect::{Reflect, ReflectDefault};
use glam::{Quat, Vec3};
use uuid::Uuid;

use crate::{
    database::MotionDatabase,
    schedule::SearchSettings,
    simulation::TrajectorySample,
    state::{MotionMatchingState, Sources},
};

/// The character's simulation transform and predicted path, published on the animation blackboard for a node to match against.
///
/// [`publish_trajectory`](crate::systems::publish_trajectory) writes it each fixed step under
/// [`key`](Self::key), in world space.
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(Default)]
pub struct MotionMatchingTrajectory {
    /// The simulation's position: the body's.
    pub translation: Vec3,
    /// The simulation's facing.
    pub rotation: Quat,
    /// The predicted samples ahead of now, nearest first.
    pub samples: Vec<TrajectorySample>,
}

impl Default for MotionMatchingTrajectory {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            samples: Vec::new(),
        }
    }
}

impl MotionMatchingTrajectory {
    /// The blackboard key the trajectory is published under.
    pub fn key() -> Name {
        name!("trajectory")
    }

    /// The samples in the animation time of a node that plays at `play_rate`.
    ///
    /// Each sample's position relative to [`translation`](Self::translation), and its velocity,
    /// are divided by `play_rate`, and its rotation is kept. At a rate of 1 the samples are
    /// returned as published. A rate of 0 gives values that are not finite; a node asks only
    /// while its rate is above 0.
    pub fn rescaled(&self, play_rate: f32) -> Vec<TrajectorySample> {
        if play_rate == 1.0 {
            return self.samples.clone();
        }
        self.samples
            .iter()
            .map(|sample| TrajectorySample {
                position: self.translation + (sample.position - self.translation) / play_rate,
                velocity: sample.velocity / play_rate,
                rotation: sample.rotation,
            })
            .collect()
    }
}

fn sources<'a>(
    node: &MotionMatchingNode,
    databases: &'a AssetStore<MotionDatabase>,
    skeletons: &'a AssetStore<Skeleton>,
    clips: &'a AssetStore<AnimationClip>,
    player_skeleton: Option<&'a Skeleton>,
) -> Option<Sources<'a>> {
    let database = databases
        .get(&node.database)
        .filter(|database| database.is_baked())?;
    Some(Sources {
        database,
        skeleton: skeletons.get(&database.skeleton)?,
        player_skeleton: player_skeleton?,
        clips: database
            .clips()
            .map(|handle| clips.get(handle))
            .collect::<Option<_>>()?,
    })
}

/// When a [`MotionMatchingNode`] searches its database.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub enum MatchMode {
    /// Searches every `search_period`, and when the trajectory settles, against the predicted
    /// trajectory.
    #[default]
    Continuous,
    /// On entering its state, matches the drawn pose once, plays that entry to its end and
    /// raises `ClipEnded`.
    ///
    /// The query is built from
    /// [`AnimationGraphContext::drawn_pose`] with [`FeatureQuery::from_pose`](crate::query::FeatureQuery::from_pose),
    /// at rest, so the database's windows must be 1 and it must have no trajectory channel. With
    /// no drawn pose, or one the query cannot be built from, the node plays the database's first
    /// frame and warns once. A database it cannot play at all stops it, as in `Continuous`, and
    /// it raises `ClipEnded` naming the first entry's clip, so a state waiting on it still
    /// leaves.
    ///
    /// A player with no `SkeletonComponent` never resolves the node's sources, so the node never
    /// ends. Inside a `RetargetNode` the inner skeleton always exists.
    FromDrawnPose,
}

/// Plays a motion database, jumping to the frame whose features best match the character's predicted trajectory.
///
/// Its root motion is the simulation bone's movement, read from the way that bone faced last
/// frame: a translation on the ground and a turn about the vertical, whichever way the root
/// leans or lies. The pose is drawn relative to the same bone.
#[derive(Clone, Reflect, serde::Serialize, serde::Deserialize)]
#[reflect(AnimationNode, Default)]
pub struct MotionMatchingNode {
    /// The database to play; the node holds the rest pose until it is baked and its clips load.
    pub database: AssetHandle<MotionDatabase>,
    /// The time between searches, in seconds; also the least time between two forced searches.
    pub search_period: f32,
    /// The change of the desired velocity, in metres per second squared, whose settling forces a
    /// search: one runs when it falls below this after being at or above it.
    pub velocity_change_threshold: f32,
    /// The angular speed of the desired facing, in radians per second, whose settling forces a
    /// search, as [`Self::velocity_change_threshold`] does.
    pub rotation_change_threshold: f32,
    /// How many frames from the current one a better frame must be for the node to jump to it.
    pub same_frame_tolerance: usize,
    /// How many frames either side of the current one are left out of a search.
    pub ignore_surrounding: usize,
    /// How many frames at the end of each clip range are left out of a search; reaching them
    /// forces a search.
    pub ignore_range_end: usize,
    /// The halflife, in seconds, of the inertialization that hides each jump.
    pub blend_halflife: f32,
    /// How many times faster than baked the database plays.
    pub play_rate: f32,
    /// The `f32` blackboard param the play rate is multiplied by, when it holds one.
    pub play_rate_param: Option<Param<f32>>,
    /// When the node searches.
    pub mode: MatchMode,
}

impl Default for MotionMatchingNode {
    fn default() -> Self {
        Self {
            database: AssetHandle::default(),
            search_period: 0.1,
            velocity_change_threshold: 50.0,
            rotation_change_threshold: 50.0,
            same_frame_tolerance: 1,
            ignore_surrounding: 20,
            ignore_range_end: 20,
            blend_halflife: 0.1,
            play_rate: 1.0,
            play_rate_param: None,
            mode: MatchMode::Continuous,
        }
    }
}

impl MotionMatchingNode {
    /// A node that plays `database` with the default search settings.
    pub fn new(database: AssetHandle<MotionDatabase>) -> Self {
        Self {
            database,
            ..Default::default()
        }
    }

    /// Sets the time between searches, in seconds.
    pub fn with_search_period(mut self, search_period: f32) -> Self {
        self.search_period = search_period;
        self
    }

    /// Sets the change of the desired velocity, in metres per second squared, whose settling
    /// forces a search.
    pub fn with_velocity_change_threshold(mut self, velocity_change_threshold: f32) -> Self {
        self.velocity_change_threshold = velocity_change_threshold;
        self
    }

    /// Sets the angular speed of the desired facing, in radians per second, whose settling forces
    /// a search.
    pub fn with_rotation_change_threshold(mut self, rotation_change_threshold: f32) -> Self {
        self.rotation_change_threshold = rotation_change_threshold;
        self
    }

    /// Sets how many frames from the current one a better frame must be to jump to it.
    pub fn with_same_frame_tolerance(mut self, same_frame_tolerance: usize) -> Self {
        self.same_frame_tolerance = same_frame_tolerance;
        self
    }

    /// Sets how many frames either side of the current one a search leaves out.
    pub fn with_ignore_surrounding(mut self, ignore_surrounding: usize) -> Self {
        self.ignore_surrounding = ignore_surrounding;
        self
    }

    /// Sets how many frames at the end of each clip range a search leaves out.
    pub fn with_ignore_range_end(mut self, ignore_range_end: usize) -> Self {
        self.ignore_range_end = ignore_range_end;
        self
    }

    /// Sets the halflife, in seconds, of the inertialization that hides each jump.
    pub fn with_blend_halflife(mut self, blend_halflife: f32) -> Self {
        self.blend_halflife = blend_halflife;
        self
    }

    /// Sets how many times faster than baked the database plays.
    pub fn with_play_rate(mut self, play_rate: f32) -> Self {
        self.play_rate = play_rate;
        self
    }

    /// Multiplies the play rate by the `f32` blackboard param named `play_rate_param`, when it
    /// holds one.
    pub fn with_play_rate_param(mut self, play_rate_param: impl Into<Param<f32>>) -> Self {
        self.play_rate_param = Some(play_rate_param.into());
        self
    }

    /// Sets when the node searches.
    pub fn with_mode(mut self, mode: MatchMode) -> Self {
        self.mode = mode;
        self
    }

    pub(crate) fn search_settings(&self) -> SearchSettings {
        SearchSettings {
            search_period: self.search_period,
            velocity_change_threshold: self.velocity_change_threshold,
            rotation_change_threshold: self.rotation_change_threshold,
        }
    }
}

impl AnimationNode for MotionMatchingNode {
    type State = MotionMatchingState;
    type CreateInput = ();
    type UpdateInput = (
        Res<'static, AssetStore<MotionDatabase>>,
        Res<'static, AssetStore<Skeleton>>,
        Res<'static, AssetStore<AnimationClip>>,
    );
    type EvaluateInput = ();
    type DriveInput = ();

    fn create_state(&self, _: &(), _context: &AnimationGraphContext<'_>) -> MotionMatchingState {
        MotionMatchingState::new(self.search_period)
    }

    fn update(
        &self,
        state: &mut MotionMatchingState,
        delta_time: f32,
        (databases, skeletons, clips): &(
            Res<AssetStore<MotionDatabase>>,
            Res<AssetStore<Skeleton>>,
            Res<AssetStore<AnimationClip>>,
        ),
        context: &mut AnimationGraphContext<'_>,
    ) {
        state.clear_fired();
        match sources(self, databases, skeletons, clips, context.skeleton()) {
            Some(sources) => {
                let rate = context
                    .blackboard()
                    .effective_play_rate(self.play_rate, self.play_rate_param);
                match self.mode {
                    MatchMode::Continuous => {
                        state.step(self, delta_time, rate, context.blackboard(), sources)
                    }
                    MatchMode::FromDrawnPose => {
                        state.step_from_drawn(self, delta_time, rate, context, sources)
                    }
                }
            }
            None => state.clear_root_motion(),
        }
    }

    fn evaluate(
        &self,
        state: &mut MotionMatchingState,
        _: &(),
        _context: &AnimationGraphContext<'_>,
        _bone_ids: &[Uuid],
        _evaluated_inputs: &[EvaluatedFrame],
        _pool: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        state.write_output(output);
        for event in state.fired() {
            output.push_event(*event);
        }
    }

    fn root_motion(
        &self,
        state: &mut MotionMatchingState,
        _: &(
            Res<AssetStore<MotionDatabase>>,
            Res<AssetStore<Skeleton>>,
            Res<AssetStore<AnimationClip>>,
        ),
        _context: &AnimationGraphContext<'_>,
        bone_ids: &[Uuid],
        _inputs: &[WeightedMotion],
    ) -> RootMotion {
        state.delta(bone_ids.len())
    }

    fn reset(&self, state: &mut MotionMatchingState) {
        *state = MotionMatchingState::new(self.search_period);
    }
}

impl EditorAnimationNode for MotionMatchingNode {
    fn describe(&self, state: &MotionMatchingState) -> Option<String> {
        if self.mode != MatchMode::FromDrawnPose {
            return None;
        }
        let Some(matched) = state.drawn_match() else {
            return Some("waiting for its database and clips to match the drawn pose".into());
        };
        let found = match matched.cost {
            Some(cost) => format!("matched at cost {cost:.3}"),
            None => "unmatched, from the first frame".into(),
        };
        let finished = if state.is_finished() {
            ", finished"
        } else {
            ""
        };
        Some(format!(
            "entry {} at {:.2} s, {found}{finished}",
            matched.entry, matched.clip_time
        ))
    }
}

#[cfg(test)]
mod tests {
    use concerto_animation::{
        graph::AnimationGraph, node::ReflectAnimationNode, plugin::register_animation_types,
    };
    use concerto_foundation::assets::handle::{AssetHandle, LiveLeaves};
    use concerto_name::name;
    use concerto_reflect::{ReflectedValue, TypeRegistry};

    use super::{MatchMode, MotionMatchingNode, MotionMatchingTrajectory};
    use crate::database::MotionDatabase;

    fn registry() -> TypeRegistry {
        let mut registry = TypeRegistry::default();
        register_animation_types(&mut registry);
        registry.register::<MotionMatchingNode>();
        registry.register::<MotionMatchingTrajectory>();
        registry.register::<MatchMode>();
        registry.register::<AssetHandle<MotionDatabase>>();
        registry
    }

    fn live_node(graph: &AnimationGraph) -> &MotionMatchingNode {
        graph
            .live_nodes()
            .find_map(|node| node.as_reflect().downcast_ref::<MotionMatchingNode>())
            .expect("the graph holds a motion matching node")
    }

    #[test]
    fn a_graph_holding_the_node_round_trips_through_serialization() {
        let registry = registry();
        let node = MotionMatchingNode::default()
            .with_search_period(0.25)
            .with_velocity_change_threshold(12.0)
            .with_rotation_change_threshold(13.0)
            .with_same_frame_tolerance(3)
            .with_ignore_surrounding(7)
            .with_ignore_range_end(9)
            .with_blend_halflife(0.4)
            .with_play_rate(1.5)
            .with_play_rate_param(name!("speed"))
            .with_mode(MatchMode::FromDrawnPose);
        let graph = AnimationGraph::from_node(node);

        let bytes = bincode::serialize(&graph).unwrap();
        let mut restored: AnimationGraph = bincode::deserialize(&bytes).unwrap();
        restored.make_live(&registry, None).unwrap();

        assert!(restored.load_warnings().is_empty());
        let restored = live_node(&restored);
        assert_eq!(restored.search_period, 0.25);
        assert_eq!(restored.velocity_change_threshold, 12.0);
        assert_eq!(restored.rotation_change_threshold, 13.0);
        assert_eq!(restored.same_frame_tolerance, 3);
        assert_eq!(restored.ignore_surrounding, 7);
        assert_eq!(restored.ignore_range_end, 9);
        assert_eq!(restored.blend_halflife, 0.4);
        assert_eq!(restored.play_rate, 1.5);
        assert_eq!(
            restored.play_rate_param,
            Some(name!("speed")).map(Into::into)
        );
        assert_eq!(restored.mode, MatchMode::FromDrawnPose);
    }

    #[test]
    fn a_stored_node_without_a_play_rate_or_a_mode_loads_at_the_defaults_with_no_warning() {
        let registry = registry();
        let node = MotionMatchingNode::default()
            .with_search_period(0.25)
            .with_play_rate(1.5)
            .with_play_rate_param(name!("speed"));
        let ReflectedValue::Struct(mut fields) = ReflectedValue::encode(&node).unwrap() else {
            panic!("a motion matching node is stored as a struct");
        };
        fields
            .retain(|(name, _)| name != "play_rate" && name != "play_rate_param" && name != "mode");
        let data = *registry
            .get_type_data::<ReflectAnimationNode>(std::any::TypeId::of::<MotionMatchingNode>())
            .unwrap();

        let mut leaves = LiveLeaves::from_parts(&registry, None);
        let (built, warnings) = (data.from_value)(&ReflectedValue::Struct(fields), &mut leaves);

        assert!(warnings.is_empty(), "{warnings:?}");
        let built = built
            .as_reflect()
            .downcast_ref::<MotionMatchingNode>()
            .unwrap();
        assert_eq!(built.search_period, 0.25);
        assert_eq!(built.play_rate, 1.0);
        assert_eq!(built.play_rate_param, None);
        assert_eq!(built.mode, MatchMode::Continuous);
    }
}
