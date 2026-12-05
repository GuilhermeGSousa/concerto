//! Scene links in the edit `App`: which edits a linked node refuses, and the changes edits record on their link.
use std::any::TypeId;

use anyhow::{Context, bail};
use concerto_app::{App, edit_time::AtEditTime, schedule_groups::Update};
use concerto_ecs::{
    Changed, Entity, Or, Query, ResMut, Resource, With, World,
    command::CommandQueue,
    component::{name::Name, removed::RemovedComponents},
    entity::{
        EntityHashSet,
        hierarchy::{ChildOf, Children},
    },
    events::{Event, event_reader::EventReader},
    reflect::{AppTypeRegistry, ReflectSceneComponent, SceneCapture},
    signal::{On, Signal},
};
use concerto_reflect::TypeRegistry;
use concerto_scene::{
    link::{
        LinkParent, LinkedNode, OwnedPath, SceneLink, SceneLinkState, scene_address, shown_name,
    },
    scene::{LinkChange, SerializedComponent},
};
use log::warn;

use crate::tools::{
    edits::{ComponentEdit, ComponentEdited},
    entity_ops::{EntityEdit, EntityEdited, in_open_scene, scene_member, scene_member_by},
    scene::{SceneRoot, SceneStatus, report_edit, write},
};

/// Removes the change at `index` from a link's own changes, and spawns the link again without it.
///
/// Trigger it in the edit `App`.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoveLinkChange {
    /// The entity that carries the `SceneLink`.
    pub link: Entity,
    /// The change's index among the link's own changes, from 0.
    pub index: usize,
}

impl Signal for RemoveLinkChange {}

/// What one `RemoveLinkChange` did, or the status text saying why it was refused.
#[derive(Event, Clone)]
pub struct LinkChangeRemoved {
    /// The removal that was asked for.
    pub request: RemoveLinkChange,
    /// `Ok` when the change was removed, or the status text saying why it was refused.
    pub result: Result<(), String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkedEdit {
    Rename,
    Duplicate,
    SetOwnComponent(TypeId),
    ChangeLink,
}

fn linked_in_open_scene_with<'a>(
    entity: Entity,
    node: impl Fn(Entity) -> Option<&'a LinkedNode>,
    member: impl FnOnce(Entity) -> anyhow::Result<bool>,
) -> Option<OwnedPath> {
    let owned = OwnedPath::of_by(entity, node)?;
    member(owned.link).ok()?;
    Some(owned)
}

pub(crate) fn linked_in_open_scene_by(
    entity: Entity,
    nodes: &Query<&LinkedNode>,
    members: &Query<(Option<&ChildOf>, Option<&SceneRoot>)>,
) -> Option<OwnedPath> {
    linked_in_open_scene_with(
        entity,
        |entity| nodes.get_entity(entity),
        |link| {
            scene_member_by(link, |entity| {
                members
                    .get_entity(entity)
                    .map(|(parent, root)| (root.is_some(), parent.map(ChildOf::parent)))
            })
        },
    )
}

pub(crate) fn added_component(
    link: &SceneLink,
    owned: &OwnedPath,
    component: TypeId,
    types: &TypeRegistry,
) -> Option<usize> {
    link.changes().iter().position(|change| {
        matches!(change, LinkChange::AddComponent { path, component: added }
            if *path == owned.path
                && types.get_by_name(&added.type_name).map(|registration| registration.type_id())
                    == Some(component))
    })
}

/// Opens or closes the listing of a link's linked nodes in the hierarchy.
///
/// Trigger it in the edit `App`. A link that holds an entity of the user's own stays open.
#[derive(Clone, Debug, PartialEq)]
pub struct ShowLinkedNodes {
    /// The entity that carries the `SceneLink`.
    pub link: Entity,
    /// Whether the link's linked nodes are listed.
    pub shown: bool,
}

impl Signal for ShowLinkedNodes {}

/// Which links list their linked nodes: the ones the user opened, and the ones holding an entity of the user's own.
#[derive(Resource, Default, Clone, PartialEq, Debug)]
pub struct OpenLinks {
    pub(crate) shown: EntityHashSet,
    pub(crate) holding: EntityHashSet,
}

impl OpenLinks {
    /// Whether `link` lists its linked nodes.
    pub fn is_open(&self, link: Entity) -> bool {
        self.is_user_opened(link) || self.is_held_open(link)
    }

    /// Whether the user opened `link`.
    pub fn is_user_opened(&self, link: Entity) -> bool {
        self.shown.contains(&link)
    }

