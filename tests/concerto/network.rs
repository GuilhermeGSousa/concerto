use concerto::{
    foundation::{mirror::Mirror, time::Time, transform::Transform},
    motion_matching::{CharacterSimulation, DesiredMotion, MotionMatchingPlugin},
    net::{
        memory::MemoryTransport,
        plugin::ReplicateApp,
        replicated::{Owned, Owner, Peer, Replicated},
        session::{Session, SessionState},
    },
    physics::{
        body::BodyId,
        collider::{Collider, GravityScale},
        physics_state::PhysicsState,
        plugin::PhysicsPlugin,
        rigid_body::RigidBody,
    },
    NetworkPlugins,
};
use concerto_animation::plugin::AnimationPlugin;
use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    schedule_groups::Update,
    App,
};
use concerto_ecs::{
    reflect::ReflectComponent, CommandQueue, Component, Entity, Query, With, Without, World,
};
use concerto_reflect::{Reflect, ReflectDefault};

#[derive(Component, Reflect, Default, Clone, Copy)]
#[reflect(Component, Default)]
struct Hero;

fn dress_heroes(heroes: Query<Entity, (With<Hero>, Without<Collider>)>, mut cmd: CommandQueue) {
    for hero in heroes.iter() {
        cmd.insert(
            (
                Collider::capsule(0.5, 0.3),
                RigidBody::default(),
                GravityScale(0.0),
                CharacterSimulation::default(),
            ),
            hero,
        );
    }
}

fn app() -> App {
    let mut app = App::new();
    app.register_plugin(MainSchedulePlugin)
        .register_plugin(TimePlugin)
        .register_plugin(AssetManagerPlugin)
        .register_plugin(TransformPlugin)
        .register_plugin(PhysicsPlugin)
        .register_plugin(MotionMatchingPlugin)
        .register_plugin(AnimationPlugin)
        .register_plugin(NetworkPlugins);
    app.replicate::<Hero>().add_system(Update, dress_heroes);
    app.finish_plugin_build();
    app.get_resource_mut::<Time>()
        .expect("TimePlugin inserts Time")
        .set_frame_delta(Some(Time::fixed_delta_time()));
    app
}

fn world(app: &mut App) -> &mut World {
    app.main_mut().world_mut()
}

fn run(apps: &mut [&mut App], rounds: usize) {
    for _ in 0..rounds {
        for app in apps.iter_mut() {
            app.update();
        }
    }
}

fn hero(app: &mut App) -> Entity {
    let world = world(app);
    world
        .query::<Entity, With<Hero>>()
        .iter(world)
        .next()
        .expect("the hero is there")
}

fn x_of(app: &mut App, hero: Entity) -> f32 {
    world(app)
        .get_component_for_entity::<Transform>(hero)
        .expect("the hero has a Transform")
        .translation
        .x
}

#[test]
fn a_joiner_steers_its_character_on_the_host_and_its_own_body_follows() {
    let mut host = app();
    let listener = MemoryTransport::listen();
    host.get_resource_mut::<Session>()
        .unwrap()
        .host(Box::new(listener.transport), 3)
        .unwrap();
    let mut joiner = app();
    joiner
        .get_resource_mut::<Session>()
        .unwrap()
        .join(Box::new(listener.address.connect()))
        .unwrap();
    run(&mut [&mut host, &mut joiner], 6);
    assert_eq!(
        joiner.get_resource::<Session>().unwrap().state(),
        SessionState::Live
    );
    let peer = {
        let world = world(&mut host);
        world
            .query::<Entity, With<Peer>>()
            .iter(world)
            .next()
            .unwrap()
    };
    world(&mut host).spawn((Replicated, Hero, Transform::IDENTITY, Owner(peer)));
    run(&mut [&mut host, &mut joiner], 8);

    let mirror = hero(&mut joiner);
    assert!(world(&mut joiner)
        .get_component_for_entity::<Mirror>(mirror)
        .is_some());
    assert!(world(&mut joiner)
        .get_component_for_entity::<Owned>(mirror)
        .is_some());
    world(&mut joiner)
        .get_component_for_entity_mut::<DesiredMotion>(mirror)
        .expect("the host's DesiredMotion arrived")
        .velocity
        .x = 2.0;
    run(&mut [&mut host, &mut joiner], 45);

    let simulated = hero(&mut host);
    let on_host = x_of(&mut host, simulated);
    let on_joiner = x_of(&mut joiner, mirror);
    assert!(on_host > 1.0, "the host moved the hero to {on_host}");
    assert!(
        on_joiner > 0.5 && on_joiner <= on_host,
        "the joiner sees the hero at {on_joiner}, the host at {on_host}"
    );
    let body = *world(&mut joiner)
        .get_component_for_entity::<BodyId>(mirror)
        .expect("the mirror has a body");
    let body_x = joiner
        .get_resource::<PhysicsState>()
        .unwrap()
        .body_transform(body)
        .translation
        .x;
    assert!(
        (body_x - on_joiner).abs() < 0.2,
        "the joiner's body is at {body_x}, its entity at {on_joiner}"
    );
}
