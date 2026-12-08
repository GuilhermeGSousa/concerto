use concerto_animation::{
    evaluation::{AnimationGraphContext, DriveContext},
    node::{AnimationNode, EditorAnimationNode, InputSlots, ReflectAnimationNode},
    pose::{AnimationFrame, EvaluatedFrame, FramePool},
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
/// passes the pose through. With `rest_seconds` set it raises [`Rested`] once
/// the body has been at rest for that long, counted from the state's entry.
#[derive(Clone, Debug, Default, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(AnimationNode, Default)]
pub struct LimpNode {
    /// The seconds the body stays at rest before the node raises [`Rested`]; never raises it when `None`.
    pub rest_seconds: Option<f32>,
}

impl LimpNode {
    /// This node, raising [`Rested`] once the body has lain at rest for `seconds`.
    pub fn with_rest_seconds(mut self, seconds: f32) -> Self {
        self.rest_seconds = Some(seconds);
        self
    }
}

/// A [`LimpNode`]'s state: the seconds the body has lain at rest and whether it has raised [`Rested`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimpState {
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

    fn update(&self, _: &mut LimpState, _: f32, _: &(), _: &mut AnimationGraphContext<'_>) {}

    fn evaluate(
        &self,
        _: &mut LimpState,
        _: &SystemInputData<'_, '_, ()>,
        _: &AnimationGraphContext<'_>,
        _: &[Uuid],
        inputs: &[EvaluatedFrame],
        _: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        if let Some(input) = inputs.first() {
            output.copy_from(&input.frame);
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
            *command = MotorCommand {
                cover: 1.0,
                target,
                stiffness: command.stiffness,
                damping: command.damping,
                torque_limit: 0.0,
                force: Vec3::ZERO,
                torque: Vec3::ZERO,
            };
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
