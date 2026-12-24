# Plan: blockout tools

Spec: `.agents/specs/2026-12-19-level-blockout-tools-design.md` (approved
2026-12-19). Read the spec before any task; this plan says how the work is
split and fixes the names the tasks share. It does not repeat the spec's
behaviour.

Branch: `claude/sharp-sagan-ir8j7n`. Each task commits on it and does not
push.

Where it runs: a machine with the Jolt submodule checked out
(`git submodule update --init`) and, for Tasks 5 to 10, a GPU, since the
editor's MCP scenarios in `crates/editor/tests/editor/mcp.rs` skip without
one. A task whose result is a picture lists it under `NOT VERIFIED:`; the
owner's look is collected at the end.

## Shared names

Tasks must agree on these exactly.

### Physics (`concerto-physics`)

- `SphereCollider { pub radius: f32 }`, default radius 0.5.
- `CapsuleCollider { pub radius: f32, pub half_height: f32 }`, default 0.25
  and 0.5.
- Systems `build_sphere_colliders` and `build_capsule_colliders`, beside
  `build_box_colliders` in `crates/physics/src/collider.rs`.
- The editor adds a collider by its short name through reflection. The names
  it uses are `BoxCollider` and `CapsuleCollider`, and the property paths
  `half_extents`, `radius` and `half_height`.

### Meshes (`concerto-mesh`)

- `Mesh::cylinder(radius: f32, half_height: f32, segments: u32) -> Mesh`.
- Module `concerto_mesh::shapes`:
  - `pub const CUBE: AssetId`, from bytes
    `[182, 45, 57, 111, 228, 175, 68, 27, 132, 230, 241, 46, 229, 171, 67, 231]`.
  - `pub const CYLINDER: AssetId`, from bytes
    `[32, 10, 2, 51, 36, 235, 67, 115, 173, 125, 200, 231, 174, 116, 44, 70]`.
  - `pub struct BuiltInMesh { pub id: AssetId, pub name: &'static str }`, with
    `BuiltInMesh::of(id: AssetId) -> Option<&'static BuiltInMesh>` and
    `BuiltInMesh::all() -> &'static [BuiltInMesh]`.
  - The names are `engine/cube` and `engine/cylinder`.
  - The unit cylinder is `Mesh::cylinder(0.5, 0.5, 32)`.

### Rendering (`concerto-render`)

- `ShapesPlugin`, and the resource `Shapes` that holds the two
  `AssetHandle<Mesh>` for the `App`'s life.

### Editor (`concerto-editor`)

- `BlockoutShape { Box, Plane, Ramp, Cylinder }`.
- Signal `PlaceShape { shape: BlockoutShape, size: Vec3, position: Vec3, yaw: f32, name: Option<String>, parent: Option<Entity>, collider: bool }`.
- Event `ShapePlaced`, forwarded to the editor as `Hosted<ShapePlaced>`, as
  `AssetPlaced` is.
- `ShapePlacementPlugin`. Signal and listener in
  `crates/editor/src/tools/shapes.rs`; tool `place_shape` in
  `crates/editor/src/shapes.rs`.
- `FlyCamera::fovy`, and `SetCameraPose::fovy: Option<f32>`.
- Signal `PlanView { entity: Option<Entity> }`.
- Tools `measure` (read-only, `Needs::Scene`) and `plan_view`
  (`Needs::Scene`).
- `PlaceAsset` gains `yaw: Option<f32>`, `scale: Option<f32>`, `drop: bool`
  and `fit_to: Option<Entity>`. A given yaw or scale is world-space; an
  omitted one leaves the entity turned and sized as its parent is, as before.
- `FitReport { scale: f32, filled: Vec3, target_size: Vec3 }`, carried by
  `AssetPlaced` as `fit: Option<FitReport>`.

### Answers

Copy these from the spec; other tasks and the skill parse them by eye.

```
placed Box as entity 42v3 · 4 × 3 × 0.3 m · BoxCollider
size 4.00 × 3.00 × 0.30 m · centre [2.00, 1.50, 0.00] · bottom centre [2.00, 0.00, 0.00]
1 px = 0.034 m · up is -Z · right is +X
fit scale 0.84 · fills 100% × 87% × 96% of 0.50 × 3.00 × 0.50 m
```

## Tasks

### Task 1: sphere and capsule colliders a scene can hold

Crate: `concerto-physics`. Spec: Part 1, Building, One per entity, Removal,
Sensors.

- Add `SphereCollider` and `CapsuleCollider` beside `BoxCollider`
  (`crates/physics/src/collider.rs:156`), with the docs the spec gives, and
  register both in `PhysicsPlugin` (`crates/physics/src/plugin.rs:33`).
