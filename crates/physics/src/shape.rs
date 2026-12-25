use std::collections::{hash_map::Entry, HashMap};

use concerto_ecs::{
    events::event_reader::EventReader,
    reflect::{ReflectComponent, ReflectSceneComponent},
    CommandQueue, Component, Entity, Query, Res, ResMut, Resource, With, Without,
};
use concerto_foundation::assets::{
    asset_store::AssetStore,
    handle::{AssetHandle, AssetLifetimeEvent},
    AssetId,
};
use concerto_mesh::{Mesh, MeshComponent};
use concerto_reflect::{Reflect, ReflectDefault};
use glam::Vec3;
use log::warn;

use crate::{
    aabb::Aabb,
    backend::{MeshShapeCreationError, PhysicsBackend},
    collider::{BoxCollider, CapsuleCollider, Collider, SphereCollider},
    ActiveBackend,
};

/// What a collision shape is, as plain data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeKind {
    /// A sphere centred on the origin.
    Sphere {
        /// The radius in metres.
        radius: f32,
    },
    /// A box centred on the origin.
    Cuboid {
        /// Half the box's size along each local axis, in metres.
        half_extents: Vec3,
    },
    /// A capsule along the local Y axis.
    Capsule {
        /// Half the length of the cylinder between the end caps, in metres.
        half_height: f32,
        /// The radius of the cylinder and its caps, in metres.
        radius: f32,
    },
    /// A triangle mesh; its bounds are the shape's `local_aabb`.
    Mesh,
}

impl ShapeKind {
    /// The scale a body of this shape takes from an entity whose scale is `scale`.
    ///
    /// A box or a mesh keeps `scale`. A sphere or a capsule cannot be scaled differently on each
    /// axis, so it takes the largest absolute component of `scale` on every axis.
    ///
    /// # Examples
    ///
    /// ```
    /// use concerto_physics::shape::ShapeKind;
    /// use glam::Vec3;
    ///
    /// let scale = Vec3::new(1.0, -2.0, 0.5);
    /// let sphere = ShapeKind::Sphere { radius: 0.5 };
    /// let cuboid = ShapeKind::Cuboid {
    ///     half_extents: Vec3::splat(0.5),
    /// };
    /// assert_eq!(sphere.body_scale(scale), Vec3::splat(2.0));
    /// assert_eq!(cuboid.body_scale(scale), scale);
    /// ```
    pub fn body_scale(&self, scale: Vec3) -> Vec3 {
        match self {
            Self::Sphere { .. } | Self::Capsule { .. } => Vec3::splat(scale.abs().max_element()),
            Self::Cuboid { .. } | Self::Mesh => scale,
        }
    }
}

/// A collision shape built by the active backend, together with what it is as plain data.
pub struct PhysicsShape(
    pub(crate) <ActiveBackend as PhysicsBackend>::ShapeHandle,
    ShapeKind,
);

impl PhysicsShape {
    /// A triangle mesh shape built from the positions and indices of `mesh`.
    ///
    /// # Errors
    ///
    /// Returns [`MeshShapeCreationError`] when the active backend cannot build a triangle mesh
    /// shape from `mesh`.
    pub fn from_mesh(mesh: &Mesh) -> Result<Self, MeshShapeCreationError> {
        Ok(Self(
            ActiveBackend::create_shape_from_mesh(mesh)?,
            ShapeKind::Mesh,
        ))
    }

    /// Creates a sphere of `radius` metres centred on the origin.
    pub fn create_sphere_shape(radius: f32) -> Self {
        Self(
            ActiveBackend::create_sphere_shape(radius),
            ShapeKind::Sphere { radius },
        )
    }

    /// Creates a box centred on the origin from its half extents along x, y and z, in metres.
    pub fn create_cuboid_shape(width: f32, height: f32, length: f32) -> Self {
        Self(
            ActiveBackend::create_cuboid_shape(width, height, length),
            ShapeKind::Cuboid {
                half_extents: Vec3::new(width, height, length),
            },
        )
    }

