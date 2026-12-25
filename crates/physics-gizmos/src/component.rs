use concerto_debug_gizmos::{ComponentGizmo, DebugGizmos};
use concerto_ecs::{Entity, Query, Res};
use concerto_foundation::transform::GlobalTransform;
use concerto_mesh::Aabb;
use concerto_physics::{
    body::BodyId,
    collider::{BoxCollider, CapsuleCollider, Collider, ColliderOffset, SphereCollider},
    contact::Contacts,
    physics_state::PhysicsState,
    ragdoll::RagdollId,
    sensor::Sensor,
    shape::MeshCollider,
};
use concerto_ragdoll::BodySense;
use glam::Vec3;

use crate::{
    gizmos::{
        SENSOR_COLOR, STATIC_COLOR, draw_collider, draw_contact_list, draw_ragdoll_of, draw_sense,
    },
    shapes::LocalShape,
};

/// Draws a `BoxCollider`'s box carried by its entity's transform.
pub struct BoxColliderGizmo;

/// Draws a `SphereCollider`'s sphere at its entity's pose, under the largest component of its scale.
pub struct SphereColliderGizmo;

/// Draws a `CapsuleCollider`'s capsule at its entity's pose, under the largest component of its scale.
pub struct CapsuleColliderGizmo;

/// Draws the bounds of the mesh a `MeshCollider` entity collides as, carried by its transform.
pub struct MeshColliderGizmo;

/// Draws the shape a `Sensor` entity detects in, from its `Collider`, `BoxCollider`,
/// `CapsuleCollider`, `SphereCollider` or mesh bounds.
pub struct SensorGizmo;

/// Draws a `Collider`'s shape, coloured by how its body moves once it has a body.
pub struct ColliderGizmo;

/// Draws the crosses and normals of a `Contacts`.
pub struct ContactsGizmo;

/// Draws the ragdoll an entity's `RagdollId` names: its parts and joint limits.
pub struct RagdollGizmo;

/// Draws what a `BodySense` perceives: its centre of mass, support, capture point, velocity and impacts.
pub struct BodySenseGizmo;

impl ComponentGizmo for BodySenseGizmo {
    type Component = BodySense;
    type Input = ();
    const NAME: &'static str = "Body sense";

    fn draw(
        _entity: Entity,
        component: &BodySense,
        _transform: &GlobalTransform,
        _input: &(),
        gizmos: &mut DebugGizmos,
    ) {
        draw_sense(gizmos, component);
    }
}

impl ComponentGizmo for ColliderGizmo {
    type Component = Collider;
    type Input = (
        Option<Res<'static, PhysicsState>>,
        Query<'static, 'static, (Option<&'static ColliderOffset>, Option<&'static BodyId>)>,
    );
    const NAME: &'static str = "Collider";

    fn draw(
        entity: Entity,
        component: &Collider,
        transform: &GlobalTransform,
        input: &(
            Option<Res<'_, PhysicsState>>,
            Query<'_, '_, (Option<&ColliderOffset>, Option<&BodyId>)>,
        ),
        gizmos: &mut DebugGizmos,
    ) {
        let (state, extras) = input;
        let (offset, body) = extras.get_entity(entity).unwrap_or((None, None));
        draw_collider(
            gizmos,
            component,
            transform,
            offset,
            body.zip(state.as_deref()),
        );
    }
}

impl ComponentGizmo for ContactsGizmo {
    type Component = Contacts;
    type Input = ();
    const NAME: &'static str = "Contacts";

    fn draw(
        _entity: Entity,
        component: &Contacts,
        _transform: &GlobalTransform,
        _input: &(),
        gizmos: &mut DebugGizmos,
    ) {
        draw_contact_list(gizmos, component);
    }
}

impl ComponentGizmo for RagdollGizmo {
    type Component = RagdollId;
    type Input = Option<Res<'static, PhysicsState>>;
    const NAME: &'static str = "Ragdoll";

    fn draw(
        _entity: Entity,
        component: &RagdollId,
        _transform: &GlobalTransform,
        state: &Option<Res<'_, PhysicsState>>,
        gizmos: &mut DebugGizmos,
    ) {
        if let Some(state) = state {
            draw_ragdoll_of(gizmos, state, *component);
        }
    }
}

impl ComponentGizmo for BoxColliderGizmo {
    type Component = BoxCollider;
    type Input = Query<'static, 'static, Option<&'static ColliderOffset>>;
    const NAME: &'static str = "Box collider";

