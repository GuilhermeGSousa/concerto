# Gotchas

Behaviour that is not visible from the API and has cost real debugging time.
Each entry was checked against the code on 2026-10-11. If one no longer holds,
fix the entry in the same commit as the change that made it false.

## ECS

- **`Changed<T>` means "since this system last ran".** Each system and listener
  run takes a tick from the world's counter, and sees writes stamped after its
  previous executed run, whatever the order within a frame. It never sees its own
  `Mut`/`ResMut` writes on its next run, and its first run sees everything
  stamped within `MAX_CHANGE_AGE`. An `Extracted<T>` reads the main world with
  its own ticks there, so an extract system sees main-world changes, direct
  writes included, since its last executed run. A query made directly on a
  `World` sees what changed since the last `world.tick()`. A test that checks
  change detection through a system must keep one system instance across runs;
  a new instance is a first run and passes vacuously.
- **Ticks are clamped from schedule runs, not from `world.tick()`.** Each
  schedule run starts with `world.check_change_ticks()`, Bevy's tick check. A
  world that only ever runs systems by hand, outside a schedule, is never
  clamped. The check clamps the stamps of components and resources and the
  ticks of a schedule's systems. A tick kept anywhere else, a `Tick` held in a
  component's or a resource's own data included, such as one kept from
  `SystemChangeTick`, clamps itself in a `CheckChangeTicks` listener with
  `Tick::check_tick`. Listener ticks are never clamped, as in Bevy.
- **Transform propagation walks only the hierarchies in which something
  changed, and stamps only what moved.** `propagate_global_transforms`
  recomputes every root, then walks a hierarchy only when its root's
  `GlobalTransform` moved or was written by something else, or when a
  descendant's `Transform` or `ChildOf` changed since the system last ran. In
  that walk it recomputes an entity only at or below the first changed one,
  reading the unchanged parent's `GlobalTransform` as the parent matrix. Every
  write is `set_if_neq`, so `Changed<GlobalTransform>` means the world
  transform changed. `extract_meshes` relies on it to re-extract only the
  meshes that moved, and `extract_skeletons` to rewrite only the bone palettes
  of skeletons whose bones moved. A descendant's `GlobalTransform` written by
  other code is therefore not put back until its `Transform`, its parent or an
  ancestor changes; a root's is put back on the next run.
- **Before propagation, a `GlobalTransform` is last frame's.** Propagation runs
  once, in `LateUpdate`, so a system ordered before it that places something
  under a parent moved this frame, such as an interpolated capsule, reads where
  that parent was. `transform::parent_world_of` composes the ancestors' current
  `Transform`s instead. The animation player uses it for the skeleton's
  model-to-world space, and `write_ragdoll_poses` uses it to draw the body.
- **Commands are seen only by systems explicitly ordered after their
  producer.** A system's commands apply before every system ordered after it
  through `.after`, `.before`, a chain or a set order, before any `&mut World`
  system, and at the end of the schedule run. Registration order, and the order
  the scheduler adds between systems whose data access conflicts, do not make
  them visible. A system that spawns or inserts what another reads in the same
  frame needs `consumer.after(producer)`; see
  [docs/scheduling.md](../../docs/scheduling.md).
- **A missing resource skips the system and warns every frame.** A system
  input declines through `SystemInput::get_data`, which returns a
  `ValidationError`. `Res`, `ResMut`, `EventReader`, `EventWriter`,
  `RemovedComponents` and `Extracted` decline as `Missing`, which logs a
  warning on every skipped run;
  `EditWorld<T>` and `EditWorldSignals` decline as `Skip`, which is silent. A warning
  flood in the log names the system and the missing type. Use `Option<Res<T>>`
  or `Option<ResMut<T>>` where absence is normal.
- **`Added<T>` and `Changed<T>` read `T`.** A query filtered by them conflicts
  with any system writing `T`, so the two never run in parallel. `With<T>` and
  `Without<T>` read only archetypes and do not conflict.
- **A lookup by entity sees what iteration sees.** `get_entity`,
  `get_entity_mut` and `contains_entity` answer `None` or `false` for an entity
  whose archetype the query did not match, whatever the filter would say about
  that entity alone. `Not` negates the archetype match as well as the check per
  entity, so `Not<Changed<T>>` and `Not<Added<T>>` match only archetypes
  without `T`; they do not mean "has `T`, unchanged".
- **A query's fetch points into an archetype's columns.** An iterator, and
  each lookup by entity, resolves column pointers and indexes them by row, so
  no row may be added to or removed from a table while a query item or
  iterator is alive. Only exclusive access to the world changes tables, and a
  system holding a query cannot reach it: commands are deferred, and a
  `&mut World` parameter beside a query that reads or writes a component
  panics at initialization.
- **`.after()` and `.before()` reference a system; they do not add it.**
  Something else must add the target to the same schedule.
- **A system takes at most twelve parameters.** A thirteenth fails with an
  `IntoSystemConfig` trait-bound error that does not mention the count. Split
  the system or group parameters.