    /// Whether `link` is open because an entity of the user's own sits under one of its nodes.
    pub fn is_held_open(&self, link: Entity) -> bool {
        self.holding.contains(&link)
    }

    pub(crate) fn selected_for<'a>(
        &self,
        hit: Entity,
        node: impl Fn(Entity) -> Option<&'a LinkedNode>,
    ) -> Entity {
        let mut selected = hit;
        let mut current = hit;
        while let Some(linked) = node(current) {
            if !self.is_open(linked.link) {
                selected = linked.link;
            }
            current = linked.link;
        }
        selected
    }

    pub(crate) fn open_above<'a>(
        &mut self,
        entity: Entity,
        node: impl Fn(Entity) -> Option<&'a LinkedNode>,
    ) {
        let mut current = entity;
        while let Some(linked) = node(current) {
            if !self.is_open(linked.link) {
                self.shown.insert(linked.link);
            }
            current = linked.link;
        }
    }
}

pub(crate) fn build_tools(app: &mut App) {
    app.register_event::<LinkChangeRemoved>()
        .insert_resource(OpenLinks::default())
        .add_listener(record_link_edits.at_edit_time())
        .add_listener(remove_link_change.at_edit_time())
        .add_listener(show_linked_nodes.at_edit_time())
        .add_system(Update, note_link_edits.at_edit_time())
        .add_system(Update, hold_links_with_own_entities.at_edit_time());
}

fn show_linked_nodes(on: On<ShowLinkedNodes>, mut open: ResMut<OpenLinks>) {
    let ShowLinkedNodes { link, shown } = *on.signal();
    if shown != open.is_user_opened(link) {
        if shown {
            open.shown.insert(link);
        } else {
            open.shown.remove(&link);
        }
    }
}

fn hold_links_with_own_entities(
    nodes: Query<&LinkedNode>,
    holders: Query<(&LinkedNode, &Children)>,
    links: Query<Entity, With<SceneLink>>,
    changed: Query<Entity, Or<(Changed<LinkedNode>, Changed<SceneLink>, Changed<Children>)>>,
    mut removed: RemovedComponents<Children>,
    open: Option<ResMut<OpenLinks>>,
) {
    let Some(mut open) = open else {
        return;
    };
    let removed = removed.read().count() > 0;
    if !removed && changed.iter().next().is_none() {
        return;
    }
    let mut holding = EntityHashSet::default();
    for (node, children) in holders.iter() {
        if children
            .iter()
            .any(|child| nodes.get_entity(*child).is_none())
        {
            let mut link = node.link;
            holding.insert(link);
            while let Some(outer) = nodes.get_entity(link) {
                link = outer.link;
                holding.insert(link);
            }
        }
    }
    let shown: EntityHashSet = open
        .shown
        .iter()
        .copied()
        .filter(|link| links.get_entity(*link).is_some())
        .collect();
    if open.holding != holding || open.shown != shown {
        open.holding = holding;
        open.shown = shown;
    }
}

pub(crate) fn refusal(world: &World, entity: Entity, edit: LinkedEdit) -> Option<String> {
    let owned = linked_in_open_scene(world, entity)?;
    if let LinkedEdit::SetOwnComponent(component) = edit
        && own_addition(world, &owned, component).is_some()
    {
        return None;
    }
    let link = world.get_component_for_entity::<SceneLink>(owned.link)?;
    let scene = scene_address(world, link.scene().id());
    Some(format!(
        "{} is a linked node of {scene}; add a component to it, or edit {scene}",
        shown_name(entity, world.get_component_for_entity::<Name>(entity))
    ))
}

fn linked_in_open_scene(world: &World, entity: Entity) -> Option<OwnedPath> {
    linked_in_open_scene_with(
        entity,
        |entity| world.get_component_for_entity::<LinkedNode>(entity),
        |link| scene_member(world, link),
    )
}

fn own_addition(world: &World, owned: &OwnedPath, component: TypeId) -> Option<usize> {
    let link = world.get_component_for_entity::<SceneLink>(owned.link)?;
    let types = world.get_resource::<AppTypeRegistry>()?.read();
    added_component(link, owned, component, &types)
}

fn push_change(world: &mut World, link: Entity, change: LinkChange) {
    if let Some(link) = world.get_component_for_entity_mut::<SceneLink>(link) {
        link.push_change(change);
    }
}