- Add `build_sphere_colliders` and `build_capsule_colliders` in `Update`.
  Change all three builders to run for an entity whose authored collider
  changed, and for one that has the authored collider and no `Collider`.
- One per entity: the order is box, capsule, sphere, mesh. Teach the two
  places that know only `BoxCollider`: the `mesh_shape` test in
  `register_colliders` (`collider.rs:232`) and the `Without<BoxCollider>`
  filter of `generate_mesh_shapes` (`crates/physics/src/shape.rs:154`). Warn
  once for an entity with more than one.
- Removal: a listener on `On<Remove<T>>` for each of the three removes the
  entity's `Collider`. Add them with `App::add_listener` in the plugin.
- Test: turn
  `a_box_collider_builds_a_cuboid_and_rebuilds_it_when_edited`
  (`crates/physics/tests/physics/box_collider.rs:73`) into a table over box,
  sphere and capsule. Each row: authored, a body exists and a cast stops at
  the shape's surface; edited, the body follows; removed, the body is gone.
  One row: an entity with a box and a capsule keeps a body when the box is
  removed. Rename the test and the file's helper to fit. Run it on both
  backends. Budget stays at 22.
- Docs: `docs/book/08-physics-gameplay.md`, where it describes `BoxCollider`.

### Task 2: one scale for a round collider

Crate: `concerto-physics`. Depends on Task 1. Spec: Part 1, Scale.

- First confirm the Jolt rule in the submodule: `SphereShape::IsValidScale`
  and `CapsuleShape::IsValidScale` under
  `crates/jolt-ffi/vendor/JoltPhysics/Jolt/Physics/Collision/Shape/`. If Jolt
  accepts a scale that differs by axis on either, stop and report; the spec's
  rule changes.
- In `register_colliders`, when the collider's `ShapeKind` is a sphere or a
  capsule, pass the largest component of the entity's scale on every axis,
  and warn once when the scale was not uniform. This is one place for both
  backends; do not change `backend/jolt.rs` or `backend/rapier.rs`.
- Test: two rows in Task 1's table. A box under a `Transform` scale of
  `(4, 3, 0.3)` with default half extents stops a cast at 2 m, 1.5 m and
  0.15 m from its centre. A capsule under a scale of `(1, 2, 1)` stops a cast
  at twice its radius on X. Both backends.
- Docs: the same chapter, one sentence on scale.

### Task 3: round colliders in the gizmos and the navmesh bake

Crates: `concerto-physics-gizmos`, `concerto-physics-editor`,
`concerto-navigation`. Depends on Task 1. Spec: Part 1, Gizmos, Navigation.

- `SphereColliderGizmo` and `CapsuleColliderGizmo` in
  `crates/physics-gizmos/src/component.rs`, mirroring `BoxColliderGizmo`
  (`:125`), drawing `LocalShape::Sphere` and `LocalShape::Capsule`. Names
  `Sphere collider` and `Capsule collider`. Re-export them in `lib.rs` and
  register them in `crates/physics-editor/src/lib.rs:16`. Add the two
  fallbacks to `SensorGizmo` (`:165`).
- Draw a round shape under a scale that differs by axis as Task 2 builds it:
  the largest component on every axis.
- Navigation: in `crates/navigation/src/scene_colliders.rs`, a node's
  `SphereCollider` or `CapsuleCollider` contributes `Shape::Box` of its
  bounding box, skipped under a `Sensor` as a box is.
- Test: a capsule row in
  `solid_colliders_in_a_scene_are_baked_and_sensor_boxes_are_not`
  (`crates/navigation/tests/navigation/navmesh_asset.rs:238`). No gizmo test.
  Budgets stay at 23 and 1.
- NOT VERIFIED: the two gizmos against their shapes.

### Task 4: the cube and the cylinder as built-in meshes

Crates: `concerto-mesh`, `concerto-render`, the root `concerto`,
`concerto-navigation`. Spec: Part 2, Built-in meshes.

- `Mesh::cylinder` in `crates/mesh/src/primitives.rs`, capped, along Y, with
  UVs like the capsule's on the side and 0..1 on each cap.
- `concerto_mesh::shapes` as Shared names gives it.
- `ShapesPlugin` in `concerto-render`: at build, `insert_loaded` the two
  meshes under their ids and keep the handles in `Shapes`. Register it in
  `DefaultPlugins` (`src/lib.rs:232`) after `RenderPlugin`, which registers
  `Mesh` as an asset (`crates/render/src/plugin.rs:116`).
- Navigation: in `scene_colliders.rs`, a `MeshCollider` whose `MeshComponent`
  names a built-in mesh is skipped with a warning that names `BoxCollider`.
