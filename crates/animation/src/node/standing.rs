use concerto_mesh::{JointName, Skeleton};
use concerto_name::name;
use concerto_reflect::{Reflect, ReflectDefault};
use glam::Vec3;
use uuid::Uuid;

use crate::{
    evaluation::AnimationGraphContext,
    message::Stood,
    node::{
        AnimationNode, EditorAnimationNode, InputSlots, ReflectAnimationNode,
        model_space::ModelJoint, pass_through,
    },
    pose::{AnimationFrame, EvaluatedFrame, FramePool, JointPose, RootMotion, WeightedMotion},
};

/// Passes its input's pose through and raises [`Stood`] once that pose stands: `joint` at `height_share` of its rest height or higher and rising slower than `rise_speed`, with an `upper` joint the line from `joint` up to it within `max_lean` of vertical, and with a `max_speed` its input's root motion slower than that over the ground.
///
/// The ground speed is read from the input's root motion, since the pose a node sees has the
/// character's travel taken out of it: with `max_speed`, a get-up that ends walking off has not
/// stood until it stops. Motion capture rarely stands still after a get-up, so it is off by
/// default.
///
/// The lean is measured as a body's sense of balance measures it, from the pelvis to the chest,
/// so a get-up whose hips have reached their height while the trunk still bends forward has not
/// stood: a balance that took over that body would give up.
/// Heights are the joint's model-space height in the pose and in the skeleton's rest pose, so a
/// rig needs no setting beyond the joint. It raises `Stood` from its update after the evaluate
/// that saw the pose stand, once per entry into its state. Put it over a get-up, so the state
/// leaves when the body has stood up rather than when the clip ends. A skeleton without `joint`
/// never stands.
#[derive(Clone, Debug, PartialEq, Reflect, serde::Serialize, serde::Deserialize)]
#[reflect(AnimationNode, Default)]
pub struct StandingNode {
    /// The joint whose height says whether the pose stands, usually the hips.
    pub joint: JointName,
    /// The share of the joint's rest height at or above which it stands.
    pub height_share: f32,
    /// The upward speed, in metres per second, below which a joint high enough has stopped rising.
    pub rise_speed: f32,
    /// The joint above `joint`, usually the chest, whose line from `joint` must be upright; no lean is checked without one.
    pub upper: Option<JointName>,
    /// The most the line from `joint` to `upper` leans from vertical, in radians, for the pose to stand.
    pub max_lean: f32,
    /// The ground speed of the input's root motion, in metres per second, below which the pose has stopped travelling; no speed is checked without one.
    pub max_speed: Option<f32>,
}

impl Default for StandingNode {
    fn default() -> Self {
        Self::new("Hips")
    }
}

impl StandingNode {
    /// A standing check on `joint`, standing at 85 % of its rest height when rising slower than 0.15 m/s, with no lean or speed checked.
    pub fn new(joint: impl Into<JointName>) -> Self {
        Self {
            joint: joint.into(),
            height_share: 0.85,
            rise_speed: 0.15,
            upper: None,
            max_lean: 0.3,
            max_speed: None,
        }
    }

    /// Sets `upper`, so the line from `joint` up to it must lean no more than `max_lean`.
    pub fn with_upper(mut self, upper: impl Into<JointName>) -> Self {
        self.upper = Some(upper.into());
        self
    }

    /// Sets `max_lean`.
    pub fn with_max_lean(mut self, max_lean: f32) -> Self {
        self.max_lean = max_lean;
        self
    }

    /// Sets `max_speed`, so the pose stands only once its root moves slower than it over the ground.
    pub fn with_max_speed(mut self, max_speed: f32) -> Self {
        self.max_speed = Some(max_speed);
        self
    }

    /// Sets `height_share`.
    pub fn with_height_share(mut self, height_share: f32) -> Self {
        self.height_share = height_share;
        self
    }

    /// Sets `rise_speed`.
    pub fn with_rise_speed(mut self, rise_speed: f32) -> Self {
        self.rise_speed = rise_speed;
        self
    }

