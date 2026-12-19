# Blockout tools: shapes, round colliders, fitted placement

Status: approved by the owner on 2026-12-19.

Companion to `.agents/specs/2026-12-19-level-authoring-skill-design.md`. That
spec is the workflow; this one is what the engine and the editor lack for it.
It also answers issue #1135, "primitive meshes a level can place without
imported art".

## Goal

An agent, or a person, can build a level's greybox at true size from the
editor, with collision that works; can see and capture the level as the game
will draw it; can place an imported asset fitted to a greybox box; and can
measure what is in the scene.

## Decisions taken with the owner

| Question | Decision |
|---|---|
| Editor tool additions | In scope. |
| Shapes | Box, plane, ramp and cylinder, each with a size in metres. |
| Shapes and collision | A placed shape carries its collider. |
| Round colliders | `SphereCollider` and `CapsuleCollider` scene components, mirroring `BoxCollider`. |
| Cylinder and convex hull shapes | A separate issue, #1226; not here. |
| Compound bodies | Separate work; not here. |
| Fit on placement | `place_asset` takes an entity to fit to: uniform scale, aligned by bounds, bottom centre. |
| Drop to ground | On `place_asset`. |
| Many copies | `place_asset` places a list in one call. |
| Shot list | No tool: poses in a file, replayed with `set_camera` and `screenshot`. |
| How a shape is made | A built-in unit mesh with a fixed id, sized by the transform. No `Primitive` component. |
| Dimensions | `measure`, on entities in the open scene, and the fit's report. Not in the answers of `import_source` and `list_assets`. |
| Top-down picture | `plan_view`, through a long lens. No orthographic camera. |
| Structure materials | Not here. Materials made in the editor are their own design, tracked in #897. Where tiling textures come from is set aside. Until then the structure stays grey. |
| The cylinder | Two entities, until #1226 gives a cylinder collider. |
| Lit captures | The viewport mirrors the main camera's look. |
| Round colliders under a scale that differs by axis | The largest component on every axis, with a warning, on both backends. |

## What reading the code changed

Four things differ from what the brainstorm assumed. The owner has decided
each as the table above says.

1. **Dimensions.** The brainstorm put an asset's dimensions in the answers of
   `import_source` and `list_assets`. Nothing computes an asset's bounds: an
   entity gets an `Aabb` only once its mesh has loaded
   (`crates/mesh/src/bounds.rs:29`), and `Aabb` is not reflected, so `inspect`
   cannot show it. Listing would have to load every scene. This spec measures
   entities in the open scene instead (`measure`), and the fit reports what it
   measured.
2. **Top-down picture.** `Camera` is perspective only
   (`crates/render/src/components/camera.rs:183`). An orthographic projection
   touches culling, the shadow cascades and every pass that reads depth. This
   spec adds a plan view through a long lens, which is near enough to read a
   layout, and leaves true orthographic to a later decision.
3. **Materials.** The brainstorm gave the structure "tiling materials". No
   material can be made or edited in the editor: `StandardMaterial` is not
   creatable and not reflected (`crates/render/src/assets/material.rs`), and a
   material exists only as the output of an import. `Mesh::cuboid` maps every
   face to 0..1 (`crates/mesh/src/primitives.rs:91`), so a stretched box
   stretches its texture, and `uv_scale` is one pair for the whole material.
   That work is #897's, not this spec's.
4. **Captures.** The editor's camera copies the `MainCamera`'s `Sky` and
   `CameraEnvironment` and nothing else
   (`crates/editor/src/tools/environment.rs:65`), so the viewport does not
   show the level's exposure, bloom or ambient occlusion. `set_camera` takes
   no field of view, and `screenshot` answers a picture without writing a
   file. A lit capture is not true to the game, and cannot be kept. Part 3
   closes all three.

## How Unreal, Unity and Bevy do it