- Test: a cylinder row in each of the two tables in
  `crates/mesh/tests/mesh/primitives.rs` (`:76` and `:131`). Budget stays at
  10. Saving and reloading a scene that uses the ids is asserted by Task 6's
  scenario.
- Docs: `docs/book/05-assets-and-scenes.md`: the built-in meshes, their names
  and ids, and that an `App` without `ShapesPlugin` cannot load a scene that
  uses them.

### Task 5: the editor names the built-in meshes

Crate: `concerto-editor`. Depends on Task 4. Spec: Part 2, the picker and
`list_assets`.

- Asset picker (`crates/editor/src/asset_picker/mod.rs:120` and `:151`): a
  mesh field accepts a built-in id and shows its name, not Missing. The
  picker's list of meshes includes the two.
- `list_assets` (`crates/editor/src/mcp/observe.rs:433`): the two appear as
  `engine/cube · Mesh · <id> · built in`, under `kind` Mesh and under a
  `query` that matches the name.
- `set_property` on a `MeshComponent`'s handle takes `engine/cube` as it takes
  an address.
- Test: assertions in
  `list_assets_filters_pages_and_folds_an_import_under_its_scene`
  (`crates/editor/tests/editor/mcp.rs:1153`). Budget unchanged.
- Docs: `crates/editor/README.md`, the `list_assets` paragraph of Agents
  (MCP).

### Task 6: `place_shape`

Crate: `concerto-editor`. Depends on Tasks 1 and 4. Spec: Part 2,
`place_shape`.

- `ShapePlacementPlugin`, `BlockoutShape`, `PlaceShape`, `ShapePlaced` and the
  tool, as Shared names gives them. Follow `place_asset`'s split and its way
  of answering on the hosted event (`crates/editor/src/placement.rs:178` and
  `:231`).
- The listener builds what the spec's shape table says. Sizes, the 0.1 m
  thickness, the ramp's pitch and the cylinder's capsule are maths: put them
  in one function from `BlockoutShape` and `size` to plain data.
- The collider is added by short name through reflection, as `add_component`
  does it (`crates/editor/src/mcp/edit.rs`). When the scene's `App` has not
  registered the type, place the shape without one and say so in the answer.
- Hierarchy: add `AddBox` and `AddCylinder` to the row menu beside `AddChild`
  (`crates/editor/src/hierarchy.rs:129`). Each triggers `PlaceShape` for a
  1 m shape under the row. The existing items read `RowMenuItem` back through
  `on.entity()` (`:447`); the two new ones capture their shape in the
  listener's closure, as `AGENTS.md` asks, and leave the existing ones alone.
- Test: one new scenario, the only one that places something without an
  asset file, in the GPU-free harness of `crates/editor/src/placement.rs:391`
  if `place_shape` can be served there, otherwise in
  `crates/editor/tests/editor/mcp.rs`. Add `concerto-physics` as a
  dev-dependency so the scene's `App` has the real collider types. It places
  each shape, then asserts through `scene_tree` and `inspect`: the entities,
  their `Transform`s, their meshes by built-in name, their colliders. It
  saves, reopens, and asserts again. One call runs against an `App` without
  the collider types and asserts the answer says so. The asserted `Transform`s
  cover the maths: the ramp's top must run from the position's height up by
  the rise. Budget: 175 to 176, as the spec says.
- Docs: `crates/editor/README.md`, Agents (MCP) and Placing assets;
  `docs/book/10-editor.md`.
- NOT VERIFIED: each shape drawn grey and lit at its size; a character on a
  plane, up a ramp, stopped by a box and a cylinder; the row menu's items.

### Task 7: the viewport's lens and look, and pictures as files

Crate: `concerto-editor`. Independent of Tasks 1 to 6. Spec: Part 3, the
first three items.

- Lens: add `fovy` to `FlyCamera` (`crates/editor/src/tools/camera.rs:59`),
  written to the editor camera's `Camera` where the pose is. Add
  `fovy: Option<f32>` to `SetCameraPose` (`:184`) and to the `set_camera`
  tool (`crates/editor/src/mcp/act.rs:135`). `None` keeps the lens. `frame`
  and Frame all put the default back, before `frame_requested_bounds` reads
  the lens for its distance (`:387`). A `fovy` outside 0.01 to 3 radians
  answers `invalid_arguments`. The pose answer gains the lens.
- Look: `mirror_scene_environment`
  (`crates/editor/src/tools/environment.rs:65`) also copies `Exposure`,
  `AutoExposure`, `Bloom` and `ScreenSpaceAmbientOcclusion` from the scene's
  `MainCamera`, and removes each from the editor's camera when the main
  camera loses it. Unlit shading keeps its own behaviour.
- `screenshot`: add `path: Option<String>` to `Screenshot`
  (`crates/editor/src/mcp/observe.rs:116`). With it, write the PNG there and
  answer `wrote <path> · <width> × <height>` with no image.
