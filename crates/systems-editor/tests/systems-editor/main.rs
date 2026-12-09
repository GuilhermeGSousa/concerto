//! The system graph tab driven through MCP on a fixture recipe without a renderer.
use std::time::{Duration, Instant};

use concerto_app::{App, edit_time::AtEditTime, schedule_groups::Update};
use concerto_ecs::{IntoSetConfig, IntoSystemConfig, Query, Res, ResMut, Resource, SystemSet};
use concerto_mcp::{AppMcpExt, McpTool, ToolCalls, host::run_with};
use concerto_render::gpu::Gpu;
use concerto_ui::graph_canvas::{CanvasEmphasis, CanvasTarget, GraphCanvas};
use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

const SIZE: (u32, u32) = (800, 600);
const PATIENCE: Duration = Duration::from_secs(120);

type Client = RunningService<RoleClient, ()>;

#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
enum Phase {
    Input,
    Physics,
}

#[derive(Resource, Default)]
struct Score;

#[derive(Resource, Default)]
struct Tally;

fn read_input(_: Res<Score>) {}

fn apply_input(_: ResMut<Score>) {}

mod bodies {
    pub fn step(_: concerto_ecs::ResMut<super::Tally>) {}
}

mod joints {
    pub fn step(_: concerto_ecs::Res<super::Tally>) {}
}

fn report(_: Res<Tally>) {}

fn audit(_: ResMut<Tally>) {}

fn fixture(app: &mut App) {
    app.configure_sets(Update, (Phase::Input, Phase::Physics).chain())
        .add_system(
            Update,
            (read_input.at_edit_time(), apply_input)
                .chain()
                .in_set(Phase::Input),
        )
        .add_system(
            Update,
            (bodies::step, joints::step).chain().in_set(Phase::Physics),
        )
        .add_system(Update, report.after(Phase::Physics))
        .add_system(Update, audit);
}

#[derive(Deserialize, JsonSchema)]
struct CanvasNodes {}

fn canvas_nodes(mut calls: ToolCalls<CanvasNodes>, canvases: Query<&GraphCanvas>) {
    for (_, reply) in calls.read() {
        let shown: Vec<String> = canvases
            .iter()
            .map(|canvas| {
                let titles: Vec<&str> = canvas
                    .nodes
                    .iter()
                    .map(|node| node.title.as_str())
                    .collect();
                let title = |id| {
                    canvas
                        .nodes
                        .iter()
                        .find(|node| node.id == id)
                        .map_or("?", |node| node.title.as_str())
                };
                let links: Vec<String> = canvas
                    .links
                    .iter()
                    .map(|link| format!("{} → {}", title(link.from), title(link.to)))
                    .collect();
                let warned: Vec<String> = canvas
                    .nodes
                    .iter()
                    .filter(|node| node.emphasis == Some(CanvasEmphasis::Warning))
                    .map(|node| {
                        let subtitle = node.subtitle.as_deref().unwrap_or_default();
                        let count = subtitle.rsplit(" · ").next().unwrap_or_default();
                        format!("{} · {count}", node.title)
                    })
                    .collect();
                let selected = match canvas.selection {
                    Some(CanvasTarget::Node(id)) => canvas
                        .nodes
                        .iter()
                        .find(|node| node.id == id)
                        .map_or("?", |node| node.title.as_str()),
                    Some(CanvasTarget::Link(_)) => "a link",
                    None => "nothing",
                };
                format!(
                    "{} | links: {} | warned: {} | selected: {selected}",
                    titles.join(", "),
                    links.join(", "),
                    warned.join(", ")
                )
            })
            .collect();
        reply.ok(shown.join("\n"));
    }
}