Unreal blocks out with engine-content shapes, a cube and a cylinder, scaled by
their transform, under a world-aligned material so the grid keeps its density
on any size. Unity does the same with its built-in primitive meshes and a
world-space or triplanar shader; ProBuilder is the heavier path, which builds
geometry to size with real UVs. Bevy has neither: a mesh is added in code with
`meshes.add(Cuboid::new(..))`, and that handle does not survive a scene file.
Bevy does give built-in assets a fixed id, with `uuid_handle!`, which is the
mechanism Part 2 uses.

This spec takes Unreal's design for the meshes: unit meshes with fixed ids,
sized by the transform. The material that maps by position is #897's. A box is
then one entity
with no system keeping a mesh, a collider and a size in step, since the
transform's scale sizes all three. The alternative in #1135, a
`Primitive { shape, size }` component that builds its mesh, needs a mesh per
size, a system to rebuild it and its collider, and a way to keep the built
mesh's random id out of the saved scene.

## Part 1: round colliders

`concerto-physics`, beside `BoxCollider` in `crates/physics/src/collider.rs`:

```rust
/// A sphere collider authored in a scene: `Collider::sphere` of this radius.
#[derive(Component, Reflect, Clone, Copy, Debug)]
#[reflect(Component, Default, SceneComponent)]
pub struct SphereCollider {
    /// The radius in metres; the collider uses the absolute value, raised to at least 0.001.
    pub radius: f32,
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
```

Defaults: a sphere of radius 0.5; a capsule of radius 0.25 and half height
0.5, which is 1.5 m tall.

- **Building.** Each has a system like `build_box_colliders`, in `Update`.
  All three run for an entity whose authored collider changed, and for one
  that has an authored collider and no `Collider`, as `generate_mesh_shapes`
  already filters (`crates/physics/src/shape.rs:154`). `PhysicsPlugin`
  registers both types.
- **One per entity.** An entity with more than one authored collider uses the
  first of box, capsule, sphere, mesh, and warns once. Two places know only
  `BoxCollider` today and learn the other two: the `mesh_shape` test in
  `register_colliders` (`collider.rs:232`) and that filter in
  `generate_mesh_shapes`.
- **Removal.** Removing `BoxCollider` today leaves its `Collider` and its body
  in place; nothing listens. All three get a listener on `On<Remove<T>>` that
  removes the `Collider`, so the body goes with the component. When another
  authored collider is still on the entity, the building rule above gives it
  a `Collider` on the next update.
- **Scale.** A sphere or a capsule cannot take a scale that differs by axis.
  Jolt's scaled shape asks for a uniform one, and the shim passes the entity's
  scale as it is (`crates/jolt-ffi/csrc/body.cpp:103`); Rapier rebuilds the
  shape as an approximation (`crates/physics/src/backend/rapier.rs:47`).
  `register_colliders` creates a round collider's body with the largest
  component of the entity's scale on every axis, on both backends, and warns
  once when the scale was not uniform. This covers a `Collider::sphere` or
  `Collider::capsule` built in code too, and it changes what Rapier does
  today. The Jolt rule is to be confirmed against the submodule, which was not
  checked out where this was written.
- **Sensors.** Both can be sensors, as a box can.
- **Gizmos.** `SphereColliderGizmo` and `CapsuleColliderGizmo` in
  `concerto-physics-gizmos`, drawing `LocalShape::Sphere` and
  `LocalShape::Capsule`, which exist; registered in
  `concerto-physics-editor`. `SensorGizmo` falls back to them as it does to
  `BoxCollider`.
- **Navigation.** The bake reads `BoxCollider` and `MeshCollider` from the
  scene's nodes (`crates/navigation/src/scene_colliders.rs:16`). A sphere or a
  capsule contributes its bounding box.

## Part 2: shapes

### Built-in meshes

`concerto-mesh` gains `Mesh::cylinder(radius, half_height, segments)`, along
the local Y axis, capped.

`concerto-render` gains `ShapesPlugin`, in `DefaultPlugins`. At build it puts
two meshes in the store under fixed ids, with `AssetServer::insert_loaded`,
and keeps their handles in a `Shapes` resource for the `App`'s life. An asset
is dropped with its last strong handle
(`crates/foundation/src/assets/asset_store.rs:86`), so without the resource
the meshes would go when the last shape did.

