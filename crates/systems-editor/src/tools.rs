use concerto_app::{App, AppDescription, schedule_groups::LateUpdate};
use concerto_ecs::{
    Component, Entity, Query, command::CommandQueue, system::description::ScheduleTarget,
};
use concerto_editor::hosted::{Described, DescriptionFailed};
use concerto_mcp::{AppMcpExt, McpTool, PendingCall, Reply, ToolCalls, ToolError, ToolRegistry};
use concerto_ui::graph_canvas::{CanvasActivated, navigation::GraphGoTo};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    SYSTEM_GRAPH,
    document::{SelectGraphItem, ShowSchedule, SystemGraphDocument},
    graph::{GraphItem, ShownSchedule, SystemLevel, SystemName},
};

/// Lists the game's schedules, one line per schedule, `world · schedule · N systems · M sets`, in the order each world runs them, then the rest by name. The system graph tab must be open: open_tool kind=system-graph.
#[derive(Deserialize, JsonSchema)]
pub struct SystemGraphSchedules {}

/// Without arguments, reads the level the system graph tab shows: the breadcrumb, one line per node, `#index name · module · order N` for a system and `set #index name · N systems` for a set, with `· game only` for a system that does not run at edit time and `· outside` for a node outside the open set, then one line per link, `from → to · N constraints` or `from → to · data` for systems whose data access conflicts with no constraint ordering them. With `system` or `set`, describes that one as the tab's inspector does.
#[derive(Deserialize, JsonSchema)]
pub struct SystemGraphInspect {
    /// A system of the schedule in view, as `#index` or by a name that matches one system: its full path, its last segment, or a tail of its path.
    pub system: Option<String>,
    /// A set of the schedule in view, as `#index` or by its name.
    pub set: Option<String>,
}

/// Shows a schedule of the game in the system graph tab, by name as system_graph_schedules lists it.
#[derive(Deserialize, JsonSchema)]
pub struct SystemGraphShow {
    /// The schedule's name, such as Update.
    pub schedule: String,
    /// The world, Main or Render, when both have a schedule of that name.
    pub world: Option<String>,
}

/// Opens a set of the schedule in view, showing its systems and the nodes outside it that they are tied to, and answers `Showing <breadcrumb>.`.
#[derive(Deserialize, JsonSchema)]
pub struct SystemGraphOpen {
    /// The set, as `#index` or by its name.
    pub set: String,
}

/// Goes back from an open set to its schedule, and answers `Showing <breadcrumb>.`.
#[derive(Deserialize, JsonSchema)]
pub struct SystemGraphUp {}

/// Selects a system or a set of the schedule in view and frames it, opening the set a system is in when the level in view does not show it; the tab's inspector then describes it, as system_graph_inspect does.
#[derive(Deserialize, JsonSchema)]
pub struct SystemGraphSelect {
    /// The system, as `#index` or by a name that matches one system.
    pub system: Option<String>,
    /// The set, as `#index` or by its name.
    pub set: Option<String>,
}

#[derive(Clone, Copy)]
enum Answer {
    Showing,
    Selected(GraphItem),
}

#[derive(Component)]
pub(crate) struct AnsweringGraph {
    document: Entity,
    answer: Answer,
}

pub(crate) fn build(app: &mut App) {
    if app.get_resource::<ToolRegistry>().is_none() {
        return;
    }
    app.add_tool::<SystemGraphSchedules, _>(
        McpTool::read_only("system_graph_schedules"),
        system_graph_schedules,
    )
    .add_tool::<SystemGraphInspect, _>(
        McpTool::read_only("system_graph_inspect"),
        system_graph_inspect,
    )
    .add_tool::<SystemGraphShow, _>(McpTool::new("system_graph_show"), system_graph_show)
    .add_tool::<SystemGraphOpen, _>(McpTool::new("system_graph_open"), system_graph_open)
    .add_tool::<SystemGraphUp, _>(McpTool::new("system_graph_up"), system_graph_up)
    .add_tool::<SystemGraphSelect, _>(McpTool::new("system_graph_select"), system_graph_select)
    .add_system(LateUpdate, answer_graph_calls);
}

const BUILDING: &str = "The system graph is still building the game's schedules; call status until it says busy: no, then try again.";

fn refused(reason: impl Into<String>) -> ToolError {
    ToolError::new("refused", reason)
}

type Documents<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static SystemGraphDocument,
        Option<&'static Described>,
        Option<&'static DescriptionFailed>,
    ),
>;

struct OpenGraph<'a> {
    document: Entity,
    state: &'a SystemGraphDocument,
    app: &'a AppDescription,
    level: SystemLevel,
}

impl<'a> OpenGraph<'a> {
    fn find(documents: &'a Documents) -> Result<Self, ToolError> {
        let Some((document, state, described, failed)) = documents.iter().next() else {
            return Err(refused(format!(
                "The system graph is not open; open it with open_tool kind={SYSTEM_GRAPH}."
            )));
        };
        let Some(described) = described else {
            return Err(refused(match failed {
                Some(failed) => format!(
                    "The game's schedules could not be described: {}. Fix the game's recipe and open the system graph again.",
                    failed.0
                ),
                None => BUILDING.to_owned(),
            }));
        };
        let Some(level) = state.level() else {
            return Err(refused(match SystemLevel::first(&described.0) {
                Some(_) => BUILDING,
                None => {
                    "The game has no schedule with a system, so the system graph shows nothing."
                }
            }));
        };
        Ok(Self {
            document,
            state,
            app: &described.0,
            level,
        })
    }

