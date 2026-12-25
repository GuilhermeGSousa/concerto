use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    App,
};
use concerto_ecs::entity::Entity;
use concerto_ecs::world::World;
use concerto_foundation::transform::Transform;
use glam::Vec3;

use concerto_physics::body::BodyId;
use concerto_physics::collider::{BoxCollider, CapsuleCollider, SphereCollider};
use concerto_physics::physics_state::PhysicsState;
use concerto_physics::plugin::PhysicsPlugin;
use concerto_physics::query::QueryFilter;

const CAST_FROM: f32 = 10.0;

struct ColliderApp {
    app: App,
}

impl ColliderApp {
    fn new() -> Self {
        let mut app = App::new();
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(TimePlugin)
            .register_plugin(AssetManagerPlugin)
            .register_plugin(TransformPlugin)
            .register_plugin(PhysicsPlugin);
        app.finish_plugin_build();
        Self { app }
    }

    fn world(&mut self) -> &mut World {
        self.app.main_mut().world_mut()
    }

    fn has_body(&mut self, entity: Entity) -> bool {
        self.world()
            .get_component_for_entity::<BodyId>(entity)
            .is_some()
    }

    fn surface_along(&self, axis: Vec3) -> Option<f32> {
        self.app
            .get_resource::<PhysicsState>()
            .unwrap()
            .cast_ray(axis * CAST_FROM, -axis * CAST_FROM, QueryFilter::default())
            .map(|hit| CAST_FROM * (1.0 - hit.fraction))
    }

    fn reach(&self) -> Option<Vec3> {
        Some(Vec3::new(
            self.surface_along(Vec3::X)?,
            self.surface_along(Vec3::Y)?,
            self.surface_along(Vec3::Z)?,
        ))
    }
}

struct Authored {
    name: &'static str,
    spawn: fn(&mut World) -> Entity,
    reach: Vec3,
    edit: fn(&mut World, Entity),
    edited_reach: Vec3,
    remove: fn(&mut World, Entity),
    reach_after_removal: Option<Vec3>,
}

fn assert_reach(physics: &ColliderApp, expected: Vec3, name: &str, stage: &str) {
    let reach = physics
        .reach()
        .unwrap_or_else(|| panic!("{name}, {stage}: a cast along each axis should hit"));
    assert!(
        (reach - expected).abs().max_element() < 0.01,
        "{name}, {stage}: the surface should be {expected} from the centre along each axis, was {reach}"
    );
}

#[test]
fn an_authored_collider_builds_its_shape_follows_edits_and_leaves_with_its_component() {
    let rows = [
        Authored {
            name: "box",
            spawn: |world| {
                world.spawn((
                    BoxCollider {
                        half_extents: Vec3::new(1.0, 2.0, 3.0),
                    },
                    Transform::default(),
                ))
            },
            reach: Vec3::new(1.0, 2.0, 3.0),
            edit: |world, entity| {
                world
                    .get_component_for_entity_mut::<BoxCollider>(entity)
                    .unwrap()
                    .half_extents = Vec3::new(3.0, 0.25, 1.0);
            },
            edited_reach: Vec3::new(3.0, 0.25, 1.0),
            remove: |world, entity| world.remove_component::<BoxCollider>(entity),
            reach_after_removal: None,
        },
        Authored {
            name: "sphere",
            spawn: |world| world.spawn((SphereCollider { radius: 0.75 }, Transform::default())),
            reach: Vec3::splat(0.75),
            edit: |world, entity| {
                world
                    .get_component_for_entity_mut::<SphereCollider>(entity)
                    .unwrap()
                    .radius = 2.0;
            },
            edited_reach: Vec3::splat(2.0),
            remove: |world, entity| world.remove_component::<SphereCollider>(entity),
            reach_after_removal: None,
        },
        Authored {
            name: "capsule",
            spawn: |world| {
                world.spawn((
                    CapsuleCollider {
                        radius: 0.5,
                        half_height: 1.0,
                    },
                    Transform::default(),
                ))
            },
            reach: Vec3::new(0.5, 1.5, 0.5),
            edit: |world, entity| {
                *world
                    .get_component_for_entity_mut::<CapsuleCollider>(entity)
                    .unwrap() = CapsuleCollider {
                    radius: 1.0,
                    half_height: 2.0,
                };
            },
            edited_reach: Vec3::new(1.0, 3.0, 1.0),
            remove: |world, entity| world.remove_component::<CapsuleCollider>(entity),
            reach_after_removal: None,
        },
        Authored {
            name: "box beside a capsule",
            spawn: |world| {
                world.spawn((
                    BoxCollider {
                        half_extents: Vec3::new(1.0, 2.0, 3.0),
                    },
                    CapsuleCollider {
                        radius: 0.5,
                        half_height: 1.0,
                    },
                    Transform::default(),
                ))
            },
            reach: Vec3::new(1.0, 2.0, 3.0),
            edit: |world, entity| {
                world
                    .get_component_for_entity_mut::<CapsuleCollider>(entity)
                    .unwrap()
                    .radius = 4.0;
            },
            edited_reach: Vec3::new(1.0, 2.0, 3.0),
            remove: |world, entity| world.remove_component::<BoxCollider>(entity),
            reach_after_removal: Some(Vec3::new(4.0, 5.0, 4.0)),
        },
        Authored {
            name: "box sized by its scale",
            spawn: |world| {
                world.spawn((
                    BoxCollider::default(),
                    Transform::from_scale(Vec3::new(4.0, 3.0, 0.3)),
                ))
            },
            reach: Vec3::new(2.0, 1.5, 0.15),
            edit: |world, entity| {
                world
                    .get_component_for_entity_mut::<BoxCollider>(entity)
                    .unwrap()
                    .half_extents = Vec3::ONE;
            },
            edited_reach: Vec3::new(4.0, 3.0, 0.3),
            remove: |world, entity| world.remove_component::<BoxCollider>(entity),
            reach_after_removal: None,
        },
        Authored {
            name: "capsule under a scale that differs by axis",
            spawn: |world| {
                world.spawn((
                    CapsuleCollider::default(),
                    Transform::from_scale(Vec3::new(1.0, 2.0, 1.0)),
                ))
            },
            reach: Vec3::new(0.5, 1.5, 0.5),
            edit: |world, entity| {
                world
                    .get_component_for_entity_mut::<CapsuleCollider>(entity)
                    .unwrap()
                    .half_height = 1.0;
            },
            edited_reach: Vec3::new(0.5, 2.5, 0.5),
            remove: |world, entity| world.remove_component::<CapsuleCollider>(entity),
            reach_after_removal: None,
        },
    ];

    for row in rows {
        let mut physics = ColliderApp::new();
        let entity = (row.spawn)(physics.world());
        physics.app.update();
        assert!(physics.has_body(entity), "{}: authored", row.name);
        assert_reach(&physics, row.reach, row.name, "authored");

        (row.edit)(physics.world(), entity);
        physics.app.update();
        assert_reach(&physics, row.edited_reach, row.name, "edited");

        (row.remove)(physics.world(), entity);
        physics.app.update();
        match row.reach_after_removal {
            Some(reach) => assert_reach(&physics, reach, row.name, "removed"),
            None => {
                assert!(
                    !physics.has_body(entity),
                    "{}: the body should go with its authored collider",
                    row.name
                );
                assert_eq!(
                    physics.reach(),
                    None,
                    "{}: nothing should be left to hit",
                    row.name
                );
            }
        }
    }
}
