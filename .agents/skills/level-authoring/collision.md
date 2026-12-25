# Collision

The greybox is the collision of the finished level. What the character walked
at gate 2 is what it walks at gate 4.

| Geometry | Collider |
|---|---|
| Structure boxes and planes | The `BoxCollider` `place_shape` gave them |
| Stairs | One `ramp`, no steeper than the brief's steepest slope |
| A piece | Its greybox box, or up to six boxes on child entities |
| Round pieces | A `cylinder` shape's `CapsuleCollider`, or a `SphereCollider` |
| Props under the step height | None: `place_shape` with `collider: false` |
| Anything the character cannot reach | None |
| Triggers | `BoxCollider` with `Sensor` |
| Uneven ground | `MeshCollider`, only where the brief lists it |

## Rules

- **Six boxes at most per piece.** Past that, simplify to what the route
  needs: a doorway is two jambs and a lintel, not its mouldings.
- **A round collider takes one scale.** A sphere or a capsule under a scale
  that differs by axis is built with the largest on every axis. Size it by its
  own fields and leave its entity unscaled.
- **A shape is not a parent.** Its scale is its size, and a child would take
  it. Extra boxes of a piece go under the piece scene's root, beside the first.
- **An off-centre collider is a child entity** with its own `Transform`.
- **Open space under a ramp.** A ramp is a tilted slab. If the character must
  not walk under its high end, put a box there.

## The navmesh

The bake reads colliders from the level's own nodes and does not follow links
(#1204). Until it does, a piece whose collider must shape the navmesh gets a
`BoxCollider` of the same size on the level's node that places it, beside the
link. Say which pieces in `assets.md`.

A round collider is baked as its bounding box, and under a scale that differs
by axis that box is smaller than the body (#1230). Another reason to leave
round colliders unscaled.

Cylinder and convex hull colliders do not exist yet (#1226).

## Checking

- `find_entities` with `component: "MeshCollider"` lists exactly the brief's
  entries.
- The collider picture of each shot shows a box, capsule or sphere wherever
  its lit picture shows something the character can touch, and nothing where
  it shows something to step over.
- The walk reached every space and stuck nowhere.
