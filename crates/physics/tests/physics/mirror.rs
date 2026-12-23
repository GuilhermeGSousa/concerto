use crate::common::physics_world;

use concerto_ecs::system::executor::single_thread::SingleThreadedExecutor;
use concerto_ecs::system::schedule::Schedule;
use concerto_ecs::{Changed, Entity, IntoSystemConfig, Query, ResMut, Resource};
use concerto_foundation::mirror::Mirror;
use concerto_foundation::time::Time;
use concerto_foundation::transform::Transform;
use concerto_physics::body::BodyId;
use concerto_physics::collider::{rebuild_mirrored_bodies, register_colliders, Collider};
use concerto_physics::interpolation::interpolate_body_transforms;
use concerto_physics::physics_pipeline::PhysicsPipeline;
use concerto_physics::physics_state::PhysicsState;
use concerto_physics::rigid_body::{MotionType, RigidBody};
use concerto_physics::step_simulation;
use glam::Vec3;

#[derive(Resource, Default)]
struct Written(Vec<usize>);

fn count_written(written_now: Query<Entity, Changed<Transform>>, mut written: ResMut<Written>) {
    written.0.push(written_now.iter().count());
}

#[test]
fn a_mirrored_body_follows_its_transform_and_a_resting_one_is_not_written() {
    let mut world = physics_world();
    world.track_removals::<Mirror>();
    world.insert_resource(PhysicsPipeline::new());
    world.insert_resource(Time::new());
    world.insert_resource(Written::default());
    let mirrored = world.spawn((
        RigidBody::default(),
        Collider::sphere(0.5),
        Transform::from_translation(Vec3::new(0.0, 5.0, 0.0)),
    ));
    world.spawn((
        RigidBody {
            motion_type: MotionType::Kinematic,
            ..Default::default()
        },
        Collider::sphere(0.5),
        Transform::from_translation(Vec3::new(10.0, 5.0, 0.0)),
    ));
    let mut registration = Schedule::new();
    registration.add_system(rebuild_mirrored_bodies);
    registration.add_system(register_colliders.after(rebuild_mirrored_bodies));
    let mut registration = registration.compile::<SingleThreadedExecutor>(&mut world);
    registration.run(&mut world);
    let simulated = *world.get_component_for_entity::<BodyId>(mirrored).unwrap();

    world.insert(Mirror, mirrored);
    registration.run(&mut world);
    let followed = *world.get_component_for_entity::<BodyId>(mirrored).unwrap();
    let target = Vec3::new(3.0, 5.0, 0.0);
    world
        .get_component_for_entity_mut::<Transform>(mirrored)
        .unwrap()
        .translation = target;
    let mut steps = Schedule::new();
    steps.add_system(step_simulation);
    steps.add_system(interpolate_body_transforms.after(step_simulation));
    steps.add_system(count_written.after(interpolate_body_transforms));
    let mut steps = steps.compile::<SingleThreadedExecutor>(&mut world);
    for _ in 0..4 {
        steps.run(&mut world);
    }

    assert_ne!(followed, simulated);
    let state = world.get_resource::<PhysicsState>().unwrap();
    assert!(state.body_transform(followed).translation.distance(target) < 1e-3);
    assert_eq!(
        world
            .get_component_for_entity::<Transform>(mirrored)
            .unwrap()
            .translation,
        target
    );
    assert_eq!(world.get_resource::<Written>().unwrap().0[1..], [0, 0, 0]);

    world.remove_component::<Mirror>(mirrored);
    registration.run(&mut world);
    for _ in 0..4 {
        steps.run(&mut world);
    }

    let falling = world
        .get_component_for_entity::<Transform>(mirrored)
        .unwrap();
    assert!(falling.translation.y < target.y);
}
