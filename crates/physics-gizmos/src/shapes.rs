use concerto_color::Color;
use concerto_debug_gizmos::DebugGizmos;
use concerto_foundation::transform::{GlobalTransform, Transform};
use concerto_physics::{
    collider::{BoxCollider, CapsuleCollider, Collider, SphereCollider},
    shape::ShapeKind,
};
use glam::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LocalShape {
    Sphere { radius: f32 },
    Capsule { half_height: f32, radius: f32 },
    Cuboid { center: Vec3, half_extents: Vec3 },
}

impl LocalShape {
    pub(crate) fn of(collider: &Collider) -> Self {
        match collider.kind() {
            ShapeKind::Sphere { radius } => Self::Sphere { radius },
            ShapeKind::Capsule {
                half_height,
                radius,
            } => Self::Capsule {
                half_height,
                radius,
            },
            ShapeKind::Cuboid { half_extents } => Self::Cuboid {
                center: Vec3::ZERO,
                half_extents,
            },
            ShapeKind::Mesh => {
                let bounds = collider.local_aabb();
                Self::bounds(*bounds.min(), *bounds.max())
            }
        }
    }

    pub(crate) fn of_box(collider: &BoxCollider) -> Self {
        Self::Cuboid {
            center: Vec3::ZERO,
            half_extents: collider.half_extents.abs(),
        }
    }

    pub(crate) fn of_sphere(collider: &SphereCollider) -> Self {
        Self::Sphere {
            radius: collider.radius.abs().max(0.001),
        }
    }

    pub(crate) fn of_capsule(collider: &CapsuleCollider) -> Self {
        Self::Capsule {
            half_height: collider.half_height.max(0.0),
            radius: collider.radius.max(0.001),
        }
    }

    pub(crate) fn bounds(min: Vec3, max: Vec3) -> Self {
        Self::Cuboid {
            center: (min + max) * 0.5,
            half_extents: (max - min) * 0.5,
        }
    }

    fn center(&self) -> Vec3 {
        match self {
            Self::Cuboid { center, .. } => *center,
            _ => Vec3::ZERO,
        }
    }

    fn kind(&self) -> ShapeKind {
        match *self {
            Self::Sphere { radius } => ShapeKind::Sphere { radius },
            Self::Capsule {
                half_height,
                radius,
            } => ShapeKind::Capsule {
                half_height,
                radius,
            },
            Self::Cuboid { half_extents, .. } => ShapeKind::Cuboid { half_extents },
        }
    }

    pub(crate) fn draw(
        &self,
        gizmos: &mut DebugGizmos,
        center: Vec3,
        rotation: Quat,
        scale: Vec3,
        color: Color,
    ) {
        let scale = self.kind().body_scale(scale).abs();
        match *self {
            Self::Sphere { radius } => gizmos.sphere(center, radius * scale.x, color),
            Self::Capsule {
                half_height,
                radius,
            } => gizmos.capsule(
                center,
                rotation,
                half_height * scale.y,
                radius * scale.x,
                color,
            ),
            Self::Cuboid { half_extents, .. } => gizmos.cuboid(
                &Transform::from_translation_rotation_scale(
                    center,
                    rotation,
                    half_extents * 2.0 * scale,
                ),
                color,
            ),
        }
    }

    pub(crate) fn draw_at(
        &self,
        gizmos: &mut DebugGizmos,
        transform: &GlobalTransform,
        offset: Vec3,
        color: Color,
    ) {
        let center = transform.matrix().transform_point3(offset + self.center());
        self.draw(
            gizmos,
            center,
            transform.rotation(),
            transform.scale(),
            color,
        );
    }
}
