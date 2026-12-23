use concerto_animation::{inertialization::PoseVelocity, pose::Pose};
use concerto_asset_format::Tagged;
use concerto_foundation::assets::{content::ContentAssetHeader, handle::AssetHandle, AssetId};
use concerto_lmm::training::{export_training, import_training};
use concerto_mesh::Skeleton;
use concerto_motion_matching::{FeatureChannelData, TrajectorySettings};
use glam::{Quat, Vec3};
use serde_json::json;

use crate::fixture::{
    child_translation, nan_stepper_networks, networks, skeleton, walk_clip, wrong_width_networks,
    OnnxFiles, Project, TrainingDirectory, DATABASE_ADDRESS, KEYS_PER_SECOND, LATENT,
    MODEL_ADDRESS, ROOT_TURN, SHORT_DATABASE_ADDRESS, SKELETON_ADDRESS,
};

const FRAMES: usize = 60;
const MIDDLE: usize = 30;
const LAST: usize = FRAMES - 1;
const STEPPER_RATE: [f32; 5] = [0.25, -0.5, 1.0, 2.0, -1.0];
const DRIFT_SECONDS: f32 = 0.2;
const DRIFT_FRAMES: usize = 6;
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

fn settings(rest: &str) -> String {
    format!("model = \"{MODEL_ADDRESS}\"\ndatabase = \"{DATABASE_ADDRESS}\"\n{rest}")
}

#[derive(Tagged)]
struct SourceBeforeSettingsFiles {
    model: AssetId,
    key: u64,
    skeleton: AssetHandle<Skeleton>,
    channels: Vec<FeatureChannelData>,
    trajectory: TrajectorySettings,
    rate: f32,
    offset: Vec<f32>,
    divisors: Vec<f32>,
}

struct RefusedSettings {
    text: String,
    naming: &'static str,
}

