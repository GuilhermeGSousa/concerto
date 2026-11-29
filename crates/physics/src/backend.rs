//! The interface between the engine-facing physics API and a concrete
//! physics engine.
//!
//! Everything above this trait — the ECS components and their lifecycles, the
//! body→entity cache, [`RayHit`](crate::ray::RayHit) assembly, ground-slope
//! classification — is shared code written once. A backend only translates
//! the shared descriptor types into its own world and answers raw queries
//! about it. Exactly one backend is compiled into a build; see the
//! [`ActiveBackend`](crate::ActiveBackend) alias.

use std::error::Error;
use std::fmt::{Debug, Display};
use std::hash::Hash;

use concerto_foundation::transform::Transform;
use concerto_mesh::Mesh;
use glam::Vec3;

use crate::aabb::Aabb;
use crate::body::BodyActivity;
use crate::collider::ColliderOffset;
use crate::layers::{CollisionLayers, Layers};
use crate::ragdoll::{BodyPose, JointDrive, RagdollBuildError, RagdollSettings};
use crate::rigid_body::{MotionType, RigidBody};
use crate::shape::PhysicsShape;

#[cfg(all(
    not(target_arch = "wasm32"),
    not(feature = "force-rapier"),
    feature = "jolt"
))]
pub mod jolt;
#[cfg(any(target_arch = "wasm32", feature = "force-rapier"))]
pub mod rapier;

/// The closest hit of a raycast, in backend terms. The facade resolves the
/// entity and computes the world-space hit point.
pub struct RawRayHit<Handle> {
    /// The body that was hit.
    pub body: Handle,
    /// Hit distance as a fraction `[0, 1]` of the ray's direction vector.
    pub fraction: f32,
    /// World-space surface normal at the hit point.
    pub normal: Vec3,
}

/// The first body a swept sphere touches, in backend terms.
pub struct RawShapeHit<Handle> {
    /// The body that was hit.
    pub body: Handle,
    /// Distance swept before the hit, as a fraction `[0, 1]` of the sweep's direction vector.
    pub fraction: f32,
    /// World-space contact point on the hit body.
    pub point: Vec3,
    /// World-space surface normal at the contact point.
    pub normal: Vec3,
}

/// A ground contact found by [`PhysicsBackend::probe_ground`].
///
/// It is the contact with the most upward-facing normal within reach of the
/// probed body's shape. Slope classification against a walkable angle
/// happens in the facade.
pub struct RawGroundHit<Handle> {
    /// The ground body.
    pub body: Handle,
    /// World-space contact point on the ground.
    pub point: Vec3,
    /// World-space contact normal (pointing away from the ground).
    pub normal: Vec3,
    /// The ground body's velocity at the contact point (moving platforms).
    pub velocity: Vec3,
}

/// Whether a sensor pair began or stopped overlapping.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SensorContactKind {
    /// The sensor began overlapping the other body.
    Enter,
    /// The sensor stopped overlapping the other body.
    Exit,
}

/// A sensor pair that began or stopped overlapping, in backend terms.
pub struct RawSensorContact<Handle> {
    /// The sensor body.
    pub sensor: Handle,
    /// The dynamic or kinematic body that entered or left the sensor.
    pub other: Handle,
    /// Whether the overlap began or ended.
    pub kind: SensorContactKind,
}

/// What a [`RawContact`] says about its pair.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RawContactKind {
    /// The pair began touching.
    Start,
    /// The pair was simulated in one collision step.
    ///
    /// `normal` points from `first` to `second`, and `impulse` is that step's
    /// normal impulse.
    Touch {
        /// World-space contact point.
        point: Vec3,
        /// World-space contact normal, from `first` towards `second`.
        normal: Vec3,
        /// The normal impulse applied in that collision step, in newton-seconds.
        impulse: f32,
    },
    /// The pair stopped touching.
    End,
}

