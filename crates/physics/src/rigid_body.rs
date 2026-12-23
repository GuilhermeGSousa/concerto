use std::ops::BitOr;

use concerto_ecs::component::Component;

/// Bitmask of the degrees of freedom a dynamic body may use, combined with `|`.
///
/// Restricting a body to [`AllowedDofs::TRANSLATION`] keeps it from ever
/// rotating, as a player capsule that must stay upright needs.
///
/// Backend-neutral: each backend translates this into its own axis-locking
/// representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllowedDofs(u32);

impl AllowedDofs {
    /// Movement along the world x axis.
    pub const TRANSLATION_X: Self = Self(1 << 0);
    /// Movement along the world y axis.
    pub const TRANSLATION_Y: Self = Self(1 << 1);
    /// Movement along the world z axis.
    pub const TRANSLATION_Z: Self = Self(1 << 2);
    /// Rotation about the world x axis.
    pub const ROTATION_X: Self = Self(1 << 3);
    /// Rotation about the world y axis.
    pub const ROTATION_Y: Self = Self(1 << 4);
    /// Rotation about the world z axis.
    pub const ROTATION_Z: Self = Self(1 << 5);
    /// All translation axes, no rotation.
    pub const TRANSLATION: Self =
        Self(Self::TRANSLATION_X.0 | Self::TRANSLATION_Y.0 | Self::TRANSLATION_Z.0);
    /// All rotation axes, no translation.
    pub const ROTATION: Self = Self(Self::ROTATION_X.0 | Self::ROTATION_Y.0 | Self::ROTATION_Z.0);
    /// Every translation and rotation axis; the default.
    pub const ALL: Self = Self(0x3f);

    /// Whether every degree of freedom in `other` is allowed.
    pub fn contains(&self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for AllowedDofs {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl Default for AllowedDofs {
    fn default() -> Self {
        Self::ALL
    }
}

/// How a [`RigidBody`] moves.
#[derive(Default, Clone, Copy, Debug)]
pub enum MotionType {
    #[default]
    /// Moved by gravity, forces, impulses and collisions.
    Dynamic,
    /// Unaffected by forces and collisions; moved only by
    /// [`set_linear_velocity`](crate::physics_state::PhysicsState::set_linear_velocity).
    Kinematic,
}

/// Marks an entity's [`Collider`](crate::collider::Collider) as a dynamic
/// body and describes its dynamics.
///
/// The body itself is created by
/// [`register_colliders`](crate::collider::register_colliders) in `LateUpdate`, for a `Collider`
/// that has no body yet. The fields are read at that moment only: changing them afterwards
/// does not affect the live body. On a [`Mirror`](concerto_foundation::mirror::Mirror) the body
/// is kinematic whatever `motion_type` says.
#[derive(Component, Clone, Debug)]
pub struct RigidBody {
    /// Density in kg/m³; the body's mass is the collider shape's volume times
    /// this. Defaults to 1000 (water).
    pub density: f32,
    /// The axes the body may move and rotate along; all by default.
    pub allowed_dofs: AllowedDofs,
    /// Whether the body is dynamic or kinematic.
    pub motion_type: MotionType,
}

impl RigidBody {
    /// A dynamic body of `density`, in kg/m³, free on every axis.
    pub fn with_density(density: f32) -> Self {
        Self {
            density,
            ..Self::default()
        }
    }
}

impl Default for RigidBody {
    fn default() -> Self {
        Self {
            density: 1000.0,
            allowed_dofs: AllowedDofs::ALL,
            motion_type: MotionType::Dynamic,
        }
    }
}
