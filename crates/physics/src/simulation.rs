use concerto_ecs::{
    query::{
        filter::{With, Without},
        Query,
    },
    resource::{Res, ResMut},
};
use concerto_foundation::{mirror::Mirror, transform::Transform};

use crate::{
    body::BodyId, interpolation::TransformInterpolation, physics_pipeline::PhysicsPipeline,
    physics_state::PhysicsState, ragdoll::BodyPose, rigid_body::RigidBody,
    settings::PhysicsSettings,
};

/// Steps the simulation and writes each simulated body's pose to its `Transform`, when the pose
/// differs from what the `Transform` holds.
///
/// A static collider's `Transform` is left to whoever moves the entity. The body of a
/// [`Mirror`] goes the other way: before the step it is sent to the entity's `Transform`, read
/// as a world pose, and the `Transform` is never written.
pub fn step_simulation(
    mut query: Query<
        (&BodyId, &mut Transform, Option<&mut TransformInterpolation>),
        (With<RigidBody>, Without<Mirror>),
    >,
    followed: Query<(&BodyId, &Transform), (With<RigidBody>, With<Mirror>)>,
    mut pipeline: ResMut<PhysicsPipeline>,
    mut state: ResMut<PhysicsState>,
    settings: Option<Res<PhysicsSettings>>,
) {
    for (body_id, transform) in followed.iter() {
        state.move_body_kinematic(
            *body_id,
            BodyPose::new(transform.translation, transform.rotation),
        );
    }

    {
        profiling::scope!("jolt::step");
        let settings = settings.map(|settings| *settings).unwrap_or_default();
        pipeline.step_with(&mut state, &settings);
    }

    {
        profiling::scope!("jolt::write_back_transforms");
        for (body_id, mut transform, interpolation) in query.iter_mut() {
            let stepped = state.body_transform(*body_id);
            if let Some(mut interpolation) = interpolation {
                interpolation.push(&stepped);
            }
            if transform.translation != stepped.translation
                || transform.rotation != stepped.rotation
            {
                transform.translation = stepped.translation;
                transform.rotation = stepped.rotation;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use concerto_ecs::system::executor::single_thread::SingleThreadedExecutor;
    use concerto_ecs::system::schedule::Schedule;
    use concerto_ecs::world::World;
    use concerto_foundation::time::Time;
    use concerto_foundation::transform::Transform;
    use glam::Vec3;

    use crate::collider::{register_colliders, Collider};
    use crate::physics_pipeline::PhysicsPipeline;
    use crate::physics_state::PhysicsState;

    use super::step_simulation;

    #[test]
    fn a_step_leaves_a_static_colliders_transform_to_its_owner() {
        let mut world = World::new();
        world.register_component::<Collider>();
        world.register_component::<Transform>();
        world.insert_resource(PhysicsState::new());
        world.insert_resource(PhysicsPipeline::new());
        world.insert_resource(Time::new());
        let door = world.spawn((Collider::cuboid(0.5, 1.0, 0.05), Transform::default()));
        let mut registration = Schedule::new();
        registration.add_system(register_colliders);
        registration
            .compile::<SingleThreadedExecutor>(&mut world)
            .run(&mut world);
        let moved = Vec3::new(0.5, 0.0, 0.5);
        world
            .get_component_for_entity_mut::<Transform>(door)
            .unwrap()
            .translation = moved;

        let mut schedule = Schedule::new();
        schedule.add_system(step_simulation);
        schedule
            .compile::<SingleThreadedExecutor>(&mut world)
            .run(&mut world);

        assert_eq!(
            world
                .get_component_for_entity::<Transform>(door)
                .unwrap()
                .translation,
            moved
        );
    }
}
