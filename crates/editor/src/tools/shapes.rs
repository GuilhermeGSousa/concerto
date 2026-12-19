//! Placing a blockout shape in the open scene: a built-in mesh sized by its transform, with its collider.
use std::any::Any;

use anyhow::Context;
use concerto_app::{App, edit_time::AtEditTime};
use concerto_ecs::{
    Entity, World,
    component::name::Name,
    events::Event,
    reflect::{AppTypeRegistry, ReflectComponent},
    signal::{On, Signal},
};
use concerto_foundation::transform::Transform;
use concerto_mesh::MeshComponent;
use concerto_reflect::{PropertyPath, Reflect, ReflectDefault};
use concerto_render::{Shapes, components::render_entity::SyncWithRenderWorld};
use concerto_scene::node_id::{NodeId, SceneNodeId};
use glam::{Mat4, Quat, Vec3};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::tools::{
    entity_ops::new_parent,
    placement::world_matrix,
    scene::{RevealEntity, SceneRoot, SceneStatus, report_edit, write},
    selection::Select,
};

const THICKNESS: f32 = 0.1;
const NO_SCENE: &str = "stop the game and open a scene to place shapes";
const NO_MESHES: &str = "the scene's App has no built-in meshes; its recipe needs ShapesPlugin, which DefaultPlugins brings";

/// A greybox shape that [`PlaceShape`] builds from a built-in mesh, and how it reads a size.
#[derive(Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BlockoutShape {
    /// A box: width, height, depth.
    Box,
    /// A floor 0.1 m thick whose top is at the position: width, ignored, depth.
    Plane,
    /// A slab 0.1 m thick whose top climbs from the position's height along the shape's forward, -Z before the yaw: width, rise, run.
    Ramp,
    /// An upright cylinder: diameter, height, and the diameter again.
    Cylinder,
}

impl BlockoutShape {
    /// The name a placed shape takes when its [`PlaceShape`] gives none.
    pub fn name(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Plane => "Plane",
            Self::Ramp => "Ramp",
            Self::Cylinder => "Cylinder",
        }
    }
}

/// Places a blockout shape in the open scene as a new entity under `parent`, or under the scene root.
///
/// Trigger it; [`ShapePlaced`] says how it ended. The entity holds a built-in mesh scaled to the
/// shape's size, so it is not a parent for other entities. A cylinder is two entities: the one
/// placed, unscaled at the cylinder's middle with the collider, and a child that holds the mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceShape {
    /// The shape to build.
    pub shape: BlockoutShape,
    /// The shape's size in metres, read as its [`BlockoutShape`] says.
    pub size: Vec3,
    /// The bottom centre of the shape, in world space.
    pub position: Vec3,
    /// The turn about world up in radians, as `FlyCamera::yaw` reads it: positive turns left.
    pub yaw: f32,
    /// The entity's name, or `None` for [`BlockoutShape::name`].
    pub name: Option<String>,
    /// The new entity's parent, or `None` for the scene root.
    pub parent: Option<Entity>,
    /// Whether the shape gets its collider.
    pub collider: bool,
}

impl Signal for PlaceShape {}

impl PlaceShape {
    /// A `shape` of `size` whose bottom centre is at `position`: unturned, named after the shape,
    /// under the scene root, with its collider.
    pub fn new(shape: BlockoutShape, size: Vec3, position: Vec3) -> Self {
        Self {
            shape,
            size,
            position,
            yaw: 0.0,
            name: None,
            parent: None,
            collider: true,
        }
    }

    /// Turns the shape by `yaw` radians about world up.
    pub fn with_yaw(mut self, yaw: f32) -> Self {
        self.yaw = yaw;
        self
    }

    /// Names the entity `name`.
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Places the shape under `parent`.
    pub fn with_parent(mut self, parent: Entity) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Sets whether the shape gets its collider.
    pub fn with_collider(mut self, collider: bool) -> Self {
        self.collider = collider;
        self
    }

