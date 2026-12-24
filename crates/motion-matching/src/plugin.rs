use concerto_animation::{
    animate_targets, param::Param, plugin::AnimationAppExt, update_animation_players,
};
use concerto_app::{
    plugins::Plugin,
    schedule_groups::{FixedUpdate, LateFixedUpdate, LateUpdate, Update},
};
use concerto_ecs::IntoSystemConfig;
use concerto_foundation::{
    assets::handle::AssetHandle,
    transform::systems::{propagate_global_transforms, update_simple_entities},
};
use concerto_physics::step_simulation;

use crate::{
    database::MotionDatabase,
    definition::{
        MotionEntry, SimulationBoneSettings, SimulationFacing, TimeRange, TrajectorySettings,
    },
    displacement::{CharacterDisplacement, CharacterLink, DataFactorNode},
    features::{
        BoneDirections, BonePositions, BoneVelocities, TrajectoryDirections, TrajectoryPositions,
    },
    node::{MatchMode, MotionMatchingNode, MotionMatchingTrajectory},
    simulation::{
        CharacterSimulation, DesiredMotion, KinematicSimulation, PredictedTrajectory,
        TrajectorySample,
    },
    systems::{
        apply_character_displacement, drive_body, move_kinematic_characters, publish_trajectory,
        restart_released_simulation,
    },
};

/// Registers motion databases, feature channels, the character simulations and the motion
/// matching node, with the systems that drive the capsule, publish its trajectory, reconcile the
/// visible character with it, and move a character that has no capsule.
pub struct MotionMatchingPlugin;

impl Plugin for MotionMatchingPlugin {
    fn build(&self, app: &mut concerto_app::App) {
        app.register_derived_asset::<MotionDatabase>()
            .register_type::<TimeRange>()
            .register_type::<MotionEntry>()
            .register_type::<SimulationBoneSettings>()
            .register_type::<SimulationFacing>()
            .register_type::<TrajectorySettings>()
            .register_type::<BoneDirections>()
            .register_type::<BonePositions>()
            .register_type::<BoneVelocities>()
            .register_type::<TrajectoryPositions>()
            .register_type::<TrajectoryDirections>()
            .register_type::<DesiredMotion>()
            .register_type::<TrajectorySample>()
            .register_type::<CharacterSimulation>()
            .register_type::<KinematicSimulation>()
            .register_type::<PredictedTrajectory>()
            .register_type::<CharacterDisplacement>()
            .register_type::<CharacterLink>()
            .register_type::<AssetHandle<MotionDatabase>>()
            .register_type::<Param<f32>>()
            .register_type::<MotionMatchingTrajectory>()
            .register_type::<MatchMode>()
            .register_animation_node::<MotionMatchingNode>()
            .register_animation_node::<DataFactorNode>()
            .add_listener(restart_released_simulation)
            .add_system(Update, move_kinematic_characters)
            .add_system(FixedUpdate, drive_body)
            .add_system(LateFixedUpdate, publish_trajectory.after(step_simulation))
            .add_system(
                LateUpdate,
                apply_character_displacement
                    .after(update_animation_players)
                    .before(animate_targets)
                    .before(update_simple_entities)
                    .before(propagate_global_transforms),
            );
    }
}

#[cfg(test)]
mod tests;