/// A contact between two solid bodies, of which at least one reports contacts, in backend terms.
pub struct RawContact<Handle> {
    /// The first body of the pair.
    pub first: Handle,
    /// The second body of the pair.
    pub second: Handle,
    /// Whether the pair began, kept or stopped touching.
    pub kind: RawContactKind,
}

/// Raw simulation operations a physics backend must provide.
///
/// Mutating operations take `&mut self` even where the underlying engine
/// could do with less, so the exclusivity the ECS scheduler grants a
/// `ResMut<PhysicsState>` is mirrored in the signatures.
pub trait PhysicsBackend: Send + Sync + Sized {
    /// The backend's native body handle, wrapped by the shared
    /// [`BodyId`](crate::body::BodyId) component and opaque above this trait.
    type BodyHandle: Copy + PartialEq + Eq + Hash + Debug + Send + Sync;

    /// The backend's native collision shape, wrapped by the shared
    /// [`PhysicsShape`]. A [`Collider`](crate::collider::Collider) component or
    /// [`PhysicsMeshShapes`](crate::shape::PhysicsMeshShapes) holds it, hence the thread bounds.
    type ShapeHandle: Send + Sync;

    /// The backend's ragdoll recipe, built once from [`RagdollSettings`] and shared by every ragdoll created from it.
    type RagdollSettingsHandle: Send + Sync;

    /// The backend's handle of a ragdoll in the world, wrapped by [`RagdollId`](crate::ragdoll::RagdollId).
    type RagdollHandle: Copy + PartialEq + Eq + Hash + Debug + Send + Sync;

    /// Per-step scratch held by
    /// [`PhysicsPipeline`](crate::physics_pipeline::PhysicsPipeline),
    /// separate from the world so stepping can borrow both.
    type Stepper: Send + Sync;

    /// Creates an empty world.
    fn new() -> Self;

    /// Creates the per-step scratch that [`step`](Self::step) borrows.
    fn new_stepper() -> Self::Stepper;

    /// Advances the world by `delta_time` seconds (one fixed timestep), in `collision_steps` equal collision steps.
    fn step(&mut self, stepper: &mut Self::Stepper, delta_time: f32, collision_steps: u32);

    /// Creates a body from the shared descriptors and adds it to the simulation.
    ///
    /// The body is static when `rigid_body` is `None`, otherwise dynamic or
    /// kinematic per its [`MotionType`], with
    /// its density and allowed degrees of freedom. `gravity_scale` multiplies
    /// gravity for a dynamic body.
    ///
    /// `offset` displaces the shape's geometry relative to the body origin;
    /// it must not leak into [`body_transform`](Self::body_transform).
    ///
    /// A `sensor` body detects bodies without colliding with them, is never
    /// dynamic, and is skipped by [`cast_ray`](Self::cast_ray),
    /// [`cast_sphere`](Self::cast_sphere) and
    /// [`probe_ground`](Self::probe_ground).
    fn create_body(
        &mut self,
        shape: &PhysicsShape,
        transform: &Transform,
        rigid_body: Option<&RigidBody>,
        offset: Option<&ColliderOffset>,
        sensor: bool,
        gravity_scale: f32,
        layers: CollisionLayers,
    ) -> Self::BodyHandle;

    /// Removes `body` from the simulation and destroys it, waking any bodies
    /// that were touching it. The handle is invalid afterwards. Sensor pairs
    /// holding the body are forgotten and report nothing more.
    fn destroy_body(&mut self, body: Self::BodyHandle);

    /// Moves the sensor pair begins and ends seen since the last drain into `out`, in order, keeping only a sensor against a dynamic or kinematic body.
    fn drain_sensor_contacts(&mut self, out: &mut Vec<RawSensorContact<Self::BodyHandle>>);

    /// Turns the reporting of `body`'s contacts with solid bodies on or off.
    fn set_contact_reporting(&mut self, body: Self::BodyHandle, enabled: bool);

    /// Moves the contacts seen since the last drain into `out`, in order.
    ///
    /// Call it after [`drain_sensor_contacts`](Self::drain_sensor_contacts).
    fn drain_contacts(&mut self, out: &mut Vec<RawContact<Self::BodyHandle>>);