| Constant | Mesh | Name |
|---|---|---|
| `shapes::CUBE` | `Mesh::cuboid(Vec3::ONE)` | `engine/cube` |
| `shapes::CYLINDER` | a cylinder of diameter 1 and height 1 | `engine/cylinder` |

- A scene saves these ids as it saves any handle, and loading finds them
  already in the store. The cook walks the registry and never meets them.
- An `App` whose recipe lacks the plugin fails to load a scene that uses
  them, with the server's `no content asset registered`. The book says so.
- They are not files, so the catalogue does not hold them. The inspector's
  asset picker rejects an id the registry lacks and labels it Missing
  (`crates/editor/src/asset_picker/mod.rs:120`). The picker and `list_assets`
  learn the built-in meshes by the names above; `list_assets` marks each
  `· built in`.
- A `MeshCollider` on a built-in mesh would fail the navmesh bake, which reads
  meshes through the content registry
  (`crates/foundation/src/assets/derived.rs:158`). The bake skips it with a
  warning that names `BoxCollider`.

A shape has no `MaterialComponent`: a mesh with no material already draws
grey (`.agents/reference/gotchas.md`, Rendering). A unit sphere and a unit
capsule can join the table when something needs them; nothing here does.

### `place_shape`

`ShapePlacementPlugin` in `concerto-editor`: the signal `PlaceShape` and its
listener in `crates/editor/src/tools/shapes.rs`, run in the edit world, and
the tool in `crates/editor/src/shapes.rs`, as `place_asset` is split between
`tools/placement.rs` and `placement.rs`.

The hierarchy's row menu gains Add box and Add cylinder beside Add child
(`crates/editor/src/hierarchy.rs:129`). Each triggers `PlaceShape` for a 1 m
shape under that row, from a listener that captures its shape in its closure.

| Parameter | Meaning |
|---|---|
| `shape` | `box`, `plane`, `ramp` or `cylinder` |
| `size` | `[x, y, z]` in metres; see below |
| `position` | `[x, y, z]`, the bottom centre of the shape, in world space |
| `yaw` | Radians about Y, as `set_camera` reads it; 0 without one |
| `name` | The entity's name; the shape's name without one |
| `parent` | An entity; the scene's top level without one |
| `collider` | `false` for a shape with none; `true` without one |

| Shape | `size` | What is placed |
|---|---|---|
| `box` | width, height, depth | One entity: the cube, scaled to `size`, with a default `BoxCollider`, which the scale sizes. |
| `plane` | width, ignored, depth | A box 0.1 m thick whose top is at `position`. A quad has no thickness to collide with and shows nothing from below. |
| `ramp` | width, rise, run | A box 0.1 m thick, as long as the slope, pitched so its top runs from `position`'s height up by the rise along the run. |
| `cylinder` | diameter, height, diameter | A parent at the cylinder's middle with a `CapsuleCollider` of that diameter and height, and a child holding the cylinder mesh scaled to `size`. A cylinder wider than it is tall takes a `BoxCollider` of half its size instead. |

