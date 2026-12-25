use std::f32::consts::FRAC_PI_2;
use std::time::Duration;

use concerto_lmm::{LearnedMotionMatchingNode, LearnedMotionModel, StartState};
use concerto_motion_matching::{MotionMatchingTrajectory, TrajectorySample};
use concerto_name::name;
use glam::{Quat, Vec3};

use crate::fixture::{narrow_networks, networks, Stage, CHILD};

const FRAME: Duration = Duration::from_millis(50);
const PLAY_RATE: f32 = 2.0;
const STEP: f32 = 0.05 * PLAY_RATE;
const START: [f32; 5] = [0.0, 0.0, 0.0, 1.0, 0.0];
const RATE: [f32; 5] = [0.25, -0.5, 1.0, 2.0, -1.0];
const START_LATENT: [f32; 2] = [0.25, 1.0];
const LATENT_RATE: [f32; 2] = [0.5, -0.25];
const PROJECTED_LATENT: [f32; 2] = [0.5, 2.0];
const OFFSET: [f32; 2] = [1.0, -1.0];
const DIVISORS: [f32; 2] = [2.0, 4.0];
const NEAR: f32 = 1e-4;

fn stepped(from: [f32; 5], steps: f32) -> [f32; 5] {
    std::array::from_fn(|index| from[index] + RATE[index] * STEP * steps)
}

fn assert_features(actual: &[f32], expected: &[f32], what: &str) {
    assert_eq!(actual.len(), expected.len(), "{what}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            (actual - expected).abs() < NEAR,
            "{what}: {actual} for {expected}"
        );
    }
}

fn towards(normalised: [f32; 2]) -> MotionMatchingTrajectory {
    let raw = Vec3::new(
        normalised[0] * DIVISORS[0] + OFFSET[0],
        0.0,
        normalised[1] * DIVISORS[1] + OFFSET[1],
    );
    MotionMatchingTrajectory {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        samples: vec![
            TrajectorySample {
                position: raw * PLAY_RATE,
                ..Default::default()
            };
            3
        ],
    }
}