- **A system a `TagFilter` rejects is a silent stand-in.** Nothing is logged. A
  component that only stand-ins would have queried is never registered in that
  world, so its lifecycle callbacks never fire. Likewise, in an edit `App` an
  unmarked listener given to `App::add_listener` is silently dropped. A game
  `App` keeps everything. `App::for_editing()` keeps only what is marked
  `.at_edit_time()` (the `EditTime` tag). `App::for_previewing()` keeps what is
  marked `.at_edit_time()` or `.at_preview_time()` (the `Preview` tag), so a
  preview plays animation but never spawns the startup scene or runs a game's
  unmarked systems. Both marks work on systems and listeners. `is_editing()` is
  true in a preview too; `is_previewing()` tells the two apart.
- **Lifecycle signals run inside the operation.** `On<Add<T>>`, `Replace<T>`,
  `Remove<T>` and `Despawn<T>` listeners run right after `T`'s hook, in the
  middle of the spawn, insert, remove or despawn. They see the new value on add
  and the old value otherwise; their `CommandQueue` applies when the operation's
  commands flush. `add_listener` panics for one that takes `&World` or
  `&mut World`, and registering one registers `T`, so its signals fire even if
  nothing queries it. An overwrite fires `Replace`, then `Add`, but stamps `T`
  changed only: `Added<T>` and `is_added()` stay false, as in Bevy.
- **An edit through `ReflectComponent::edit` fires no lifecycle signal.** It
  mutates the component in place and stamps `T` changed, so `On<Replace<T>>`
  and the hooks never see it. React to an edit with `Changed<T>`.
- **A lifecycle callback maintains data and is not game behaviour.** It runs in
  every `App`. Put behaviour in a system or a listener.
- **A plugin's `build` may check `app.is_editing()` only to skip resources that
  its unmarked systems alone use.** Anything else it builds the same way in
  every role.
- **`SystemLocal<T>` needs `T: FromWorld`,** and its field is private. Give the
  local type a named field and implement `FromWorld` for it.
- **An entity carries one `Listener<S>` per signal type.** Two features that
  both want `UIPointerDown` on the same node must share a listener, or one of
  them polls input instead.
- **Lifecycle hooks fire only where the component is registered.** `on_add` and
  `on_remove` are recorded by `World::register_component`, which queries and
  filters call for the types they name. Spawning or inserting a component does
  not register it. A hook on a component that nothing in that world queries
  never runs.
- **Spawning or inserting registers the requirement table, not the callbacks.**
  `#[require]` takes effect on the first spawn or insert of the type, and a
  requirement cycle panics then, not at startup. Call
  `World::register_component` to fail early. See
  [docs/required-components.md](../../docs/required-components.md).
- **Scene loading inserts one component at a time,** so a component that
  requires another can be inserted before the stored value of the required one.
  The default is added first and the stored value replaces it
  (`Replace<T>`, then `Add<T>`; `Added<T>` is false for the second write).
- **An `InputSet<K>` holds what was registered before its system was
  initialized.** Schedules initialize their systems when they compile, so
  `register_input::<K, P>()` belongs in a plugin's `build`; a member registered
  later is in no system's access, and `get` refuses it. Read an `InputSet`
  system's access only after `initialize`: before it, the system declares a
  read of the whole world.
- **A `Mirror` entity is simulated somewhere else.** `Mirror`
  (`concerto_foundation::mirror`) marks an entity whose simulated state is
  written from outside this world. A system that decides or integrates state
  excludes it with `Without<Mirror>`, as `follow_nav_steering` and
  `steer_nav_agents` do; one that forgets overwrites what the outside wrote. A
  system that derives presentation from that state, such as animation, still
  runs on it.
- **A `Mirror` with a `RigidBody` has a kinematic body that follows its
  `Transform`.** `step_simulation` sends the body to the `Transform` each fixed
  step and never writes it, and the entity has no `TransformInterpolation`.
  Adding or removing `Mirror` on a live body makes `rebuild_mirrored_bodies`
  destroy it and `register_colliders` build it again in the same `LateUpdate`,
  with a new `BodyId`. A collider without a `RigidBody` stays static.
- **Physics writes a `Transform` only when the pose differs.** A body at rest
  is not `Changed<Transform>` after a step or a frame; do not use the stamp as
  "a step ran".

## Networking

- **A joiner's `Replicated` entities are exactly the host's.** On a joiner a
  `Replicated` entity gets `Mirror` as it appears, and one the host did not
  send is despawned when the session goes live. Spawn local-only things
  without `Replicated`.
- **A joiner writes values, never structure.** Only owner-written types on an
  `Owned` mirror go back to the host; a component a joiner inserts or removes
  on a mirror stays local and is overwritten or ignored.
- **Sending needs fixed steps.** `NetSet::Send` runs in `LateFixedUpdate`, so
  an `App` whose frames hold no fixed step sends nothing. Receiving, and the
  connect handshake, run every frame in `First`.