    fn shown(&self) -> ShownSchedule<'a> {
        self.level
            .find(self.app)
            .expect("the level in view names a described schedule")
    }

    fn breadcrumb(&self) -> String {
        self.shown().breadcrumb(self.level).join(" › ")
    }

    fn system(&self, name: &str) -> Result<usize, ToolError> {
        let shown = self.shown();
        let systems = &shown.description().systems;
        if let Some(index) = name.strip_prefix('#') {
            return index
                .parse::<usize>()
                .ok()
                .filter(|index| *index < systems.len())
                .ok_or_else(|| {
                    refused(format!(
                        "{} has no system {name}; system_graph_inspect lists the systems in view.",
                        shown.title()
                    ))
                });
        }
        let tail = format!("::{name}");
        let matches: Vec<usize> = systems
            .iter()
            .enumerate()
            .filter(|(_, system)| {
                system.name == name
                    || SystemName::of(system.name).short == name
                    || system.name.ends_with(&tail)
            })
            .map(|(index, _)| index)
            .collect();
        match matches.as_slice() {
            [index] => Ok(*index),
            [] => Err(refused(format!(
                "{} has no system named {name}; system_graph_inspect lists the systems in view, and system_graph_open shows those of a set.",
                shown.title()
            ))),
            many => {
                let listed: Vec<String> = many
                    .iter()
                    .map(|index| format!("#{index} {}", systems[*index].name))
                    .collect();
                Err(refused(format!(
                    "{name} names {} systems: {}. Name one by its index or its full path.",
                    many.len(),
                    listed.join(", ")
                )))
            }
        }
    }

    fn set(&self, name: &str) -> Result<usize, ToolError> {
        let shown = self.shown();
        let sets = &shown.description().sets;
        if let Some(index) = name.strip_prefix('#') {
            return index
                .parse::<usize>()
                .ok()
                .filter(|index| *index < sets.len())
                .ok_or_else(|| {
                    refused(format!(
                        "{} has no set {name}; system_graph_inspect lists its sets.",
                        shown.title()
                    ))
                });
        }
        let matches: Vec<usize> = sets
            .iter()
            .enumerate()
            .filter(|(_, set)| set.name == name)
            .map(|(index, _)| index)
            .collect();
        match matches.as_slice() {
            [index] => Ok(*index),
            [] => {
                let names: Vec<&str> = sets.iter().map(|set| set.name.as_str()).collect();
                Err(refused(format!(
                    "{} has no set named {name}; its sets are: {}.",
                    shown.title(),
                    if names.is_empty() {
                        "none".to_owned()
                    } else {
                        names.join(", ")
                    }
                )))
            }
            many => {
                let listed: Vec<String> = many
                    .iter()
                    .map(|index| format!("#{index} {}", sets[*index].name))
                    .collect();
                Err(refused(format!(
                    "{name} names {} sets: {}. Name one by its index.",
                    many.len(),
                    listed.join(", ")
                )))
            }
        }
    }

    fn target(&self, system: Option<&str>, set: Option<&str>) -> Result<ScheduleTarget, ToolError> {
        match (system, set) {
            (Some(system), None) => self.system(system).map(ScheduleTarget::System),
            (None, Some(set)) => self.set(set).map(ScheduleTarget::Set),
            _ => Err(ToolError::new(
                "invalid_arguments",
                "Give system or set, not both.",
            )),
        }
    }
}

fn system_graph_schedules(mut calls: ToolCalls<SystemGraphSchedules>, documents: Documents) {
    for (_, reply) in calls.read() {
        match OpenGraph::find(&documents) {
            Ok(graph) => {
                let lines: Vec<String> = graph
                    .app
                    .worlds
                    .iter()
                    .flat_map(|world| {
                        world
                            .schedules
                            .iter()
                            .map(move |schedule| ShownSchedule { world, schedule }.summary())
                    })
                    .collect();
                reply.ok(lines.join("\n"));
            }
            Err(error) => reply.err(error),
        }
    }
}