    /// Gives the body its collision layers.
    ///
    /// A body in no layer collides with nothing and no query sees it.
    fn set_body_layers(&mut self, body: Self::BodyHandle, layers: CollisionLayers);

    /// Sets the body's velocities so that it reaches `pose` after `delta_time`.
    fn move_body_kinematic(&mut self, body: Self::BodyHandle, pose: BodyPose, delta_time: f32);

    /// Moves the body's origin at once, keeping its rotation and velocity.
    fn set_body_translation(&mut self, body: Self::BodyHandle, translation: Vec3);

    /// How `body` is moving right now.
    fn body_activity(&self, body: Self::BodyHandle) -> BodyActivity;

    /// A body's current world-space pose (translation and rotation).
    fn body_transform(&self, body: Self::BodyHandle) -> Transform;

    /// The body's linear velocity, in m/s in world space.
    fn linear_velocity(&self, body: Self::BodyHandle) -> Vec3;

    /// The body's angular velocity, in rad/s about the world axes.
    fn angular_velocity(&self, body: Self::BodyHandle) -> Vec3;

    /// Also wakes the body, so a sleeping body picks the velocity up.
    fn set_linear_velocity(&mut self, body: Self::BodyHandle, velocity: Vec3);

    /// Applies an impulse, in N·s, at the body's centre of mass, changing its velocity at once.
    fn add_impulse(&mut self, body: Self::BodyHandle, impulse: Vec3);

    /// Applies an impulse, in N·s, at the world-space `position`, which also changes its spin.
    fn add_impulse_at(&mut self, body: Self::BodyHandle, impulse: Vec3, position: Vec3);

    /// Adds a force, in N, at the body's centre of mass for the next step.
    fn add_force(&mut self, body: Self::BodyHandle, force: Vec3);

    /// Adds a force, in N, at the world-space `position` for the next step, which also adds torque.
    fn add_force_at(&mut self, body: Self::BodyHandle, force: Vec3, position: Vec3);

    /// Adds a torque, in N·m about the world axes, for the next step.
    fn add_torque(&mut self, body: Self::BodyHandle, torque: Vec3);

    /// Casts a ray from `origin` along `direction` — whose length is the
    /// maximum cast distance — and returns the closest hit, if any, skipping
    /// the bodies in `ignore`.
    fn cast_ray(
        &self,
        origin: Vec3,
        direction: Vec3,
        ignore: &[Self::BodyHandle],
        layers: Layers,
    ) -> Option<RawRayHit<Self::BodyHandle>>;

    /// Sweeps a sphere of `radius` from `origin` along `direction` and returns the first body it touches, skipping `ignore`.
    fn cast_sphere(
        &self,
        origin: Vec3,
        radius: f32,
        direction: Vec3,
        ignore: &[Self::BodyHandle],
        layers: Layers,
    ) -> Option<RawShapeHit<Self::BodyHandle>>;

    /// Collides `body`'s shape against the world (ignoring `body` itself)
    /// and reports the contact with the most upward-facing normal within
    /// `max_separation` of the shape, or `None` when airborne.
    fn probe_ground(
        &self,
        body: Self::BodyHandle,
        max_separation: f32,
    ) -> Option<RawGroundHit<Self::BodyHandle>>;

    /// Builds a ragdoll recipe from already validated settings.
    ///
    /// # Errors
    ///
    /// Returns [`RagdollBuildError::Rejected`] when the engine refuses the
    /// parts, such as a zero-sized shape or a zero joint axis.
    fn build_ragdoll(
        settings: &RagdollSettings,
    ) -> Result<Self::RagdollSettingsHandle, RagdollBuildError>;

    /// Creates a ragdoll with each part at its world pose in `pose` and adds it to the simulation.
    ///
    /// Returns `None` when the backend has no ragdolls or is out of bodies.
    fn create_ragdoll(
        &mut self,
        built: &Self::RagdollSettingsHandle,
        pose: &[BodyPose],
    ) -> Option<Self::RagdollHandle>;