- **`SessionEnded` lives two frames, like every event.** Read it with an
  `EventReader` in a system, not once after the fact.

## Rendering

- **`add_system(Extract | Render | LateRender, …)` is always a bug.** It adds
  the system to the main world, where those schedules never run. Nothing
  panics and nothing draws. Use `add_render_system`.
- **No `SyncWithRenderWorld`, no render-world mirror.** Camera, light, mesh,
  material, UI layout and the world grid require it, so spawning one adds it. A
  mesh gets it only when `RenderPlugin` is built. An entity with none of these
  still needs it explicitly, for example one the editor creates. A scene that
  renders black is usually an entity that has none of them.
- **A scene pass draws into the camera's `ViewTarget`, not its target.**
  `RenderCamera::view_target` holds the HDR colour and depth textures, cleared
  once by `clear_cameras`; passes in `Background`, `Draw` and `Transparent` take
  their attachments from it with `LoadOp::Load` and a pipeline built for
  `RenderContext::view_target_format` and the view target's `sample_count()`,
  one or four under `Msaa`; `ViewPipelines` holds one of each. `main_texture()`
  is the resolved scene only after `resolve_view_targets`, which runs between
  `Transparent` and `PostProcess`. `tonemap_cameras` then overwrites the
  camera's rect of the window, or its whole texture, so anything drawn on
  `RenderCamera::output_view` before `RenderSet::Tonemap` is lost. Passes in
  `Overlay` and the UI draw on the output, in `surface_config.format`.
- **A material plugin owns no pass.** `queue_material_meshes<M>` pushes a
  `PhaseItem` per batch into `ViewPhases`, and `render_opaque_phase` and
  `render_transparent_phase` draw each camera's lists in one pass each, always
  with the view target's depth attached: a full `MaterialPlugin` whose material
  has no depth state gets one that always passes and never writes. An item
  clones the wgpu handles it draws with, so nothing is looked up at draw time.
  Opaque items draw in the order queued, which is plugin registration order, so
  the world grid still blends over the standard material. Blended instances are
  one item each and are sorted across material types by distance.
- **A material's shader returns linear scene light.** The tonemapping pass
  applies exposure and the curve; a shader that tonemaps is tonemapped twice.
  `MaterialPlugin::pipeline_only` is the exception: its pipeline targets the
  window's format, for passes that draw on the output, as the UI does.
- **The camera bind group holds the camera's ambient occlusion at binding 3.**
  It is `FallbackTextures`' white texel until `prepare_ambient_occlusion` gives
  the camera a texture and calls `RenderCamera::rebind`. A pass that draws to
  that texture must not bind the camera group. Anything else that builds a
  camera bind group goes through `rebind`, or the occlusion is lost.
