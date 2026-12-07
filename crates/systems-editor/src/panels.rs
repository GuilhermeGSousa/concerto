use concerto_ecs::{
    Added, Component, Entity, Query, Res, With,
    command::CommandQueue,
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
};
use concerto_editor::{
    asset_editor::EditorHosts,
    hosted::{Described, DescriptionFailed},
};
use concerto_ui::{
    elements::prelude::*,
    graph_canvas::{
        CanvasActivated, CanvasMode, CanvasSelected, FrameCanvasGraph, FrameCanvasNode,
        GraphCanvas, navigation::GraphBreadcrumb,
    },
    items::UIItemActivated,
    node::{UINode, UIRect},
    text::UIText,
    theme::UITheme,
};

use crate::{
    document::{SelectGraphItem, ShowSchedule, SystemGraphDocument},
    graph::{GraphItem, SystemLevel},
};

const BUILDING: &str = "Building the game's schedules…";

#[derive(Component)]
pub(crate) struct SystemGraphPanels {
    status: Entity,
    breadcrumb: Entity,
    canvas: Entity,
    schedules: Option<Entity>,
    inspector: Option<Entity>,
    shown: Option<SystemLevel>,
    listed: Option<SystemLevel>,
    inspected: Vec<String>,
    selected: Option<GraphItem>,
}

fn select_on_canvas(document: Entity) -> Listener<CanvasSelected> {
    (move |on: On<CanvasSelected>,
           documents: Query<(&SystemGraphDocument, &Described)>,
           mut cmd: CommandQueue| {
        let item = match on.signal().target {
            None => None,
            Some(target) => {
                let Some((state, described)) = documents.get_entity(document) else {
                    return;
                };
                let Some(level) = state.level() else {
                    return;
                };
                let Some(shown) = level.find(&described.0) else {
                    return;
                };
                let Some(item) = shown.level(level.set).item_at(target) else {
                    return;
                };
                Some(item)
            }
        };
        cmd.entity(document).trigger(SelectGraphItem(item));
    })
    .into_listener()
}

fn activate_on_canvas(document: Entity) -> Listener<CanvasActivated> {
    (move |on: On<CanvasActivated>, mut cmd: CommandQueue| {
        cmd.entity(document).trigger(*on.signal());
    })
    .into_listener()
}

fn show_on_click(document: Entity, world: usize, schedule: usize) -> Listener<UIItemActivated> {
    (move |_: On<UIItemActivated>, mut cmd: CommandQueue| {
        cmd.entity(document)
            .trigger(ShowSchedule { world, schedule });
    })
    .into_listener()
}

pub(crate) fn build_system_graph_panels(
    documents: Query<(Entity, &EditorHosts), (With<SystemGraphDocument>, Added<EditorHosts>)>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (document, hosts) in documents.iter() {
        let Some(host) = hosts.canvas else {
            continue;
        };
        let mut host = cmd.entity(host);
        let mut panel = host.spawn_child(
            theme
                .column()
                .gap(theme.spacing_xs)
                .grow()
                .padding(UIRect::all(theme.spacing_sm)),
        );
        let status = panel
            .spawn_child(theme.label(BUILDING).muted().fixed())
            .entity();
        let breadcrumb = panel
            .spawn_child((
                theme.row().gap(theme.spacing_xs).fixed(),
                GraphBreadcrumb::new(document),
            ))
            .entity();
        let canvas = panel
            .spawn_child((
                UINode::default().with_flex_grow(1.0),
                GraphCanvas::new(CanvasMode::Diagram)
                    .with_read_only()
                    .with_zoom(),
                select_on_canvas(document),
                activate_on_canvas(document),
            ))
            .entity();
        let schedules = hosts.left.map(|left| {
            cmd.entity(left)
                .spawn_child(theme.column().grow().padding(UIRect::all(theme.spacing_sm)))
                .entity()
        });
        let inspector = hosts.inspector.map(|inspector| {
            cmd.entity(inspector)
                .spawn_child(
                    theme
                        .column()
                        .gap(theme.spacing_xs)
                        .padding(UIRect::all(theme.spacing_sm)),
                )
                .entity()
        });
        cmd.insert(
            SystemGraphPanels {
                status,
                breadcrumb,
                canvas,
                schedules,
                inspector,
                shown: None,
                listed: None,
                inspected: Vec::new(),
                selected: None,
            },
            document,
        );
    }
}

