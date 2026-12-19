use concerto_ecs::component::{Component, ComponentLifecycleCallback, ComponentLifecycleContext};
use concerto_ecs::reflect::{ReflectComponent, ReflectSceneComponent};
use concerto_ecs::signal::{lifecycle::Remove, On};
use concerto_ecs::world::RestrictedWorld;
use concerto_ecs::{Added, Changed, CommandQueue, Entity, Or, Query, Res, ResMut, Without};

use concerto_foundation::assets::handle::AssetHandle;
use concerto_foundation::transform::GlobalTransform;
use concerto_mesh::Mesh;
use concerto_reflect::{Reflect, ReflectDefault};
use glam::Vec3;
use log::warn;

use crate::aabb::Aabb;
use crate::body::BodyId;
use crate::contact::Contacts;
use crate::interpolation::TransformInterpolation;
use crate::layers::CollisionLayers;
use crate::physics_state::PhysicsState;
use crate::rigid_body::{MotionType, RigidBody};
use crate::sensor::Sensor;
use crate::shape::{MeshCollider, PhysicsMeshShapes, PhysicsShape, ShapeKind};

/// The collision shape of an entity's physics body.
///
/// An entity with a `Collider` and a [`GlobalTransform`] gets a body, static unless a [`RigidBody`]
/// sits beside it. Replacing or removing the collider destroys the body. A sphere, box or capsule
/// collider owns its shape; a mesh collider names its mesh, whose one shape [`PhysicsMeshShapes`]
/// holds.
pub struct Collider {
    kind: ShapeKind,
    bounds: Aabb,
    shape: ColliderShape,
}

enum ColliderShape {
    Owned(PhysicsShape),
    Mesh(AssetHandle<Mesh>),
}

const UNIFORM_SCALE_TOLERANCE: f32 = 1.0e-4;

impl Collider {
    /// Creates a collider that owns an already built shape.
    pub fn from_shape(shape: PhysicsShape) -> Self {
        Self {
            kind: shape.kind(),
            bounds: shape.local_aabb(),
            shape: ColliderShape::Owned(shape),
        }
    }

    pub(crate) fn of_mesh(mesh: AssetHandle<Mesh>, shape: &PhysicsShape) -> Self {
        Self {
            kind: shape.kind(),
            bounds: shape.local_aabb(),
            shape: ColliderShape::Mesh(mesh),
        }
    }

    /// A sphere collider of the given radius.
    pub fn sphere(radius: f32) -> Self {
        Self::from_shape(PhysicsShape::create_sphere_shape(radius))
    }

    /// A box collider (`width`/`height`/`length` are half-extents).
    pub fn cuboid(width: f32, height: f32, length: f32) -> Self {
        Self::from_shape(PhysicsShape::create_cuboid_shape(width, height, length))
    }

    /// A capsule collider: `half_height` is half the length of the cylinder, `radius` that of its caps.
    pub fn capsule(half_height: f32, radius: f32) -> Self {
        Self::from_shape(PhysicsShape::create_capsule_shape(half_height, radius))
    }

    /// How far the shape reaches below its origin, in metres: the negated minimum y of its local
    /// bounds.
    pub fn bottom_offset(&self) -> f32 {
        -self.bounds.min().y
    }

    /// What the collider's shape is, for drawing it.
    pub fn kind(&self) -> ShapeKind {
        self.kind
    }

    /// The shape's axis-aligned bounds in its own local space, before any body pose or scale.
    pub fn local_aabb(&self) -> &Aabb {
        &self.bounds
    }

    pub(crate) fn shape<'a>(
        &'a self,
        meshes: Option<&'a PhysicsMeshShapes>,
    ) -> Option<&'a PhysicsShape> {
        match &self.shape {
            ColliderShape::Owned(shape) => Some(shape),
            ColliderShape::Mesh(mesh) => meshes?.get(mesh),
        }
    }

    fn body_scale(&self, entity: Entity, scale: Vec3) -> Vec3 {
        if !matches!(
            self.kind,
            ShapeKind::Sphere { .. } | ShapeKind::Capsule { .. }
        ) {
            return scale;
        }
        let size = scale.abs();
        let largest = size.max_element();
        if largest - size.min_element() > UNIFORM_SCALE_TOLERANCE * largest {
            warn!(
                "Entity {entity:?} has a sphere or capsule collider under a scale of {scale} that differs by axis: using {largest} on every axis"
            );
        }
        Vec3::splat(largest)
    }
}

/// Local offset of the collider's geometry relative to the entity origin.
/// Optional sibling of [`Collider`], read when the body is created.
#[derive(Component, Clone, Debug)]
pub struct ColliderOffset(pub Vec3);

