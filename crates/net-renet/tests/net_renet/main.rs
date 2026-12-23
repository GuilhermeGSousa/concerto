//! Tests of a session over UDP on the loopback interface.

use std::net::{Ipv4Addr, SocketAddr};

use concerto_app::{
    App, main_schedule::MainSchedulePlugin, plugins::TimePlugin, schedule_groups::LateUpdate,
};
use concerto_ecs::{
    Component, Entity, ResMut, Resource, World, events::event_reader::EventReader,
    reflect::ReflectComponent,
};
use concerto_foundation::time::Time;
use concerto_net::{
    plugin::{NetPlugin, ReplicateApp},
    replicated::{Peer, Replicated},
    session::{LeaveSession, Session, SessionEnd, SessionEnded, SessionState},
};
use concerto_net_renet::{HostSession, Hosting, JoinSession, RenetPlugin};
use concerto_reflect::{Reflect, ReflectDefault};

#[derive(Component, Reflect, Default, Clone, Debug, PartialEq)]
#[reflect(Component, Default)]
struct Score {
    points: u32,
}

#[derive(Resource, Default)]
struct Heard {
    hosting: Vec<SocketAddr>,
    ended: Vec<SessionEnd>,
}

fn hear(
    mut hosting: EventReader<Hosting>,
    mut ended: EventReader<SessionEnded>,
    mut heard: ResMut<Heard>,
) {
    heard
        .hosting
        .extend(hosting.read().map(|hosting| hosting.address));
    heard
        .ended
        .extend(ended.read().map(|ended| ended.reason.clone()));
}

fn app() -> App {
    let mut app = App::new();
    app.register_plugin(MainSchedulePlugin)
        .register_plugin(TimePlugin)
        .register_plugin(NetPlugin)
        .register_plugin(RenetPlugin);
    app.replicate::<Score>()
        .insert_resource(Heard::default())
        .add_system(LateUpdate, hear);
    app.finish_plugin_build();
    app.get_resource_mut::<Time>()
        .expect("TimePlugin inserts Time")
        .set_frame_delta(Some(Time::fixed_delta_time()));
    app
}

fn world(app: &mut App) -> &mut World {
    app.main_mut().world_mut()
}

fn state(app: &App) -> SessionState {
    app.get_resource::<Session>().unwrap().state()
}

fn heard(app: &App) -> &Heard {
    app.get_resource::<Heard>().unwrap()
}

fn score(app: &mut App) -> Option<u32> {
    let world = world(app);
    world
        .query::<&Score, ()>()
        .iter(world)
        .next()
        .map(|score| score.points)
}

fn peers(app: &mut App) -> Vec<Entity> {
    let world = world(app);
    world
        .query::<Entity, concerto_ecs::With<Peer>>()
        .iter(world)
        .collect()
}

fn run_until(apps: &mut [&mut App], what: &str, done: impl Fn(&mut [&mut App]) -> bool) {
    for _ in 0..600 {
        if done(apps) {
            return;
        }
        for app in apps.iter_mut() {
            app.update();
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("gave up waiting until {what}");
}

#[test]
fn a_session_over_loopback_udp_connects_replicates_and_ends() {
    let mut host = app();
    world(&mut host).trigger(HostSession {
        port: 0,
        max_joiners: 3,
    });
    host.update();
    host.update();
    assert_eq!(state(&host), SessionState::Live);
    let port = heard(&host).hosting[0].port();
    let entity = world(&mut host).spawn((Replicated, Score { points: 3 }));

    let mut joiner = app();
    world(&mut joiner).trigger(JoinSession {
        address: SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
    });
    run_until(
        &mut [&mut host, &mut joiner],
        "the joiner has the score",
        |apps| score(apps[1]) == Some(3),
    );
    assert_eq!(state(&joiner), SessionState::Live);
    assert_eq!(peers(&mut host).len(), 1);

    world(&mut host)
        .get_component_for_entity_mut::<Score>(entity)
        .unwrap()
        .points = 8;
    run_until(
        &mut [&mut host, &mut joiner],
        "the joiner has the new score",
        |apps| score(apps[1]) == Some(8),
    );

    world(&mut joiner).trigger(LeaveSession);
    run_until(
        &mut [&mut host, &mut joiner],
        "the host sees the joiner leave",
        |apps| peers(apps[0]).is_empty(),
    );
    assert_eq!(heard(&joiner).ended, [SessionEnd::Left]);
    assert_eq!(state(&host), SessionState::Live);

    let mut second = app();
    world(&mut second).trigger(HostSession {
        port,
        max_joiners: 3,
    });
    second.update();
    second.update();
    assert_eq!(state(&second), SessionState::Offline);
    assert!(matches!(heard(&second).ended[..], [SessionEnd::Lost(_)]));
}
