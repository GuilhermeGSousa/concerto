//! The one thing every panel agrees on.
use concerto_app::{App, edit_time::AtEditTime};
use concerto_ecs::{
    Query, ResMut,
    entity::Entity,
    resource::Resource,
    signal::{On, Signal},
};
use concerto_scene::link::LinkedNode;

use crate::tools::links::OpenLinks;

/// The entity selected in the edit target's world, which the hierarchy, the inspector and the
/// viewport all show.
#[derive(Resource, Default)]
pub struct Selection {
    current: Option<Entity>,
}

impl Selection {
    /// The selected entity, or `None` when nothing is selected.
    pub fn entity(&self) -> Option<Entity> {
        self.current
    }

    pub(crate) fn set(&mut self, entity: Option<Entity>) {
        self.current = entity;
    }
}

/// Selects one entity of the scene, or nothing.
pub struct Select(pub Option<Entity>);

impl Signal for Select {}

pub(crate) fn select(
    on: On<Select>,
    mut selection: ResMut<Selection>,
    open: Option<ResMut<OpenLinks>>,
    nodes: Query<&LinkedNode>,
) {
    if let (Some(entity), Some(mut open)) = (on.signal().0, open)
        && open.selected_for(entity, |entity| nodes.get_entity(entity)) != entity
    {
        open.open_above(entity, |entity| nodes.get_entity(entity));
    }
    if selection.entity() != on.signal().0 {
        selection.set(on.signal().0);
    }
}

pub(crate) fn build(app: &mut App) {
    app.insert_resource(Selection::default())
        .add_listener(select.at_edit_time());
}
