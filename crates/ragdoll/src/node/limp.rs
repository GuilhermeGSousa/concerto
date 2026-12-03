use concerto_animation::{
    attribute::PoseAttribute,
    evaluation::{AnimationGraphContext, DriveContext},
    node::{AnimationNode, EditorAnimationNode, InputSlots, ReflectAnimationNode},
    pose::{AnimationFrame, EvaluatedFrame, FramePool, JointPose},
};
use concerto_ecs::system::input::SystemInputData;
use concerto_name::name;
use concerto_reflect::{Reflect, ReflectDefault};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    attributes::{MotorCommand, PhysicsAmount},
    messages::Rested,
    view::{BodyInput, BodyView},
};

/// Lets the whole body go: every part drawn from physics, its motors off, their stiffness kept so a motor taking hold again does not jump.
///
/// In its drive it gives every bone with a part a [`PhysicsAmount`] of 1 and a
/// [`MotorCommand`] that covers it with a torque limit of 0; its evaluate
/// passes its input's pose through. Its input is optional: without one it holds
/// the pose the character was drawn in when its state was entered, so the bones
/// without a part, such as fingers, stay as they were, and the skeleton's rest
/// pose until a drawn pose is available. With `rest_seconds` set it raises [`Rested`] once
/// the body has been at rest for that long, counted from the state's entry.
///
/// With `fade_seconds` set the motors give out over that long instead of at
/// once: the limp command's cover rises from 0 to 1 over the seconds from the
/// state's entry, so the strength that held each part before, the incoming
/// command's or else the character's strength profile's, falls linearly to
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(AnimationNode, Default)]
pub struct LimpNode {
    /// The seconds the body stays at rest before the node raises [`Rested`]; never raises it when `None`.
    pub rest_seconds: Option<f32>,
    /// The seconds over which the motors give out from the state's entry; they are off at once when `None`.
    pub fade_seconds: Option<f32>,
}

impl LimpNode {
    /// This node, raising [`Rested`] once the body has lain at rest for `seconds`.
    pub fn with_rest_seconds(mut self, seconds: f32) -> Self {
        self.rest_seconds = Some(seconds);
        self
    }

    /// This node, letting the motors give out over `seconds` from the state's entry.
    pub fn with_fade_seconds(mut self, seconds: f32) -> Self {
        self.fade_seconds = Some(seconds);
        self
    }
}

/// A [`LimpNode`]'s state: the pose drawn on entry, the seconds since entry and at rest, and whether it has raised [`Rested`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LimpState {
    held: Vec<JointPose>,
    elapsed: f32,
    resting: f32,
    raised: bool,
}

impl LimpState {
    fn advance(&mut self, at_rest: bool, dt: f32, rest_seconds: f32) -> bool {
        self.resting = if at_rest { self.resting + dt } else { 0.0 };
        let reached = !self.raised && self.resting >= rest_seconds;
        self.raised |= reached;
        reached
    }

    fn limp_share(&mut self, dt: f32, fade_seconds: Option<f32>) -> f32 {
        self.elapsed += dt;
        match fade_seconds {
            Some(seconds) if seconds > 0.0 => (self.elapsed / seconds).min(1.0),
            _ => 1.0,
        }
    }
}

impl AnimationNode for LimpNode {
    type State = LimpState;
    type CreateInput = ();
    type UpdateInput = ();
    type EvaluateInput = ();
    type DriveInput = BodyInput;

    fn create_state(&self, _: &(), _: &AnimationGraphContext<'_>) -> LimpState {
        LimpState::default()
    }

    fn update(
        &self,
        state: &mut LimpState,
        _: f32,
        _: &(),
        context: &mut AnimationGraphContext<'_>,
    ) {
        if state.held.is_empty() {
            context.drawn_pose(&mut state.held);
        }
    }

    fn evaluate(
        &self,
        state: &mut LimpState,
        _: &SystemInputData<'_, '_, ()>,
        context: &AnimationGraphContext<'_>,
        _: &[Uuid],
        inputs: &[EvaluatedFrame],
        _: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        if let Some(input) = inputs.first() {
            output.copy_from(&input.frame);
            return;
        }
        let rest = context.skeleton().map(|skeleton| &skeleton.rest_pose[..]);
        let pose = Some(&state.held[..])
            .filter(|held| held.len() == output.len())
            .or(rest.filter(|rest| rest.len() == output.len()));
        if let Some(pose) = pose {
            output.pose_mut().joints_mut().clone_from_slice(pose);
        }
    }

    fn drive(
        &self,
        state: &mut LimpState,
        bodies: &SystemInputData<'_, '_, BodyInput>,
        context: &mut DriveContext<'_>,
        _: &[Uuid],
        inputs: &[EvaluatedFrame],
        _: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        if let Some(input) = inputs.first() {
            output.attributes_mut().copy_from(input.frame.attributes());
        }
        let (Some(body), Some(skeleton)) =
            (BodyView::read(context.entity(), bodies), context.skeleton())
        else {
            return;
        };
        if let (Some(rest_seconds), Some(sense)) = (self.rest_seconds, body.sense())
            && state.advance(sense.at_rest, context.delta_time(), rest_seconds)
        {
            context.raise(Rested);
        }
        let share = state.limp_share(context.delta_time(), self.fade_seconds);
        let bone_count = skeleton.bone_count();
        let attributes = output.attributes_mut();
        let amounts = attributes.channel_mut::<PhysicsAmount>(bone_count);
        for bone in body.resolved().bones() {
            if let Some(amount) = amounts.get_mut(*bone) {
                *amount = PhysicsAmount(1.0);
            }
        }
        let commands = attributes.channel_mut::<MotorCommand>(bone_count);
        for (part, bone) in body.resolved().bones().iter().enumerate() {
            let Some(command) = commands.get_mut(*bone) else {
                continue;
            };
            let target = if command.cover > 0.0 {
                command.target
            } else {
                body.animated_target(part)
            };
            let limp = MotorCommand {
                cover: 1.0,
                target,
                stiffness: command.stiffness,
                damping: command.damping,
                torque_limit: 0.0,
                force: Vec3::ZERO,
                torque: Vec3::ZERO,
            };
            if share < 1.0 {
                command.blend(1.0 - share, &limp, share);
            } else {
                *command = limp;
            }
        }
    }

    fn reset(&self, state: &mut LimpState) {
        *state = LimpState::default();
    }
}

impl EditorAnimationNode for LimpNode {
    fn input_slots(&self) -> InputSlots {
        InputSlots::Fixed(vec![name!("pose")])
    }
}