    pub(crate) fn parts(&self) -> Result<Parts, String> {
        let size = match self.shape {
            BlockoutShape::Plane => self.size.with_y(THICKNESS),
            _ => self.size,
        };
        if !(size.is_finite() && size.cmpgt(Vec3::ZERO).all()) {
            return Err(
                "size needs three positive numbers, [x, y, z] in metres; only a plane ignores y."
                    .into(),
            );
        }
        if !(self.position.is_finite() && self.yaw.is_finite()) {
            return Err(
                "position needs three finite numbers, [x, y, z] in world space, and yaw a finite number of radians."
                    .into(),
            );
        }
        let half = size / 2.0;
        let upright = Parts {
            origin: Vec3::Y * half.y,
            pitch: 0.0,
            scale: size,
            mesh_on_child: false,
            collider: Collider::Box {
                half_extents: Vec3::splat(0.5),
            },
            size,
        };
        Ok(match self.shape {
            BlockoutShape::Box => upright,
            BlockoutShape::Plane => Parts {
                origin: Vec3::NEG_Y * half.y,
                ..upright
            },
            BlockoutShape::Ramp => {
                let pitch = size.y.atan2(size.z);
                let normal = Quat::from_rotation_x(pitch) * Vec3::Y;
                Parts {
                    origin: Vec3::Y * half.y - normal * (THICKNESS / 2.0),
                    pitch,
                    scale: Vec3::new(size.x, THICKNESS, size.y.hypot(size.z)),
                    ..upright
                }
            }
            BlockoutShape::Cylinder if size.x != size.z => {
                return Err(
                    "a cylinder's size is [diameter, height, diameter]; x and z must be equal."
                        .into(),
                );
            }
            BlockoutShape::Cylinder => Parts {
                mesh_on_child: true,
                collider: if size.x > size.y {
                    Collider::Box { half_extents: half }
                } else {
                    Collider::Capsule {
                        radius: half.x,
                        half_height: half.y - half.x,
                    }
                },
                ..upright
            },
        })
    }

    fn place(&self, world: &mut World) -> anyhow::Result<PlacedShape> {
        let root = world
            .query::<(Entity, &SceneRoot), ()>()
            .iter(world)
            .map(|(root, _)| root)
            .next()
            .context(NO_SCENE)?;
        let parts = self.parts().map_err(anyhow::Error::msg)?;
        let meshes = world.get_resource::<Shapes>().context(NO_MESHES)?;
        let mesh = match self.shape {
            BlockoutShape::Cylinder => meshes.cylinder.clone(),
            _ => meshes.cube.clone(),
        };
        let parent = match self.parent {
            Some(parent) => {
                new_parent(world, Some(parent))?;
                parent
            }
            None => root,
        };
        let placed =
            Mat4::from_rotation_translation(Quat::from_rotation_y(self.yaw), self.position)
                * Mat4::from_rotation_translation(Quat::from_rotation_x(parts.pitch), parts.origin);
        let above = world_matrix(world, parent);
        let local = if above.determinant().abs() < 1e-12 {
            placed
        } else {
            above.inverse() * placed
        };
        let (scale, rotation, translation) = local.to_scale_rotation_translation();
        let own = if parts.mesh_on_child {
            scale
        } else {
            scale * parts.scale
        };
        let name = self.name.as_deref().unwrap_or(self.shape.name());
        let entity = world.spawn((
            Name::new(name),
            Transform::from_translation_rotation_scale(translation, rotation, own),
            SyncWithRenderWorld,
            SceneNodeId(NodeId::fresh()),
        ));
        world.entity_mut(parent).add_child(entity);
        let holder = if parts.mesh_on_child {
            let child = world.spawn((
                Name::new("Mesh"),
                Transform::from_scale(parts.scale),
                SyncWithRenderWorld,
                SceneNodeId(NodeId::fresh()),
            ));
            world.entity_mut(entity).add_child(child);
            child
        } else {
            entity
        };
        world.insert(MeshComponent { handle: mesh }, holder);
        let collider = if !self.collider {
            ShapeCollider::NotAsked
        } else if parts.collider.add_to(world, entity) {
            ShapeCollider::Added(parts.collider.name())
        } else {
            ShapeCollider::Unregistered(parts.collider.name())
        };
        Ok(PlacedShape {
            entity,
            size: parts.size,
            collider,
        })
    }
}

