use concerto_animation::{
    evaluation::AnimationGraphContext,
    node::{AnimationNode, EditorAnimationNode, ReflectAnimationNode},
    param::Param,
    pose::{AnimationFrame, EvaluatedFrame, FramePool, RootMotion, WeightedMotion},
};
use concerto_ecs::Res;
use concerto_foundation::assets::{asset_store::AssetStore, handle::AssetHandle};
use concerto_mesh::Skeleton;
use concerto_motion_matching::SearchSettings;
use concerto_neural::Network;
use concerto_reflect::{Reflect, ReflectDefault};
use uuid::Uuid;

use crate::{
    model::LearnedMotionModel,
    state::{LearnedMotionMatchingState, Sources, Step, Wait},
};

/// Plays a trained [`LearnedMotionModel`], jumping to the state its Projector finds for the character's predicted trajectory.
///
/// It goes in a graph where a
/// [`MotionMatchingNode`](concerto_motion_matching::MotionMatchingNode) would: it reads the same
/// published [`MotionMatchingTrajectory`](concerto_motion_matching::MotionMatchingTrajectory)
/// and gives a pose and root motion, and the fields the two share mean the same. It loads the
/// model, its networks and its skeleton, and never the database or its clips.
///
/// The node keeps the model's features and latent for its player. Each update the Stepper
/// advances them, a search that is due projects a query built from them and the trajectory, and
/// the Decompressor turns them into the pose. While the model, one of its networks or its skeleton is
/// missing, or the model is untrained, the node holds the pose it has, the rest pose at first, and moves the
/// root by nothing.
///
/// It fires no clip events, has no
/// [`MatchMode`](concerto_motion_matching::MatchMode), no frame and no clip time, and takes each
/// bone's scale from the rest pose of the model's skeleton.
#[derive(Clone, Reflect)]
#[reflect(AnimationNode, Default)]
pub struct LearnedMotionMatchingNode {
    /// The model to play; the node waits until it is loaded and trained.
    pub model: AssetHandle<LearnedMotionModel>,
    /// The time between searches, in seconds; also the least time between two forced searches.
    pub search_period: f32,
    /// The change of the desired velocity, in metres per second squared, whose settling forces a
    /// search: one runs when it falls below this after being at or above it.
    pub velocity_change_threshold: f32,
    /// The angular speed of the desired facing, in radians per second, whose settling forces a
    /// search, as [`Self::velocity_change_threshold`] does.
    pub rotation_change_threshold: f32,
    /// The squared distance, in normalised feature space, that a projection must be from the
    /// node's features for the node to jump to it; one at or below it is ignored.
    pub same_state_tolerance: f32,
    /// The halflife, in seconds, of the inertialization that hides each jump.
    pub blend_halflife: f32,
    /// How many times faster than trained the model plays.
    pub play_rate: f32,
    /// The `f32` blackboard param the play rate is multiplied by, when it holds one.
    pub play_rate_param: Option<Param<f32>>,
}

impl Default for LearnedMotionMatchingNode {
    fn default() -> Self {
        Self {
            model: AssetHandle::default(),
            search_period: 0.1,
            velocity_change_threshold: 50.0,
            rotation_change_threshold: 50.0,
            same_state_tolerance: 0.1,
            blend_halflife: 0.1,
            play_rate: 1.0,
            play_rate_param: None,
        }
    }
}

impl LearnedMotionMatchingNode {
    /// A node that plays `model` with the default search settings.
    pub fn new(model: AssetHandle<LearnedMotionModel>) -> Self {
        Self {
            model,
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

    /// Sets the squared distance a projection must be from the node's features to jump to it.
    pub fn with_same_state_tolerance(mut self, same_state_tolerance: f32) -> Self {
        self.same_state_tolerance = same_state_tolerance;
        self
    }

    /// Sets the halflife, in seconds, of the inertialization that hides each jump.
    pub fn with_blend_halflife(mut self, blend_halflife: f32) -> Self {
        self.blend_halflife = blend_halflife;
        self
    }

    /// Sets how many times faster than trained the model plays.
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

    pub(crate) fn search_settings(&self) -> SearchSettings {
        SearchSettings {
            search_period: self.search_period,
            velocity_change_threshold: self.velocity_change_threshold,
            rotation_change_threshold: self.rotation_change_threshold,
        }
    }
}

impl AnimationNode for LearnedMotionMatchingNode {
    type State = LearnedMotionMatchingState;
    type CreateInput = ();
    type UpdateInput = (
        Res<'static, AssetStore<LearnedMotionModel>>,
        Res<'static, AssetStore<Network>>,
        Res<'static, AssetStore<Skeleton>>,
    );
    type EvaluateInput = ();
    type DriveInput = ();

    fn create_state(
        &self,
        _: &(),
        _context: &AnimationGraphContext<'_>,
    ) -> LearnedMotionMatchingState {
        LearnedMotionMatchingState::new()
    }

    fn update(
        &self,
        state: &mut LearnedMotionMatchingState,
        delta_time: f32,
        (models, networks, skeletons): &(
            Res<AssetStore<LearnedMotionModel>>,
            Res<AssetStore<Network>>,
            Res<AssetStore<Skeleton>>,
        ),
        context: &mut AnimationGraphContext<'_>,
    ) {
        let Some(model) = models.get(&self.model) else {
            return state.wait(Wait::Loading);
        };
        let Some(model) = model.trained() else {
            return state.wait(Wait::Untrained);
        };
        let (Some(networks), Some(skeleton), Some(player_skeleton)) = (
            model.networks(networks),
            skeletons.get(&model.skeleton),
            context.skeleton(),
        ) else {
            return state.wait(Wait::Loading);
        };
        let step = Step {
            delta_time,
            play_rate: context
                .blackboard()
                .effective_play_rate(self.play_rate, self.play_rate_param),
        };
        let sources = Sources {
            model,
            networks,
            skeleton,
            player_skeleton,
        };
        state.step(self, step, context.blackboard(), &sources);
    }

    fn evaluate(
        &self,
        state: &mut LearnedMotionMatchingState,
        _: &(),
        _context: &AnimationGraphContext<'_>,
        _bone_ids: &[Uuid],
        _evaluated_inputs: &[EvaluatedFrame],
        _pool: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        state.write_output(output);
    }

    fn root_motion(
        &self,
        state: &mut LearnedMotionMatchingState,
        _: &(
            Res<AssetStore<LearnedMotionModel>>,
            Res<AssetStore<Network>>,
            Res<AssetStore<Skeleton>>,
        ),
        _context: &AnimationGraphContext<'_>,
        bone_ids: &[Uuid],
        _inputs: &[WeightedMotion],
    ) -> RootMotion {
        state.delta(bone_ids.len())
    }

    fn reset(&self, state: &mut LearnedMotionMatchingState) {
        *state = LearnedMotionMatchingState::new();
    }
}

impl EditorAnimationNode for LearnedMotionMatchingNode {
    fn describe(&self, state: &LearnedMotionMatchingState) -> Option<String> {
        state.describe()
    }
}