The cylinder is two entities because a capsule cannot take the mesh's scale,
and `ColliderOffset` is not reflected, so the collider's entity sits at
mid-height. A click in the viewport selects the child, which holds the mesh;
moving that leaves the collider behind, so a person moves the parent, from
the hierarchy. It becomes one entity when a cylinder collider exists (#1226).

A shape's scale is its size, so a shape is not a parent for other entities:
its children would take its scale. `parent` is a group.

The editor does not depend on `concerto-physics`. The collider is added by
name through reflection, as `add_component` adds one. In a scene whose `App`
has not registered the type, the shape is placed without a collider and the
answer says so.

The answer is one line: `placed Box as entity 42v3 · 4 × 3 × 0.3 m · BoxCollider`.
A `size` with a component that is not positive, or an `x` and `z` that differ
for a cylinder, answers `invalid_arguments`; a game that is playing answers
`refused`, as `place_asset` does.

## Part 3: seeing and measuring

`measure` and `plan_view` belong to the camera tools' plugin, with their
signals in `crates/editor/src/tools/camera.rs`.

**The viewport shows the level's look.** `mirror_scene_environment` copies
`Exposure`, `AutoExposure`, `Bloom` and `ScreenSpaceAmbientOcclusion` from
the scene's `MainCamera` to the editor's camera, as it copies `Sky` and
`CameraEnvironment`. A scene with no `MainCamera` shows none, as today.

**`set_camera` takes `fovy`**, in radians. The lens moves into `FlyCamera`,
which holds the pose today and no lens
(`crates/editor/src/tools/camera.rs:59`); `SetCameraPose` carries it. Without
`fovy` the lens stays as it is. `frame`, by tool or by key, puts the default
lens back.

**`screenshot` takes `path`.** With it the picture is written there as a PNG
and the answer is one line, the file and its size, with no image. `max_edge`
applies as before. A path whose folder does not exist answers
`invalid_arguments`.

**`measure`** looks. With `entity` it answers the world-space bounds of that
entity and its descendants; without one, of everything under the scene's
root, which leaves out the editor's own grid:

```
size 4.00 × 3.00 × 0.30 m · centre [2.00, 1.50, 0.00] · bottom centre [2.00, 0.00, 0.00]
```

It merges each entity's `Aabb` as placement at the pointer already does for
the scene's subtree (`crates/editor/src/tools/placement.rs:344`). An entity
with no mesh under it answers `nothing to measure`. It needs an open scene.

**`plan_view`** acts. It puts the editor's camera above `entity`, or above the
scene without one, looking down at the camera's pitch limit, 1.2° off
vertical, through a 10° lens, far enough to hold the bounds with a margin,
and raises the far plane to reach, as `frame` does. It answers the pose and
the scale and orientation of the viewport's picture at full size:

```
1 px = 0.034 m · up is -Z · right is +X
```

The skill reads a plan with `viewport_shading` unlit, since fog and shadow
cascades are tuned for the play camera's distances.

## Part 4: `place_asset` grows

Today it takes `asset`, `parent` and `position`
(`crates/editor/src/placement.rs:162`). It gains:

| Parameter | Meaning |
|---|---|
| `yaw` | Radians about Y. |
| `scale` | One number, applied on every axis. |
| `drop` | `true` puts the asset's lowest point on the first surface below `position`. |
| `fit_to` | An entity. The asset is scaled and placed to fit that entity's bounds. |
| `placements` | A list of `{position, yaw, scale}`, at most 256. One entity each. |

Only a scene can be placed, and it is placed as a link whose nodes spawn
after the entity exists. `AssetPlaced` is sent at the spawn today
(`crates/editor/src/tools/placement.rs:284`), before any mesh has bounds. A
placement with `drop` or `fit_to` finishes later: the edit world waits until
the link has spawned, links inside it included, and every mesh under it has
its `Aabb`; then it applies the transform and sends `AssetPlaced`, carrying
the fit's numbers. `PlaceAsset` carries the yaw, the scale, the drop and the
fit target.

- **`drop`** casts straight down against the scene's render meshes, with the
  test the pointer's pick uses (`crates/editor/src/tools/picking.rs:86`), so
  it needs no collider. The cast ignores the entities the same call placed.
- **`fit_to`** measures the asset and the target in the target's own frame,
  so a target that is turned or pitched is not measured by an inflated box.
  The asset takes the target's rotation. The scale is the largest one at
  which the asset stays inside the target's bounds, and the asset's bottom
  centre is put on the target's. The target is left as it is. The answer adds
  `fit scale 0.84 · fills 100% × 87% × 96% of 0.50 × 3.00 × 0.50 m`: how much
  of the target the asset fills on each axis. The skill rejects an asset that
  fills less than 85% of any axis; the tool only reports.
- **What cannot be measured.** A link that is refused, a mesh that fails to
  load, a scene with no mesh, or nothing below a drop: the placed entity is
  removed and the call answers `refused` with the reason.
- **`placements`** answers one line each, `placed <name> as entity <id>` or
  `refused: <reason>`, once every one has finished. One that is refused does
  not stop the others.
- `fit_to` excludes `position`, `yaw`, `scale`, `drop` and `placements`;
  `placements` excludes `position`, `yaw` and `scale`. A call that mixes them
  answers `invalid_arguments`, naming the pair.

Dragging a tile onto the viewport sends `PlaceAsset` as today, with none of
these.

## Tests

Following `docs/testing.md`: scenarios on the seams, table rows before new
tests.

| Package | Change | Budget |
|---|---|---|
| `concerto-physics` | The `box_collider` scenario becomes a table over box, sphere and capsule: authored, a body exists and stops a cast at the shape's surface; edited, the body follows; removed, the body is gone. Rows for a box scaled by its transform and for a capsule under a scale that differs by axis. Runs on both backends. | 22, unchanged |
| `concerto-mesh` | A row for the cylinder in `crates/mesh/tests/mesh/primitives.rs`. | 10, unchanged |
| `concerto-navigation` | A row for a round collider in the scene-collider scenario. | 23, unchanged |
| `concerto-editor` | One scenario over MCP: `place_shape` each shape, then `scene_tree`, `inspect` and `measure` assert the entities, their colliders and their sizes; save and reopen keeps them. `fit_to`, `drop` and `placements` join the existing `place_asset` scenario. `plan_view`, `fovy` and `screenshot`'s `path` join the camera scenario. | 175 to 176 |

The one new test is the shapes scenario, which no existing scenario can hold:
it is the only one that places something without an asset file. The editor's
scenario cannot see a body, since the edit `App` runs no physics; a shape's
body is covered by the physics rows.

## A look at the running program

For the owner, or a local session with the `visual-verification` skill:

- Each shape draws grey and lit, at its size, in the editor and in Play.
- A character walks on a plane, up a ramp, and is stopped by a box and a
  cylinder.
- The collider gizmos of a sphere and a capsule match their shapes.
- The viewport shows the main camera's exposure, bloom and ambient occlusion,
  and matches Play from the same pose and lens.
- A plan view of the tech demo's level reads as a plan.

## Documentation

- `crates/editor/README.md`: the Agents (MCP) tools, and Placing assets.
- `docs/book/05-assets-and-scenes.md` for the built-in meshes and their ids,
  `08-physics-gameplay.md` for the round colliders, `10-editor.md` for the
  shapes.

## Order and size

Each part stands alone and can be its own plan task or pull request.

| Part | Size | Needs a look |
|---|---|---|
| 1. Round colliders | Small | Gizmos |
| 2. Shapes | Medium | Yes |
| 3. Seeing and measuring | Small to medium | Yes |
| 4. `place_asset` grows | Medium | No |

The four parts are enough for every stage of the skill but its structure
materials pass, which waits for #897.

## Related issues

- #1135 is answered by Part 2.
- #1204: the navmesh bake does not follow links, so a piece scene's collider
  does not shape the navmesh. The skill works around it; the fix is that
  issue's.
- #1226: cylinder and convex hull shapes.
- #897: materials made in the editor, and box mapping for a shape sized by
  its transform. #899 comes before it: a material edited in place does not
  reach the GPU today.

## Not in this spec

- Cylinder, convex hull and compound shapes.
- Materials for the structure, and where tiling textures come from.
- An orthographic camera.
- Undo. The editor has none, and these edits are like any other.
- Terrain.
- Snapping to a grid in the viewport. The tools take exact coordinates.

## To confirm while building

- Jolt's rule that a sphere or a capsule takes only a uniform scale, against
  the submodule.
- That each game's recipe uses `DefaultPlugins`, so its edit, play and preview
  `App`s all get `ShapesPlugin`.
