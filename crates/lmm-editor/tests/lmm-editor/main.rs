//! The learned motion model's tab and its `learned_model_status` tool, driven over MCP.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use concerto_animation::clip::{AnimationChanelOutput, AnimationChannel, AnimationClip};
use concerto_app::{App, plugins::AssetManagerPlugin};
use concerto_ecs::reflect::AppTypeRegistry;
use concerto_foundation::assets::{
    Asset, AssetId, ContentAssetRoot, asset_server::AssetServer, content::save_content_asset_into,
    handle::AssetHandle, registry::AssetRegistry,
};
use concerto_lmm::{
    ModelTraining,
    training::{ExportOptions, ExportOutcome, export_training, import_training},
};
use concerto_mcp::host::run_with;
use concerto_mesh::{JointPose, Skeleton};
use concerto_motion_matching::{
    BonePositions, FeatureChannelData, JointAxis, MotionDatabase, MotionEntry,
    SimulationBoneSettings, SimulationFacing, TrajectoryPositions,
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
const LATENT: usize = 2;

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

    fn training(&self) -> ModelTraining {
        let registry = self.scanned();
        let model = registry.id_for_address(MODEL).unwrap();
        ModelTraining::read(&self.root, registry.get(model).unwrap()).unwrap()
    }

    fn scanned(&self) -> AssetRegistry {
        AssetRegistry::from_content_tree(&self.root, "content", "gasset").unwrap()
    }

    fn train(&self) -> Vec<String> {
        let mut app = App::new();
        app.register_plugin(AssetManagerPlugin)
            .register_type::<TrajectoryPositions>()
            .register_type::<BonePositions>();
        let server = app.get_resource::<AssetServer>().unwrap();
        server.publish_content_source(
            ContentAssetRoot::Directory(self.root.clone()),
            self.scanned(),
        );
        let types = app.get_resource::<AppTypeRegistry>().unwrap().read();
        let out = tempfile::tempdir().unwrap();
        let options = ExportOptions {
            force: true,
            ..ExportOptions::default()
        };
        let exported = export_training(server, &types, out.path(), &options).unwrap();
        let ExportOutcome::Exported(dataset) = &exported.models[0].outcome else {
            panic!("{exported}");
        };
        let id = self.scanned().id_for_address(MODEL).unwrap();
        let directory = out.path().join(id.simple_hex());
        let networks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../lmm/tests/fixtures");
        for network in ["decompressor.onnx", "stepper.onnx", "projector.onnx"] {
            std::fs::copy(networks.join(network), directory.join(network)).unwrap();
        }
        let latent = vec![0; dataset.frames * LATENT * size_of::<f32>()];
        std::fs::write(directory.join("latent.bin"), latent).unwrap();
        let imported = import_training(server, &types, out.path()).unwrap();
        assert!(imported.lines()[0].starts_with("trained "), "{imported}");
        self.training().result().unwrap().report().lines()
    }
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
    set(&client, "settings.latent_dims", json!(LATENT)).await;
    ok(&client, "save", json!({})).await;
    assert_eq!(project.training().database.id(), project.database);

    let report = project.train().join("\n");
    assert_eq!(
        status(&client).await,
        format!("{MODEL} · LearnedMotionModel\nSource: {DATABASE}\nFresh\n{report}")
    );

    let trained = project.training();
    set(&client, "settings.seed", json!(7)).await;
    ok(&client, "save", json!({})).await;
    let saved = project.training();
    assert_eq!(saved.settings.seed, 7);
    assert_eq!(saved.result(), trained.result());

    project.train();
    project.save_database(2.0);
    assert_eq!(
        status(&client).await,
        format!(
            "{MODEL} · LearnedMotionModel\nSource: {DATABASE}\nStale: the database, its clips or its weights changed since training.\n{run}\n{report}"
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
        concerto_editor::mcp::editor(game, root, vec![concerto_lmm_editor::install]),
        SIZE,
    );
    client
        .join()
        .expect("the client's assertions hold")
        .expect("the client connects");
}
