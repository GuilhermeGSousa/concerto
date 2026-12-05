//! Scene links in the editor: how links and linked nodes show in the tree and the inspector, the tool that removes a link's change, and reloading the files a save or an import rewrote.
use concerto_app::{
    App, Plugin,
    schedule_groups::{LateUpdate, Update},
};
use concerto_ecs::{
    Component, Entity, IntoSystemConfig, Query, Ref, Res,
    command::CommandQueue,
    component::{name::Name, removed::RemovedComponents},
    entity::{
        EntityHashMap,
        hierarchy::{ChildOf, Children},
    },
    events::event_reader::EventReader,
    query::{
        change_detection::DetectChanges,
        filter::{Added, Changed, Or, With, Without},
    },
    reflect::AppTypeRegistry,
    resource::ResMut,
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
};
use concerto_foundation::assets::{
    AssetId,
    asset_store::AssetStore,
    registry::{AssetEntry, AssetRegistry},
};
use concerto_mcp::{AppMcpExt, McpTool, Needs, PendingCall, ToolCalls, ToolError, ToolRegistry};
use concerto_reflect::TypeRegistry;
use concerto_scene::{
    link::{ChangeOutcome, LinkedNode, SceneLink, SceneLinkState, shown_name},
    link_path::LinkPath,
    scene::{LinkChange, Scene},
};
use concerto_ui::{
    checkbox::UICheckboxChanged,
    elements::{Surface, prelude::*},
    interaction::{UIClick, UIDisabled},
    node::{UINode, UIRect},
    theme::UITheme,
};
use concerto_window::input::MouseButton;
use schemars::JsonSchema;
use serde::Deserialize;
use taffy::AlignItems;

use crate::{
    asset_editor::ActiveEditor,
    entity_ids::{SceneEntities, resolve},
    fonts::{button_icon, glyph, icon_button},
    hierarchy::{RowLook, RowLooks, playing, reconcile_content},
    hosted::{
        EditTarget, EditWorld, EditWorldSignals, HostRole, Hosted, HostedApp, HostedEventsAppExt,
        ParkedEditApp, PendingApp, PlayState,
    },
    import::ImportFinished,
    inspector::{InspectedComponent, InspectorHeader, ReadOnlyCard, WriteRefusal},
    scene::SceneSaved,
    tools::{
        entity_ops::scene_member_by,
        links::{OpenLinks, ShowLinkedNodes, added_component, linked_in_open_scene_by},
        scene::SceneRoot,
    },
};

pub use crate::tools::links::{LinkChangeRemoved, RemoveLinkChange};

/// Shows links and their linked nodes in the tree and the inspector, and reloads what a save or
/// an import rewrote.
///
/// In every `App` but a playing game's, the assets of the rewritten files are reloaded, so the
/// links to their scenes spawn again.
pub struct LinksPlugin;

impl Plugin for LinksPlugin {
    fn build(&self, app: &mut App) {
        app.forward_hosted_event::<LinkChangeRemoved>()
            .add_system(Update, reload_rewritten_files)
            .add_system(LateUpdate, look_linked_rows.before(reconcile_content))
            .add_system(LateUpdate, lock_linked_cards)
            .add_system(LateUpdate, fill_inspector_headers);
    }

    fn finish(&self, app: &mut App) {
        if app.get_resource::<ToolRegistry>().is_none() {
            return;
        }
        app.add_tool::<RemoveLinkChangeArgs, _>(
            McpTool::new("remove_link_change").needs(Needs::Scene),
            call_remove_link_change,
        )
        .add_tool::<ShowLinkedNodesArgs, _>(
            McpTool::new("show_linked_nodes").needs(Needs::Scene),
            call_show_linked_nodes,
        )
        .add_system(LateUpdate, answer_link_change_removals);
    }
}

/// Shows or hides the linked nodes of a placed link in the hierarchy panel, which `scene_tree` does not follow; a link holding an entity of your own stays open, and while the game plays every link lists its nodes.
#[derive(Deserialize, JsonSchema)]
pub struct ShowLinkedNodesArgs {
    /// The link, such as 42v3, as scene_tree shows it with [link → …].
    pub entity: String,
    /// True to list the link's nodes, false to fold them into the link's one row.
    pub shown: bool,
}