/// How one [`PlaceShape`] ended: what it made, or the status text saying why it made nothing.
#[derive(Event, Clone, Debug, PartialEq)]
pub struct ShapePlaced {
    /// The placement that was asked for.
    pub request: PlaceShape,
    /// What was placed, or the status text saying why nothing was.
    pub result: Result<PlacedShape, String>,
}

/// The shape one [`PlaceShape`] made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedShape {
    /// The new entity; a cylinder's holds the collider, and its child holds the mesh.
    pub entity: Entity,
    /// The size the shape takes, in metres; a plane's height is its thickness.
    pub size: Vec3,
    /// The collider the entity got.
    pub collider: ShapeCollider,
}

/// The collider a placed shape got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeCollider {
    /// The collider component of this short name was added.
    Added(&'static str),
    /// The [`PlaceShape`] asked for none.
    NotAsked,
    /// None was added: the scene's `App` has not registered exactly one component of this short
    /// name with a default and the fields the shape sets.
    Unregistered(&'static str),
}

pub(crate) struct Parts {
    origin: Vec3,
    pitch: f32,
    scale: Vec3,
    mesh_on_child: bool,
    collider: Collider,
    size: Vec3,
}

#[derive(Clone, Copy)]
enum Collider {
    Box { half_extents: Vec3 },
    Capsule { radius: f32, half_height: f32 },
}

struct Registered {
    component: ReflectComponent,
    value: Box<dyn Reflect>,
}

impl Collider {
    fn name(self) -> &'static str {
        match self {
            Self::Box { .. } => "BoxCollider",
            Self::Capsule { .. } => "CapsuleCollider",
        }
    }

    fn add_to(self, world: &mut World, entity: Entity) -> bool {
        let Some(registry) = world.get_resource::<AppTypeRegistry>().cloned() else {
            return false;
        };
        let named: Vec<Registered> = registry
            .read()
            .iter()
            .filter(|registration| registration.short_name() == self.name())
            .filter_map(|registration| {
                Some(Registered {
                    component: *registration.data::<ReflectComponent>()?,
                    value: registration.data::<ReflectDefault>()?.default(),
                })
            })
            .collect();
        let Ok(
            [
                Registered {
                    component,
                    mut value,
                },
            ],
        ) = <[Registered; 1]>::try_from(named)
        else {
            return false;
        };
        let filled = match self {
            Self::Box { half_extents } => set(&mut *value, "half_extents", half_extents),
            Self::Capsule {
                radius,
                half_height,
            } => set(&mut *value, "radius", radius) && set(&mut *value, "half_height", half_height),
        };
        filled && (component.insert_boxed)(world, entity, value)
    }
}

fn set<T: Any + Copy>(owner: &mut dyn Reflect, field: &'static str, value: T) -> bool {
    let mut written = false;
    let _ = PropertyPath::new([field]).access_mut(owner, &mut |slot| {
        if let Some(slot) = (slot as &mut dyn Any).downcast_mut::<T>() {
            *slot = value;
            written = true;
        }
    });
    written
}

pub(crate) fn place_shape(on: On<PlaceShape>, world: &mut World) {
    let request = on.signal();
    let result = request.place(world).map_err(|error| format!("{error:#}"));
    match &result {
        Ok(placed) => {
            world.trigger(Select(Some(placed.entity)));
            write(world, RevealEntity(placed.entity));
            report_edit(world);
        }
        Err(error) => write(world, SceneStatus(error.clone())),
    }
    write(
        world,
        ShapePlaced {
            request: request.clone(),
            result,
        },
    );
}

pub(crate) fn build(app: &mut App) {
    app.register_event::<ShapePlaced>()
        .add_listener(place_shape.at_edit_time());
}