fn canvas_tools(app: &mut App) {
    app.add_tool::<CanvasNodes, _>(McpTool::read_only("canvas_nodes"), canvas_nodes);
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

async fn refused(client: &Client, tool: &'static str, arguments: Value) -> String {
    let result = call(client, tool, arguments).await;
    assert_eq!(result.is_error, Some(true), "{tool}: {result:?}");
    let error: Value = serde_json::from_str(&text(&result)).unwrap();
    assert_eq!(error["code"], "refused", "{tool}: {error}");
    error["message"].as_str().unwrap().to_owned()
}

async fn until(
    client: &Client,
    tool: &'static str,
    done: impl Fn(&CallToolResult) -> bool,
) -> String {
    let started = Instant::now();
    loop {
        let result = call(client, tool, json!({})).await;
        if done(&result) {
            return text(&result);
        }
        assert!(
            started.elapsed() < PATIENCE,
            "{tool} still answers {result:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

struct Walked {
    closed: String,
    building: Option<String>,
    schedules: String,
    root: String,
    root_canvas: String,
    opened: String,
    set_level: String,
    set_canvas: String,
    up: String,
    top: String,
    selected: String,
    selected_canvas: String,
    system: String,
    set: String,
    ambiguous: String,
    unknown_schedule: String,
    shown: String,
}

async fn walk(client: Client) -> Walked {
    let closed = refused(&client, "system_graph_schedules", json!({})).await;
    ok(&client, "open_tool", json!({ "kind": "system-graph" })).await;
    let first = call(&client, "system_graph_inspect", json!({})).await;
    let building = (first.is_error == Some(true)).then(|| text(&first));
    let schedules = until(&client, "system_graph_schedules", |result| {
        result.is_error == Some(false)
    })
    .await;
    let root = ok(&client, "system_graph_inspect", json!({})).await;
    let root_canvas = until(&client, "canvas_nodes", |result| {
        text(result).starts_with("Input")
    })
    .await;
    let opened = ok(&client, "system_graph_open", json!({ "set": "Physics" })).await;
    let set_level = ok(&client, "system_graph_inspect", json!({})).await;
    let set_canvas = ok(&client, "canvas_nodes", json!({})).await;
    let up = ok(&client, "system_graph_up", json!({})).await;
    let top = refused(&client, "system_graph_up", json!({})).await;
    let selected = ok(&client, "system_graph_select", json!({ "system": "#3" })).await;
    let selected_canvas = ok(&client, "canvas_nodes", json!({})).await;
    let system = ok(
        &client,
        "system_graph_inspect",
        json!({ "system": "report" }),
    )
    .await;
    let set = ok(&client, "system_graph_inspect", json!({ "set": "#1" })).await;
    let ambiguous = refused(&client, "system_graph_select", json!({ "system": "step" })).await;
    let unknown_schedule = refused(
        &client,
        "system_graph_show",
        json!({ "schedule": "Nothing" }),
    )
    .await;
    let shown = ok(
        &client,
        "system_graph_show",
        json!({ "schedule": "Update", "world": "Main" }),
    )
    .await;
    client.cancel().await.unwrap();
    Walked {
        closed,
        building,
        schedules,
        root,
        root_canvas,
        opened,
        set_level,
        set_canvas,
        up,
        top,
        selected,
        selected_canvas,
        system,
        set,
        ambiguous,
        unknown_schedule,
        shown,
    }
}

#[test]
fn the_system_graph_shows_a_games_schedules_sets_and_ordering_to_an_agent() {
    let Some(gpu) = Gpu::request_for_test() else {
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_path_buf();
    std::fs::create_dir(root.join("content")).unwrap();
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let client = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let client = ().serve(client_io).await.ok()?;
                Some(walk(client).await)
            })
    });
    run_with(
        server_io,
        gpu,
        concerto_editor::mcp::editor(
            fixture,
            root,
            vec![concerto_systems_editor::install, canvas_tools],
        ),
        SIZE,
    );
    let walked = client
        .join()
        .expect("the client's assertions hold")
        .expect("the client connects");

    assert!(walked.closed.contains("open_tool"), "{}", walked.closed);
    if let Some(building) = &walked.building {
        assert!(building.contains("building"), "{building}");
    }
    assert!(
        walked
            .schedules
            .lines()
            .any(|line| line == "Main · Update · 6 systems · 2 sets"),
        "{}",
        walked.schedules
    );
    assert_eq!(
        walked.root,
        [
            "Main · Update",
            "set #0 Input · 2 systems",
            "set #1 Physics · 2 systems",
            "#4 report · systems_editor · order 4 · game only",
            "#5 audit · systems_editor · order 5 · game only",
            "set #1 Physics → #4 report · 1 constraint",
            "set #0 Input → set #1 Physics · 1 constraint",
            "set #1 Physics → #5 audit · data",
            "#4 report → #5 audit · data",
        ]
        .join("\n")
    );
    assert_eq!(
        walked.root_canvas,
        [
            "Input, Physics, report, audit",
            "links: Physics → report, Input → Physics",
            "warned: Physics · 2 conflicts, report · 1 conflict, audit · 3 conflicts",
            "selected: nothing",
        ]
        .join(" | ")
    );
    assert_eq!(walked.opened, "Showing Main · Update › Physics.");
    assert_eq!(
        walked.set_level,
        [
            "Main · Update › Physics",
            "#2 step · systems_editor::bodies · order 2 · game only",
            "#3 step · systems_editor::joints · order 3 · game only",
            "#4 report · systems_editor · order 4 · game only · outside",
            "set #0 Input · 2 systems · outside",
            "#5 audit · systems_editor · order 5 · game only · outside",
            "#2 step → #3 step · 1 constraint",
            "#2 step → #4 report · 1 constraint",
            "#3 step → #4 report · 1 constraint",
            "set #0 Input → #2 step · 1 constraint",
            "set #0 Input → #3 step · 1 constraint",
            "#2 step → #5 audit · data",
            "#3 step → #5 audit · data",
        ]
        .join("\n")
    );
    assert_eq!(
        walked.set_canvas,
        [
            "step, step, report, Input, audit",
            "links: step → step, step → report, step → report, Input → step, Input → step",
            "warned: step · 1 conflict, step · 1 conflict, audit · 2 conflicts",
            "selected: nothing",
        ]
        .join(" | ")
    );
    assert_eq!(walked.up, "Showing Main · Update.");
    assert!(walked.top.contains("system_graph_open"), "{}", walked.top);
    assert_eq!(
        walked.selected,
        "Selected #3 step in Main · Update › Physics."
    );
    assert_eq!(
        walked.selected_canvas,
        [
            "step, step, report, Input, audit",
            "links: step → step, step → report, step → report, Input → step, Input → step, step → audit",
            "warned: step · 1 conflict, step · 1 conflict, audit · 2 conflicts",
            "selected: step",
        ]
        .join(" | ")
    );
    assert_eq!(
        walked.system,
        [
            "#4 report",
            "name: systems_editor::report",
            "order: 4",
            "runs at edit time: no",
            "sets: none",
            "tags: none",
            "reads: systems_editor::Tally",
            "writes: none",
            "world: none",
            "after: set #1 Physics · declared on #4 report",
            "data: after #2 step · constrained",
            "data: before #5 audit · unconstrained",
        ]
        .join("\n")
    );
    assert_eq!(
        walked.set,
        [
            "set #1 Physics",
            "members: #2 step, #3 step",
            "before: #4 report · declared on #4 report",
            "after: set #0 Input · declared on set #1 Physics",
        ]
        .join("\n")
    );
    assert!(
        walked.ambiguous.contains("#2 systems_editor::bodies::step")
            && walked.ambiguous.contains("#3 systems_editor::joints::step"),
        "{}",
        walked.ambiguous
    );
    assert!(
        walked.unknown_schedule.contains("Main · Update"),
        "{}",
        walked.unknown_schedule
    );
    assert_eq!(walked.shown, "Showing Main · Update.");
}