fn call_show_linked_nodes(
    mut calls: ToolCalls<ShowLinkedNodesArgs>,
    (active, states): (Res<ActiveEditor>, Query<&PlayState>),
    scene: EditWorld<(
        SceneEntities,
        Query<&SceneLink>,
        Query<&Name>,
        Option<Res<OpenLinks>>,
    )>,
    mut signals: EditWorldSignals,
) {
    let (entities, links, names, open) = &*scene;
    for (arguments, reply) in calls.read() {
        if playing(&active, &states) {
            reply.err(ToolError::new(
                "refused",
                "The game is playing and every link lists its nodes; stop the game to show or hide them.",
            ));
            continue;
        }
        let link = match resolve(&arguments.entity, entities) {
            Ok(link) if links.get_entity(link).is_some() => link,
            Ok(link) => {
                reply.err(ToolError::new(
                    "not_a_link",
                    format!(
                        "{} is not a placed link. Pass the id scene_tree shows with [link → …].",
                        link.to_id_string()
                    ),
                ));
                continue;
            }
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let held = open.as_deref().is_some_and(|open| open.is_held_open(link));
        let name = match names
            .get_entity(link)
            .filter(|name| !name.as_str().is_empty())
        {
            Some(name) => format!("{} {}", link.to_id_string(), name.as_str()),
            None => link.to_id_string(),
        };
        signals.trigger(ShowLinkedNodes {
            link,
            shown: arguments.shown,
        });
        reply.ok(match (arguments.shown, held) {
            (true, _) => format!("Showing the nodes of {name}."),
            (false, false) => format!("Hiding the nodes of {name}."),
            (false, true) => {
                format!("{name} stays open: an entity of your own sits under one of its nodes.")
            }
        });
    }
}

/// Removes one change from a link, by its index in the changes inspect lists for the link, and spawns the link again without it.
#[derive(Deserialize, JsonSchema)]
pub struct RemoveLinkChangeArgs {
    /// The link, such as 42v3, as scene_tree shows it with [link → …].
    pub entity: String,
    /// The change's index, from 0, as inspect lists it under changes.
    pub index: usize,
}

#[derive(Component)]
struct RemovingLinkChange {
    document: Entity,
    request: RemoveLinkChange,
}

fn call_remove_link_change(
    mut calls: ToolCalls<RemoveLinkChangeArgs>,
    entities: EditWorld<SceneEntities>,
    targets: Query<Entity, With<EditTarget>>,
    mut scene: EditWorldSignals,
    mut cmd: CommandQueue,
) {
    let Some(document) = targets.iter().next() else {
        return;
    };
    for (arguments, reply) in calls.read() {
        match resolve(&arguments.entity, &entities) {
            Ok(link) => {
                let request = RemoveLinkChange {
                    link,
                    index: arguments.index,
                };
                scene.trigger(request.clone());
                cmd.spawn((
                    PendingCall::new(reply, "the change to be removed"),
                    RemovingLinkChange { document, request },
                ));
            }
            Err(error) => reply.err(error),
        }
    }
}

fn answer_link_change_removals(
    mut removed: EventReader<Hosted<LinkChangeRemoved>>,
    waiting: Query<(Entity, &PendingCall, &RemovingLinkChange)>,
    names: EditWorld<Query<&Name>>,
    mut cmd: CommandQueue,
) {
    for Hosted { document, event } in removed.read() {
        for (call, pending, removing) in waiting.iter() {
            if removing.document != *document || removing.request != event.request {
                continue;
            }
            match &event.result {
                Ok(()) => {
                    let link = event.request.link;
                    let name = shown_name(link, names.get_entity(link));
                    pending.reply.ok(format!(
                        "Removed change {} from {name}.",
                        event.request.index
                    ));
                }
                Err(reason) => pending.reply.err(WriteRefusal::refused(reason).into()),
            }
            cmd.despawn(call);
        }
    }
}

pub(crate) fn look_linked_rows(
    mut scene: EditWorld<(
        Query<Entity, With<LinkedNode>>,
        Query<&LinkedNode>,
        Query<(Entity, &SceneLink)>,
        Query<&Children>,
        Query<(Option<&ChildOf>, Option<&SceneRoot>)>,
        Query<
            Entity,
            Or<(
                Changed<LinkedNode>,
                Changed<SceneLink>,
                Changed<Children>,
                Added<SceneRoot>,
            )>,
        >,
        RemovedComponents<Children>,
        Option<Res<OpenLinks>>,
    )>,
    targeted: Query<Entity, Added<EditTarget>>,
    looks: Option<ResMut<RowLooks>>,
) {
    let Some(mut looks) = looks else {
        return;
    };
    let (linked, nodes, links, children, members, changed, removed, open) = &mut *scene;
    let removed = removed.read().count() > 0;
    let opened = open.as_ref().is_some_and(|open| open.is_changed());
    if !removed && !opened && changed.iter().next().is_none() && targeted.iter().next().is_none() {
        return;
    }
    let mut wanted: EntityHashMap<RowLook> = links
        .iter()
        .map(|(link, scene_link)| {
            let closed = open.as_deref().is_some_and(|open| !open.is_open(link));
            (
                link,
                RowLook {
                    icon: Some(glyph::LINK_SIMPLE),
                    marker: (closed && !scene_link.changes().is_empty())
                        .then_some(glyph::PENCIL_SIMPLE),
                    ..RowLook::default()
                },
            )
        })
        .collect();
    for entity in linked.iter() {
        let Some(owned) = linked_in_open_scene_by(entity, nodes, members) else {
            continue;
        };
        let changed = links.get_entity(owned.link).is_some_and(|(_, link)| {
            link.changes()
                .iter()
                .any(|change| *change.path() == owned.path)
        });
        let holds_own = children.get_entity(entity).is_some_and(|children| {
            children
                .iter()
                .any(|child| nodes.get_entity(*child).is_none())
        });
        let look = wanted.entry(entity).or_default();
        look.muted = true;
        if changed || holds_own {
            look.marker = Some(glyph::PENCIL_SIMPLE);
        }
    }
    if looks.0 != wanted {
        looks.0 = wanted;
    }
}

fn lock_linked_cards(
    scene: EditWorld<(
        Query<&LinkedNode>,
        Query<&SceneLink>,
        Query<(Option<&ChildOf>, Option<&SceneRoot>)>,
        Res<AppTypeRegistry>,
    )>,
    cards: Query<(Entity, &InspectedComponent), Without<ReadOnlyCard>>,
    mut cmd: CommandQueue,
) {
    let (nodes, links, members, types) = &*scene;
    let types = types.read();
    for (card, inspected) in cards.iter() {
        let Some(owned) = linked_in_open_scene_by(inspected.scene_entity, nodes, members) else {
            continue;
        };
        let added = links
            .get_entity(owned.link)
            .is_some_and(|link| added_component(link, &owned, inspected.type_id, &types).is_some());
        if !added {
            cmd.insert(ReadOnlyCard, card);
        }
    }
}

fn fill_inspector_headers(
    scene: EditWorld<(
        Query<(Ref<SceneLink>, Ref<SceneLinkState>)>,
        Query<&LinkedNode>,
        Query<(Option<&ChildOf>, Option<&SceneRoot>)>,
        Res<AppTypeRegistry>,
        Option<Res<AssetStore<Scene>>>,
        Option<Res<OpenLinks>>,
    )>,
    assets: Option<Res<AssetRegistry>>,
    mut headers: Query<(Entity, Ref<InspectorHeader>, &mut UINode, Option<&Children>)>,
    theme: Res<UITheme>,
    (active, states, played): (
        Res<ActiveEditor>,
        Query<&PlayState>,
        Query<Entity, Or<(Added<PlayState>, Changed<PlayState>)>>,
    ),
    mut cmd: CommandQueue,
) {
    let (links, nodes, members, types, scenes, open) = &*scene;
    let opened = open.as_ref().is_some_and(|open| open.is_changed())
        || active.is_changed()
        || played.iter().next().is_some();
    let playing = playing(&active, &states);
    let address = |link: &SceneLink| {
        let id = link.scene().id();
        assets
            .as_deref()
            .and_then(|assets| assets.get(id))
            .map_or_else(|| id.simple_hex(), |entry| entry.address.clone())
    };
    for (header, inspected, mut layout, children) in headers.iter_mut() {
        let scene_entity = inspected.scene_entity;
        let link = links.get_entity(scene_entity).filter(|_| {
            scene_member_by(scene_entity, |entity| {
                members
                    .get_entity(entity)
                    .map(|(parent, root)| (root.is_some(), parent.map(ChildOf::parent)))
            })
            .is_ok()
        });
        let changed = link
            .as_ref()
            .is_some_and(|(link, state)| link.is_changed() || state.is_changed() || opened);
        if !inspected.is_added() && !changed {
            continue;
        }
        if children.is_some() {
            cmd.entity(header).despawn_children();
        }
        let linked = linked_in_open_scene_by(scene_entity, nodes, members);
        let visible = link.is_some() || linked.is_some();
        if layout.visible != visible {
            layout.visible = visible;
        }
        if let Some(owned) = linked {
            let scene = links
                .get_entity(owned.link)
                .map(|(link, _)| address(&link))
                .unwrap_or_default();
            spawn_linked_note(&mut cmd, header, &scene, &theme);
        } else if let Some((link, state)) = link {
            let changes = shown_changes(&link, &state, &types.read(), scenes.as_deref());
            spawn_link_changes(
                &mut cmd,
                header,
                LinkCard {
                    link: scene_entity,
                    scene: address(&link),
                    state: state.clone(),
                    changes,
                    nodes: if playing {
                        None
                    } else {
                        open.as_deref().map(|open| NodesSwitch {
                            shown: open.is_open(scene_entity),
                            held: open.is_held_open(scene_entity),
                        })
                    },
                },
                &theme,
            );
        }
    }
}

fn info_card(theme: &UITheme) -> Surface {
    theme
        .card()
        .column()
        .fixed()
        .gap(theme.spacing_xs)
        .padding(UIRect::axes(theme.spacing_xs + 2.0, theme.spacing_sm))
}

fn spawn_linked_note(cmd: &mut CommandQueue, header: Entity, scene: &str, theme: &UITheme) {
    cmd.entity(header)
        .add_child_with(info_card(theme), |mut card| {
            card.add_child(theme.label(format!("Linked from {scene}")).single_line())
                .add_child(
                    theme
                        .label(format!(
                            "Its own components are read-only. Add a component to change it, or edit {scene}."
                        ))
                        .small()
                        .muted(),
                );
        });
}

struct LinkCard {
    link: Entity,
    scene: String,
    state: SceneLinkState,
    changes: Vec<ShownChange>,
    nodes: Option<NodesSwitch>,
}

struct NodesSwitch {
    shown: bool,
    held: bool,
}

fn spawn_link_changes(cmd: &mut CommandQueue, header: Entity, shown: LinkCard, theme: &UITheme) {
    let scene_link = shown.link;
    let card = cmd
        .entity(header)
        .spawn_child(info_card(theme))
        .add_child(theme.label(format!("Link → {}", shown.scene)).single_line())
        .entity();
    match &shown.state {
        SceneLinkState::Spawned => {}
        SceneLinkState::Waiting => {
            cmd.entity(card)
                .add_child(theme.label(state_text(&shown.state)).small().muted());
        }
        SceneLinkState::Refused(_) => {
            cmd.entity(card).add_child(
                theme
                    .label(state_text(&shown.state))
                    .small()
                    .color(theme.error),
            );
        }
    }
    if let Some(switch) = &shown.nodes {
        let checkbox = cmd
            .spawn(
                theme
                    .checkbox("Show linked nodes", switch.shown)
                    .on_change(show_nodes_on_change(scene_link)),
            )
            .entity();
        if switch.held {
            cmd.insert(UIDisabled, checkbox);
        }
        cmd.add_child(card, checkbox);
    }
    if shown.changes.is_empty() {
        cmd.entity(card)
            .add_child(theme.label("No changes").small().muted());
    }
    for (index, change) in shown.changes.into_iter().enumerate() {
        let what = theme.label(change.what).small();
        let outcome = match change.outcome {
            Shown::Applied => theme.label("applied").small().muted(),
            Shown::Unapplied(reason) => theme
                .label(format!("unapplied: {reason}"))
                .small()
                .color(theme.error),
            Shown::NotApplied(state) => theme
                .label(format!("not applied: link {state}"))
                .small()
                .muted(),
        };
        let text = cmd
            .spawn(theme.column().grow().shrink(1.0).gap(2.0))
            .add_child(what)
            .add_child(outcome)
            .entity();
        let button = cmd
            .spawn((
                icon_button(theme).on_click(remove_change_on_click(scene_link, index)),
                button_icon(theme, glyph::X),
            ))
            .entity();
        let row = cmd
            .spawn(
                theme
                    .row()
                    .fixed()
                    .gap(theme.spacing_xs)
                    .align_items(AlignItems::Center),
            )
            .entity();
        cmd.add_child(row, text);
        cmd.add_child(row, button);
        cmd.add_child(card, row);
    }
}

fn show_nodes_on_change(scene_link: Entity) -> Listener<UICheckboxChanged> {
    (move |on: On<UICheckboxChanged>, mut scene: EditWorldSignals| {
        scene.trigger(ShowLinkedNodes {
            link: scene_link,
            shown: on.signal().checked,
        });
    })
    .into_listener()
}

fn remove_change_on_click(scene_link: Entity, index: usize) -> Listener<UIClick> {
    (move |on: On<UIClick>, mut scene: EditWorldSignals| {
        if on.signal().button == MouseButton::Left {
            scene.trigger(RemoveLinkChange {
                link: scene_link,
                index,
            });
        }
    })
    .into_listener()
}

struct ShownChange {
    what: String,
    outcome: Shown,
}

enum Shown {
    Applied,
    Unapplied(String),
    NotApplied(String),
}

pub(crate) fn state_text(state: &SceneLinkState) -> String {
    match state {
        SceneLinkState::Spawned => "spawned".to_owned(),
        SceneLinkState::Waiting => "waiting".to_owned(),
        SceneLinkState::Refused(reason) => format!("refused: {reason}"),
    }
}

pub(crate) fn link_row(
    link: &SceneLink,
    state: &SceneLinkState,
    registry: Option<&AssetRegistry>,
) -> String {
    let id = link.scene().id();
    let scene = registry
        .and_then(|registry| registry.get(id))
        .map_or_else(|| id.simple_hex(), |entry| entry.address.clone());
    let changes = match link.changes().len() {
        1 => "1 change".to_owned(),
        count => format!("{count} changes"),
    };
    match state {
        SceneLinkState::Spawned => format!("[link → {scene}] ({changes})"),
        _ => format!("[link → {scene}] ({changes}) — {}", state_text(state)),
    }
}

fn shown_changes(
    link: &SceneLink,
    state: &SceneLinkState,
    types: &TypeRegistry,
    scenes: Option<&AssetStore<Scene>>,
) -> Vec<ShownChange> {
    let short = |type_name: &str| {
        types.get_by_name(type_name).map_or_else(
            || type_name.to_owned(),
            |registration| registration.short_name().to_owned(),
        )
    };
    let node = |path: &LinkPath| {
        scenes
            .and_then(|scenes| path.node_name(scenes, link.scene().id()))
            .filter(|name| !name.is_empty())
            .map_or_else(|| path.to_string(), str::to_owned)
    };
    link.changes()
        .iter()
        .enumerate()
        .map(|(index, change)| ShownChange {
            what: match change {
                LinkChange::AddComponent { path, component } => {
                    format!(
                        "AddComponent {} [{}]",
                        node(path),
                        short(&component.type_name)
                    )
                }
                LinkChange::RemoveComponent { path, type_name } => {
                    format!("RemoveComponent {} [{}]", node(path), short(type_name))
                }
                LinkChange::RemoveNode { path } => format!("RemoveNode {}", node(path)),
            },
            outcome: match (state, link.outcomes().get(index)) {
                (SceneLinkState::Spawned, Some(ChangeOutcome::Unapplied(reason))) => {
                    Shown::Unapplied(reason.clone())
                }
                (SceneLinkState::Spawned, _) => Shown::Applied,
                _ => Shown::NotApplied(state_text(state)),
            },
        })
        .collect()
}

pub(crate) fn change_lines(
    link: &SceneLink,
    state: &SceneLinkState,
    types: &TypeRegistry,
    scenes: Option<&AssetStore<Scene>>,
) -> Vec<String> {
    shown_changes(link, state, types, scenes)
        .into_iter()
        .enumerate()
        .map(|(index, change)| match change.outcome {
            Shown::Applied => format!("{index}: {} — applied", change.what),
            Shown::Unapplied(reason) => format!("{index}: {} — unapplied: {reason}", change.what),
            Shown::NotApplied(state) => {
                format!("{index}: {} — not applied: link {state}", change.what)
            }
        })
        .collect()
}

fn rewritten_files<'a>(
    saved: impl Iterator<Item = &'a SceneSaved>,
    imported: impl Iterator<Item = &'a ImportFinished>,
) -> Vec<AssetId> {
    let saved = saved.flat_map(|saved| std::iter::once(&saved.asset).chain(&saved.written));
    let imported = imported
        .filter_map(|finished| finished.result.as_ref().ok())
        .flat_map(|source| &source.assets);
    let mut files: Vec<AssetId> = saved.chain(imported).map(AssetEntry::file).collect();
    files.sort_unstable();
    files.dedup();
    files
}

fn reload_rewritten_files(
    mut saved: EventReader<SceneSaved>,
    mut imported: EventReader<ImportFinished>,
    hosted: Query<&HostedApp>,
    parked: Query<&ParkedEditApp>,
    pending: Query<&PendingApp>,
) {
    let files = rewritten_files(saved.read(), imported.read());
    if files.is_empty() {
        return;
    }
    let apps = hosted
        .iter()
        .chain(parked.iter().map(|parked| &parked.0))
        .chain(pending.iter().filter_map(PendingApp::held));
    for app in apps.filter(|app| app.role() != HostRole::Game) {
        app.reload_files(&files);
    }
}