#[test]
fn a_node_plays_its_model_from_the_start_steps_it_and_jumps_to_what_the_projector_finds() {
    let mut stage = Stage::new();
    let trained = stage.trained(networks());
    let model = stage.add(trained.clone());
    let node = LearnedMotionMatchingNode::new(model.clone())
        .with_search_period(0.02)
        .with_play_rate(PLAY_RATE)
        .with_play_rate_param(name!("rate"));

    let character = stage.play(node, stage.skeleton.clone());

    assert!(stage.state(&character, |state| state.playing().is_some()));
    assert_features(
        &stage.playing(&character, |playing| playing.features().to_vec()),
        &START,
        "the node starts from the model's start",
    );
    let child = stage.bone(&character, CHILD);
    assert!(
        child
            .translation
            .distance(Vec3::new(START_LATENT[0], 1.0, 0.0))
            < NEAR,
        "the first pose is the decompressed start: {:?}",
        child.translation
    );
    assert!(
        child
            .rotation
            .angle_between(Quat::from_rotation_z(FRAC_PI_2))
            < NEAR,
        "a rotation is rebuilt from its two columns: {:?}",
        child.rotation
    );
    assert_eq!(child.scale, Vec3::ONE, "scale is the rest pose's");

    stage.advance(FRAME);
    assert_features(
        &stage.playing(&character, |playing| playing.features().to_vec()),
        &stepped(START, 1.0),
        "an update advances the features by the stepper's rate times dt * r",
    );
    let child = stage.bone(&character, CHILD).translation;
    assert!(
        (child.x - (START_LATENT[0] + LATENT_RATE[0] * STEP)).abs() < NEAR,
        "the latent advances with the features, and projecting the node's own state does not replace it: {child:?}"
    );

    stage.publish(&character, towards([0.15, 0.0]));
    stage.advance(FRAME);
    assert_features(
        &stage.playing(&character, |playing| playing.features().to_vec()),
        &stepped(START, 2.0),
        "a projection within same_state_tolerance changes nothing",
    );
    let last = stage.playing(&character, |playing| playing.last_projection().cloned());
    let last = last.expect("the node searched");
    assert!(!last.jumped);
    let child = stage.bone(&character, CHILD).translation;
    let before_the_jump = START_LATENT[0] + LATENT_RATE[0] * STEP * 2.0;
    assert!((child.x - before_the_jump).abs() < NEAR, "{child:?}");

    stage.publish(&character, towards([1.0, 1.0]));
    stage.advance(FRAME);
    let expected = stepped(START, 3.0);
    assert_features(
        &stage.playing(&character, |playing| playing.features().to_vec()),
        &[1.0, 1.0, expected[2], expected[3], expected[4]],
        "a projection beyond same_state_tolerance replaces the features",
    );
    let last = stage.playing(&character, |playing| playing.last_projection().cloned());
    assert!(last.expect("the node searched").jumped);
    let target = stage.playing(&character, |playing| {
        playing.pose().joints()[CHILD].translation
    });
    assert!(
        target.distance(Vec3::new(PROJECTED_LATENT[0], 1.0, 0.0)) < NEAR,
        "the node's pose is the candidate's: {target:?}"
    );
    let child = stage.bone(&character, CHILD).translation;
    assert!(
        child.x > before_the_jump + 0.01 && child.x < PROJECTED_LATENT[0] - 0.01,
        "the drawn pose blends from the old one to the candidate's: {child:?}"
    );
    let motion = stage.root_motion(&character);
    assert!(
        motion
            .translation
            .distance(Vec3::new(0.0, 0.0, PROJECTED_LATENT[1] * STEP))
            < NEAR,
        "the root motion is the decompressed velocity times dt * r: {:?}",
        motion.translation
    );
    assert!(
        motion
            .rotation
            .angle_between(Quat::from_rotation_y(0.5 * STEP))
            < NEAR,
        "{:?}",
        motion.rotation
    );

    let held = stage.playing(&character, |playing| playing.features().to_vec());
    stage.set_float(&character, name!("rate"), 0.0);
    stage.publish(&character, towards([-1.0, -1.0]));
    stage.advance(FRAME);
    assert_features(
        &stage.playing(&character, |playing| playing.features().to_vec()),
        &held,
        "a play rate of 0 advances nothing and drops the search that is due",
    );
    let target = stage.playing(&character, |playing| {
        playing.pose().joints()[CHILD].translation
    });
    assert!(
        target.distance(Vec3::new(PROJECTED_LATENT[0], 1.0, 0.0)) < NEAR,
        "a play rate of 0 holds the pose: {target:?}"
    );
    let motion = stage.root_motion(&character);
    assert_eq!(motion.translation, Vec3::ZERO);
    assert!(motion.rotation.angle_between(Quat::IDENTITY) < 1e-6);

    let published = MotionMatchingTrajectory {
        translation: Vec3::new(1.0, 0.0, 2.0),
        rotation: Quat::from_rotation_y(0.5),
        samples: vec![
            TrajectorySample {
                position: Vec3::new(4.0, 0.0, 5.0),
                velocity: Vec3::new(0.0, 0.0, 1.0),
                rotation: Quat::from_rotation_y(0.6),
            };
            3
        ],
    };
    stage.set_float(&character, name!("rate"), 1.0);
    stage.publish(&character, published.clone());
    stage.advance(FRAME);
    let last = stage.playing(&character, |playing| playing.last_projection().cloned());
    let last = last.expect("the node searched");
    let rescaled = published.rescaled(PLAY_RATE);
    let local = published.rotation.inverse() * (rescaled[0].position - published.translation);
    let pose_features = stepped([0.0, 0.0, expected[2], expected[3], expected[4]], 1.0);
    assert_features(
        &last.query,
        &[
            local.x,
            local.z,
            pose_features[2],
            pose_features[3],
            pose_features[4],
        ],
        "the query's trajectory ranges are the published trajectory's features, and the rest the node's own",
    );
    assert_features(
        &last.projected,
        &last.query,
        "the fixture's projector gives the query back",
    );
    assert!(last.distance < NEAR);
    assert_eq!(last.simulation.translation, published.translation);
    assert_eq!(last.simulation.rotation, published.rotation);
    assert_eq!(last.trajectory, rescaled);

    let retrained = StartState {
        features: vec![0.5, 0.0, 0.0, 1.0, 0.0],
        ..trained.start.clone()
    };
    stage.put(
        model.id(),
        LearnedMotionModel {
            start: retrained.clone(),
            ..trained.clone()
        },
    );
    stage.advance(FRAME);
    assert_features(
        &stage.playing(&character, |playing| playing.features().to_vec()),
        &retrained.features,
        "a node starts again from a model that another training wrote",
    );

    let held = stage.bone(&character, CHILD).translation;
    let narrow = LearnedMotionModel {
        start: StartState {
            latent: vec![0.75],
            ..trained.start.clone()
        },
        ..trained.clone()
    };
    stage.put(model.id(), narrow);
    let onnx = narrow_networks();
    let reloaded = trained.networks;
    for (network, onnx) in [
        (&reloaded.decompressor, onnx.decompressor),
        (&reloaded.stepper, onnx.stepper),
        (&reloaded.projector, onnx.projector),
    ] {
        stage.advance(FRAME);
        assert_eq!(
            stage.bone(&character, CHILD).translation,
            held,
            "a node holds its pose while its model and networks do not fit each other"
        );
        assert_eq!(stage.root_motion(&character).translation, Vec3::ZERO);
        assert!(!stage.state(&character, |state| state.has_failed()));
        stage.put_network(network, onnx);
    }
    stage.advance(FRAME);
    assert_features(
        &stage.playing(&character, |playing| playing.features().to_vec()),
        &START,
        "a node starts again once its reloaded model and networks fit",
    );
    stage.advance(FRAME);
    let child = stage.bone(&character, CHILD).translation;
    assert!(child.distance(held) > 0.001, "it plays again: {child:?}");

    let unpaused = jumped_after(&[FRAME; 4]);
    let paused = jumped_after(&[FRAME, FRAME, FRAME, FRAME, Duration::ZERO]);
    assert!(
        paused.distance(unpaused) < NEAR,
        "a jump after a paused frame blends from the motion before the pause: {paused:?} for {unpaused:?}"
    );
}

fn jumped_after(frames: &[Duration]) -> Vec3 {
    let mut stage = Stage::new();
    let trained = stage.trained(networks());
    let model = stage.add(trained);
    let node = LearnedMotionMatchingNode::new(model).with_search_period(0.02);
    let character = stage.play(node, stage.skeleton.clone());
    for frame in frames {
        stage.advance(*frame);
    }
    stage.publish(&character, towards([1.0, 1.0]));
    stage.advance(FRAME);
    let last = stage.playing(&character, |playing| playing.last_projection().cloned());
    assert!(last.expect("the node searched").jumped);
    stage.bone(&character, CHILD).translation
}