fn list_schedules(
    document: Entity,
    described: &Described,
    level: SystemLevel,
    list: Entity,
    theme: &UITheme,
    cmd: &mut CommandQueue,
) {
    cmd.entity(list).despawn_children();
    let mut tree = theme.tree().click_activates();
    for (world_index, world) in described.0.worlds.iter().enumerate() {
        let mut row = theme.list_item(world.name);
        for (index, schedule) in world.schedules.iter().enumerate() {
            let systems = schedule.description.systems.len();
            row = row.child(
                theme
                    .list_item(schedule.name.as_str())
                    .detail(systems.to_string())
                    .selected(level.world == world_index && level.schedule == index)
                    .on_activate(show_on_click(document, world_index, index)),
            );
        }
        tree = tree.item(row);
    }
    tree.spawn_in(list, cmd);
}

fn write_lines(lines: &[String], column: Entity, theme: &UITheme, cmd: &mut CommandQueue) {
    let mut column = cmd.entity(column).despawn_children();
    for line in lines {
        column.add_child(theme.label(line.as_str()).small().fixed());
    }
}

pub(crate) fn sync_system_graph_panels(
    mut documents: Query<(
        Entity,
        &SystemGraphDocument,
        Option<&Described>,
        Option<&DescriptionFailed>,
        &mut SystemGraphPanels,
    )>,
    mut canvases: Query<&mut GraphCanvas>,
    mut breadcrumbs: Query<&mut GraphBreadcrumb>,
    mut texts: Query<&mut UIText>,
    mut nodes: Query<&mut UINode>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (document, state, described, failed, mut panels) in documents.iter_mut() {
        let status = match (described, failed) {
            (Some(_), _) => "",
            (None, Some(failed)) => failed.0.as_str(),
            (None, None) => BUILDING,
        };
        if let Some(mut text) = texts.get_entity_mut(panels.status)
            && text.text != status
        {
            text.text = status.to_owned();
        }
        if let Some(mut node) = nodes.get_entity_mut(panels.status)
            && node.visible == status.is_empty()
        {
            node.visible = !status.is_empty();
        }
        let (Some(described), Some(level)) = (described, state.level()) else {
            continue;
        };
        let Some(shown) = level.find(&described.0) else {
            continue;
        };
        let selection = state.selection();
        if panels.shown == Some(level) && panels.selected == selection {
            continue;
        }
        let view = shown.level(level.set);
        let target = selection.and_then(|item| view.canvas_target(item));
        if panels.shown != Some(level) {
            let mut wanted = shown.canvas(level.set, &view);
            wanted.selection = target;
            if let Some(mut canvas) = canvases.get_entity_mut(panels.canvas) {
                **canvas = wanted;
            }
            cmd.entity(panels.canvas).trigger(FrameCanvasGraph);
        } else if let Some(mut canvas) = canvases.get_entity_mut(panels.canvas)
            && canvas.selection != target
        {
            canvas.selection = target;
        }
        let labels = shown.breadcrumb(level);
        if let Some(mut breadcrumb) = breadcrumbs.get_entity_mut(panels.breadcrumb)
            && breadcrumb.labels != labels
        {
            breadcrumb.labels = labels;
        }
        if panels.selected != selection
            && let Some(GraphItem::Node(target)) = selection
            && let Some(node) = view.node(target)
        {
            cmd.entity(panels.canvas).trigger(FrameCanvasNode {
                node: node.canvas_id(),
            });
        }
        panels.shown = Some(level);
        panels.selected = selection;
        if panels.listed != Some(level.root())
            && let Some(list) = panels.schedules
        {
            panels.listed = Some(level.root());
            list_schedules(document, described, level, list, &theme, &mut cmd);
        }
        let inspected = match selection {
            Some(item) => shown.inspect(item, level.set),
            None => vec![
                shown.summary(),
                "Select a node or a link to describe it.".to_owned(),
            ],
        };
        if panels.inspected != inspected
            && let Some(column) = panels.inspector
        {
            write_lines(&inspected, column, &theme, &mut cmd);
            panels.inspected = inspected;
        }
    }
}