pub(crate) fn record_removal(world: &mut World, entity: Entity) {
    if let Some(owned) = linked_in_open_scene(world, entity) {
        push_change(
            world,
            owned.link,
            LinkChange::RemoveNode { path: owned.path },
        );
    }
}

enum LinkEdit {
    Added { entity: Entity, component: TypeId },
    Removed { entity: Entity, component: TypeId },
    Created { entity: Entity, parent: Entity },
}

struct RecordLinkEdits(Vec<LinkEdit>);

impl Signal for RecordLinkEdits {}

fn note_link_edits(
    mut components: EventReader<ComponentEdited>,
    mut entities: EventReader<EntityEdited>,
    linked: Query<&LinkedNode>,
    mut cmd: CommandQueue,
) {
    let is_linked = |entity: Entity| linked.get_entity(entity).is_some();
    let mut edits: Vec<LinkEdit> = components
        .read()
        .filter(|edited| edited.result.is_ok())
        .filter_map(|edited| match edited.edit {
            ComponentEdit::Add { entity, component } if is_linked(entity) => {
                Some(LinkEdit::Added { entity, component })
            }
            ComponentEdit::Remove { entity, component } if is_linked(entity) => {
                Some(LinkEdit::Removed { entity, component })
            }
            _ => None,
        })
        .collect();
    edits.extend(
        entities
            .read()
            .filter_map(|edited| match (&edited.edit, &edited.result) {
                (
                    EntityEdit::Create {
                        parent: Some(parent),
                    },
                    Ok(Some(entity)),
                ) if is_linked(*parent) => Some(LinkEdit::Created {
                    entity: *entity,
                    parent: *parent,
                }),
                _ => None,
            }),
    );
    if !edits.is_empty() {
        cmd.trigger(RecordLinkEdits(edits));
    }
}

fn record_link_edits(on: On<RecordLinkEdits>, world: &mut World) {
    for edit in &on.signal().0 {
        match *edit {
            LinkEdit::Added { entity, component } => record_added(world, entity, component),
            LinkEdit::Removed { entity, component } => record_removed(world, entity, component),
            LinkEdit::Created { entity, parent } => {
                if let Some(owned) = linked_in_open_scene(world, parent)
                    && world.entity_is_valid(entity)
                {
                    world.insert(LinkParent { path: owned.path }, entity);
                }
            }
        }
    }
}

fn record_added(world: &mut World, entity: Entity, component: TypeId) {
    let Some(owned) = linked_in_open_scene(world, entity) else {
        return;
    };
    let Some(registration) = world
        .get_resource::<AppTypeRegistry>()
        .and_then(|registry| registry.read().get(component))
    else {
        return;
    };
    let captured = registration
        .data::<ReflectSceneComponent>()
        .and_then(|scene| (scene.capture)(world, entity, &mut SceneCapture::default()));
    match captured {
        Some(Ok(value)) => push_change(
            world,
            owned.link,
            LinkChange::AddComponent {
                path: owned.path,
                component: SerializedComponent {
                    type_name: registration.type_path().to_owned(),
                    value,
                },
            },
        ),
        _ => warn!(
            "{} added to {} cannot be written to a scene, so its link does not keep it",
            registration.short_name(),
            shown_name(entity, world.get_component_for_entity::<Name>(entity))
        ),
    }
}

fn record_removed(world: &mut World, entity: Entity, component: TypeId) {
    let Some(owned) = linked_in_open_scene(world, entity) else {
        return;
    };
    if let Some(index) = own_addition(world, &owned, component) {
        if let Some(link) = world.get_component_for_entity_mut::<SceneLink>(owned.link) {
            link.remove_change(index);
        }
        return;
    }
    let Some(type_name) = world
        .get_resource::<AppTypeRegistry>()
        .and_then(|registry| registry.read().get(component))
        .map(|registration| registration.type_path().to_owned())
    else {
        return;
    };
    push_change(
        world,
        owned.link,
        LinkChange::RemoveComponent {
            path: owned.path,
            type_name,
        },
    );
}

fn remove_link_change(on: On<RemoveLinkChange>, world: &mut World) {
    let request = on.signal().clone();
    let result = remove_change(world, &request).map_err(|error| {
        let status = format!("Remove change failed: {error:#}");
        write(world, SceneStatus(status.clone()));
        status
    });
    if result.is_ok() {
        report_edit(world);
    }
    write(world, LinkChangeRemoved { request, result });
}

