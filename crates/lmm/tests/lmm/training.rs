use concerto_animation::{inertialization::PoseVelocity, pose::Pose};
use concerto_lmm::{
    training::{export_training, import_training, ExportOptions},
    Freshness, LearnedMotionModel, TRAINING_VERSION,
};
use concerto_neural::Network;
use glam::{Quat, Vec3};
use serde_json::json;

use crate::fixture::{
    child_translation, nan_stepper_networks, networks, skeleton, walk_clip, wrong_width_networks,
    Project, TrainingDirectory, KEYS_PER_SECOND, LATENT, MODEL_ADDRESS, ROOT_TURN,
};

const FRAMES: usize = 60;
const MIDDLE: usize = 30;
const LAST: usize = FRAMES - 1;
const STEPPER_RATE: [f32; 5] = [0.25, -0.5, 1.0, 2.0, -1.0];
const DRIFT_SECONDS: f32 = 0.2;
const DRIFT_FRAMES: usize = 6;
const NETWORKS: [&str; 3] = ["decompressor", "stepper", "projector"];
const NEAR: f32 = 1e-4;

fn assert_near(actual: &[f32], expected: &[f32], what: &str) {
    assert_eq!(actual.len(), expected.len(), "{what}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            (actual - expected).abs() < NEAR,
            "{what}: {actual} where {expected} is expected"
        );
    }
}

fn seconds(frame: usize) -> f32 {
    frame as f32 / KEYS_PER_SECOND
}

fn indented(lines: Vec<String>) -> Vec<String> {
    lines.into_iter().map(|line| format!("  {line}")).collect()
}

fn assert_networks_changed(project: &Project) {
    let Freshness::NetworksChanged { reason } = project.freshness() else {
        panic!(
            "a model whose stepper is not the one trained is {:?}",
            project.freshness()
        );
    };
    assert!(reason.contains("stepper"), "{reason}");
}