fn system_graph_inspect(mut calls: ToolCalls<SystemGraphInspect>, documents: Documents) {
    for (arguments, reply) in calls.read() {
        let graph = match OpenGraph::find(&documents) {
            Ok(graph) => graph,
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let shown = graph.shown();
        if arguments.system.is_none() && arguments.set.is_none() {
            let view = shown.level(graph.level.set);
            let mut lines = vec![graph.breadcrumb()];
            lines.extend(view.nodes.iter().map(|node| shown.node_line(node)));
            lines.extend(view.links.iter().map(|link| shown.link_line(link)));
            reply.ok(lines.join("\n"));
            continue;
        }
        match graph.target(arguments.system.as_deref(), arguments.set.as_deref()) {
            Ok(target) => reply.ok(shown
                .inspect(GraphItem::Node(target), graph.level.set)
                .join("\n")),
            Err(error) => reply.err(error),
        }
    }
}

fn wait(reply: &Reply, document: Entity, answer: Answer, cmd: &mut CommandQueue) {
    cmd.spawn((
        PendingCall::new(reply, "the system graph"),
        AnsweringGraph { document, answer },
    ));
}

fn system_graph_show(
    mut calls: ToolCalls<SystemGraphShow>,
    documents: Documents,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let graph = match OpenGraph::find(&documents) {
            Ok(graph) => graph,
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let mut found = Vec::new();
        for (world_index, world) in graph.app.worlds.iter().enumerate() {
            if arguments
                .world
                .as_deref()
                .is_some_and(|wanted| wanted != world.name)
            {
                continue;
            }
            for (index, schedule) in world.schedules.iter().enumerate() {
                if schedule.name == arguments.schedule {
                    found.push(ShowSchedule {
                        world: world_index,
                        schedule: index,
                    });
                }
            }
        }
        let shown = match found.as_slice() {
            [shown] => *shown,
            [] => {
                let listed: Vec<String> = graph
                    .app
                    .worlds
                    .iter()
                    .flat_map(|world| {
                        world
                            .schedules
                            .iter()
                            .map(move |schedule| format!("{} · {}", world.name, schedule.name))
                    })
                    .collect();
                reply.err(refused(format!(
                    "No schedule {} with a system; the schedules are: {}.",
                    arguments.schedule,
                    listed.join(", ")
                )));
                continue;
            }
            _ => {
                reply.err(refused(format!(
                    "Both worlds have a schedule {}; give world, Main or Render.",
                    arguments.schedule
                )));
                continue;
            }
        };
        cmd.entity(graph.document).trigger(shown);
        wait(reply, graph.document, Answer::Showing, &mut cmd);
    }
}

fn system_graph_open(
    mut calls: ToolCalls<SystemGraphOpen>,
    documents: Documents,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let graph = match OpenGraph::find(&documents) {
            Ok(graph) => graph,
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let set = match graph.set(&arguments.set) {
            Ok(set) => set,
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let node = graph
            .shown()
            .level(None)
            .node(ScheduleTarget::Set(set))
            .map(|node| node.canvas_id());
        let Some(node) = node else {
            reply.err(refused(format!("Set {} has no system.", arguments.set)));
            continue;
        };
        let mut document = cmd.entity(graph.document);
        if graph.state.depth() > 0 {
            document.trigger(GraphGoTo { depth: 0 });
        }
        document.trigger(CanvasActivated { node });
        wait(reply, graph.document, Answer::Showing, &mut cmd);
    }
}

fn system_graph_up(
    mut calls: ToolCalls<SystemGraphUp>,
    documents: Documents,
    mut cmd: CommandQueue,
) {
    for (_, reply) in calls.read() {
        let graph = match OpenGraph::find(&documents) {
            Ok(graph) => graph,
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let depth = graph.state.depth();
        if depth == 0 {
            reply.err(refused(format!(
                "{} is in view, which has no level above it; system_graph_open opens one of its sets.",
                graph.breadcrumb()
            )));
            continue;
        }
        cmd.entity(graph.document)
            .trigger(GraphGoTo { depth: depth - 1 });
        wait(reply, graph.document, Answer::Showing, &mut cmd);
    }
}

fn system_graph_select(
    mut calls: ToolCalls<SystemGraphSelect>,
    documents: Documents,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let graph = match OpenGraph::find(&documents) {
            Ok(graph) => graph,
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let item = match graph.target(arguments.system.as_deref(), arguments.set.as_deref()) {
            Ok(target) => GraphItem::Node(target),
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        cmd.entity(graph.document)
            .trigger(SelectGraphItem(Some(item)));
        wait(reply, graph.document, Answer::Selected(item), &mut cmd);
    }
}

pub(crate) fn answer_graph_calls(
    waiting: Query<(Entity, &PendingCall, &AnsweringGraph)>,
    documents: Query<(&SystemGraphDocument, &Described)>,
    mut cmd: CommandQueue,
) {
    for (call, pending, answering) in waiting.iter() {
        let shown = documents
            .get_entity(answering.document)
            .and_then(|(state, described)| {
                let level = state.level()?;
                let shown = level.find(&described.0)?;
                let breadcrumb = shown.breadcrumb(level).join(" › ");
                Some(match answering.answer {
                    Answer::Showing => format!("Showing {breadcrumb}."),
                    Answer::Selected(GraphItem::Node(target)) => {
                        format!("Selected {} in {breadcrumb}.", shown.label(target))
                    }
                    Answer::Selected(GraphItem::Link { from, to }) => format!(
                        "Selected {} → {} in {breadcrumb}.",
                        shown.label(from),
                        shown.label(to)
                    ),
                })
            });
        match shown {
            Some(answer) => pending.reply.ok(answer),
            None => pending
                .reply
                .err(refused("The system graph was closed before it answered.")),
        }
        cmd.despawn(call);
    }
}
