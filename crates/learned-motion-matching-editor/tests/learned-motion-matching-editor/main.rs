//! The learned motion model's tab and its `learned_model_status` tool, driven over MCP.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use concerto_animation::clip::{AnimationChanelOutput, AnimationChannel, AnimationClip};
use concerto_app::App;
use concerto_foundation::assets::{
    Asset, AssetId, ContentAssetRoot,
    content::{decode_content_asset, save_content_asset_into},
    handle::AssetHandle,
    registry::AssetRegistry,
};
use concerto_learned_motion_matching::{
    ErrorStats, LearnedMotionModel, OnnxNetworks, StartState, TrainedModel, TrainedSource,
    TrainingReport,
};
use concerto_mcp::host::run_with;
use concerto_mesh::{JointPose, Skeleton};
use concerto_motion_matching::{
    BonePositions, FeatureChannelData, JointAxis, MotionDatabase, MotionEntry,
    SimulationBoneSettings, SimulationFacing, TrajectoryPositions, TrajectorySettings,
};
use concerto_render::gpu::Gpu;
use glam::{Mat4, Vec3};
use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
};
use serde_json::{Value, json};
use uuid::Uuid;

const SIZE: (u32, u32) = (800, 600);
const PATIENCE: Duration = Duration::from_secs(120);
const DATABASE: &str = "content/locomotion.gasset";
const MODEL: &str = "content/Hero.gasset";

type Client = RunningService<RoleClient, ()>;

fn game(_: &mut App) {}

struct Project {
    root: PathBuf,
    registry: AssetRegistry,
    skeleton: AssetId,
    clip: AssetId,
    database: AssetId,
}

impl Project {
    fn write(root: &Path) -> Self {
        let mut project = Self {
            root: root.to_path_buf(),
            registry: AssetRegistry::new(),
            skeleton: AssetId::nil(),
            clip: AssetId::nil(),
            database: AssetId::nil(),
        };
        let skeleton = Skeleton::new(
            vec![Mat4::IDENTITY; 2],
            vec![None, Some(0)],
            vec!["Root".into(), "Child".into()],
            vec![
                JointPose::IDENTITY,
                JointPose {
                    translation: Vec3::Y,
                    ..JointPose::IDENTITY
                },
            ],
            vec![Uuid::from_u128(1), Uuid::from_u128(2)],
        )
        .unwrap();
        project.skeleton = project.save(&skeleton, "content/skeleton.gasset");
        let mut clip = AnimationClip::default();
        clip.add_channel(
            Uuid::from_u128(1),
            AnimationChannel::new(
                vec![0.0, 2.0],
                AnimationChanelOutput::Translation(vec![Vec3::ZERO, Vec3::new(0.0, 0.0, -2.0)]),
            ),
        );
        project.clip = project.save(&clip, "content/walk.gasset");
        project.save_database(1.0);
        project
    }

    fn save<A: Asset>(&mut self, value: &A, address: &str) -> AssetId {
        save_content_asset_into(value, &self.root, address, &mut self.registry).unwrap()
    }

    fn save_database(&mut self, trajectory_weight: f32) {
        let database = MotionDatabase {
            skeleton: AssetHandle::weak(self.skeleton),
            entries: vec![MotionEntry {
                clip: AssetHandle::weak(self.clip),
                ranges: Vec::new(),
                mirrored: false,
            }],
            rate: 30.0,
            simulation: SimulationBoneSettings {
                position_joint: "Root".into(),
                facing_joint: "Root".into(),
                facing: SimulationFacing::Along(JointAxis::Z),
                position_window: 5,
                facing_window: 5,
            },
            channels: vec![
                FeatureChannelData::live(TrajectoryPositions {
                    samples: vec![0],
                    weight: trajectory_weight,
                }),
                FeatureChannelData::live(BonePositions {
                    bones: vec!["Child".into()],
                    weight: 1.0,
                }),
            ],
            ..Default::default()
        };
        self.database = self.save(&database, DATABASE);
    }

    fn model(&self) -> LearnedMotionModel {
        let bytes = std::fs::read(self.root.join(MODEL)).unwrap();
        decode_content_asset::<LearnedMotionModel>(&bytes)
            .unwrap()
            .1
    }

    fn train(&mut self) -> u64 {
        let model = self.model();
        let key = model
            .training_key(
                &ContentAssetRoot::Directory(self.root.clone()),
                &self.registry,
            )
            .unwrap();
        let trained = model.with_trained(trained_part(key, self.skeleton));
        self.save(&trained, MODEL);
        key
    }
}

