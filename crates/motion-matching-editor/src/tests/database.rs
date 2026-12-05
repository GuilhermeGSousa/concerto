use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use concerto_app::{App, schedule_groups::LateUpdate};
use concerto_ecs::{Query, Res};
use concerto_foundation::assets::{
    AssetId,
    content::{decode_content_asset, save_content_asset_into},
    handle::AssetHandle,
    registry::AssetRegistry,
};
use concerto_mcp::host::run_with;
use concerto_motion_matching::{
    BonePositions, FeatureChannelData, MotionDatabase, MotionEntry, TimeRange,
};
use concerto_render::gpu::Gpu;
use rmcp::ServiceExt;
use serde_json::{Value, json};

use super::graph::{Client, PATIENCE, SIZE, call, game, ok, until_idle};
use crate::{
    DefinitionDocument,
    panels::tests::{clip_of, skeleton_of},
};

const DATABASE: &str = "content/hero/database.gasset";

#[derive(Clone, Debug, Default, PartialEq)]
struct Seen {
    entries: usize,
    selected: Option<usize>,
    stats: Vec<String>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn record_document(documents: Query<&DefinitionDocument>, assets: Res<AssetRegistry>) {
    let seen = documents.iter().next().map(|state| Seen {
        entries: state.database.entries.len(),
        selected: state.selected_entry,
        stats: state
            .stats
            .iter()
            .flat_map(|stats| stats.stat_lines(&assets))
            .map(|line| line.name)
            .collect(),
    });
    *SEEN.lock().unwrap() = seen;
}

fn watch(app: &mut App) {
    app.add_system(LateUpdate, record_document);
}

struct Project {
    root: PathBuf,
    skeleton: AssetId,
    walk: AssetId,
}

impl Project {
    fn write(root: &Path) -> Self {
        let mut assets = AssetRegistry::default();
        let skeleton = skeleton_of(&["Hips", "Spine", "Head"]);
        let skeleton =
            save_content_asset_into(&skeleton, root, "content/hero/skeleton.gasset", &mut assets);
        let walk = clip_of(2, 0..3);
        let walk = save_content_asset_into(&walk, root, "content/hero/walk.gasset", &mut assets);
        let mut definition = MotionDatabase::default();
        definition.simulation.position_joint = "Spine".into();
        definition.channels = vec![FeatureChannelData::live(BonePositions {
            bones: vec!["Head".into()],
            weight: 1.0,
        })];
        save_content_asset_into(&definition, root, DATABASE, &mut assets).unwrap();
        Self {
            root: root.to_path_buf(),
            skeleton: skeleton.unwrap(),
            walk: walk.unwrap(),
        }
    }

    fn saved(&self) -> MotionDatabase {
        let bytes = std::fs::read(self.root.join(DATABASE)).unwrap();
        decode_content_asset::<MotionDatabase>(&bytes).unwrap().1
    }
}

async fn edit(client: &Client, tool: &'static str, mut arguments: Value) -> String {
    arguments["target"] = json!("Database");
    ok(client, tool, arguments).await
}

async fn set(client: &Client, path: &str, value: Value) {
    edit(
        client,
        "set_property",
        json!({ "path": path, "value": value }),
    )
    .await;
}

async fn until_seen(client: &Client, wanted: &Seen) {
    let started = Instant::now();
    loop {
        until_idle(client).await;
        let seen = SEEN.lock().unwrap().clone();
        if seen.as_ref() == Some(wanted) {
            return;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "the document shows {seen:?}, not {wanted:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn adapted(inspected: &Value, path: &str) -> bool {
    inspected["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|listed| listed["path"] == path && listed["adapter"] == true)
}

async fn edit_a_database(client: Client, project: &Project) {
    until_idle(&client).await;
    ok(&client, "open_asset", json!({ "asset": DATABASE })).await;
    until_idle(&client).await;
    let status = ok(&client, "status", json!({})).await;
    assert!(
        status.contains("values: Database, Settings, BonePositions"),
        "{status}"
    );

    edit(&client, "list_push", json!({ "path": "entries" })).await;
    set(&client, "entries.0.clip", json!(project.walk.simple_hex())).await;
    for _ in 0..2 {
        edit(&client, "list_push", json!({ "path": "entries.0.ranges" })).await;
    }
    set(&client, "entries.0.ranges.0.end", json!(0.5)).await;
    set(&client, "entries.0.ranges.1.start", json!(0.6)).await;
    set(&client, "entries.0.ranges.1.end", json!(1.0)).await;
    set(&client, "entries.0.mirrored", json!(true)).await;
    set(&client, "skeleton", json!(project.skeleton.simple_hex())).await;
    let inspected = edit(&client, "inspect", json!({})).await;
    let inspected: Value = serde_json::from_str(&inspected).unwrap();
    for path in ["skeleton", "entries.0.clip", "entries.0.ranges.1.start"] {
        assert!(adapted(&inspected, path), "{path}: {inspected}");
    }
    let saved = ok(&client, "save", json!({})).await;
    assert!(saved.contains(DATABASE), "{saved}");

    let walk = MotionEntry {
        clip: AssetHandle::weak(project.walk),
        ranges: vec![
            TimeRange {
                start: 0.0,
                end: 0.5,
            },
            TimeRange {
                start: 0.6,
                end: 1.0,
            },
        ],
        mirrored: true,
    };
    let written = project.saved();
    assert_eq!(written.skeleton.id(), project.skeleton);
    assert_eq!(written.entries, std::slice::from_ref(&walk));
    let derived = Seen {
        entries: 1,
        selected: Some(0),
        stats: [
            "Frames",
            "Memory",
            "walk · 0.00–0.50 s",
            "Shorter than the 1.00 s trajectory",
            "walk · 0.60–1.00 s",
            "Shorter than the 1.00 s trajectory",
            "BonePositions",
        ]
        .map(str::to_owned)
        .to_vec(),
    };
    until_seen(&client, &derived).await;

    edit(&client, "list_push", json!({ "path": "entries" })).await;
    ok(&client, "save", json!({})).await;
    assert_eq!(project.saved().entries, [walk, MotionEntry::default()]);
    let unclipped = Seen {
        entries: 2,
        selected: Some(0),
        stats: Vec::new(),
    };
    until_seen(&client, &unclipped).await;
    let status = ok(&client, "status", json!({})).await;
    assert!(status.contains("entry 1 has no clip"), "{status}");

    for left in [1, 0] {
        let removed = call(
            &client,
            "list_remove",
            json!({ "target": "Database", "path": "entries", "index": 0 }),
        )
        .await;
        assert_eq!(removed.is_error, Some(false), "{removed:?}");
        let cleared = Seen {
            entries: left,
            selected: (left > 0).then_some(0),
            stats: Vec::new(),
        };
        until_seen(&client, &cleared).await;
    }
    let status = ok(&client, "status", json!({})).await;
    assert!(status.contains("values: Database, Settings"), "{status}");
    client.cancel().await.unwrap();
}

#[test]
fn a_databases_entries_ranges_and_skeleton_are_edited_over_mcp() {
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
                edit_a_database(client, &project).await;
                Some(())
            })
    });
    run_with(
        server_io,
        gpu,
        concerto_editor::mcp::editor(
            game,
            root,
            vec![concerto_animation_editor::install, crate::install, watch],
        ),
        SIZE,
    );
    client
        .join()
        .expect("the client's assertions hold")
        .expect("the client connects");
}