    /// Removes the ragdoll's bodies and joints from the simulation and destroys them.
    fn destroy_ragdoll(&mut self, ragdoll: Self::RagdollHandle);

    /// The body of each part, in part order.
    fn ragdoll_bodies(&self, ragdoll: Self::RagdollHandle) -> Vec<Self::BodyHandle>;

    /// Writes every part's world pose into `out`, in part order.
    fn ragdoll_pose(&self, ragdoll: Self::RagdollHandle, out: &mut Vec<BodyPose>);

    /// Moves every part to its world pose in `pose` at once, keeping velocities.
    fn set_ragdoll_pose(&mut self, ragdoll: Self::RagdollHandle, pose: &[BodyPose]);

    /// Sets each part's velocity so that it reaches its world pose in `pose` after `delta_time`.
    fn drive_ragdoll_kinematic(
        &mut self,
        ragdoll: Self::RagdollHandle,
        pose: &[BodyPose],
        delta_time: f32,
    );

    /// Turns every joint's motor on, aimed at the rotation each part has relative to its parent in `pose`.
    fn drive_ragdoll_motors(&mut self, ragdoll: Self::RagdollHandle, pose: &[BodyPose]);

    /// Sets what the motor of the joint between `part` and its parent does.
    ///
    /// A backend without ragdolls does nothing.
    fn set_ragdoll_joint_drive(
        &mut self,
        ragdoll: Self::RagdollHandle,
        part: usize,
        drive: JointDrive,
    );

    /// Makes one part kinematic or dynamic, keeping its velocity.
    ///
    /// A backend without ragdolls does nothing.
    fn set_ragdoll_part_motion(
        &mut self,
        ragdoll: Self::RagdollHandle,
        part: usize,
        motion: MotionType,
    );

    /// Freezes every part where it stands, out of the simulation, or makes every part dynamic
    /// again.
    ///
    /// A backend without ragdolls does nothing.
    fn set_ragdoll_frozen(&mut self, ragdoll: Self::RagdollHandle, frozen: bool);

    /// The angular impulse the motor of `part`'s joint applied in the last collision step.
    ///
    /// Zero for the root part, for a joint whose motor is off, and on a backend without ragdolls.
    fn ragdoll_joint_motor_impulse(&self, ragdoll: Self::RagdollHandle, part: usize) -> Vec3;

    /// The shape's axis-aligned bounds (min, max) in its own local space, before any body pose or scale.
    ///
    /// The engine stores no collider's dimensions, so this is how they are
    /// recovered.
    fn shape_local_aabb(shape: &Self::ShapeHandle) -> Aabb;

    /// Creates a sphere of `radius` metres centred on the origin.
    fn create_sphere_shape(radius: f32) -> Self::ShapeHandle;
    /// Creates a box centred on the origin from its half extents along x, y and z.
    fn create_cuboid_shape(width: f32, height: f32, length: f32) -> Self::ShapeHandle;
    /// Creates a capsule along the y axis: a cylinder of `half_height` above and below the origin,
    /// capped by hemispheres of `radius`.
    fn create_capsule_shape(half_height: f32, radius: f32) -> Self::ShapeHandle;
    /// Builds a triangle mesh shape from the positions and indices of `mesh`.
    ///
    /// # Errors
    ///
    /// Returns [`MeshShapeCreationError`] when the backend cannot build a triangle mesh shape from
    /// `mesh`.
    fn create_shape_from_mesh(mesh: &Mesh) -> Result<Self::ShapeHandle, MeshShapeCreationError>;
}

/// The error returned when a backend cannot build a triangle mesh shape from a mesh.
#[derive(Debug)]
pub struct MeshShapeCreationError;

impl Display for MeshShapeCreationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Failed to create mesh shape")
    }
}
impl Error for MeshShapeCreationError {}