impl ColliderOffset {
    /// Lifts the shape so its bottom touches the entity origin.
    ///
    /// Use it for a standing character whose transform, and skeleton root,
    /// sits at the feet.
    pub fn bottom_origin(collider: &Collider) -> Self {
        Self(Vec3::Y * collider.bottom_offset())
    }
}

/// Multiplies gravity for the entity's dynamic body.
///
/// An optional sibling of [`Collider`], read when the body is created. A
/// scale of 0 makes a body that moves only by the velocities it is given.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct GravityScale(pub f32);

impl Component for Collider {
    fn on_add() -> Option<ComponentLifecycleCallback> {
        None
    }

    fn on_replace() -> Option<ComponentLifecycleCallback> {
        Some(destroy_collider_body)
    }

    fn on_remove() -> Option<ComponentLifecycleCallback> {
        Some(destroy_collider_body)
    }
}

fn destroy_collider_body(mut world: RestrictedWorld, context: ComponentLifecycleContext) {
    if let Some(&body) = world.get_component_for_entity::<BodyId>(context.entity) {
        if let Some(state) = world.get_resource_mut::<PhysicsState>() {
            state.destroy_body(body);
            state.unregister_body_entity(body);
        }

        world.remove_component::<BodyId>(context.entity);
        // Without a body there are no more fixed-step poses; left in
        // place the interpolator would keep rewriting the Transform
        // from stale history.
        if world
            .get_component_for_entity::<TransformInterpolation>(context.entity)
            .is_some()
        {
            world.remove_component::<TransformInterpolation>(context.entity);
        }
    }
}

/// A box collider authored in a scene: `Collider::cuboid` of these half extents.
#[derive(Component, Reflect, Clone, Copy, Debug)]
#[reflect(Component, Default, SceneComponent)]
pub struct BoxCollider {
    /// Half the box's size along each local axis, in metres; the collider uses the absolute value,
    /// raised to at least 0.001.
    pub half_extents: Vec3,
}

impl Default for BoxCollider {
    fn default() -> Self {
        Self {
            half_extents: Vec3::splat(0.5),
        }
    }
}

/// A sphere collider authored in a scene: `Collider::sphere` of this radius.
#[derive(Component, Reflect, Clone, Copy, Debug)]
#[reflect(Component, Default, SceneComponent)]
pub struct SphereCollider {
    /// The radius in metres; the collider uses the absolute value, raised to at least 0.001.
    pub radius: f32,
}

impl Default for SphereCollider {
    fn default() -> Self {
        Self { radius: 0.5 }
    }
}

/// A capsule collider along the local Y axis, authored in a scene: `Collider::capsule`.
#[derive(Component, Reflect, Clone, Copy, Debug)]
#[reflect(Component, Default, SceneComponent)]
pub struct CapsuleCollider {
    /// The radius of the cylinder and its caps, in metres, at least 0.001.
    pub radius: f32,
    /// Half the length of the cylinder between the caps, in metres, at least 0.
    pub half_height: f32,
}

impl Default for CapsuleCollider {
    fn default() -> Self {
        Self {
            radius: 0.25,
            half_height: 0.5,
        }
    }
}

/// Inserts a `Collider::cuboid` for every `BoxCollider` that is new or edited, or whose entity has
/// no [`Collider`], with each half extent at least 0.001.
///
/// An entity with more than one authored collider uses the first it has of `BoxCollider`,
/// [`CapsuleCollider`], [`SphereCollider`] and [`MeshCollider`].
pub fn build_box_colliders(
    boxes: Query<(Entity, &BoxCollider), Or<(Changed<BoxCollider>, Without<Collider>)>>,
    mut cmd: CommandQueue,
) {
    for (entity, box_collider) in boxes.iter() {
        let half_extents = box_collider.half_extents.abs().max(Vec3::splat(0.001));
        cmd.insert(
            Collider::cuboid(half_extents.x, half_extents.y, half_extents.z),
            entity,
        );
    }
}

/// Inserts a `Collider::capsule` for every `CapsuleCollider` that is new or edited, or whose
/// entity has no [`Collider`], with a radius of at least 0.001 and a half height of at least 0.
///
/// It skips an entity with a [`BoxCollider`], which takes precedence.
pub fn build_capsule_colliders(
    capsules: Query<
        (Entity, &CapsuleCollider),
        (
            Without<BoxCollider>,
            Or<(Changed<CapsuleCollider>, Without<Collider>)>,
        ),
    >,
    mut cmd: CommandQueue,
) {
    for (entity, capsule) in capsules.iter() {
        cmd.insert(
            Collider::capsule(capsule.half_height.max(0.0), capsule.radius.max(0.001)),
            entity,
        );
    }
}

