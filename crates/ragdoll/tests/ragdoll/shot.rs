use concerto_animation::{
    graph::AnimationGraph,
    node::{
        AnimationClipNode,
        state_machine::{AnimationFSMTrigger, AnimationStateMachine},
    },
};
use concerto_foundation::assets::asset_server::AssetServer;
use concerto_name::{Name, name};
use concerto_physics::physics_state::PhysicsState;
use concerto_physics::ragdoll::RagdollId;
use concerto_ragdoll::{
    BodyHit, BodySense, LimpNode, RagdollBody,
    messages::{Rested, Shot},
    testing::humanoid_skeleton,
};
use glam::Vec3;

use crate::balance::{Stage, over_clip, standing_clip};

const SURFACE: f32 = 0.12;

struct Bullet {
    bone: &'static str,
    impulse: Vec3,
}

#[derive(Debug)]
struct Answered {
    entries: Vec<Name>,
    rested: Vec<bool>,
}

fn shoot(stage: &mut Stage, bullet: &Bullet) {
    let world = stage.app.main().world();
    let ragdoll = *world
        .get_component_for_entity::<RagdollId>(stage.character)
        .unwrap();
    let part = world
        .get_component_for_entity::<RagdollBody>(stage.character)
        .unwrap()
        .resolved()
        .part_of(bullet.bone)
        .unwrap();
    let mut pose = Vec::new();
    stage
        .app
        .get_resource::<PhysicsState>()
        .unwrap()
        .ragdoll_pose(ragdoll, &mut pose);
    let point = pose[part].translation - bullet.impulse.normalize() * SURFACE;
    stage
        .app
        .main_mut()
        .world_mut()
        .trigger(BodyHit::new(stage.character, part, point, bullet.impulse).shot());
}

fn limp_on_shot_graph(server: &AssetServer) -> AnimationGraph {
    let skeleton = humanoid_skeleton();
    let clip = server.add(standing_clip(&skeleton));
    let walk = server.add(AnimationGraph::from_node(AnimationClipNode::new(
        clip.clone(),
    )));
    let fallen = server.add(over_clip(LimpNode::default().with_rest_seconds(0.5), &clip));
    let up = server.add(AnimationGraph::from_node(AnimationClipNode::new(
        clip.clone(),
    )));
    AnimationGraph::from_node(
        AnimationStateMachine::from_initial_state(name!("walk"), walk, |to| {
            to.to(
                name!("fallen"),
                AnimationFSMTrigger::on_message::<Shot>(),
                0.0,
            );
        })
        .state(name!("fallen"), fallen, |to| {
            to.to(
                name!("up"),
                AnimationFSMTrigger::on_message::<Rested>(),
                0.0,
            );
        })
        .state(name!("up"), up, |to| {
            to.to(
                name!("fallen"),
                AnimationFSMTrigger::on_message::<Shot>(),
                0.0,
            );
        })
        .build(),
    )
}

fn shot_down(again: &[Bullet]) -> Answered {
    let mut stage = Stage::graphed(limp_on_shot_graph);
    stage.run(10);
    shoot(&mut stage, &bullet("spine_03", 300.0));
    let mut rested = Vec::new();
    let mut up_frame = None;
    for frame in 0..360 {
        let before = stage.entries().len();
        stage.run(1);
        if stage.entries().len() > before && stage.entries().last() == Some(&name!("up")) {
            let at_rest = stage
                .app
                .main()
                .world()
                .get_component_for_entity::<BodySense>(stage.character)
                .unwrap()
                .at_rest;
            rested.push(at_rest);
            up_frame.get_or_insert(frame);
        }
        if up_frame.is_some_and(|up| frame == up + 30) {
            for bullet in again {
                shoot(&mut stage, bullet);
            }
        }
    }
    stage.run(2);
    Answered {
        entries: stage.entries().to_vec(),
        rested,
    }
}

fn bullet(bone: &'static str, impulse: f32) -> Bullet {
    Bullet {
        bone,
        impulse: Vec3::new(0.0, 0.0, -impulse),
    }
}

#[test]
fn a_shot_body_goes_limp_gets_up_once_at_rest_and_falls_again_when_shot_again() {
    let once = shot_down(&[]);
    assert_eq!(
        once.entries,
        [name!("walk"), name!("fallen"), name!("up")],
        "a shot body goes limp at once and gets up once it rests: {once:?}"
    );
    assert_eq!(
        once.rested,
        [true],
        "the body gets up only once it has been at rest: {once:?}"
    );

    let twice = shot_down(&[bullet("spine_03", 300.0)]);
    assert_eq!(
        twice.entries[2..],
        [name!("up"), name!("fallen"), name!("up")],
        "a body shot down a second time falls and gets up again: {twice:?}"
    );
    assert_eq!(
        twice.rested,
        [true, true],
        "the second fall also waits for rest: {twice:?}"
    );
}
