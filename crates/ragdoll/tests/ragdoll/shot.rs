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
    BalanceNode, BalanceSettings, BodyHit, BodySense, LimpNode, RagdollBody, ShotNode,
    ShotSettings,
    messages::{Rested, Shot, Steadied, Toppled},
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
    animated: bool,
    chest: Vec3,
    bend: f32,
    early: Vec3,
    lowest: f32,
    feet: [f32; 2],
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

fn shooting_graph(server: &AssetServer, node: ShotNode) -> AnimationGraph {
    let skeleton = humanoid_skeleton();
    let clip = server.add(standing_clip(&skeleton));
    let walk = server.add(over_clip(
        BalanceNode::default()
            .with_settings(BalanceSettings::default().with_settle_seconds(f32::MAX)),
        &clip,
    ));
    let shot = server.add(over_clip(node, &clip));
    let steady = server.add(AnimationGraph::from_node(AnimationClipNode::new(
        clip.clone(),
    )));
    let fallen = server.add(over_clip(LimpNode::default().with_rest_seconds(0.5), &clip));
    let up = server.add(AnimationGraph::from_node(AnimationClipNode::new(
        clip.clone(),
    )));
    AnimationGraph::from_node(
        AnimationStateMachine::from_initial_state(name!("walk"), walk, |to| {
            to.to(
                name!("shot"),
                AnimationFSMTrigger::on_message::<Shot>(),
                0.0,
            );
        })
        .state(name!("shot"), shot, |to| {
            to.to(
                name!("steady"),
                AnimationFSMTrigger::on_message::<Steadied>(),
                0.0,
            )
            .to(
                name!("fallen"),
                AnimationFSMTrigger::on_message::<Toppled>(),
                0.0,
            );
        })
        .state(name!("steady"), steady, |_| {})
        .state(name!("fallen"), fallen, |to| {
            to.to(
                name!("up"),
                AnimationFSMTrigger::on_message::<Rested>(),
                0.0,
            );
        })
        .state(name!("up"), up, |to| {
            to.to(
                name!("shot"),
                AnimationFSMTrigger::on_message::<Shot>(),
                0.0,
            );
        })
        .build(),
    )
}

fn shot(bullets: &[Bullet]) -> Answered {
    shot_with(ShotNode::default(), bullets, &[])
}

fn shot_with(node: ShotNode, bullets: &[Bullet], again: &[Bullet]) -> Answered {
    let mut stage = Stage::graphed(move |server| shooting_graph(server, node));
    stage.run(10);
    let start = stage.part("pelvis");
    let chest_start = stage.part("spine_03");
    for bullet in bullets {
        shoot(&mut stage, bullet);
    }
    let mut lowest = f32::MAX;
    let mut feet = [0.0_f32; 2];
    let mut chest = Vec3::ZERO;
    let mut bend = 0.0_f32;
    let mut early = Vec3::ZERO;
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
        let pelvis = stage.part("pelvis");
        lowest = lowest.min(pelvis.y);
        if frame < 30 {
            for (foot, height) in ["foot_l", "foot_r"].into_iter().zip(&mut feet) {
                *height = height.max(stage.part(foot).y);
            }
        }
        let moved = stage.part("spine_03") - chest_start;
        if frame < 20 && moved.length() > chest.length() {
            chest = moved;
        }
        let leant = (stage.part("spine_03") - pelvis) - (chest_start - start);
        if frame < 20 {
            bend = bend.max(leant.length());
        }
        if frame == 20 {
            early = pelvis - start;
        }
    }
    stage.run(2);
    Answered {
        entries: stage.entries().to_vec(),
        rested,
        animated: stage.animated(),
        chest,
        bend,
        early,
        lowest,
        feet,
    }
}

fn bullet(bone: &'static str, impulse: f32) -> Bullet {
    Bullet {
        bone,
        impulse: Vec3::new(0.0, 0.0, -impulse),
    }
}

#[test]
fn a_shot_body_gives_at_the_wound_and_balances() {
    let chest = shot(&[bullet("spine_03", 40.0)]);
    assert!(
        chest.chest.z < -0.05,
        "a shot to the chest from the front throws it back: {chest:?}"
    );
    let unyielding = shot_with(
        ShotNode::default().with_settings(ShotSettings::default().with_slack(1.0)),
        &[bullet("spine_03", 40.0)],
        &[],
    );
    assert!(
        chest.bend > unyielding.bend * 1.2,
        "the muscles at the wound give, so the chest bends further over the pelvis than one that keeps its strength: {chest:?} and {unyielding:?}"
    );
    assert_eq!(
        chest.entries,
        [name!("walk"), name!("shot"), name!("steady")],
        "a body that keeps its feet ends the reaction, steady once and for good: {chest:?}"
    );
    assert!(
        chest.animated,
        "a body that keeps its feet ends the reaction drawn from its animation: {chest:?}"
    );

    let heavy = shot(&[bullet("spine_03", 300.0)]);
    assert_eq!(
        heavy.entries,
        [name!("walk"), name!("shot"), name!("fallen"), name!("up")],
        "a shot the body cannot take ends the reaction fallen, and a fallen body gets up once it rests: {heavy:?}"
    );
    assert_eq!(
        heavy.rested,
        [true],
        "the body gets up only once it has been at rest: {heavy:?}"
    );
    assert!(
        heavy.lowest < 0.3,
        "a shot the body cannot take puts it on the ground: {heavy:?}"
    );

    let twice = shot_with(
        ShotNode::default(),
        &[bullet("spine_03", 300.0)],
        &[bullet("spine_03", 300.0)],
    );
    assert_eq!(
        twice.entries[3..],
        [name!("up"), name!("shot"), name!("fallen"), name!("up")],
        "a body shot down a second time falls and gets up again: {twice:?}"
    );
    assert_eq!(
        twice.rested,
        [true, true],
        "the second fall also waits for rest: {twice:?}"
    );

    let left = shot(&[bullet("thigh_l", 20.0)]);
    let right = shot(&[bullet("thigh_r", 20.0)]);
    assert!(
        (left.feet[0] - right.feet[1]).abs() < 0.03
            && (left.feet[1] - right.feet[0]).abs() < 0.03
            && (left.early.x + right.early.x).abs() < 0.05,
        "the same shot on the left and on the right mirror each other: {left:?} and {right:?}"
    );
}