- **`Prepass` and `PostProcess` are ordered by their own edges, not in the
  `RenderSet` chain.** Each is empty without its plugin, and a chained set with
  no systems breaks the chain around it (#867). `Shadows` is empty without
  `ShadowPipelinePlugin` or a material with a cutout shader, so `Background`
  is also ordered after `Queue` by an edge of its own.
- **A light no camera sees is not sent to the GPU.** A point or spot light is
  culled by the sphere of its `range` against every camera's frustum. A
  `range` of 0 is unbounded, so that light is never culled and always takes one of the 128 light slots and, when
  it casts shadows, a shadow map. An `App` with no camera has no visible
  light: a test that reads shadow layers or `RenderLights::written` spawns a
  camera.
- **A directional light takes a shadow layer for each cascade of each
  camera,** four with the defaults, so its `shadow_layer` is the first of a
  run and a test that counts shadow layers gives the light
  `ShadowCascades::new().with_count(1)`. The cascade matrices are computed in
  `RenderSet::Lights`, before `queue_shadow_meshes` culls with them.
- **`RenderPlugin::build` registers the mesh and skeleton requirement,** so
  register the plugin before anything spawns meshes, or the registration
  panics. `entity_ops.rs` keeps `SyncWithRenderWorld` on purpose: an
  editor-created `Name` + `Transform` entity requires nothing.
- **Extract only inserts and updates, except for meshes and materials.**
  Removing `MeshComponent` from a living entity drops it from
  `RenderMeshInstances` and frees its instance slot, through
  `RemovedComponents<MeshComponent>`. Removing a `MaterialComponent<M>`, or
  setting its handle to nil, takes its render-world copy away, and the mesh
  draws with the renderer's grey fallback material from the next frame.
  Removing `Light`, `Camera`, or a skeleton still leaves its render-world
  copy in place, so a removed light keeps shining. Those mirrors go away only
  when the main entity is despawned. Do not fix this in passing.
- **A mesh with no material draws grey; it is not hidden.**
  `assign_fallback_material` gives every render-world mesh entity that no
  `MaterialPlugin<M>` marked with `HasMaterial` a
  `RenderMaterialComponent<StandardMaterial>` naming a material that exists
  only in the render world. It needs `MaterialPlugin<StandardMaterial>`;
  without it such a mesh is still not drawn.
- **Skinned meshes use an identity instance matrix, and are neither batched
  nor culled.** The bone palette carries the world transform, and the shader
  applies it to the position. Giving a skinned mesh entity a real world
  transform as well transforms it twice.
- **A mesh whose shader ignores its vertices or its model matrix needs
  `NoFrustumCulling`.** Culling judges a mesh by its `Aabb` under its
  `GlobalTransform`, so such a mesh disappears whenever that box is out of
  view. The world grid, whose three vertices sit at the origin, requires
  `NoFrustumCulling` and `NotShadowCaster` for this reason.
- **A normal map's blue channel is ignored.** The standard shader reads x and
  y and rebuilds `z = sqrt(max(0, 1 - x² - y²))`, because BC5, the default for
  normal maps, has no blue channel. A shader that samples a normal map itself
  rebuilds z the same way, and a tangent-space normal with z below 0 cannot
  be stored.
- **A BC texture needs `TEXTURE_COMPRESSION_BC` on the device.** `Gpu`
  requests it when the adapter has it, and `RenderCapabilities::bc_textures`
  says whether it did. Without it, preparing a BC texture logs an error naming
  the texture and binds a `FallbackTextures` stand-in by the texture's role:
  opaque white for `Color`, a flat normal for `Normal`, white for `Data`.
  Nothing decodes BC on the CPU.
- **`Pose::identity` and `AnimationFrame::identity` have zero translation per
  joint.** Applying a pose that was never evaluated collapses every bone to the
  origin and the mesh folds onto itself. A frame from `FramePool::acquire` starts at the skeleton's rest pose,
  recycled ones too, so a node that writes nothing leaves rest; don't overwrite
  `output` with identity. A pool that was never given a rest pose, as in a test,
  hands out identity. `AnimationPlayer::evaluate` calls `set_rest` first, and
  returns early when no graph evaluated; keep that guard in any new pose path.
- **An animation node is registered with `register_animation_node`, not
  `register_type`.** `register_type` alone makes the node load into a graph,
  but its inputs are in no walk's input set, so every walk skips the node with
  a warning each frame and its pose stays rest.
- **The `SkyRadianceMap` encoding is written in three shaders.** The standard
  shader's `sky_radiance_uv` and `sky_radiance` and the skybox crate's
  `sky.wgsl` read the map, and `sky_view.wgsl` writes it with the inverse
  mapping: equirectangular, `u = atan2(d.x, -d.z) / 2π + 0.5`,
  `v = 0.5 - asin(d.y) / π`, `Rgba16Float`, or `Rgba8Unorm` holding
  `sqrt(radiance / SKY_RADIANCE_SCALE)` when `SKY_RADIANCE_SQRT` is defined.
  Change one and change all three. The skybox replaces the render crate's
  1×1 black map once in `finish` and then renders into it in place, so
  `rebind_sky_radiance` rebuilds camera bind groups only then.
- **The sky shader copies `CameraUniform`.** The skybox crate's `sky.wgsl`
  declares the whole struct to reach `inverse_view_proj` and `night_color`,
  and nothing checks it against the Rust layout in `camera.rs`. A change to
  `CameraUniform` changes the render crate's `shader.wgsl` and `sky.wgsl`
  together.
- **Masked instances are drawn into depth by their material, not by the
  shadow pass.** `queue_shadow_meshes` and the ambient occlusion prepass skip
  `CUTOUT` instances; `collect_shadow_depth_views` and
  `queue_ambient_occlusion_meshes` list each depth target in
  `DepthPassViews`, and `queue_cutout_meshes<M>` and `render_cutout_meshes<M>`
  draw the masked instances of `M` into every one of them with `M`'s cutout
  shader, in `PrepassSet::Cutout`, loading the depth the uncut pass left. A
  new depth-only pass pushes a `DepthPassView` to get cutouts.
- **Blended instances cast no shadow, and blended assets of different
  material types do not interleave.** `flag_alpha_instances<M>` sets
  `RenderMeshInstanceFlags::BLENDED`, and `CUTOUT` for a `Mask` asset of a
  material with a cutout shader, every frame from the prepared material's
  alpha mode, because `extract_mesh` overwrites the flags whenever it
  extracts the mesh again, and `queue_shadow_meshes` skips the flag. Each
  `MaterialPlugin<M>` sorts and draws only its own blended instances in
  `RenderSet::Transparent`, so where blended surfaces of two types overlap,
  one type is drawn wholly over the other whatever their distance; one sorted
  phase across types is #898.
- **Present mode is whatever the surface lists first,** usually vsync. Frame
  rate is not a measure of CPU cost; see [docs/profiling.md](../../docs/profiling.md).

## UI

- **`UILayout` is written only when it differs,** so `Changed<UILayout>` means
  the rectangle, clip or paint order moved. It is inserted the first time a
  node is laid out, so a node spawned this frame has none until the layout set
  runs.
- **A scroll area's offset is applied in the layout walk,** not in Taffy. Every
  child of a node with `UIScrollArea` except its `UIWidgetPart`s is moved up by
  the offset, so a scrolled child's `UINode` says where it sits in unscrolled
  content and its `UILayout` says where it is drawn.
- **A write to `UIScrollArea` causes a walk of the whole tree,** so compare
  before writing it.
- **A `UITree` lays out its rows again only when it is stale.** `update_trees`
  runs a tree's body only when, since it last ran, the tree's `UITree`,
  `UIScrollArea` or `UILayout` changed; `Children` changed on, or was removed
  from, the tree or an entity that resolves to it; `UITreeElement` was added
  to, changed on or removed from such an entity; `UIHidden` was added to or
  removed from one; or `UITheme` changed. An entity resolves to a tree when it
  is the tree, through its `UIItem`'s owner, or through its `ChildOf` parent by
  either of those. A write that bypasses these, such as an item's `UINode`
  padding, is overwritten only on the tree's next stale run. A world that runs
  `update_trees` without `UIPlugin` calls `tree::install_listeners`, which
  tracks the three removals; without the channels the system is skipped.
- **Changing a label's text lays it out again unless its size cannot depend on
  the text.** That holds when its width and height are `Px` and it cannot
  shrink below them: `flex_shrink` is 0, or each axis has a minimum size or a
  clipping overflow (`single_line` counts as a minimum on the width). A
  readout that changes every frame, such as a counter, should be sized that
  way, or it lays itself out on every refresh and counts its own passes.
- **A text field's `UIText` is on its label, inside a viewport child.** In the
  frame a node with `UITextInput`, `UIText` and `UINode` appears, it gets two
  children: a viewport, which clips to the field's content box and holds the
  selection quad and then the label, and the caret quad. Its `UIText` moves to
  the label, so a query for `UIText` on the field entity no longer matches it.
  Write `UITextInput::value`; the label follows it. The label's colour follows
  too: the field's text colour, captured at setup, or half its alpha while the
  placeholder shows, so a colour written on the label directly is overwritten.
  The label carries 1 px (`CARET`) of right padding.
- **`Color::rgba` takes linear channels; sRGB hex is `Color::srgba`.** A
  colour picked from a design, a hex code or a screenshot is sRGB-encoded.
  Written with `Color::rgba`, it draws noticeably lighter than intended. Write
  theme and widget colours with `Color::srgba`, or read them from `UITheme`.

## Scenes and assets

- **A respawned link takes its linked nodes away.** Spawning a link again
  despawns every `LinkedNode` of it, so state on one is lost unless a change
  records it. An entity that is not a linked node and sits under one, put
  there by a game, a placement or `create_entity`, is lifted onto the link
  before the respawn and given `LinkParent { path }` when it has none, which
  parents it again afterwards; capture writes that path too. A path is a
  `LinkPath` of node ids, one per link level, so a node keeps its changes and
  lodgers while its id does: an import derives the id from the name path, and a
  rename in the source orphans them.
- **Linked scenes' editor rules are off in play.** The read-only refusals and
  the recording of edits as changes apply to the edit target's scene, never to
  a playing game, and a save never reloads a playing game's assets.
- **A type nothing registered is invisible.** Scenes spawn and capture, and the
  inspector shows, only types registered with `app.register_type::<T>()` in that
  `App`. The derive's `#[reflect(...)]` says what a type supports; registering
  is a separate call, made once by the plugin that owns the type. It also
  registers the types the type's fields hold.
- **`#[reflect(Component, Default, SceneComponent)]` names types at the use
  site.** `ReflectComponent` and `ReflectSceneComponent` (from
  `concerto_ecs::reflect`) and `ReflectDefault` (from `concerto_reflect`) must
  be imported where the derive uses them, and `ReflectInternal` (from
  `concerto_reflect`) where a type declares `Internal`.
- **Everything a scene component reaches implements `Default`.** Loading starts
  from `T::default()` and writes the stored fields into it, so the component,
  every `Option` and `Vec` element type, and every enum variant's fields need
  `Default`. A field the stored data lacks keeps its default.
- **`#[reflect(opaque)]` makes a type a serde leaf.** It is stored as bytes
  through its `Serialize` and `Deserialize`, so it needs both. Use it only for
  values with no reflected inside; structs and enums derive `Reflect` plainly.
- **`#[reflect(skip)]` hides a struct field from everything reflective.** The
  inspector, MCP, property paths and scenes do not see it, its type need not be
  `Reflect`, and a load leaves it at its default.
- **A handle type must be registered to load from a scene.** Registering the
  component that holds `AssetHandle<A>` registers it. A handle whose type
  nothing registered spawns weak and loads nothing, with a warning.
- **`AppTypeRegistry` is one shared lock.** It is a `Clone` handle on an
  `Arc<parking_lot::RwLock<TypeRegistry>>`; `read()` and `write()` return the
  guards. `get_type_data::<D>(id)` copies a `Copy` type data out under the read
  lock. `TypeRegistry::get`, `get_by_name` and `iter` return
  `Arc<TypeRegistration>`, so they outlive the guard.
- **Registry lock rules.** Never hold a read guard while calling anything that
  registers a type: it takes the write lock and deadlocks. Never hold a guard
  across an `.await` in a load task. A second `read()` on a thread that holds
  one can deadlock when a writer queues between them, so take one `read()` and
  pass the guard down. `AssetServer::add` runs `on_load` inline on the caller's
  thread, so do not call it while holding a registry guard.
- **`.type_id()` on an `Arc<TypeRegistration>` is the `Arc`'s.** With
  `std::any::Any` in scope the call resolves to the `Arc`, not the
  registration's type. Write `(*registration).type_id()`.
- **An asset's `on_load` reads the world's registry through its context.**
  `AssetLoadContext::type_registry()` returns the registry the server holds
  when that load's `on_load` starts, since the context is built just before
  `on_load`, after the file read. `AssetManagerPlugin::build` links the world's
  registry to the server it inserts. A server inserted some other way has its
  own empty registry until `set_type_registry` is called, and `on_load` then
  finds no type data. A `set_type_registry` made while a load is still reading
  its file is seen by that load; one made after its `on_load` began is not. A
  load requested from inside another plugin's
  `build` sees a partial registry, since plugins register their types in
  `build`, before `Startup`.
- **An asset type's fields are stored by name, its plain types are not.** A
  type that derives `Tagged` reads files written before a field was added,
  removed, renamed or reordered; a new field needs `#[tagged(default)]`, or
  every older file fails to load. A plain bincode type nested in it, such as
  `Vertex`, has no such tolerance: changing its layout raises the `VERSION`
  and `OLDEST_VERSION` of each asset that holds it. `Asset::fix_up` gets no
  type registry, so data a registry would compute is built in `on_load`. See
  "Changing an asset type" in `docs/asset-importing.md`.
- **An `AssetStore<A>` reads as changed when an asset of type `A` is
  inserted, removed or edited through `ResMut`.** A system that only drains or
  inspects a store through `ResMut` marks it changed on every run; take the
  borrow through `ResMut::bypass_change_detection` and call `mark_changed` when
  the contents change. A load or an `AssetServer::add` also sends
  `AssetLoaded<A>`, which says which asset landed; a direct `AssetStore::insert`
  sends nothing. `register_asset::<A>()` does nothing for a type already
  registered, so two plugins may both register it.
- **`AssetServer::add` takes a `LoadableAsset` and runs `on_load` before the
  `Loaded` event.** When `on_load` fails, it logs an error and inserts nothing:
  the handle it returned never resolves.
- **Examples share one `target/` directory.** Each copies its `content/` to its
  own `<package>-content/` directory beside the binary. After changing an
  example's sources or content, build that example, not just the workspace.
  `cargo concerto build --cook` stages cooked files over that copy; they stay
  until `build.rs` next reruns, which only a change to `content/` or
  `content.toml` causes.
- **A cooked section is trusted as it is.** A load applies it without checking
  its key. A change to how a derived input decodes or is fixed up, made without
  raising `DERIVED_VERSION`, leaves a staged cooked blob (and a cached one)
  derived by the old code; cook again, or delete `derived-cache/`.
- **Cooked files hold no uncooked section.** A cook drops every one, so a
  cooked asset whose blob is refused cannot derive: its load fails. A cook
  writes a payload as it is, so the bytes of a field that was removed or
  deprecated ship until the asset is saved again.
- **Large scenes take a long time to load in a debug build.** A scene
  such as Sponza can need more than 40 seconds before anything but the clear
  colour and the grid appears. That looks exactly like a broken renderer.

## Editor

- **One listener applies each kind of edit.** Panels trigger a signal such as
  `EntityEdit`, `Select`, or `SetGizmoMode`; they do not mutate the scene, the
  selection, or the gizmo themselves. The listeners live in
  `crates/editor/src/tools/`, which names no document, tab, or panel type.
  `CommitValue`, which edits a value a document holds, is the exception: it
  needs `EditorDocument`, so its listener lives in
  `crates/editor/src/inspector/values.rs`.
- **Hosted events arrive in the editor a frame after a signal wrote them.**
  `forward_events::<E>` runs in `First`, after the hosted step. An event written
  during the step reaches `EventReader<Hosted<E>>` systems in the same frame;
  one written by a signal (`EditWorldSignals`, `hosted::trigger_on`) arrives on the
  next frame. Decisions that must not lag, such as Play's "save first", read
  the edit `App`'s state (`HostedApp::scene_dirty`) instead of an event. A
  value's `Hosted<PropertyCommitted>` does not lag: the value lives in the
  editor's world, and the event is written there directly.
- **Events written by a warming-up `App` are never forwarded.** An edit or
  play `App` is stepped hidden after its build until it settles, and it is not
  a `HostedApp` yet, so `forward_events` does not read it. A `SceneStatus` or
  `SceneEdited` it writes then is gone by the time it is shown.
- **The inspector's one `ComponentStack` has two owners.** Entity cards and
  value cards share it, because it is the scroll area's content.
  `sync_value_cards` returns while a document has `EditTarget`, despawns only
  `ValueCard`s, and never writes `ComponentStack`;
  `sync_inspected_components`' rebuild clears the stack's children, which
  removes any value card left there.
- **`Unsaved` on a Scene document follows the edit `App`'s `SceneDirty`.**
  `follow_unsaved_edits` inserts or removes it each frame while the document is
  `Editing`. Clearing `Unsaved` by hand does not stick; mark the scene saved
  through `HostedApp::mark_saved` after a successful write. The guard's
  Discard does the same through the `DiscardEdits` signal, whose scene
  listener calls `mark_saved`.
- **`forward_hosted_event::<E>()` adds a system,** so call it before the editor
  `App` finishes building.
- **Change detection crosses the seam in the target's ticks.** `EditWorld<T>`
  keeps its own last run in the edit target's tick space, so `is_changed()` and
  `Changed<T>` through it mean "since this system last read this world",
  including signals sent through `EditWorldSignals` and direct writes by the
  host. Its first look at a newly targeted world, another scene or a play
  `App`, sees as added and changed everything stamped within `MAX_CHANGE_AGE`.
- **Hosted `App`s track removals of `Children`, `Name`, `Camera`, `Light` and
  `MeshComponent` for the editor's panels,** which read them through
  `EditWorld<RemovedComponents<T>>`. `build_core` does it, so every edit and
  play `App` has the channels. A panel that needs another removal adds it in
  `build_core`; without it the system is skipped with a warning every frame.
  The reader's cursor starts again at the beginning of the channel of each new
  target world.
- **A scene id is not an editor entity.** Both are `Entity`. A field in the
  editor's world that holds a scene id is named `scene_…` and is only ever
  looked up through `EditWorld<…>`.
- **Tools run in the edit `App`.** A system added to the editor `App` never
  sees a scene entity, and a component used only by tools must be registered
  there for its hooks to fire. A tool's system or listener must be marked
  `.at_edit_time()`, or it is a stand-in or is dropped there. A play `App`
  gets only `EditToolsCorePlugin`, the tools that select, edit, and capture,
  and the component gizmos, with `DebugGizmosPlugin` when the game has a
  renderer, so nothing else from the viewport half runs in a game. Changes made while
  playing are made to the play `App`'s world and are lost on Stop; they never
  mark the document unsaved.
- **A placeable asset kind is registered in the game's recipe, not in the
  editor `App`.** `PlaceAsset` runs in the edit `App` and reads its
  `PlaceableAssets`, which `app.register_placeable_asset::<A>()` fills there.
  The same call on the editor `App` places nothing and marks nothing: the
  editor's `PlaceableKinds` is a copy of the names taken from the edit `App`
  each time a scene opens, and it is empty until one has. An editor extension
  that brings a placeable kind must have the recipe register it.
- **`EditWorld<T>` and `EditWorldSignals` skip their system** while no document
  has `EditTarget`: no scene is open in the front tab, the front tab's `App` is
  a preview, or its game is starting. Whatever such a system drew stays on screen unless an
  `On<Remove<EditTarget>>` listener empties it. A skipped system does not
  advance its event readers either, so on its next run it reads the events of
  the frame it missed.
- **Change the edit target with `SetEditTarget`, never by moving the marker.**
  Its one listener moves `ViewportTarget` and `EditTarget` and enforces that at
  most the front tab's document holds them, and only once it has an `App`.
  `ViewportTarget` goes on any hosted `App`; `EditTarget` goes on every role but
  `HostRole::Preview`. A `SetEditTarget(Some(document))` for a document that is
  not the front tab changes nothing, so an `App` finishing, failing to play, or
  stopping in the background leaves the front tab's markers alone.
  Re-targeting the same document removes the markers and adds them again, so
  Play and Stop are a `Remove` followed by an `Add`.
- **`InViewport` follows `ViewportTarget` while the viewport is shown.**
  `sync_in_viewport` keeps it in step in `First`, before the step. Its `Add`
  focuses the `App`; its `Remove` unfocuses it and steps it once. Only the
  document with both is stepped, by `step_viewport_target`, and only it gets
  routed input.
- **Only the editor camera draws in an edit `App`.** The viewport tools insert
  `ExclusiveCamera` naming it at `Startup`, and `extract_cameras` skips every
  other camera while the resource exists, so a scene camera never gets a render
  camera. Nothing removes one afterwards. The scene `MainCamera`'s `Sky`,
  `CameraEnvironment`, `Tonemapping` and `Msaa` reach the viewport only because
  `ViewportEnvironmentPlugin` copies them onto the editor camera; another
  camera's are ignored, and another per-camera setting does not show while
  editing unless it is mirrored the same way. `DepthOfField` is left out on
  purpose, so the viewport stays sharp; it shows only in Play.
- **The scene root in the hierarchy is the editor's wrapper,** not part of the
  scene. It cannot be deleted, duplicated, or renamed.
- **Entity edits pick their rules from whether the world has a `SceneRoot`.**
  With one, only that scene's entities other than the root can be changed;
  without one, as in a play world, any entity can, and `Create` with no parent
  adds a top-level entity. Property and component edits (`SetValue`,
  `CommitProperty`, `EditComponent`) and the MCP tools' entity ids follow the
  same rule through `entity_ops::in_open_scene` and `scene_member_by`, so the
  editor camera and other helpers are out of reach while a scene is edited. Only the edit `App`'s `open_scene` may spawn a
  `SceneRoot`, and an edit world always has exactly one.
- **The viewport tools learn about the pointer from one resource.** The fly
  camera, the wheel, picking, and the gizmo read `ViewportPointer`, which
  `fill_pointer_from_window` in `tools/camera.rs` fills at the start of
  `Update` from the edit `App`'s own `Window` and `Input`. Nothing under
  `tools/` imports `concerto_ui`. The host decides what reaches that `Input`:
  the viewport panel publishes `ViewportShown` in `First`, just before the
  step, from the UI's layout and hit test of the frame before, and a press is
  forwarded only while the pointer is over the viewport, so the scene gets no
  press while the pointer is over a menu, a prompt, or a panel. `over` is whether
  the pointer lies on the picture; when the viewport stops being under the
  pointer with no button held, the host moves the edit `App`'s pointer to
  `POINTER_GONE`, off the picture, so a hovered gizmo handle lets go. When the
  viewport is under the pointer again, the host moves it to where the editor's
  pointer is, so a press or a wheel before the next move lands in place.
- **A panic in an edit `App` is caught only until it is shown.** A panic in
  the recipe or a plugin's `build`, in a plugin's `ready` or `finish`, in
  `Startup`, in the ready step that publishes the content and opens the
  scene, or in a hidden step while it warms up becomes the open request's
  error. A panic while the shown `App` is stepped or takes a signal still
  takes the editor down. Catching a panic from a
  schedule is safe only because `TaskPool::scope` re-raises a task's panic
  after every task it spawned has finished; the panicked system's dependants
  never run.
- **Asynchronous editor work must check its request** before it mutates
  anything: capture the `AssetEntry` it was started for and pass it to
  `asset_request_is_current`. A result for a replaced or cancelled request is
  discarded; a closed tab, and every tab after a project switch, is gone. A
  late result of a request repeated for the same asset is accepted, since it
  read the same file. Work started after a document has opened cannot use it,
  since `pending` is then empty: it compares `current` with the captured entry
  and requires `pending` to be empty, as `finish_build` does.
- **A closed `InputGate` hides input from that `App`.** Its `Input` sees no
  keys, mouse buttons, wheel, or raw motion, and closing the gate releases the
  keys and mouse buttons held; the cursor position and pad events are still
  folded, and pads keep their state. The editor closes its own gate while a
  game has input, so its UI and `ActionMap` see no keys or mouse, but pads
  reach the playing game under either owner.
- **While a game has input, Esc and every other key go to the game.** The
  editor's UI and `ActionMap` see nothing until input is released by a click
  anywhere but the viewport's picture, Shift+F1, or the window losing focus.
  A press counts as on the picture only if the viewport was the hovered node in
  the frame before and the pointer is inside its rectangle, so the tab strip,
  the panels and the splitters beside the viewport take the click. A shortcut that
  must work while playing cannot be an `ActionMap` binding; the host reads
  Ctrl+P and Shift+F1 from the raw window events in `route_play_input`
  (`hosted/input.rs`). That system decides the gate for the frame, so it runs
  before `concerto_window::FoldInput`; the click that releases input is then
  folded in the same frame and reaches the panel under it. While playing,
  `step_viewport_target` routes nothing, including on the frame Stop happens.

## wasm

- **Run with `trunk serve` from the example's directory,** not `cargo run`. The
  `wasm-server-runner` entry in `.cargo/config.toml` points at an `index.html`
  that does not exist at the root.
- **The web target is WebGL2.** wasm pins `wgpu::Backends::GL` and uses
  `downlevel_webgl2` limits. A feature that WebGL2 lacks must be gated through
  `crates/render/src/capabilities.rs`, not requested unconditionally.
- **There are no system fonts on wasm.** The UI embeds DejaVu Sans Mono and
  uses it for every generic family.
- **Assets are fetched over HTTP on wasm,** so `content/` must be served from
  the page's origin. An example's `index.html` does this with `copy-dir` and
  `copy-file` links, and a file no link copies is a 404.
- **wasm has no threads.** Jolt is not built there; physics is Rapier.