fn trained_part(key: u64, skeleton: AssetId) -> TrainedModel {
    let source = TrainedSource {
        model: AssetId::nil(),
        key,
        skeleton: AssetHandle::weak(skeleton),
        channels: Vec::new(),
        trajectory: TrajectorySettings::default(),
        rate: 30.0,
        offset: vec![0.0; 5],
        divisors: vec![1.0; 5],
    };
    let start = StartState {
        features: vec![0.0; 5],
        latent: vec![0.0; 2],
    };
    let networks = OnnxNetworks {
        decompressor: include_bytes!(
            "../../../learned-motion-matching/tests/fixtures/decompressor.onnx"
        )
        .to_vec(),
        stepper: include_bytes!("../../../learned-motion-matching/tests/fixtures/stepper.onnx")
            .to_vec(),
        projector: include_bytes!("../../../learned-motion-matching/tests/fixtures/projector.onnx")
            .to_vec(),
    };
    let report = TrainingReport {
        frames: 60,
        pose_error: ErrorStats {
            mean: 0.004,
            p99: 0.019,
            max: 0.062,
        },
        worst_bone: "Child".into(),
        step_drift: ErrorStats {
            mean: 0.03,
            p99: 0.2,
            max: 0.41,
        },
        projection_error: ErrorStats {
            mean: 0.01,
            p99: 0.1,
            max: 0.22,
        },
    };
    TrainedModel::new(source, start, networks, report)
}

async fn call(client: &Client, tool: &'static str, arguments: Value) -> CallToolResult {
    client
        .call_tool(
            CallToolRequestParams::new(tool)
                .with_arguments(arguments.as_object().cloned().unwrap()),
        )
        .await
        .unwrap()
}

fn text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|block| block.as_text().map(|text| text.text.clone()))
        .collect()
}

async fn ok(client: &Client, tool: &'static str, arguments: Value) -> String {
    let result = call(client, tool, arguments).await;
    assert_eq!(result.is_error, Some(false), "{tool}: {result:?}");
    text(&result)
}

async fn until_idle(client: &Client) {
    let started = Instant::now();
    loop {
        let status = ok(client, "status", json!({})).await;
        if !status.contains("project: none") && status.ends_with("busy: no") {
            return;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "status still answers {status}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn status(client: &Client) -> String {
    ok(client, "learned_model_status", json!({ "asset": MODEL })).await
}

async fn set(client: &Client, path: &str, value: Value) {
    ok(
        client,
        "set_property",
        json!({ "target": "LearnedMotionModel", "path": path, "value": value }),
    )
    .await;
}

const REPORT: &str = "Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at Child
Step drift after 0.2 s: mean 0.03 · max 0.41
Projection error: mean 0.01 · max 0.22";

async fn train_a_model(client: Client, mut project: Project) {
    until_idle(&client).await;
    let run = format!("Run: cargo concerto train {}", project.root.display());
    ok(
        &client,
        "create_asset",
        json!({ "kind": "LearnedMotionModel", "name": "Hero" }),
    )
    .await;
    assert_eq!(
        status(&client).await,
        format!("{MODEL} · LearnedMotionModel\nSource: none\nNot trained\n{run}")
    );
    let wrong = call(
        &client,
        "learned_model_status",
        json!({ "asset": DATABASE }),
    )
    .await;
    assert_eq!(wrong.is_error, Some(true), "{wrong:?}");
    let wrong: Value = serde_json::from_str(&text(&wrong)).unwrap();
    assert_eq!(wrong["code"], "wrong_kind", "{wrong}");
    assert!(
        wrong["message"]
            .as_str()
            .unwrap()
            .contains("MotionDatabase"),
        "{wrong}"
    );

    ok(&client, "open_asset", json!({ "asset": MODEL })).await;
    until_idle(&client).await;
    set(&client, "database", json!(project.database.simple_hex())).await;
    ok(&client, "save", json!({})).await;
    assert_eq!(project.model().database.id(), project.database);

    let key = project.train();
    assert_eq!(
        status(&client).await,
        format!("{MODEL} · LearnedMotionModel\nSource: {DATABASE}\nFresh\n{REPORT}")
    );

    set(&client, "training.seed", json!(7)).await;
    ok(&client, "save", json!({})).await;
    let saved = project.model();
    assert_eq!(saved.training.seed, 7);
    assert_eq!(saved.trained().map(TrainedModel::key), Some(key));

    project.train();
    project.save_database(2.0);
    assert_eq!(
        status(&client).await,
        format!(
            "{MODEL} · LearnedMotionModel\nSource: {DATABASE}\nStale: the database, its clips or its weights changed since training.\n{run}\n{REPORT}"
        )
    );
    client.cancel().await.unwrap();
}

#[test]
fn a_learned_models_status_follows_its_training_and_a_save_keeps_its_trained_part() {
    let Some(gpu) = Gpu::request_for_test() else {
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let project = Project::write(directory.path());
    let root = project.root.clone();
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let client = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let client = ().serve(client_io).await.ok()?;
                train_a_model(client, project).await;
                Some(())
            })
    });
    run_with(
        server_io,
        gpu,
        concerto_editor::mcp::editor(
            game,
            root,
            vec![concerto_learned_motion_matching_editor::install],
        ),
        SIZE,
    );
    client
        .join()
        .expect("the client's assertions hold")
        .expect("the client connects");
}
