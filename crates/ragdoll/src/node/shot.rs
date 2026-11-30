use concerto_animation::{
    evaluation::{AnimationGraphContext, DriveContext},
    node::{AnimationNode, EditorAnimationNode, InputSlots, ReflectAnimationNode},
    pose::{AnimationFrame, EvaluatedFrame, FramePool},
};
use concerto_ecs::{Res, system::input::SystemInputData};
use concerto_name::{Name, name};
use concerto_physics::physics_state::PhysicsState;
use concerto_reflect::{Reflect, ReflectDefault};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    generate::BRACED,
    messages,
    node::balance::{BalanceEnd, BalanceSettings, Balancing, BalancingStep, Hindrance},
    shot::{ShotController, ShotSettings, Wound},
    view::{BodyInput, BodyView},
};

/// Makes a body answer a gunshot from the moment it receives a [`Shot`](messages::Shot) message: the muscles at the wound go slack and come back while it balances as a [`BalanceNode`](crate::node::BalanceNode) does.
///
/// Until the first `Shot` it only passes its input through. From then on, in
/// its drive, it writes a [`PhysicsAmount`](crate::PhysicsAmount) of 1 and a
/// [`MotorCommand`](crate::MotorCommand) on every bone whose part it holds
/// with `profile`, balance or the reaction; its evaluate passes the pose
/// through. Each further `Shot` slackens the muscles at its own wound. The
/// character's hit routing applies the bullets' impulses, not the node, and
/// nothing the node does outlasts its state.
///
/// It raises [`Steadied`](messages::Steadied) from its drive once balance
/// settles and [`Toppled`](messages::Toppled) when balance gives up; after
/// either it holds the body with `profile` alone. The character needs a
/// [`BodySense`](crate::sensing::BodySense); without one the node holds the
/// body with `profile` and never balances or ends.
#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(AnimationNode, Default)]
pub struct ShotNode {
    /// The strength profile the body is powered with while it answers the shot.
    pub profile: Name,
    /// How the muscles at a wound give and come back.
    pub settings: ShotSettings,
    /// How the body balances while it answers.
    pub balance: BalanceSettings,
}

impl Default for ShotNode {
    fn default() -> Self {
        Self::new(BRACED)
    }
}

impl ShotNode {
    /// A shot reaction powering `profile`, with the default settings.
    pub fn new(profile: impl Into<Name>) -> Self {
        Self {
            profile: profile.into(),
            settings: ShotSettings::default(),
            balance: BalanceSettings::default(),
        }
    }

    /// Sets `settings`.
    pub fn with_settings(mut self, settings: ShotSettings) -> Self {
        self.settings = settings;
        self
    }

    /// Sets `balance`.
    pub fn with_balance(mut self, balance: BalanceSettings) -> Self {
        self.balance = balance;
        self
    }
}

/// A [`ShotNode`]'s state: the wounds still slack, its balance's run and how it ended.
#[derive(Default)]
pub struct ShotState {
    started: bool,
    wounds: Vec<Wound>,
    balancing: Balancing,
}

impl AnimationNode for ShotNode {
    type State = ShotState;
    type CreateInput = ();
    type UpdateInput = ();
    type EvaluateInput = ();
    type DriveInput = (BodyInput, Res<'static, PhysicsState>);

    fn create_state(&self, _: &(), _: &AnimationGraphContext<'_>) -> ShotState {
        ShotState::default()
    }

    fn update(
        &self,
        state: &mut ShotState,
        _: f32,
        _: &(),
        context: &mut AnimationGraphContext<'_>,
    ) {
        for shot in context.message::<messages::Shot>() {
            state.started = true;
            state.wounds.push(Wound::struck(shot.part));
        }
    }

    fn evaluate(
        &self,
        _: &mut ShotState,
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
        state: &mut ShotState,
        input: &SystemInputData<'_, '_, Self::DriveInput>,
        context: &mut DriveContext<'_>,
        _: &[Uuid],
        inputs: &[EvaluatedFrame],
        _: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        let (bodies, physics) = input;
        if let Some(input) = inputs.first() {
            output.attributes_mut().copy_from(input.frame.attributes());
        }
        let (Some(body), true) = (BodyView::read(context.entity(), bodies), state.started) else {
            return;
        };
        let wounds = &mut state.wounds;
        state.balancing.drive(
            BalancingStep {
                settings: &self.balance,
                profile: &self.profile,
                body,
                physics,
            },
            context,
            output,
            |claims, dt| {
                ShotController {
                    settings: &self.settings,
                    wounds,
                }
                .step(body.resolved(), dt, claims);
                Hindrance::default()
            },
        );
    }

    fn reset(&self, state: &mut ShotState) {
        *state = ShotState::default();
    }
}

impl EditorAnimationNode for ShotNode {
    fn input_slots(&self) -> InputSlots {
        InputSlots::Fixed(vec![name!("pose")])
    }

    fn describe(&self, state: &ShotState) -> Option<String> {
        let text = match state.balancing.ended() {
            _ if !state.started => format!("waiting for a shot at {}", self.profile),
            Some(BalanceEnd::Steadied) => format!("kept its feet at {}", self.profile),
            Some(BalanceEnd::Toppled) => format!("fell at {}", self.profile),
            None => format!(
                "answering a shot at {}, {} wounds still slack",
                self.profile,
                state.wounds.len()
            ),
        };
        Some(text)
    }
}