    fn draw(
        entity: Entity,
        component: &BoxCollider,
        transform: &GlobalTransform,
        offsets: &Query<'_, '_, Option<&ColliderOffset>>,
        gizmos: &mut DebugGizmos,
    ) {
        LocalShape::of_box(component).draw_at(
            gizmos,
            transform,
            offset(offsets, entity),
            STATIC_COLOR,
        );
    }
}

impl ComponentGizmo for SphereColliderGizmo {
    type Component = SphereCollider;
    type Input = Query<'static, 'static, Option<&'static ColliderOffset>>;
    const NAME: &'static str = "Sphere collider";

    fn draw(
        entity: Entity,
        component: &SphereCollider,
        transform: &GlobalTransform,
        offsets: &Query<'_, '_, Option<&ColliderOffset>>,
        gizmos: &mut DebugGizmos,
    ) {
        LocalShape::of_sphere(component).draw_at(
            gizmos,
            transform,
            offset(offsets, entity),
            STATIC_COLOR,
        );
    }
}

impl ComponentGizmo for CapsuleColliderGizmo {
    type Component = CapsuleCollider;
    type Input = Query<'static, 'static, Option<&'static ColliderOffset>>;
    const NAME: &'static str = "Capsule collider";

    fn draw(
        entity: Entity,
        component: &CapsuleCollider,
        transform: &GlobalTransform,
        offsets: &Query<'_, '_, Option<&ColliderOffset>>,
        gizmos: &mut DebugGizmos,
    ) {
        LocalShape::of_capsule(component).draw_at(
            gizmos,
            transform,
            offset(offsets, entity),
            STATIC_COLOR,
        );
    }
}

impl ComponentGizmo for MeshColliderGizmo {
    type Component = MeshCollider;
    type Input = Query<'static, 'static, (Option<&'static Aabb>, Option<&'static ColliderOffset>)>;
    const NAME: &'static str = "Mesh collider";

    fn draw(
        entity: Entity,
        _component: &MeshCollider,
        transform: &GlobalTransform,
        meshes: &Query<'_, '_, (Option<&Aabb>, Option<&ColliderOffset>)>,
        gizmos: &mut DebugGizmos,
    ) {
        let Some((Some(bounds), offset)) = meshes.get_entity(entity) else {
            return;
        };
        let offset = offset.map_or(Vec3::ZERO, |offset| offset.0);
        LocalShape::bounds(bounds.min, bounds.max).draw_at(gizmos, transform, offset, STATIC_COLOR);
    }
}

impl ComponentGizmo for SensorGizmo {
    type Component = Sensor;
    type Input = Query<
        'static,
        'static,
        (
            Option<&'static Collider>,
            Option<&'static BoxCollider>,
            Option<&'static CapsuleCollider>,
            Option<&'static SphereCollider>,
            Option<&'static Aabb>,
            Option<&'static ColliderOffset>,
        ),
    >;
    const NAME: &'static str = "Sensor";

    fn draw(
        entity: Entity,
        _component: &Sensor,
        transform: &GlobalTransform,
        shapes: &Query<
            '_,
            '_,
            (
                Option<&Collider>,
                Option<&BoxCollider>,
                Option<&CapsuleCollider>,
                Option<&SphereCollider>,
                Option<&Aabb>,
                Option<&ColliderOffset>,
            ),
        >,
        gizmos: &mut DebugGizmos,
    ) {
        let Some((collider, box_collider, capsule, sphere, bounds, offset)) =
            shapes.get_entity(entity)
        else {
            return;
        };
        let shape = if let Some(collider) = collider {
            LocalShape::of(collider)
        } else if let Some(box_collider) = box_collider {
            LocalShape::of_box(box_collider)
        } else if let Some(capsule) = capsule {
            LocalShape::of_capsule(capsule)
        } else if let Some(sphere) = sphere {
            LocalShape::of_sphere(sphere)
        } else if let Some(bounds) = bounds {
            LocalShape::bounds(bounds.min, bounds.max)
        } else {
            return;
        };
        let offset = offset.map_or(Vec3::ZERO, |offset| offset.0);
        shape.draw_at(gizmos, transform, offset, SENSOR_COLOR);
    }
}

fn offset(offsets: &Query<'_, '_, Option<&ColliderOffset>>, entity: Entity) -> Vec3 {
    offsets
        .get_entity(entity)
        .flatten()
        .map_or(Vec3::ZERO, |offset| offset.0)
}