#[test]
fn a_model_is_exported_imported_and_fresh_until_its_database_or_its_clips_change() {
    let mut project = Project::new();
    let server = project.server();
    let types = project.types();
    let out = project.root().join("training");

    assert_eq!(project.freshness(), Freshness::Untrained);

    let elsewhere = ExportOptions {
        model: Some("content/elsewhere.gasset".to_owned()),
        ..ExportOptions::default()
    };
    assert!(export_training(&server, &types.read(), &out, &elsewhere).is_err());

    let exported =
        export_training(&server, &types.read(), &out, &ExportOptions::default()).unwrap();
    assert_eq!(
        exported.lines(),
        [
            format!("exported {MODEL_ADDRESS}: 60 frames, 2 bones, 5 features"),
            "  Clip events a learned node will not fire: 0".to_owned(),
        ]
    );
    assert!(
        out.join("train.py").is_file() && out.join("requirements.txt").is_file(),
        "an export writes the training script and its requirements beside the model directories"
    );
    let directory = out.join(project.model.simple_hex());
    let files = TrainingDirectory::read(directory.clone());
    assert_eq!(
        files.manifest,
        json!({
            "version": TRAINING_VERSION,
            "frames": FRAMES,
            "bones": 2,
            "features": 5,
            "rate": 30.0,
            "parents": [-1, 0],
            "bone_names": ["Root", "Child"],
            "spans": [{ "start": 0, "end": FRAMES }],
            "settings": { "latent_dims": LATENT, "iterations": 500_000, "seed": 0 },
            "arrays": [
                { "name": "features", "width": 5 },
                { "name": "translations", "width": 6 },
                { "name": "rotations", "width": 8 },
                { "name": "linear_velocities", "width": 6 },
                { "name": "angular_velocities", "width": 6 },
                { "name": "root_velocity", "width": 3 },
                { "name": "root_angular_velocity", "width": 3 },
            ],
        })
    );

    let database = project.derived_database();
    let features = |frame: usize| database.normalised_features(frame).unwrap();
    let pose = database.pose(MIDDLE, &skeleton(), &[&walk_clip()]).unwrap();
    let translations: Vec<f32> = pose
        .iter()
        .flat_map(|joint| joint.translation.to_array())
        .collect();
    let rotations: Vec<f32> = pose
        .iter()
        .flat_map(|joint| joint.rotation.to_array())
        .collect();
    assert_near(files.row("features", MIDDLE), &features(MIDDLE), "features");
    assert_near(
        files.row("translations", MIDDLE),
        &translations,
        "translations",
    );
    assert_near(files.row("rotations", MIDDLE), &rotations, "rotations");
    assert_near(
        files.row("root_velocity", MIDDLE),
        &(Quat::from_rotation_y(-ROOT_TURN * seconds(MIDDLE)) * Vec3::NEG_Z).to_array(),
        "the root velocity, seen from a root that turns, of a clip that walks 2 m along -Z in 2 s",
    );
    let pose_at = |frame: usize| {
        Pose::from_joints(database.pose(frame, &skeleton(), &[&walk_clip()]).unwrap())
    };
    for frame in [MIDDLE, LAST] {
        let first = frame.min(LAST - 1);
        let velocity =
            PoseVelocity::between(&pose_at(first), &pose_at(first + 1), 1.0 / database.rate);
        let linear: Vec<f32> = velocity.linear.iter().flat_map(|v| v.to_array()).collect();
        let angular: Vec<f32> = velocity.angular.iter().flat_map(|v| v.to_array()).collect();
        let turn_back = database.simulation_bone(frame).unwrap().rotation.inverse();
        let root_angular = turn_back * database.body_motion(frame).unwrap().angular_velocity;
        assert_near(
            files.row("linear_velocities", frame),
            &linear,
            &format!("the linear velocities of frame {frame}"),
        );
        assert_near(
            files.row("angular_velocities", frame),
            &angular,
            &format!("the angular velocities of frame {frame}"),
        );
        assert_near(
            files.row("root_angular_velocity", frame),
            &root_angular.to_array(),
            &format!("the root angular velocity of frame {frame}"),
        );
    }

    let mut latent = vec![0.0; FRAMES * LATENT];
    latent[MIDDLE * LATENT] = 0.5;
    latent[(MIDDLE + 1) * LATENT] = 0.25;
    files.write_trained(&networks(), &latent);
    let imported = import_training(&server, &types.read(), &out).unwrap();

    assert_eq!(
        project.freshness(),
        Freshness::Fresh,
        "a registry read before the import finds the networks it wrote"
    );
    let model = project.model();
    let trained = model.trained().unwrap();
    for network in NETWORKS {
        assert!(project.network_file(network).is_file(), "{network}");
    }
    let start = &trained.start;
    assert_near(&start.features, &features(0), "the start features");
    assert_eq!(start.latent, [0.0, 0.0]);
    let training = project.training();
    let report = training.result().unwrap().report();
    let mut lines = vec![format!("trained {MODEL_ADDRESS}")];
    lines.extend(indented(report.lines()));
    assert_eq!(imported.lines(), lines);
    let mut pose_errors: Vec<f32> = (0..FRAMES)
        .map(|frame| {
            let decompressed = Vec3::new(latent[frame * LATENT], 1.0, 0.0);
            (decompressed - child_translation(seconds(frame))).length()
        })
        .chain(std::iter::repeat_n(0.0, FRAMES))
        .collect();
    pose_errors.sort_by(f32::total_cmp);
    let pose_error = [
        pose_errors.iter().sum::<f32>() / pose_errors.len() as f32,
        pose_errors[pose_errors.len() - 2],
        pose_errors[pose_errors.len() - 1],
    ];
    assert_eq!(
        lines[1],
        format!(
            "  Pose error: mean {:.1} cm · p99 {:.1} cm · max {:.1} cm at Child",
            pose_error[0] * 100.0,
            pose_error[1] * 100.0,
            pose_error[2] * 100.0
        )
    );
    assert_eq!(report.frames, FRAMES);
    assert_near(
        &[
            report.pose_error.mean,
            report.pose_error.p99,
            report.pose_error.max,
        ],
        &pose_error,
        "the pose error of a still decompressed child against a lifted one, moved 0.5 m in one frame and 0.25 m in another",
    );
    let drifts: Vec<f32> = (0..FRAMES)
        .step_by(10)
        .map(|frame| {
            features(frame)
                .iter()
                .zip(STEPPER_RATE)
                .zip(features(frame + DRIFT_FRAMES))
                .map(|((from, rate), to)| (from + rate * DRIFT_SECONDS - to).powi(2))
                .sum::<f32>()
                .sqrt()
        })
        .collect();
    assert_near(
        &[report.step_drift.mean, report.step_drift.max],
        &[
            drifts.iter().sum::<f32>() / drifts.len() as f32,
            drifts.iter().copied().fold(0.0, f32::max),
        ],
        "the drift of a stepper with a constant rate",
    );
    assert_near(
        &[report.projection_error.mean, report.projection_error.max],
        &[0.0, 0.0],
        "the error of a projector that returns its query",
    );

    let again = export_training(&server, &types.read(), &out, &ExportOptions::default()).unwrap();
    assert_eq!(again.lines(), [format!("fresh {MODEL_ADDRESS}")]);
    assert!(!directory.exists());

    let forced = ExportOptions {
        force: true,
        ..ExportOptions::default()
    };
    let exported = export_training(&server, &types.read(), &out, &forced).unwrap();
    assert!(exported.lines()[0].starts_with("exported "));

    let copy = "content/locomotion-copy.gasset";
    project.save(&LearnedMotionModel::trained_from(trained.clone()), copy);
    let server = project.server();
    TrainingDirectory::read(directory.clone()).write_trained(&networks(), &latent);
    let imported = import_training(&server, &types.read(), &out).unwrap();
    let last = imported.lines().pop().unwrap();
    assert!(
        last.starts_with(&format!("warning: {copy}: ")),
        "an import names a copy that plays the networks it replaced: {last}"
    );
    assert_eq!(
        project.model().trained().unwrap().networks,
        trained.networks,
        "a second import keeps the ids of the networks"
    );
    assert_eq!(project.freshness(), Freshness::Fresh);

    let stepper = project.network_file("stepper");
    let trained_stepper = std::fs::read(&stepper).unwrap();
    let other = Network::from_onnx(nan_stepper_networks().stepper.to_vec()).unwrap();
    project.save(&other, "content/locomotion-learned.stepper.gasset");
    assert_networks_changed(&project);
    let unforced = ExportOptions {
        model: Some(MODEL_ADDRESS.to_owned()),
        ..ExportOptions::default()
    };
    let exported = export_training(&server, &types.read(), &out, &unforced).unwrap();
    assert!(exported.lines()[0].starts_with("exported "), "{exported}");
    std::fs::remove_file(&stepper).unwrap();
    assert_networks_changed(&project);

    project.save(&skeleton(), "content/locomotion-learned.stepper.gasset");
    let files = || {
        let networks = NETWORKS.map(|network| project.network_file(network));
        networks
            .into_iter()
            .chain([project.model_file()])
            .map(|file| std::fs::read(file).unwrap())
            .collect::<Vec<_>>()
    };
    let before = files();
    TrainingDirectory::read(directory.clone()).write_trained(&networks(), &latent);
    let refused = import_training(&server, &types.read(), &out).unwrap();
    assert!(
        refused.lines()[0].starts_with(&format!("failed {MODEL_ADDRESS}: "))
            && refused.lines()[0].contains("stepper"),
        "{refused}"
    );
    assert!(
        files() == before,
        "an import that would replace a skeleton writes nothing"
    );
    std::fs::write(&stepper, trained_stepper).unwrap();

    let before = std::fs::read(project.model_file()).unwrap();
    TrainingDirectory::read(directory.clone()).write_trained(&wrong_width_networks(), &latent);
    let refused = import_training(&server, &types.read(), &out).unwrap();
    let lines = refused.lines();
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].starts_with(&format!("failed {MODEL_ADDRESS}: "))
            && lines[0].contains("decompressor"),
        "{lines:?}"
    );
    assert_eq!(std::fs::read(project.model_file()).unwrap(), before);

    TrainingDirectory::read(directory).write_trained(&nan_stepper_networks(), &latent);
    let refused = import_training(&server, &types.read(), &out).unwrap();
    let lines = refused.lines();
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].starts_with(&format!("failed {MODEL_ADDRESS}: "))
            && lines[0].contains("stepper")
            && lines[0].contains("not finite"),
        "{lines:?}"
    );
    assert_eq!(std::fs::read(project.model_file()).unwrap(), before);

    project.save_database(2.0);
    assert_eq!(project.freshness(), Freshness::Stale);

    project.registry.remove(project.clip);
    let Freshness::SourceMissing { reason } = project.freshness() else {
        panic!("a model whose clip is not in the registry has no source");
    };
    assert!(
        reason.contains("clip") && reason.contains(&project.clip.simple_hex()),
        "{reason}"
    );
    project.save(&LearnedMotionModel::default(), MODEL_ADDRESS);
    assert_eq!(
        project.freshness(),
        Freshness::Untrained,
        "whatever its source"
    );
    let skipped = export_training(&project.server(), &types.read(), &out, &unforced).unwrap();
    assert!(skipped.lines()[0].starts_with("skipped "), "{skipped}");
}
