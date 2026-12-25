//! Placing blockout shapes in the open scene: the `place_shape` MCP tool over the [`PlaceShape`] signal.
use concerto_app::{App, Plugin, schedule_groups::LateUpdate};
use concerto_ecs::{
    Component, Entity, Query, command::CommandQueue, component::name::Name,
    events::event_reader::EventReader, query::filter::With,
};
use concerto_mcp::{AppMcpExt, McpTool, Needs, PendingCall, ToolCalls, ToolError, ToolRegistry};
use glam::Vec3;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    entity_ids::{SceneEntities, resolve},
    hosted::{EditTarget, EditWorld, EditWorldSignals, Hosted, HostedEventsAppExt},
    inspector::WriteRefusal,
    tools::shapes::{BlockoutShape, PlaceShape, PlacedShape, ShapeCollider, ShapePlaced},
};

/// Places blockout shapes in the open scene: forwards [`ShapePlaced`] to the editor as a
/// [`Hosted`] event and, when the editor serves MCP, adds the `place_shape` tool.
pub struct ShapePlacementPlugin;

impl Plugin for ShapePlacementPlugin {
    fn build(&self, app: &mut App) {
        app.forward_hosted_event::<ShapePlaced>();
    }

    fn finish(&self, app: &mut App) {
        if app.get_resource::<ToolRegistry>().is_none() {
            return;
        }
        app.add_tool::<PlaceShapeArgs, _>(
            McpTool::new("place_shape").needs(Needs::Scene),
            place_shape,
        )
        .add_system(LateUpdate, answer_shapes);
    }
}

/// Places a greybox shape in the open scene, a built-in mesh sized in metres with its collider, selects it, and answers `placed <name> as entity <id> · <x> × <y> × <z> m · <collider>`, or `· no collider` and why. The entity's scale is its size, so give it no children. A cylinder is an unscaled entity that holds the collider, with a child named Mesh; move the entity, not the child.
#[derive(Deserialize, JsonSchema)]
pub struct PlaceShapeArgs {
    /// The shape: box, plane, ramp or cylinder.
    pub shape: BlockoutShape,
    /// [x, y, z] in metres. box: width, height, depth. plane: width, ignored, depth, a floor 0.1 m thick whose top is at position. ramp: width, rise, run, a slab 0.1 m thick whose top climbs from position's height by the rise over the run, toward -Z before the yaw. cylinder: diameter, height, diameter.
    pub size: [f32; 3],
    /// The bottom centre of the shape, [x, y, z] in world space.
    pub position: [f32; 3],
    /// Radians around world up, as set_camera reads it: a positive yaw turns left. 0 without one.
    pub yaw: Option<f32>,
    /// The entity's name; the shape's, such as Box, without one.
    pub name: Option<String>,
    /// The parent, a group such as 42v3, as scene_tree shows it; the scene root without one.
    pub parent: Option<String>,
    /// false places the shape with no collider; true without one.
    pub collider: Option<bool>,
}

#[derive(Component)]
struct PlacingShape {
    document: Entity,
    request: PlaceShape,
}

fn place_shape(
    mut calls: ToolCalls<PlaceShapeArgs>,
    entities: EditWorld<SceneEntities>,
    targets: Query<Entity, With<EditTarget>>,
    mut scene: EditWorldSignals,
    mut cmd: CommandQueue,
) {
    let Some(document) = targets.iter().next() else {
        return;
    };
    for (arguments, reply) in calls.read() {
        let parent = match arguments.parent.as_deref().map(|id| resolve(id, &entities)) {
            Some(Ok(parent)) => Some(parent),
            Some(Err(error)) => {
                reply.err(error);
                continue;
            }
            None => None,
        };
        let request = PlaceShape {
            shape: arguments.shape,
            size: Vec3::from_array(arguments.size),
            position: Vec3::from_array(arguments.position),
            yaw: arguments.yaw.unwrap_or(0.0),
            name: arguments.name.clone(),
            parent,
            collider: arguments.collider.unwrap_or(true),
        };
        if let Err(reason) = request.parts() {
            reply.err(ToolError::new("invalid_arguments", reason));
            continue;
        }
        scene.trigger(request.clone());
        cmd.spawn((
            PendingCall::new(reply, "the shape to be placed"),
            PlacingShape { document, request },
        ));
    }
}

impl PlacedShape {
    fn answer(&self, name: &str) -> String {
        let [x, y, z] = self.size.to_array();
        let collider = match self.collider {
            ShapeCollider::Added(collider) => collider.to_owned(),
            ShapeCollider::NotAsked => "no collider".to_owned(),
            ShapeCollider::Unregistered(collider) => {
                format!("no collider: the scene's App has not registered {collider}")
            }
        };
        format!(
            "placed {name} as entity {} · {x} × {y} × {z} m · {collider}",
            self.entity.to_id_string()
        )
    }
}

fn answer_shapes(
    mut placed: EventReader<Hosted<ShapePlaced>>,
    waiting: Query<(Entity, &PendingCall, &PlacingShape)>,
    names: EditWorld<Query<&Name>>,
    mut cmd: CommandQueue,
) {
    for Hosted { document, event } in placed.read() {
        for (call, pending, placing) in waiting.iter() {
            if placing.document != *document || placing.request != event.request {
                continue;
            }
            match &event.result {
                Ok(shape) => pending
                    .reply
                    .ok(shape.answer(names.get_entity(shape.entity).map_or("it", Name::as_str))),
                Err(reason) => pending.reply.err(WriteRefusal::refused(reason).into()),
            }
            cmd.despawn(call);
        }
    }
}