struct RefusedNetworks {
    networks: OnnxFiles,
    naming: [&'static str; 2],
}

#[test]
fn a_settings_file_is_exported_and_its_trained_networks_imported_beside_the_model() {
    let mut project = Project::new();
    let server = project.server();
    let types = project.types();
    let out = project.root().join("training");

    let refused = [
        RefusedSettings {
            text: settings("latent = 2"),
            naming: "latent",
        },
        RefusedSettings {
            text: settings("latent_dims = 0"),
            naming: "latent_dims",
        },
        RefusedSettings {
            text: format!("model = \"{MODEL_ADDRESS}\""),
            naming: "database",
        },
        RefusedSettings {
            text: format!("model = \"{MODEL_ADDRESS}\"\ndatabase = \"content/none.gasset\""),
            naming: "content/none.gasset",
        },
        RefusedSettings {
            text: format!("model = \"{MODEL_ADDRESS}\"\ndatabase = \"{SKELETON_ADDRESS}\""),
            naming: "Skeleton",
        },
        RefusedSettings {
            text: format!("model = \"{SKELETON_ADDRESS}\"\ndatabase = \"{DATABASE_ADDRESS}\""),
            naming: "Skeleton",
        },
        RefusedSettings {
            text: format!("model = \"{MODEL_ADDRESS}\"\ndatabase = \"{SHORT_DATABASE_ADDRESS}\""),
            naming: "20 frames",
        },
        RefusedSettings {
            text: format!("model = \"learned.gasset\"\ndatabase = \"{DATABASE_ADDRESS}\""),
            naming: "content/",
        },
        RefusedSettings {
            text: format!("model = \"../a.gasset\"\ndatabase = \"{DATABASE_ADDRESS}\""),
            naming: "../a.gasset",
        },
    ];
    for RefusedSettings { text, naming } in refused {
        let file = project.write_settings(&text);
        let error = export_training(&server, &types.read(), &file, &out).unwrap_err();
        let error = format!("{error:#}");
        assert!(
            error.contains(naming) && error.contains("locomotion.toml"),
            "{text}: {error}"
        );
        assert!(!out.exists(), "{text}: a refused export writes nothing");
    }

    let file = project.write_settings(&settings(&format!("latent_dims = {LATENT}")));
    let exported = export_training(&server, &types.read(), &file, &out).unwrap();
    assert_eq!(
        exported.lines(),
        [
            format!("exported {MODEL_ADDRESS}: 60 frames, 2 bones, 5 features"),
            "  Clip events a learned node will not fire: 0".to_owned(),
        ]
    );
    let again = export_training(&server, &types.read(), &out.join("settings.toml"), &out);
    assert_eq!(
        again.unwrap(),
        exported,
        "an export takes the settings an earlier one left in its directory"
    );
    assert!(
        out.join("train.py").is_file() && out.join("requirements.txt").is_file(),
        "an export writes the training script and its requirements"
    );
    let files = TrainingDirectory::read(out.clone());
    assert_eq!(
        files.manifest,
        json!({
            "version": 1,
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

    let trained = project.model();
    let start = &trained.start;
    assert_near(&start.features, &features(0), "the start features");
    assert_eq!(start.latent, [0.0, 0.0]);
    let report = &imported.report;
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

    let ids = || -> Vec<AssetId> {
        let files = project.trained_files();
        let id = |file: &std::path::PathBuf| ContentAssetHeader::read_file(file).unwrap().asset_id;
        files.iter().map(id).collect()
    };
    let first = ids();
    assert_eq!(
        [
            trained.networks.decompressor.id(),
            trained.networks.stepper.id(),
            trained.networks.projector.id(),
        ],
        first[..3],
        "the model names the networks written beside it"
    );
    let source = SourceBeforeSettingsFiles {
        model: AssetId::new(),
        key: 7,
        skeleton: AssetHandle::weak(project.skeleton),
        channels: trained.channels.clone(),
        trajectory: trained.trajectory,
        rate: trained.rate,
        offset: trained.normalisation.offset.clone(),
        divisors: trained.normalisation.divisors.clone(),
    };
    std::fs::write(out.join("source.bin"), bincode::serialize(&source).unwrap()).unwrap();
    import_training(&server, &types.read(), &out).unwrap();
    assert_eq!(
        ids(),
        first,
        "a second import keeps the ids of the model and its networks"
    );
    assert_eq!(
        project.model(),
        trained,
        "a source from before settings files, which also names a model and a key, imports the same"
    );

    let contents = || -> Vec<Vec<u8>> {
        let files = project.trained_files();
        files
            .iter()
            .map(|file| std::fs::read(file).unwrap())
            .collect()
    };
    let before = contents();
    let refused = [
        RefusedNetworks {
            networks: wrong_width_networks(),
            naming: ["decompressor", "35"],
        },
        RefusedNetworks {
            networks: nan_stepper_networks(),
            naming: ["stepper", "not finite"],
        },
    ];
    for RefusedNetworks { networks, naming } in refused {
        files.write_trained(&networks, &latent);
        let error = import_training(&server, &types.read(), &out).unwrap_err();
        let error = format!("{error:#}");
        assert!(naming.iter().all(|name| error.contains(name)), "{error}");
        assert!(contents() == before, "a refused import writes nothing");
    }

    files.write_trained(&networks(), &latent);
    project.save(&skeleton(), "content/learned/other.gasset");
    std::fs::copy(
        project.root().join("content/learned/other.gasset"),
        project.network_file("stepper"),
    )
    .unwrap();
    let before = project
        .trained_files()
        .iter()
        .map(|file| std::fs::read(file).unwrap())
        .collect::<Vec<_>>();
    let error = import_training(&server, &types.read(), &out).unwrap_err();
    assert!(format!("{error:#}").contains("stepper"), "{error:#}");
    let after = project
        .trained_files()
        .iter()
        .map(|file| std::fs::read(file).unwrap())
        .collect::<Vec<_>>();
    assert!(
        after == before,
        "an import that would replace a skeleton writes nothing"
    );
}