    fn height(skeleton: &Skeleton, joints: &[JointPose], bone: usize) -> Option<f32> {
        ModelJoint::of(skeleton, joints, bone).map(|joint| joint.transform.translation.y)
    }

    fn upright(&self, skeleton: &Skeleton, joints: &[JointPose], bone: usize) -> bool {
        let Some(upper) = self.upper else {
            return true;
        };
        let place = |bone: usize| {
            ModelJoint::of(skeleton, joints, bone)
                .map(|joint| Vec3::from(joint.transform.translation))
        };
        let trunk = skeleton
            .bone_index(upper.0)
            .and_then(place)
            .zip(place(bone))
            .map(|(top, bottom)| top - bottom);
        trunk.is_some_and(|trunk| {
            trunk.length_squared() > 1e-8 && trunk.angle_between(Vec3::Y) <= self.max_lean
        })
    }
}

/// A [`StandingNode`]'s state: the seconds since the last measure and of the last update, the root's ground speed, the joint's last height, whether the pose stands and whether it has raised [`Stood`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StandingState {
    delta: f32,
    step: f32,
    speed: f32,
    height: Option<f32>,
    stands: bool,
    raised: bool,
}

impl AnimationNode for StandingNode {
    type State = StandingState;
    type CreateInput = ();
    type UpdateInput = ();
    type EvaluateInput = ();
    type DriveInput = ();

    fn create_state(&self, _: &(), _: &AnimationGraphContext<'_>) -> StandingState {
        StandingState::default()
    }

    fn update(
        &self,
        state: &mut StandingState,
        delta_time: f32,
        _: &(),
        context: &mut AnimationGraphContext<'_>,
    ) {
        state.delta += delta_time;
        state.step = delta_time;
        if state.stands && !state.raised {
            state.raised = true;
            context.raise(Stood);
        }
    }

    fn evaluate(
        &self,
        state: &mut StandingState,
        _: &(),
        context: &AnimationGraphContext<'_>,
        _: &[Uuid],
        inputs: &[EvaluatedFrame],
        _: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        pass_through(inputs, output);
        let Some(skeleton) = context.skeleton() else {
            return;
        };
        let Some(bone) = skeleton.bone_index(self.joint.0) else {
            return;
        };
        let (Some(rest), Some(height)) = (
            Self::height(skeleton, &skeleton.rest_pose, bone),
            Self::height(skeleton, output.joints(), bone),
        ) else {
            return;
        };
        match state.height {
            Some(previous) if state.delta > 0.0 => {
                let rise = (height - previous) / state.delta;
                state.stands = height >= self.height_share * rest
                    && rise < self.rise_speed
                    && self.max_speed.is_none_or(|max| state.speed < max)
                    && self.upright(skeleton, output.joints(), bone);
            }
            Some(_) => return,
            None => {}
        }
        state.height = Some(height);
        state.delta = 0.0;
    }

    fn root_motion(
        &self,
        state: &mut StandingState,
        _: &(),
        _: &AnimationGraphContext<'_>,
        _: &[Uuid],
        inputs: &[WeightedMotion],
    ) -> RootMotion {
        let motion = inputs
            .first()
            .map_or(RootMotion::IDENTITY, |input| input.motion);
        if state.step > 0.0 {
            state.speed = motion.translation.with_y(0.0).length() / state.step;
        }
        motion
    }

    fn reset(&self, state: &mut StandingState) {
        *state = StandingState::default();
    }
}

impl EditorAnimationNode for StandingNode {
    fn input_slots(&self) -> InputSlots {
        InputSlots::Fixed(vec![name!("pose")])
    }

    fn describe(&self, state: &StandingState) -> Option<String> {
        let text = match (state.raised, state.height) {
            (true, _) => format!("stood on {}", &*self.joint),
            (false, Some(height)) => format!("{} at {height:.2} m, not standing", &*self.joint),
            (false, None) => format!("waiting to measure {}", &*self.joint),
        };
        Some(text)
    }
}