fn remove_change(world: &mut World, request: &RemoveLinkChange) -> anyhow::Result<()> {
    if !world.entity_is_valid(request.link) {
        bail!("the entity no longer exists");
    }
    in_open_scene(world, request.link)?;
    if let Some(reason) = refusal(world, request.link, LinkedEdit::ChangeLink) {
        bail!(reason);
    }
    let name = shown_name(
        request.link,
        world.get_component_for_entity::<Name>(request.link),
    );
    let link = world
        .get_component_for_entity_mut::<SceneLink>(request.link)
        .with_context(|| format!("{name} is not a link; scene_tree marks links with [link → …]"))?;
    let count = link.changes().len();
    if link.remove_change(request.index).is_none() {
        match count {
            0 => bail!("{name} has no changes"),
            1 => bail!(
                "{name} has only change 0; there is no change {}",
                request.index
            ),
            _ => bail!(
                "{name} has changes 0–{}; there is no change {}",
                count - 1,
                request.index
            ),
        }
    }
    world.insert(SceneLinkState::Waiting, request.link);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{
        scene::testing::tools_app,
        selection::{Select, Selection},
    };
    use concerto_ecs::entity::{EntityHashMap, EntityHashSet, hierarchy::Children};
    use concerto_foundation::assets::{AssetId, handle::AssetHandle};
    use concerto_scene::node_id::NodeId;

    struct Pick {
        hit: usize,
        open: Vec<usize>,
        selected: usize,
    }

    #[test]
    fn selected_for_answers_the_outermost_closed_link() {
        let mut world = World::new();
        let entities: Vec<Entity> = (0..6).map(|_| world.spawn(())).collect();
        let node = |link: usize| LinkedNode {
            link: entities[link],
            node: NodeId(1),
        };
        let nodes: EntityHashMap<LinkedNode> = [(2, node(1)), (4, node(3)), (5, node(4))]
            .into_iter()
            .map(|(index, linked)| (entities[index], linked))
            .collect();
        let picks = [
            Pick {
                hit: 0,
                open: vec![],
                selected: 0,
            },
            Pick {
                hit: 2,
                open: vec![],
                selected: 1,
            },
            Pick {
                hit: 2,
                open: vec![1],
                selected: 2,
            },
            Pick {
                hit: 5,
                open: vec![3],
                selected: 4,
            },
            Pick {
                hit: 5,
                open: vec![4],
                selected: 3,
            },
            Pick {
                hit: 5,
                open: vec![],
                selected: 3,
            },
            Pick {
                hit: 5,
                open: vec![3, 4],
                selected: 5,
            },
        ];
        for pick in picks {
            let open = OpenLinks {
                shown: pick.open.iter().map(|index| entities[*index]).collect(),
                holding: EntityHashSet::default(),
            };
            assert_eq!(
                open.selected_for(entities[pick.hit], |entity| nodes.get(&entity)),
                entities[pick.selected],
                "hit {} with {:?} open",
                pick.hit,
                pick.open
            );
        }
    }

    #[test]
    fn a_link_is_open_when_shown_or_holding_an_entity_of_the_user_and_selecting_into_it_opens_it() {
        let mut app = tools_app();
        let world = app.main_mut().world_mut();
        world.register_component::<ChildOf>();
        world.register_component::<Children>();
        let link = world.spawn(SceneLink::new(AssetHandle::weak(AssetId::new())));
        let node = world.spawn(LinkedNode {
            link,
            node: NodeId(1),
        });
        world.entity_mut(link).add_child(node);
        let open = |app: &App, link| app.get_resource::<OpenLinks>().unwrap().is_open(link);

        app.main_mut()
            .world_mut()
            .trigger(ShowLinkedNodes { link, shown: true });
        assert!(open(&app, link));
        app.main_mut()
            .world_mut()
            .trigger(ShowLinkedNodes { link, shown: false });
        assert!(!open(&app, link));

        let world = app.main_mut().world_mut();
        let own = world.spawn(());
        world.entity_mut(node).add_child(own);
        app.update();
        let links = app.get_resource::<OpenLinks>().unwrap();
        assert!(links.is_held_open(link) && !links.is_user_opened(link));
        app.main_mut().world_mut().despawn(own);
        app.update();
        assert!(!open(&app, link));

        app.main_mut().world_mut().trigger(Select(Some(node)));
        assert!(open(&app, link));
        assert_eq!(
            app.get_resource::<Selection>().unwrap().entity(),
            Some(node)
        );

        app.main_mut().world_mut().despawn(link);
        app.update();
        assert!(
            !app.get_resource::<OpenLinks>()
                .unwrap()
                .is_user_opened(link)
        );
    }
}
