use concerto_ecs::{Entity, component::scene::SceneEntityRef, entity::hierarchy::ChildOf};
use concerto_foundation::{mirror::Mirror, transform::Transform};
use concerto_net::{
    replicated::{Owned, Owner, Replicated},
    session::{LeaveSession, SessionEnd, SessionState},
};

use crate::common::{
    Armor, Health, Intent, ended, get, host, join, label, labelled, peers, run, state, world,
};

fn has<T: concerto_ecs::Component>(app: &mut concerto_app::App, text: &str) -> bool {
    labelled(app, text)
        .is_some_and(|entity| world(app).get_component_for_entity::<T>(entity).is_some())
}

fn parent_of(app: &mut concerto_app::App, text: &str) -> Option<Entity> {
    let entity = labelled(app, text)?;
    world(app)
        .get_component_for_entity::<ChildOf>(entity)
        .map(ChildOf::parent)
}

fn x_of(app: &mut concerto_app::App, text: &str) -> f32 {
    get::<Transform>(app, text)
        .expect("the entity has a Transform")
        .translation
        .x
}

fn guard_of(app: &mut concerto_app::App, text: &str) -> Option<Entity> {
    get::<Health>(app, text)?.guard.entity()
}

#[test]
fn a_session_keeps_every_joiners_replicated_entities_equal_to_the_hosts() {
    let mut hosted = host(3, |_| {});
    let host = &mut hosted.app;
    let mut ana = join(&hosted.address, |_| {});
    let mut ben = join(&hosted.address, |_| {});
    world(&mut ana).spawn((Replicated, label("stray")));
    let guard = world(host).spawn((Replicated, label("guard")));
    let door = world(host).spawn((
        Replicated,
        label("door"),
        Health {
            points: 5,
            guard: SceneEntityRef::Entity(guard),
        },
    ));
    let handle = world(host).spawn((Replicated, label("handle"), ChildOf::new(door)));
    world(host).spawn(label("private"));
    run(&mut [host, &mut ana, &mut ben], 8);

    assert_eq!(state(&mut ana), SessionState::Live);
    assert_eq!(state(&mut ben), SessionState::Live);
    assert_eq!(peers(host).len(), 2);
    for joiner in [&mut ana, &mut ben] {
        assert_eq!(
            get::<Health>(joiner, "door").map(|health| health.points),
            Some(5)
        );
        assert_eq!(guard_of(joiner, "door"), labelled(joiner, "guard"));
        assert_eq!(parent_of(joiner, "handle"), labelled(joiner, "door"));
        assert!(has::<Mirror>(joiner, "door"));
        assert!(labelled(joiner, "private").is_none());
    }
    assert!(labelled(&mut ana, "stray").is_none());

    world(host)
        .get_component_for_entity_mut::<Health>(door)
        .unwrap()
        .points = 7;
    world(host).insert(
        Armor {
            plates: vec![1.0, 2.5],
        },
        door,
    );
    run(&mut [host, &mut ana, &mut ben], 6);
    for joiner in [&mut ana, &mut ben] {
        assert_eq!(
            get::<Health>(joiner, "door").map(|health| health.points),
            Some(7)
        );
        assert_eq!(
            get::<Armor>(joiner, "door").map(|armor| armor.plates),
            Some(vec![1.0, 2.5])
        );
    }

    world(host).remove_component::<Armor>(door);
    world(host).despawn(handle);
    run(&mut [host, &mut ana, &mut ben], 6);
    for joiner in [&mut ana, &mut ben] {
        assert!(!has::<Armor>(joiner, "door"));
        assert!(labelled(joiner, "handle").is_none());
        assert!(labelled(joiner, "door").is_some());
    }

    let ana_peer = peers(host)[0];
    let hero = world(host).spawn((
        Replicated,
        label("hero"),
        Intent { speed: 0.0 },
        Owner(ana_peer),
    ));
    run(&mut [host, &mut ana, &mut ben], 6);
    let owners = [
        has::<Owned>(&mut ana, "hero"),
        has::<Owned>(&mut ben, "hero"),
    ];
    assert_eq!(owners.iter().filter(|owned| **owned).count(), 1);
    let (owner, other) = if owners[0] {
        (&mut ana, &mut ben)
    } else {
        (&mut ben, &mut ana)
    };
    for (joiner, speed) in [(&mut *owner, 9.0), (&mut *other, 3.0)] {
        let mirror = labelled(joiner, "hero").unwrap();
        world(joiner)
            .get_component_for_entity_mut::<Intent>(mirror)
            .unwrap()
            .speed = speed;
    }
    run(&mut [host, owner, other], 8);
    assert_eq!(get::<Intent>(host, "hero"), Some(Intent { speed: 9.0 }));
    assert_eq!(get::<Intent>(other, "hero"), Some(Intent { speed: 9.0 }));
    assert_eq!(get::<Intent>(owner, "hero"), Some(Intent { speed: 9.0 }));

    let mut cleo = join(&hosted.address, |_| {});
    run(&mut [host, owner, other, &mut cleo], 8);
    assert_eq!(state(&mut cleo), SessionState::Live);
    assert_eq!(
        get::<Health>(&mut cleo, "door").map(|health| health.points),
        Some(7)
    );
    assert_eq!(guard_of(&mut cleo, "door"), labelled(&mut cleo, "guard"));
    assert_eq!(
        get::<Intent>(&mut cleo, "hero"),
        Some(Intent { speed: 9.0 })
    );
    assert!(!has::<Owned>(&mut cleo, "hero"));
    assert!(labelled(&mut cleo, "handle").is_none());

    let ball = world(host).spawn((Replicated, label("ball"), Transform::IDENTITY));
    run(&mut [host, owner, other, &mut cleo], 6);
    for push in 1..=10 {
        world(host)
            .get_component_for_entity_mut::<Transform>(ball)
            .unwrap()
            .translation
            .x = push as f32;
        run(&mut [host, owner, other, &mut cleo], 1);
    }
    let trailing = x_of(other, "ball");
    assert!((5.0..10.0).contains(&trailing), "the ball is at {trailing}");
    run(&mut [host, owner, other, &mut cleo], 6);
    assert_eq!(x_of(other, "ball"), 10.0);
    assert_eq!(x_of(&mut cleo, "ball"), 10.0);

    world(owner).trigger(LeaveSession);
    run(&mut [host, owner, other, &mut cleo], 6);
    assert_eq!(state(owner), SessionState::Offline);
    assert_eq!(ended(owner), [SessionEnd::Left]);
    assert!(labelled(owner, "door").is_none());
    assert_eq!(peers(host).len(), 2);
    assert!(
        world(host)
            .get_component_for_entity::<Owner>(hero)
            .is_none()
    );
    assert!(labelled(other, "door").is_some());

    world(host).trigger(LeaveSession);
    run(&mut [host, other, &mut cleo], 4);
    assert_eq!(state(other), SessionState::Offline);
    assert!(matches!(ended(other)[..], [SessionEnd::Lost(_)]));
    assert!(labelled(other, "door").is_none());
    assert!(labelled(host, "door").is_some());
    assert!(peers(host).is_empty());
}