/// Inserts a `Collider::sphere` for every `SphereCollider` that is new or edited, or whose entity
/// has no [`Collider`], with a radius of at least 0.001.
///
/// It skips an entity with a [`BoxCollider`] or a [`CapsuleCollider`], which take precedence.
pub fn build_sphere_colliders(
    spheres: Query<
        (Entity, &SphereCollider),
        (
            Without<BoxCollider>,
            Without<CapsuleCollider>,
            Or<(Changed<SphereCollider>, Without<Collider>)>,
        ),
    >,
    mut cmd: CommandQueue,
) {
    for (entity, sphere) in spheres.iter() {
        cmd.insert(Collider::sphere(sphere.radius.abs().max(0.001)), entity);
    }
}

pub(crate) fn remove_built_collider<T: Component>(on: On<Remove<T>>, mut cmd: CommandQueue) {
    cmd.remove::<Collider>(on.signal().entity);
}

pub(crate) fn warn_of_extra_colliders(
    authored: Query<
        (
            Entity,
            Option<&BoxCollider>,
            Option<&CapsuleCollider>,
            Option<&SphereCollider>,
            Option<&MeshCollider>,
        ),
        Or<(
            Added<BoxCollider>,
            Added<CapsuleCollider>,
            Added<SphereCollider>,
            Added<MeshCollider>,
        )>,
    >,
) {
    for (entity, box_collider, capsule, sphere, mesh) in authored.iter() {
        let present: Vec<&str> = [
            box_collider.map(|_| "BoxCollider"),
            capsule.map(|_| "CapsuleCollider"),
            sphere.map(|_| "SphereCollider"),
            mesh.map(|_| "MeshCollider"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if present.len() > 1 {
            warn!(
                "Entity {entity:?} has more than one authored collider: using {}, ignoring {}",
                present[0],
                present[1..].join(", ")
            );
        }
    }
}

/// Creates a physics body for every entity with a [`Collider`] and a [`GlobalTransform`] but no
/// [`BodyId`], and inserts the `BodyId`.
///
/// The body takes the entity's [`RigidBody`], [`ColliderOffset`], [`Sensor`], [`GravityScale`] and
/// [`CollisionLayers`] if present, reports contacts when [`Contacts`] is present, and gets a
/// [`TransformInterpolation`] when it has a `RigidBody`. A `Sensor` on a mesh collider is ignored,
/// and a sensor with a dynamic rigid body is made kinematic.
///
/// A box or a mesh takes the entity's scale as it is. A sphere or a capsule takes one scale on
/// every axis, the largest absolute component of the entity's, with a warning when the entity's
/// scale differs by axis.
pub fn register_colliders(
    colliders: Query<
        (
            Entity,
            &GlobalTransform,
            &Collider,
            Option<&RigidBody>,
            Option<&ColliderOffset>,
            Option<&Sensor>,
            Option<&MeshCollider>,
            Option<&Contacts>,
            Option<&GravityScale>,
            Option<&CollisionLayers>,
        ),
        Without<BodyId>,
    >,
    mesh_shapes: Option<Res<PhysicsMeshShapes>>,
    mut physics_state: ResMut<PhysicsState>,
    mut cmd: CommandQueue,
) {
    for (
        entity,
        global_transform,
        collider,
        rigid_body,
        offset,
        sensor,
        mesh_collider,
        contacts,
        gravity_scale,
        layers,
    ) in colliders.iter()
    {
        let Some(shape) = collider.shape(mesh_shapes.as_deref()) else {
            continue;
        };
        let mesh_shape = mesh_collider.is_some() && collider.kind() == ShapeKind::Mesh;
        let sensor = match (sensor, mesh_shape) {
            (Some(_), true) => {
                warn!("Ignoring Sensor on entity {entity:?}: a mesh collider cannot be a sensor");
                false
            }
            (Some(_), false) => {
                if rigid_body
                    .is_some_and(|rigid_body| matches!(rigid_body.motion_type, MotionType::Dynamic))
                {
                    warn!("Sensor on entity {entity:?} has a dynamic RigidBody: creating it kinematic");
                }
                true
            }
            (None, _) => false,
        };
        let transform = global_transform.to_transform();
        let body_transform = transform
            .clone()
            .with_scale(collider.body_scale(entity, transform.scale));
        let body_id = physics_state.create_body(
            shape,
            &body_transform,
            rigid_body,
            offset,
            sensor,
            gravity_scale.map_or(1.0, |scale| scale.0),
            layers.copied().unwrap_or(if sensor {
                CollisionLayers::sensor()
            } else {
                CollisionLayers::default()
            }),
        );
        physics_state.register_body_entity(body_id, entity);
        if contacts.is_some() {
            physics_state.set_contact_reporting(body_id, true);
        }
        cmd.insert(body_id, entity);

        if rigid_body.is_some() {
            cmd.insert(TransformInterpolation::from_transform(&transform), entity);
        }
    }
}