    /// Creates a capsule along the local y axis: a cylinder of `half_height` above and below the
    /// origin, capped by hemispheres of `radius`, in metres.
    pub fn create_capsule_shape(half_height: f32, radius: f32) -> Self {
        Self(
            ActiveBackend::create_capsule_shape(half_height, radius),
            ShapeKind::Capsule {
                half_height,
                radius,
            },
        )
    }

    /// What the shape is, for drawing it.
    pub fn kind(&self) -> ShapeKind {
        self.1
    }

    /// The shape's axis-aligned bounds (min, max) in its own local space,
    /// before any body pose or scale.
    pub fn local_aabb(&self) -> Aabb {
        <ActiveBackend as PhysicsBackend>::shape_local_aabb(&self.0)
    }
}

/// The mesh collision shapes built so far, one per mesh asset, dropped with the asset.
///
/// It owns each shape. A mesh [`Collider`] holds the mesh's handle and its
/// body is created from the shape held here, so every collider of one mesh
/// uses one shape.
#[derive(Resource, Default)]
pub struct PhysicsMeshShapes {
    cache: HashMap<AssetId, PhysicsShape>,
}

impl PhysicsMeshShapes {
    /// The shape built from `mesh`, or `None` when none was built or the mesh was dropped.
    pub fn get(&self, mesh: &AssetHandle<Mesh>) -> Option<&PhysicsShape> {
        self.cache.get(&mesh.id())
    }

    pub(crate) fn get_or_create_mesh_shape(
        &mut self,
        asset_id: AssetId,
        mesh: &Mesh,
    ) -> Result<&PhysicsShape, MeshShapeCreationError> {
        Ok(match self.cache.entry(asset_id) {
            Entry::Occupied(built) => built.into_mut(),
            Entry::Vacant(empty) => empty.insert(PhysicsShape::from_mesh(mesh)?),
        })
    }

    pub(crate) fn drop_shape(&mut self, asset_id: &AssetId) {
        self.cache.remove(asset_id);
    }
}

/// Gives the entity a triangle mesh [`Collider`] built from its [`MeshComponent`]'s mesh.
///
/// A [`BoxCollider`], [`CapsuleCollider`] or [`SphereCollider`] on the same entity takes
/// precedence. A mesh the backend rejects is skipped with a warning and the `MeshCollider`
/// removed. A mesh collider cannot be a sensor.
#[derive(Component, Reflect, Default)]
#[reflect(Component, Default, SceneComponent)]
pub struct MeshCollider;

pub(crate) fn generate_mesh_shapes(
    meshes_to_generate: Query<
        (Entity, &MeshComponent),
        (
            With<MeshCollider>,
            Without<Collider>,
            Without<BoxCollider>,
            Without<CapsuleCollider>,
            Without<SphereCollider>,
        ),
    >,
    meshes: Res<AssetStore<Mesh>>,
    mut mesh_shapes: ResMut<PhysicsMeshShapes>,
    mut cmd: CommandQueue,
) {
    // TODO: move this logic to component lifecycles
    for (entity, mesh_comp) in meshes_to_generate.iter() {
        let Some(mesh) = meshes.get(&mesh_comp.handle) else {
            continue;
        };

        // The mesh data will not change, so a rejected mesh would be rejected
        // identically every frame: drop the request rather than retrying.
        let shape = match mesh_shapes.get_or_create_mesh_shape(mesh_comp.handle.id(), mesh) {
            Ok(shape) => shape,
            Err(error) => {
                warn!("Skipping collider for entity {entity:?}: {error}");
                cmd.remove::<MeshCollider>(entity);
                continue;
            }
        };

        cmd.insert(Collider::of_mesh(mesh_comp.handle.clone(), shape), entity);
    }
}

pub(crate) fn clean_shapes_for_dropped_meshes(
    mut mesh_shapes: ResMut<PhysicsMeshShapes>,
    mut dropped_events: EventReader<AssetLifetimeEvent>,
) {
    for e in dropped_events.read() {
        match e {
            AssetLifetimeEvent::Dropped(asset_id) => {
                mesh_shapes.drop_shape(asset_id);
            }
        }
    }
}