- Test: assertions in
  `frame_and_set_camera_answer_the_pose_once_the_camera_shows_it`
  (`mcp.rs:2083`) for the lens, and in
  `screenshot_answers_the_viewport_and_the_whole_editor_as_png` (`:2225`) for
  the file. Budget unchanged.
- Docs: `crates/editor/README.md`, the `set_camera`, `frame` and `screenshot`
  paragraphs.
- NOT VERIFIED: the viewport against Play from the same pose and lens, with
  exposure, bloom and ambient occlusion set on the main camera.

### Task 8: `measure` and `plan_view`

Crate: `concerto-editor`. Depends on Tasks 6 and 7. Spec: Part 3, the last
two items.

- `measure`: a read-only tool. Bounds are merged from each entity's `Aabb`
  under its `GlobalTransform`, over the entity's subtree, or over the scene
  root's subtree without one, as placement at the pointer walks it
  (`crates/editor/src/tools/placement.rs:344`). Share that walk; do not copy
  it. A looking tool answers between frames, so read how `inspect` reaches the
  edit world (`crates/editor/src/mcp/observe.rs`) and do the same.
- `plan_view`: the signal `PlanView` and its listener in `tools/camera.rs`,
  added in `build` (`:123`). It sets the pose and a 10° lens through
  `FlyCamera`, at the pitch limit, far enough for the bounds with a 10%
  margin, and raises the far plane as `frame` does (`:397`). The answer's
  scale is metres per pixel of the viewport's picture at full size.
- Test: `measure` joins Task 6's scenario, asserting each shape's size, and
  the scene's. `plan_view` joins the camera scenario (`mcp.rs:2083`). Budget
  unchanged.
- Docs: `crates/editor/README.md`, Agents (MCP).
- NOT VERIFIED: a plan view of the tech demo's level reading as a plan.

### Task 9: `place_asset` takes a turn, a scale and a list

Crate: `concerto-editor`. Independent of Tasks 1 to 8. Spec: Part 4, `yaw`,
`scale`, `placements`.

- Add `yaw` and `scale` to `PlaceAssetArgs`
  (`crates/editor/src/placement.rs:162`) and to `PlaceAsset`
  (`crates/editor/src/tools/placement.rs:51`); `spawn` (`:274`) applies them.
  A drag from the browser sends 0 and 1.
- `placements`: a list of `{position, yaw, scale}`, at most 256. The tool
  triggers one `PlaceAsset` each and answers one line each once every one has
  answered. Each entry is a struct with named fields.
- The exclusions the spec lists answer `invalid_arguments`, naming the pair.
- Test: assertions in
  `place_asset_puts_an_asset_in_the_scene_and_list_assets_marks_what_it_takes`
  (`crates/editor/src/placement.rs:463`). Budget unchanged.
- Docs: `crates/editor/README.md`, the `place_asset` paragraph and Placing
  assets.

### Task 10: `place_asset` drops and fits

Crate: `concerto-editor`. Depends on Task 9. Spec: Part 4, the deferred
finish, `drop`, `fit_to`, What cannot be measured.

- `PlaceAsset` gains `drop` and `fit_to`; `AssetPlaced` gains
  `fit: Option<FitReport>`.
- A placement with either does not send `AssetPlaced` at the spawn. It waits
  until the link has spawned, links inside it included, and every
  `MeshComponent` under it has an `Aabb`; then applies the transform and
  sends the event. Hold what is waiting in a component on the placed entity,
  not in a resource keyed by entity.
- `drop`: a straight-down cast from `position` against the scene's meshes,
  reusing `pick_hit`'s triangle test
  (`crates/editor/src/tools/picking.rs:95`) through a function that takes a
  ray, not a pointer. It ignores the entities this call placed.
- `fit_to`: as the spec describes, measured in the target's frame. Keep the
  fit's arithmetic in one function.
- What cannot be measured removes the placed entity and answers `refused`.
  The tool's wait is `PendingCall`'s; a link still waiting at the timeout
  answers as a refused one.
- Test: assertions in the same `place_asset` scenario, with a scene asset
  that holds a mesh: a fit into a box of known size, the same fit into that
  box turned by 45°, which must give the same scale, a drop onto a plane, and
  a scene with no mesh refused. Budget unchanged.
- Docs: the same two README sections.

## After the last task

Run the full done gate from `AGENTS.md`, then run `branch-reviewer` over the
branch against the spec. Collect every task's `NOT VERIFIED:` into one list
for the owner with the spec's "A look at the running program", and report the
net change to `test-budget.toml`: `crates/editor` from 175 to 176, every
other package unchanged.

Then the skill in the companion spec is written, in a local session with the
Meshy server.
