use concerto_app::{App, plugins::AssetManagerPlugin};
use concerto_ecs::Component;
use concerto_foundation::{
    assets::{AssetId, asset_server::AssetServer},
    mirror::Mirror,
    transform::Transform,
};
use concerto_net::{
    replicated::{Owned, Owner, Replicated},
    session::SessionState,
};
use concerto_scene::{
    link::SceneLink,
    node_id::NodeId,
    plugin::ScenePlugin,
    scene::{Scene, SceneNode},
};

use crate::common::{
    Health, Intent, Label, get, host, join, label, labelled, peers, run, state, world,
};

fn node(name: &str, children: Vec<usize>) -> SceneNode {
    let mut node = SceneNode {
        id: NodeId::from_name_path(name),
        name: name.into(),
        children,
        components: vec![],
        link: None,
    };
    node.push_component(&Transform::IDENTITY).unwrap();
    node.push_component(&label(name)).unwrap();
    node
}

fn shared(mut node: SceneNode) -> SceneNode {
    node.push_component(&Replicated).unwrap();
    node
}

fn scene(mut nodes: Vec<SceneNode>) -> Scene {
    SceneNode::derive_ids(&mut nodes);
    Scene {
        nodes,
        referenced_assets: vec![],
    }
}

fn room() -> Scene {
    let mut lamp = shared(node("lamp", vec![]));
    lamp.push_component(&Health::default()).unwrap();
    scene(vec![
        node("room", vec![1, 2, 3]),
        lamp,
        shared(node("chest", vec![])),
        node("rug", vec![]),
    ])
}

fn hero() -> Scene {
    let mut hero = shared(node("hero", vec![]));
    hero.push_component(&Intent::default()).unwrap();
    scene(vec![hero])
}

fn scenes(app: &mut App) {
    app.register_plugin(AssetManagerPlugin)
        .register_plugin(ScenePlugin)
        .register_type::<Label>()
        .register_type::<Health>()
        .register_type::<Intent>();
}

fn server(app: &App) -> AssetServer {
    app.get_resource::<AssetServer>().unwrap().clone()
}

fn has<T: Component>(app: &mut App, text: &str) -> bool {
    labelled(app, text)
        .is_some_and(|entity| world(app).get_component_for_entity::<T>(entity).is_some())
}

fn hurt(app: &mut App, points: u32) {
    let lamp = labelled(app, "lamp").unwrap();
    world(app)
        .get_component_for_entity_mut::<Health>(lamp)
        .unwrap()
        .points = points;
}

fn lamp(app: &mut App) -> Option<u32> {
    get::<Health>(app, "lamp").map(|health| health.points)
}

#[test]
fn a_shared_scene_is_loaded_by_each_machine_and_its_nodes_follow_the_hosts() {
    let room_id = AssetId::new();
    let hero_id = AssetId::new();
    let mut hosted = host(3, scenes);
    let host = &mut hosted.app;
    let room_scene = server(host).insert_loaded(room_id, room());
    let level = world(host).spawn((SceneLink::new(room_scene), Replicated));
    let mut ana = join(&hosted.address, scenes);
    server(&ana).insert_loaded(room_id, room());
    server(&ana).insert_loaded(hero_id, hero());
    run(&mut [host, &mut ana], 10);

    assert_eq!(state(&mut ana), SessionState::Live);
    assert!(has::<Mirror>(&mut ana, "lamp"));
    assert!(!has::<Mirror>(&mut ana, "rug"));
    hurt(host, 4);
    run(&mut [host, &mut ana], 6);
    assert_eq!(lamp(&mut ana), Some(4));

    let mut ben = join(&hosted.address, scenes);
    run(&mut [host, &mut ana, &mut ben], 8);
    assert_eq!(state(&mut ben), SessionState::Syncing);
    hurt(host, 6);
    run(&mut [host, &mut ana, &mut ben], 4);
    server(&ben).insert_loaded(room_id, room());
    server(&ben).insert_loaded(hero_id, hero());
    run(&mut [host, &mut ana, &mut ben], 8);
    assert_eq!(state(&mut ben), SessionState::Live);
    assert_eq!(lamp(&mut ben), Some(6));

    let chest = labelled(host, "chest").unwrap();
    world(host).despawn(chest);
    run(&mut [host, &mut ana, &mut ben], 6);
    assert!(labelled(&mut ana, "chest").is_none());
    let mut cleo = join(&hosted.address, scenes);
    server(&cleo).insert_loaded(room_id, room());
    server(&cleo).insert_loaded(hero_id, hero());
    run(&mut [host, &mut ana, &mut ben, &mut cleo], 10);
    assert_eq!(state(&mut cleo), SessionState::Live);
    assert!(labelled(&mut cleo, "chest").is_none());
    assert!(labelled(&mut cleo, "rug").is_some());
    assert_eq!(lamp(&mut cleo), Some(6));

    let owner = peers(host)[0];
    let hero_scene = server(host).load::<Scene>(hero_id);
    world(host).spawn((SceneLink::new(hero_scene), Replicated, Owner(owner)));
    run(&mut [host, &mut ana, &mut ben, &mut cleo], 8);
    assert!(labelled(host, "hero").is_none());
    for joiner in [&mut ana, &mut ben, &mut cleo] {
        assert!(labelled(joiner, "hero").is_some());
    }
    server(host).insert_loaded(hero_id, hero());
    run(&mut [host, &mut ana, &mut ben, &mut cleo], 10);
    let mut owners = 0;
    for joiner in [&mut ana, &mut ben, &mut cleo] {
        assert!(has::<Mirror>(joiner, "hero"));
        if has::<Owned>(joiner, "hero") {
            owners += 1;
            let hero = labelled(joiner, "hero").unwrap();
            world(joiner)
                .get_component_for_entity_mut::<Intent>(hero)
                .unwrap()
                .speed = 2.5;
        }
    }
    assert_eq!(owners, 1);
    run(&mut [host, &mut ana, &mut ben, &mut cleo], 8);
    assert_eq!(get::<Intent>(host, "hero"), Some(Intent { speed: 2.5 }));
    for joiner in [&mut ana, &mut ben, &mut cleo] {
        assert_eq!(get::<Intent>(joiner, "hero"), Some(Intent { speed: 2.5 }));
    }

    world(host).despawn(level);
    run(&mut [host, &mut ana, &mut ben, &mut cleo], 6);
    for joiner in [&mut ana, &mut ben, &mut cleo] {
        assert!(labelled(joiner, "lamp").is_none());
        assert!(labelled(joiner, "rug").is_none());
        assert!(labelled(joiner, "hero").is_some());
        assert_eq!(state(joiner), SessionState::Live);
    }
}
