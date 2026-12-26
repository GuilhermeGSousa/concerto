# Plan: GPU crowds

Spec: `.agents/specs/2026-12-21-gpu-crowds-design.md`. The owner asked for the
work to start on 2026-12-24; the spec's "Open questions" are still the
owner's to answer, and each task below runs on the default the spec gives.
Read the spec before any task; this plan says how the work is split and fixes
the names the tasks share. It does not repeat the spec's behaviour.

Branch: `claude/pensive-goodall-5azh6b`, which is `master` with #1238's head
merged in. Each task commits on it and does not push. Tracking issue: #1235.

Tasks run in order. GPU tests run in the session's container on Mesa's
software Vulkan driver, so a task's GPU scenario is run with
`CONCERTO_REQUIRE_GPU=1`, which turns a silent skip into a failure.

## Shared names

Every task must agree on these exactly.

### `concerto-neural`

A new module `dense`, private, with its types re-exported from the crate root.

| Name | What |
|---|---|
| `Activation` | `Relu`, `Identity`; `Clone, Copy, Debug, PartialEq, Eq` |
| `DenseLayer` | Public fields `inputs: usize`, `outputs: usize`, `weights: Vec<f32>` (row-major, `outputs` rows of `inputs`), `bias: Vec<f32>`, `activation: Activation` |
| `DenseNetwork` | Public fields `input_offset: Vec<f32>`, `input_scale: Vec<f32>`, `layers: Vec<DenseLayer>`; `input_width()`, `output_width()`, `run(&self, input: &[f32], output: &mut [f32]) -> anyhow::Result<()>` |
| `NotDense` | Why a file is not a chain of dense layers; `Display` names the operator or attribute. `Clone, Debug, PartialEq`, and `std::error::Error` |
| `Network::dense(&self) -> Result<&DenseNetwork, &NotDense>` | Built once in `Network::from_onnx` |

A network with no input scaling has `input_offset` of zeros and `input_scale`
of ones, both `input_width()` long. `input_scale` is the reciprocal of the
file's `Div` constant.

### `concerto-motion-matching`

| Name | What |
|---|---|
| `PredictedTrajectory` | Component with one public field, `trajectory: MotionMatchingTrajectory`; `Reflect` with `#[reflect(Component, Default)]` |
| `KinematicSimulation` | Component: public `velocity_halflife`, `rotation_halflife`, `sample_dt`, `sample_count`, and the springs under `#[reflect(skip)]`. `#[require(DesiredMotion, Transform, PredictedTrajectory)]`, `#[reflect(Component, Default, SceneComponent)]`, `new()`, a `with_<field>` per public field, and `restart(velocity, facing)` |
| `move_kinematic_characters` | The system, in `Update`, unmarked |

Both are re-exported from the crate root and registered by
`MotionMatchingPlugin`.

### `concerto-render`

| Name | What |
|---|---|
| `RenderCapabilities::gpu_skinning` | Public `bool` |
| `RenderSet::Animate` | New variant, ordered as the spec says, outside the chain |
| `skin_palette` | New public module |
| `SkinPalettes` | Render-world resource, present only with `gpu_skinning`. `allocate(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bones: u32) -> Option<Range<u32>>`, `free(&mut self, range: Range<u32>)`, `buffer(&self) -> &wgpu::Buffer`, `bind_group(&self) -> &wgpu::BindGroup` (the read-only group vertex shaders take), `capacity(&self) -> u32` in matrices |
| `SkinPaletteLayout` | Render-world resource holding the read-only layout: binding 0, a read-only storage buffer visible to the vertex stage |
| `PaletteSkinnedPart` | Public fields `mesh: AssetId`, `material: AssetId`, `casts_shadows: bool` |
| `PaletteSkinnedInstances` | Render-world component: public `palette: Option<Range<u32>>`, `transform: Mat4`, `parts: Vec<PaletteSkinnedPart>`. Its `on_remove` frees `palette` |
| `Material::supports_palette_skinning()` | Hook, `false` by default; the derive's `#[material(palette_skinning = true)]` sets it |
| `PALETTE_SKINNED` | The shader def, a `pub const` in `shader.rs` |
| `PhaseBindings::palette` | `bool`: the item's pipeline takes the storage palette at group 3 |
| `MaterialPipeline::palette_pipeline(samples) -> Option<&wgpu::RenderPipeline>` | The `PALETTE_SKINNED` opaque pipeline |

The buffer's usages are `STORAGE | COPY_SRC | COPY_DST`. A matrix is 64
bytes, and a range counts matrices. Growth doubles the capacity and clamps it
to what the device's `max_storage_buffer_binding_size` and `max_buffer_size`
allow; `allocate` returns `None` when a range does not fit a buffer at that
size.

The instance buffer of palette-skinned parts holds one `u32` per instance at
shader location 7, the first matrix of the instance's palette.

`RenderPlugin::finish` reads `RenderCapabilities` from the adapter only when
the render world holds none; a host or a test that inserted one before the
plugins finish gets what it asked for.

### `concerto-lmm`

| Name | What |
|---|---|
| `LearnedMotionModel::live_channels()` | Made public |
| `Normalisation::normalised(index, raw)` | Made public |
| `LearnedMotionModel::bone_count(&self, networks: &AssetStore<Network>) -> Option<anyhow::Result<usize>>` | `None` while a network is not loaded; otherwise what `Networks::check` gives today |

### `concerto-lmm-gpu`

In `crates/lmm-gpu`, engine layer, `[lints] workspace = true`. Modules:
`skeleton`, `status`, `input`, `model`, `crowd`, `extract`, `passes`,
`plugin`, and `shaders/` for the WGSL.

| Name | What |
|---|---|
| `GpuMeshPart` | `Reflect`, `Default`, `Clone`: public `mesh: AssetHandle<Mesh>`, `material: AssetHandle<StandardMaterial>` |
| `GpuSkeleton` | The scene component of the spec's "The skeleton", with `#[require(Transform, SyncWithRenderWorld, GpuSkeletonStatus, GpuSkeletonInput)]` |
| `GpuSkeletonStatus` | Public component, `Reflect` with `#[reflect(Component, Default)]`, not a scene component: `Waiting` (the default), `Playing`, `Refused { reason: String }` |
| `GpuSkeletonInput` | Crate-private component, as the spec's "Inputs"; its default is `dt` 0 and no search |
| `validate_gpu_skeletons`, `prepare_gpu_skeleton_inputs` | Main-world systems; the first `.at_edit_time()` in `Update`, the second unmarked in `LateUpdate` |
| `GpuModel` | The `RenderAsset` of `LearnedMotionModel`; no `byte_len` |
| `GpuCrowds` | Render-world resource: per model, its slots, buffers and the frame's uploads |
| `GpuCharacter` | Crate-private render-world component: `model: AssetId`, `slot: u32`. Its `on_remove` frees the slot |
| `extract_gpu_skeletons` | Render system in `Extract`, after `PrepareRenderAssets` |
| `animate_gpu_skeletons` | Render system in `RenderSet::Animate` |
| `GpuSkeletonPlugin` | Registers all of it, and tracks `GpuSkeleton`'s removals. It needs `RenderPlugin` and `MaterialPlugin<StandardMaterial>` registered before it |

### What a model holds on the GPU

`F` is the feature width, `Z` the latent width, `S = F + Z` the state width
and `B` the bone count. A width rounded up to whole `vec4`s is written `F4`,
`S4`, and so on; `W4` is the widest layer output of the three networks.

- **`net`**, `array<vec4<f32>>`, read-only. For each network: its input offset
  and input scale, one row each of the padded input width, with a padded
  lane's scale 0. For each layer: `outputs` rows of the padded input width,
  with padded lanes 0, then the bias padded to whole `vec4`s. Then the start
  state, `S4`, and the feature kinds, `F4`: 0 for a feature a pose channel
  writes, 1 for one a trajectory channel writes, 2 in the padded lanes.
- **`bones`**, read-only, one per bone: `inverse_bind: mat4x4<f32>`,
  `rest_scale: vec3<f32>`, `parent: i32` with -1 for a root.
- **One uniform per layer**: where its rows, bias and input scaling sit in
  `net`, its padded input width, its outputs, its activation, and the strides
  of the rows it reads and writes.

### What a crowd holds on the GPU

Per model, for `C` slots, growing by doubling, clamped as `SkinPalettes`
clamps, with their contents copied:

| Buffer | Element | Holds |
|---|---|---|
| `state` | `array<vec4<f32>>`, `S4` per slot | `x` then `z`, contiguous, padded lanes 0 |
| `characters` | 16 bytes per slot | `flags: u32`, `remaining: u32` (substeps left this frame), padding |
| `poses` | 64 bytes per bone | `translation: vec4` (`w`: 1 once a velocity was measured), `rotation: vec4` (a quaternion), `linear_velocity: vec4`, `angular_velocity: vec4` |
| `offsets` | 64 bytes per bone | `position`, `velocity`, `rotation` (a quaternion), `angular_velocity`, one `vec4` each |
| `scratch_a`, `scratch_b` | `array<vec4<f32>>`, `W4` per slot | A layer's outputs; a padded lane is written 0 |
| `inputs` | 112 bytes per slot, uploaded each frame | `world: mat4x4`, `dt`, `substeps: u32`, `substep_seconds`, `play_rate`, `blend_halflife`, `same_state_tolerance`, `flags: u32`, `search: i32`, `palette: u32`, padding |
| `searches` | 16 bytes per search, uploaded | `slot: u32`, `has_trajectory: u32`, padding |
| `queries` | `array<vec4<f32>>`, `F4` per search, uploaded | The normalised trajectory part of each query, 0 elsewhere |

Flags of `inputs`: `ACTIVE = 1`, `FRESH = 2` (the slot's first frame). Flags
of `characters`: `STARTED = 1`, `JUMPED = 2`, `RESTARTED = 4`; the last two
are cleared at the start of each frame.

### The frame of one model

One compute pass, in this order. A dense layer is
`dispatch_workgroups(ceil(outputs4 / 8), ceil(rows / 64), 1)` with a workgroup
of 8 by 4 threads, each computing four outputs of sixteen rows; a pass over
slots is `ceil(C / 64)` groups of 64; a pass over bones
is `(ceil(B / 64), C, 1)`.

1. `start`: over slots. Clears `JUMPED` and `RESTARTED`. A `FRESH` slot, or an
   active one without `STARTED`, takes the start state and loses its flags.
   Any other active slot takes its `substeps` as `remaining`.
2. For each substep below the model's most this frame: the Stepper's layers
   from `state` over all slots, then `integrate`: a slot with `remaining`
   above 0 adds `rate * substep_seconds` and counts down. On its last substep
   a value that is not finite puts the start state back and sets
   `JUMPED | RESTARTED`.
3. When a search is due: `query`, which fills the features no trajectory
   channel wrote, in each search's row, from `x`; the Projector's layers from
   `queries` over the searches; then `jump`, for a started slot that was not
   restarted this frame: it restarts on any candidate value that is not
   finite, and otherwise applies the spec's rule.
4. The Decompressor's layers from `state` over all slots.
5. `pose`: over bones. A slot without `STARTED` takes the decompressed pose as
   its blended pose with offsets of zero first. Then every slot: the
   transition when `JUMPED`, the decay, the blended pose, and the kept
   velocity.
6. `palette_walk`, over slots, which also sets `STARTED`, then
   `palette_bind`, over bones.

The CPU never includes a search for a slot on its `FRESH` frame, and the
`jump` pass ignores one if it arrives.

The shaders were drafted and checked with naga before the tasks started; Task
6's brief carries them.

## Tasks

### Task 1: dense layers in `concerto-neural`

Crates: `concerto-neural`, and the fixtures under `crates/lmm/tests/fixtures`.

- Add the `dense` module with the types of Shared names, and
  `Network::dense()`. Read the file's graph with `tract`'s own ONNX protobuf
  types, which the crate already depends on; add no dependency unless reading
  an initializer needs one, and say which in the report. Check the calls
  against `tract-onnx` 0.23.12 in `~/.cargo/registry/src`.
- Accept exactly the chain the spec's "The networks" names: an optional
  `Sub` then `Div` on the input, each with a constant of the input's width;
  then `Gemm` and `Relu` pairs; a last `Gemm`; an optional `Mul` then `Add`
  on the output, folded into the last layer. `Gemm` must have `alpha` and
  `beta` of 1, `transA` of 0 and `transB` of 1, each read with its ONNX
  default when absent, so a `Gemm` without `transB` is refused. Each node must
  read the node before it. Anything else gives a `NotDense` naming the
  operator or the attribute.
- `DenseNetwork::run` errors on a slice of the wrong length, as
  `Network::run` does, and never panics.
- Fixtures: extend `crates/lmm/tests/fixtures/make_fixtures.py` with a second
  set built as `train.py` builds its networks, written by a seeded
  `numpy.random.default_rng`: `trained_decompressor.onnx` (7 to 70 to 36,
  output scaling and no input scaling), `trained_stepper.onnx` (7 to 8 to 12
  to 7, both scalings) and `trained_projector.onnx` (5 to 8 to 8 to 8 to 8 to
  7, both scalings), plus `tanh_stepper.onnx`, the stepper with `Tanh` in
  place of `Relu`. Keep the stepper's rates small (output deviations near
  0.2) so that 60 frames of it stay bounded, and give the input scalings
  deviations between 0.5 and 2 and one of `1e-5`. Run the script and commit
  the four files; the existing fixtures must come out byte for byte as they
  are.
- Tests: one table in `crates/neural/tests/neural/main.rs`. For each of the
  three trained fixtures, `dense()` is `Ok` and `run` matches
  `Network::run` within `1e-5` of the larger of 1 and the output's magnitude
  on four inputs, one of them zeros. For `tanh_stepper.onnx` and for the
  existing bare-`Gemm` `stepper.onnx`, the network runs; the first's
  `dense()` names `Tanh`, and the second's is `Ok` with one `Identity` layer.
- `test-budget.toml`: `crates/neural` goes from 2 to 3.
- Docs: `crates/neural/README.md`.

Done in `379ca72`, with no dependency added. What the later tasks use from
it:

- **The fixtures.** `trained_decompressor.onnx` is 7 to 70 to 36 with output
  scaling only, `trained_stepper.onnx` 7 to 8 to 12 to 7 and
  `trained_projector.onnx` 5 to 8 to 8 to 8 to 8 to 7, both with both
  scalings: dense forms of 2, 3 and 5 layers.
- **The still lane.** State lane 6, the second latent, has an input deviation
  of `1e-5` in the stepper and the projector, so its `input_scale` is 100,000.
  A model built on these fixtures must start `latent[1]` at 0: a value near 1
  puts 1e5 into the stepper and the state diverges. From zeros, 60 frames at
  1/60 s keep every scaled lane within 0.6.
- **The dense form.** `weights[row * inputs + column]`. The last layer already
  holds the output scaling. `input_scale` is `1.0 / deviation`. Without input
  scaling the offsets are zeros and the scales ones.
- **`Relu` keeps a value that is not a number.** `Activation::Relu` gives 0
  only for a sum below 0, as `tract` does, and `f32::max` would not. The
  compute shader must do the same with a comparison, not `max`, or a restart
  never fires.
- **`NotDense`** is an opaque struct with `Display`. `dense()` returns
  `&NotDense`, so `?` into `anyhow` needs `.map_err(Clone::clone)`. Its text
  for the `Tanh` fixture is "the operator Tanh where Relu, Mul or the end of
  the chain is expected".
- `DenseLayer` and `DenseNetwork` also derive `Clone, Debug, PartialEq`.
- The dense form of the three reference networks is a third copy of their
  weights, about 6.8 MB.

### Task 2: `KinematicSimulation` in `concerto-motion-matching`

Crate: `concerto-motion-matching`. Independent of Task 1.

- Move `CharacterSimulation`'s two springs into a private struct that both
  simulations hold under `#[reflect(skip)]`, whose `advance` and `predict`
  take the halflives and the sampling as parameters. `predict` writes into a
  `Vec` it is given, so the kinematic system reuses its samples' allocation.
  `CharacterSimulation`'s behaviour and its tests must not change; its
  crate-private field accesses in `systems.rs`, `displacement.rs` and the
  tests follow the move.
- Add `PredictedTrajectory`, `KinematicSimulation` and
  `move_kinematic_characters` as the spec's "The simulation" and Shared
  names. The move by `Spring::integral` comes before the springs advance.
- Register both types and the system in `MotionMatchingPlugin`.
- Tests: the scenario of the spec's Tests section, one test, where the
  crate's feature scenarios are today. It holds `DesiredMotion`, keeps the
  trajectory predicted on the first frame, steps with a delta that divides
  `sample_dt`, and asserts that at each sample's time the entity's position,
  the spring's velocity (through the next prediction or the distance moved)
  and its facing are that sample's, within the tolerance the existing
  property uses.
- `test-budget.toml`: `crates/motion-matching` goes from 69 to 70.
- Docs: `crates/motion-matching/README.md`.

Done in `019eadf`. What the later tasks use from it, and what it decided
where the spec was silent:

- **The surface.** `PredictedTrajectory { pub trajectory }` and
  `KinematicSimulation` are at the crate root; the system is
  `concerto_motion_matching::systems::move_kinematic_characters`. The
  builders are `with_velocity_halflife`, `with_rotation_halflife`,
  `with_sample_dt` and `with_sample_count`. `restart(&mut self, velocity,
  facing)` is not consuming and drops the vertical part of `velocity`.
- **What `PredictedTrajectory` holds.** Until the system first runs for the
  entity, and for ever in an edit or preview `App`, it is the default, with no
  samples: a search then finds the trajectory too short and is skipped. After
  any run its `translation` and `rotation` are the `Transform`'s, and it has
  `sample_count` samples.
- **A new simulation faces `Quat::IDENTITY`**, whatever rotation the
  `Transform` holds, and the first frame turns the entity to it. Spawn code
  calls `restart(Vec3::ZERO, facing)` and writes `DesiredMotion::rotation`.
  Whether it should adopt a placed yaw is now the spec's open question 6.
- **Order.** A system that writes `DesiredMotion` runs
  `.before(move_kinematic_characters)`, or the character follows it a frame
  late.
- **The entity has no parent**: its `Transform` is read as a world placement.
- **Cost.** About 0.75 microseconds a character a frame on one thread in a
  test build, 7.9 ms for 10,000. Each frame advances the springs
  `1 + sample_count` times, and each advance recomputes the same spring
  coefficients and repeats the velocity update inside `Spring::integral`. A
  `Spring` step that advances and integrates in one go would cut most of it;
  that is in `concerto-foundation`, outside the task.
- The scenario is in `src/systems.rs`, where the every-plugin `App` fixture
  is, and also covers the edit and preview `App`s.

### Task 3: the renderer's seams

Crates: `concerto-render`, and the struct literals of `RenderCapabilities` in
`concerto-particles`' and `concerto-skybox`' tests. Read
`.agents/reference/gotchas.md`'s Rendering section first.

- `RenderCapabilities::gpu_skinning`, from the two downlevel flags, false in
  the WebGL2 constants the tests hold. `RenderPlugin::finish` keeps a
  `RenderCapabilities` the render world already holds.
- `RenderSet::Animate`, configured in `RenderPlugin::build` with the four
  edges of the spec and not added to the chain.
- The `skin_palette` module with `SkinPaletteLayout` and `SkinPalettes`.
  `RenderPlugin::finish` inserts both only when `gpu_skinning` is true. The
  allocator hands out exact-size ranges from per-size free lists and
  otherwise bumps; growth copies the old contents with an encoder submitted
  at once, as `SkinUniforms::alloc_slot` does, and rebuilds the bind group.
- Tests: start `crates/render/tests/render/palette_skinning.rs` with one
  scenario, which Task 4 extends: two ranges do not overlap; a freed range is
  handed out again for the same size; matrices written to a range are read
  back unchanged after a growth forced by a larger allocation; and an `App`
  built with `gpu_skinning` false, through the capabilities seam, has no
  `SkinPalettes`.
- `test-budget.toml`: `crates/render` goes from 92 to 93.

Done in `c494afe`. What the later tasks use from it:

- **The surface.** `concerto_render::skin_palette`, not re-exported at the
  crate root: `SkinPaletteLayout { pub palette_layout }` and `SkinPalettes`
  with the methods of Shared names. Their constructors are crate-private, so
  only `RenderPlugin::finish` makes them, and only with `gpu_skinning`.
- **Ranges** bump from 0 with no reserved slot. A new range reads as zeros
  until written, and a reused one holds its last owner's matrices. Reuse is
  by exact length. A double free is not detected.
- **A growth** starts from 1,024 matrices, replaces `buffer()` and
  `bind_group()`, and submits its copy at once: a pass already recorded in
  the frame that writes the old buffer is lost to the new one, so ranges are
  allocated in `Extract`. Any `allocate` or `free` through `ResMut` marks the
  resource changed, so "changed" means "may have grown".
- **The seam.** `RenderPlugin::finish` keeps a `RenderCapabilities` the
  render world holds and inserts it again, so other plugins' `finish` read
  the narrowed one. Nothing stops a host claiming `gpu_skinning` on an
  adapter without it; the docs say not to.
- **The scenario** asserts one thing more than planned: a range the device's
  largest buffer cannot hold is refused and the capacity stays. Its `Scene`
  takes optional capabilities and finishes the plugins last.
- **`Animate`'s order** was checked by hand, with members in every set, with
  `Shadows` empty, and without `MaterialPlugin<StandardMaterial>`: the direct
  edge to `Prepass` only matters when `Shadows` is empty. Task 4's scenario
  guards the main pass with a copy recorded in `Animate`.
- With wgpu's default limits the largest palette is 2,097,152 matrices, and
  doubling from 1,024 lands on it exactly, so the clamp only bites on a
  device a host built with other limits.

### Task 4: palette-skinned draws

Crates: `concerto-render`, its `macros` sub-crate for the derive's attribute,
and `concerto-particles` for its `PhaseBindings` literal.

- `PaletteSkinnedPart`, `PaletteSkinnedInstances` and its `on_remove`.
- One binning system in `RenderSet::Queue`, after `clear_draw_stats`, that
  fills a crate-private resource each frame: the palette instances grouped by
  `(mesh, material)` for the main pass, the shadow casters among them grouped
  by mesh, and the same two groupings of the fallback instances (no palette)
  as `GlobalTransformRaw`. It uploads each to its own vertex buffer. Group
  with maps that keep their allocations; do not sort every instance.
- `Material::supports_palette_skinning()` and the derive's
  `palette_skinning = true`, set on `StandardMaterial`.
- `shader.wgsl` and `shadow.wgsl` under `PALETTE_SKINNED`: the instance input
  is one `u32` at location 7, and the bones come from
  `var<storage, read> palette: array<mat4x4<f32>>` at group 3 (group 1 in
  `shadow.wgsl`) in place of the uniform palette. A vertex whose weights sum
  to 0 follows bone 0. Lighting and fragment code stay one copy.
- The ordinary skinned branch of `shader.wgsl` multiplies the palette's
  rotation by the instance's for the normal matrix, as the spec's item 5.
- `MaterialPlugin<M>::finish` builds the `PALETTE_SKINNED` opaque pipelines
  when the material supports it and `gpu_skinning` is true, and adds a queue
  system that pushes one `PhaseItem` per main-pass group of this material
  into the opaque phase of each camera that draws layer 0: palette groups
  with the new pipeline and `PhaseBindings::palette`, fallback groups with
  the ordinary opaque pipeline and the uniform palette at offset 0.
  `PhasePass::draw` binds the storage palette for an item that takes it, and
  the phase systems take `Option<Res<SkinPalettes>>`.
- Depth: one system in `RenderSet::Prepass` and `PrepassSet::Cutout` draws the
  caster groups into every `DepthPassView`, with `LoadOp::Load`, as
  `render_cutout_meshes` does: palette groups with a `PALETTE_SKINNED`
  pipeline per `DepthPassKind`, fallback groups with an ordinary one per kind
  at the uniform palette's offset 0. A view with `layers` draws them only
  when it draws layer 0. `ShadowPipeline`, `AmbientOcclusionPipelines`,
  `render_shadow_maps` and `render_ambient_occlusion_depth` stay as they are.
- Draw statistics: a group is one draw in `RenderDrawStats`, for each camera
  and each shadow layer.
- Tests: extend Task 3's scenario with a camera, a directional light of one
  cascade and `ShadowPipelinePlugin`, spawning `PaletteSkinnedInstances` in
  the render world: the drawing assertions of the spec's Tests section,
  including the `App` built with `gpu_skinning` false.
- Docs: `docs/book/06-rendering.md`, `docs/scheduling.md` and the two entries
  of `.agents/reference/gotchas.md` the spec lists.

Done in `675956b`. What the later tasks use from it, and what it decided
where the spec was silent:

- **The surface.** `concerto_render::skin_palette::PaletteSkinnedPart` and
  `PaletteSkinnedInstances`, not re-exported at the crate root, as Shared
  names has them. `PaletteSkinnedInstances` is not `Clone`, since it owns its
  range. `MaterialPipeline::with_palette_pipelines` is public, as
  `with_masked_pipeline` is.
- **Inserting the component again does not free the old range.** Only removal
  and despawn do. A consumer writes the component in place through
  `Query<&mut PaletteSkinnedInstances>`, and frees a range itself when it
  swaps one.
- **A growth needs nothing of the renderer**: it takes `bind_group()` at draw
  time. A consumer with its own bind group over `buffer()` rebuilds it when
  `Res<SkinPalettes>::is_changed()`, which every `free` also sets, the hook's
  included.
- **A pass recorded in `RenderSet::Animate` in the frame of an allocation is
  drawn that frame.** The scenario asserts it for the main pass with a copy
  recorded there; for the depth passes it follows from the set order.
- **The renderer logs nothing for the fallback.** The one warning naming the
  adapter is Task 6's.
- **Nothing checks that `palette.start + bone index` stays inside the
  range.** Task 5's validation of a mesh's bone indices is the only guard.
- **Depth draws every caster whatever its material type**, while only a
  material that supports palette skinning draws a part in a camera's scene.
  A masked material on a part with a palette discards in the main pass and
  casts an uncut shadow; Task 5 refuses such materials.
- **`RenderSet::Prepass` is never empty now**: `RenderPlugin` puts the depth
  system in it, ordered after the binning. The gotchas file says so.
- An item with `palette: true` where no `SkinPalettes` exists is skipped.
- The scenario asserts four things beyond the plan: the second instance of a
  shared draw is at its own place, a vertex with no weight follows bone 0, a
  turned fallback character is lit (the only guard of the normal fix), and a
  despawned character's range is handed out again.
- Not checked on this machine: point and spot shadow maps with palette
  casters, and the ambient occlusion prepass beyond one run by hand.
- The owner's games are not in this container: a `PhaseBindings { .. }`
  literal in them needs `palette: false`.

**Two things about this machine, found while Tasks 4 and 5 ran side by side:**

- **One build directory does not serve two checkouts.** Cargo names a
  workspace crate's unit by its workspace-relative path, so a worktree
  sharing `target/` takes the other checkout's build of a crate as fresh.
  A task that runs beside another gets a build directory of its own.
- **`/dev/null` was a regular file for fifteen minutes**, because a task ran
  `rustc -o /dev/null` as root, which replaces the device with the compiler's
  output. Cargo then cached a failed `rustc` probe in
  `target/.rustc_info.json`. Never give `/dev/null` to `-o`, and check
  `stat -c %F /dev/null` when a cargo failure makes no sense.

### Task 5: the GPU skeleton's main-world half

Crates: `concerto-lmm`, `concerto-lmm-gpu` (new), the root `Cargo.toml` and
`src/lib.rs`.

- `concerto-lmm`: the three public items of Shared names, with the node
  using `bone_count` where it used the private check, so there is one copy.
- Create `concerto-lmm-gpu` with `skeleton`, `status`, `input` and `plugin`.
  `validate_gpu_skeletons` and `prepare_gpu_skeleton_inputs` as the spec's
  "Refusals" and "Inputs". One `FeatureQuery` per model, kept in a main-world
  resource and rebuilt when the model store changes. The play rate goes
  through the same rule as `AnimationBlackboard::effective_play_rate`.
- The root crate: the feature, the re-export and `DefaultPlugins`, as the
  spec's "Crates". Add the `[workspace.dependencies]` entry. Run
  `cargo metadata --format-version 1 > /dev/null` and commit `Cargo.lock`.
  Report `cargo build --locked --target wasm32-unknown-unknown --features
  learned-motion-matching`.
- Tests: the statuses table of the spec, in `crates/lmm-gpu/tests/lmm-gpu/`,
  asserting on `GpuSkeletonStatus`: one row per reason of "Refusals", one for
  a character that waits, one that plays. It needs no adapter. Build the
  model and skeleton from the fixture files of `crates/lmm/tests/fixtures`,
  not by depending on that crate's tests.
- `test-budget.toml`: `crates/lmm-gpu` is new at 1.

Done in `6bd77a6`, built in a worktree beside Task 4 and brought over. What
the later tasks use from it, and what it decided where the spec was silent:

- **`GpuSkeletonInput`** (`crates/lmm-gpu/src/input.rs`), all crate-private:
  `dt`, `play_rate` (the effective one), `search: GpuSearch` (`None`,
  `Current`, `Trajectory`) and `query: Vec<f32>`, which holds
  `feature_dims()` normalised values with 0 where no trajectory channel
  writes, and means something only when `search` is `Trajectory`. It is
  rewritten every frame in a game, and stays at rest in an edit `App`.
- **The first search.** A character whose status first reads `Playing` in the
  `Update` of frame N has its first input in that frame's `LateUpdate`, with
  a real `dt` and no search, and its first search in frame N + 1. A
  trajectory that is too short still restarts the timer, as on the node.
- **Starting the two sides together.** Assets land in their stores in
  `LateUpdate` and validation runs in `Update`, so a character spawned in the
  frame its assets are added plays one frame later than a node spawned beside
  it. A scenario lets the assets land for one `update()` before it spawns
  either side.
- **The fixture** (`tests/lmm-gpu/fixture.rs`): `OnnxFiles::trained()` and its
  variants; `Assets::of(&App)` with `skeleton(bones)` (a chain, 1 m a bone,
  inverse binds the inverse of the rest pose), `model(files, &skeleton)`
  (`F` = 5, offset `[1, -1, 0, 0, 0]`, divisors `[2, 4, 1, 1, 1]`, rate 60, a
  start of zeros), `mesh(bone_indices, bone_weights)` (one triangle) and
  `material(alpha_mode)`; and `Stage`, a renderer-less `App`. An unused
  helper fails the build, since dead code is denied in test binaries too.
- **Waiting beats refused**: a character waits while anything it names is not
  loaded, and only then takes the first refusal, model before parts.
- **A warning is logged each time the status becomes a `Refused` it does not
  already hold**, so refused, waiting, refused warns twice.
- **The node keeps calling the private check**, which `bone_count` wraps, so
  there is one copy.
- **The two systems are crate-private**, since a public one could not name
  `GpuSkeletonInput`. A game that writes `PredictedTrajectory` does it in
  `Update`.
- A play rate other than 1 allocates one `Vec` a search, in
  `MotionMatchingTrajectory::rescaled`.
- A model whose decompressor writes no bone, on a skeleton with none, passes
  validation; Task 6 treats it as having nothing to animate.
- An entity's name is `concerto_ecs::component::name::Name`.
- The plugin does not track `GpuSkeleton`'s removals yet; Task 6 adds it.
- `cargo deny` passes. It warns on a yanked `owned_ttf_parser` and on an
  ignore entry no crate matches, neither from this work.
- Not run: the inspector and the MCP tools on a `GpuSkeleton`. A throwaway
  test showed it captures and spawns as a scene component.

### Task 6: the model and the crowd on the GPU, from start to palette

Crate: `concerto-lmm-gpu`.

- `GpuModel`, `GpuCrowds`, `GpuCharacter`, `extract_gpu_skeletons` and
  `animate_gpu_skeletons`, with the buffers of Shared names.
- The passes `start`, the Decompressor's layers, `pose`, `palette_walk` and
  `palette_bind`: a character shows its model's start pose where its entity
  is, as an edit `App` shows it.
- The fallback: a character that waits or is refused, any character on an
  adapter without `gpu_skinning`, one whose model no longer matches its
  `GpuModel`, and one there is no room for, gets a `PaletteSkinnedInstances`
  with no palette. A removed `GpuSkeleton` loses its mirror's components.
- Tests: start the GPU scenario of the spec, in the crate's one test binary.
  Three characters at different transforms on the trained fixture model, and
  three `LearnedMotionMatchingNode`s on the same model. After the first
  frame, every palette matrix read from `SkinPalettes::buffer()` matches
  `entity world × forward kinematics of the pose the node's player wrote to
  its bones × inverse bind` within `1e-3`. A refused character has no
  palette.
- `test-budget.toml`: `crates/lmm-gpu` goes from 1 to 2.

Done in `ce33ce3`, with the five shaders as they were drafted. What Task 7
uses from it, and what it decided where the spec was silent:

- **Where a network's result lands.** `GpuModel::result(Role)` names the
  scratch buffer: layer `i` writes A when even and B when odd, so on the
  fixture the Decompressor ends in B and the Stepper and the Projector in A.
  `GpuModel::layers_of(Role)` indexes the layers and the crowd's dense bind
  groups, which exist for all three networks already.
- **The one `character` bind group binds `scratch_a` as `values`.** Task 7
  builds one for the Stepper's result and one for the Projector's.
- **Uploads.** `GpuCrowds::begin_frame` clears every slot's flags, `write`
  stores a character's input, `upload` writes a crowd's inputs, and
  `Crowd::write_frame` writes the `Frame` uniform. `substeps` and
  `substep_seconds` are filled; `search` is always -1. The searches, the
  queries and the most substeps are not staged yet, though their buffers
  exist and are bound.
- **Start frames.** A node starts on the second `update()` after its player
  is spawned and a GPU character on the first. The scenario spawns its
  players paused, updates once, then spawns the GPU characters and releases
  the players in the same step, so both start on the next `update()`. The
  delta is fixed at 16 ms.
- **The fixture changed**: the skeleton's rest pose is turned 0.25 rad about
  z a bone, the child has a rest scale of (1, 1.25, 0.8), and the model
  starts at features `[0.3, -0.2, 0.1, 0.25, -0.15]` and latent `[0.2, 0.0]`,
  since buffers begin zeroed and a start of zeros hid a missing start. The
  trained stepper stays bounded from it for 60 frames.
- **A second clamp on capacity.** A pass dispatches one workgroup row a slot,
  so a crowd is also held to `max_compute_workgroups_per_dimension`, 65,535
  by default. With 65 bones the byte limit bites first.
- `GpuModel`, `GpuCrowds` and the two systems are crate-private.
- A crowd's buffers are never shrunk. "No room" is one warning for the `App`.
- The scenario also asserts that a removed `GpuSkeleton` leaves no
  `PaletteSkinnedInstances`, that a model replaced by one with another start
  drops its characters to no palette, and that an `App` narrowed to no
  `gpu_skinning` draws a character with no palette.
- Not exercised: a character whose `model` changes while animated, a
  character with no room, a growth with live state, and an edit `App`.

### Task 7: stepping and searching on the GPU

Crate: `concerto-lmm-gpu`.

- The Stepper's layers and `integrate`, with the substeps of the spec; the
  uploads of `searches` and `queries`; `query`, the Projector's layers and
  `jump`; both restarts.
- Tests: extend Task 6's scenario to the spec's: the three characters each
  with its own `PredictedTrajectory`, written by the test, a search period of
  a few frames, 60 frames, every palette matrix within `1e-3` of the CPU
  node's on every frame, and at least one jump on the CPU side; the
  character on `stepper_nan.onnx` for the same frames; the character on
  `projector_nan.onnx` up to its first search.
- Docs: `crates/lmm-gpu/README.md`, and the pointer in
  `crates/lmm/README.md`.

Done in `f1230ef`, with no change to a shader. What it measured and decided:

- **The scenario** runs 60 frames of 16 ms with seven characters beside CPU
  nodes: three on their own trajectories, one of them at a play rate of 1.5
  and so on two substeps; one on the `stepper_nan` model; one on the
  `projector_nan` model; and two that enter at frame 31. The largest
  difference in any palette matrix is 1.58e-5.
- **Jumps** on the CPU side, matched on the GPU: frames 1, 25 and 37 for the
  three, and frame 32 for both newcomers, from a search with no trajectory.
- **A growth mid-motion**: 600 bystanders join at frame 20, the crowd grows
  from 64 to 1,024 slots and the palettes from 1,024 to 2,048 matrices, and
  the comparison goes on.
- **A reused slot**: at frame 30 one bystander loses its `GpuSkeleton` and
  another is refused; the two newcomers take their slots and palettes and
  start from the model's start.
- **The scenario's tolerance and halflife are not the defaults**:
  `same_state_tolerance` 0.5 and `blend_halflife` 0.15 on both sides, since
  with 0.1 one jump sat 0.004 from its threshold. Every decision is then at
  least 0.14 from its threshold.
- **The fixture's Projector answers nearly the same for every query**, so the
  trajectories reach 3.5 to 6.75 m to pass the "nearer" test.
- **The `projector_nan` character is compared on two frames only**: its first
  search, and so its restart, is on frame 1, where both sides still show the
  start pose.
- Broken on purpose, each of these fails the scenario: no Stepper rounds, no
  search passes, a growth that does not copy `state`, no `FRESH` on a reused
  slot.
- Not exercised: a `model` changed while animated, a character with no room,
  an edit `App`, a trajectory that is too short, a play rate of 0, and the
  inspector and MCP `inspect` on the status.
- Only Mesa's software Vulkan driver has run any of it.

### Task 8: the benchmark

Crate: `concerto-benches`.

- `gpu_crowd`: a frame of 100, 1,000 and 10,000 characters on the reference
  network sizes, as the spec's Tests section, on a frame with no search and
  on one where every character searches. Build the networks as `train.py`
  does, which `learned_motion_matching`'s `Tanh` chain is not. Each character
  wears one small skinned mesh, under one camera and one directional light.
- Docs: `docs/testing.md`.

Done in `12b4244`:

- **To run it:** `cargo bench -p concerto-benches --features run --bench
  gpu_crowd`, and `-- '/100$'` for one size alone, since a plain `100` also
  matches 1000 and 10000. A line reads
  `gpu_crowd_256_triangles/<no_search|every_character_searches>/<count>` and
  is the time of one frame, the wait for the GPU included.
- **An `App` is built only for a selected benchmark**, the first time
  criterion calls it, so a filter for 100 never spawns 10,000 characters.
- **Its setup panics** unless every character's status is `Playing`, its
  render entity has a palette, and the camera recorded a draw.
- **The model** has the reference sizes with seeded weights, written as
  `train.py` writes them. The Stepper's output deviation is 0.01, so states
  stay bounded over the thousands of frames criterion runs. `no_search` uses
  a period of `f32::MAX`; its one search, on the frame after the start, falls
  in the four warm-up frames.
- **The `run` feature now turns on the root crate's
  `learned-motion-matching`**, for every benchmark.
- **On the software driver**, where the numbers mean nothing, a frame of
  100, 1,000 and 10,000 characters took 38 ms, 186 ms and 1.38 s with no
  search, and 53 ms, 303 ms and 2.39 s with every character searching. At
  10,000 the palettes grew to 1,048,576 matrices with 650,000 in use, and no
  character was refused.
- With no adapter it prints the `SKIPPED` line and exits 0.
- `CARGO_BUILD_WARNINGS=deny cargo clippy -p concerto-benches --all-targets
  --features run` fails on cargo's unused-dependency warning for `concerto`
  and `criterion`. That is #1109, on `master` too, and no line of the done
  gate turns `run` on.

### Task 9: the remaining documentation

- `docs/book/07-animation.md`, `docs/book/11-crate-map.md`,
  `.agents/reference/architecture.md` and `AGENTS.md`, as the spec lists.

Done in `e927892`, before Tasks 8 and 10, which had not started:

- The book's chapter 7 has a "GPU skeletons" section after "Learned motion
  matching"; the crate map has an `lmm-gpu` row; the architecture reference
  and `AGENTS.md`'s "Read when relevant" name the crate.
- `docs/testing.md` says nothing of `gpu_crowd` yet; Task 8 adds it.
- The crate map has no row for `motion-matching`, `bvh`,
  `motion-matching-editor`, `texture-editor` or `benches`; none was added.
- `docs/book/06-rendering.md`'s "Characters skinned on the GPU" names no
  crate and does not link to the new section.
- `crates/lmm-gpu/README.md` says an edit `App` shows the start pose and that
  the inspector and MCP `inspect` show the status. Neither has been run.

### Task 10: the demo

Waited on the spec's open question 1. The owner gave no answer, so it was
built on the default the session announced: a self-contained example,
`examples/crowd`.

Done in `1ddc7b8`, `f053b93` and `c7614c5`, the last holding only the trained
files so the owner can drop them:

- **To run it:** `cargo run -p crowd --release -- --characters 5000`. The
  panel shows the count, how many are `Playing`, and the frame time. The up
  arrow doubles the crowd; a smaller crowd needs a restart (#1252).
- **Everything in it is made in code:** a 19-bone mannequin of 228 triangles,
  ten gait routines giving 152.5 s of clips at 30 keys a second, and a model
  trained from them here with `export_training`, `train.py` and
  `import_training`. `--train <work dir>` makes the model again.
- **The trained files** are 5.35 MB: `decompressor.onnx`, `stepper.onnx`,
  `projector.onnx` and `model.toml` under `examples/crowd/model/`. A
  `build.rs` sets `cfg(trained)` when they are there, so the example builds
  without them and then only says how to train.
- **Training ran 13,000 iterations in nine minutes** on the CPU. Pose error:
  mean 0.5 cm, 99th centile 1.6 cm, largest 3.1 cm. The losses were still
  falling, so a longer run would do better.
- **`--capture <dir>`** draws the demo to numbered pictures with no window,
  at a fixed 1/60 s. It is how the demo was looked at here: 200 mannequins in
  four colours on a lit ground under a sky, upright, mid-stride, with
  shadows, and moving between pictures.
- **It does not turn on the root crate's `learned-motion-matching`.** It
  depends on the four crates directly and registers their plugins after
  `DefaultPlugins`, unless `is_plugin_added` says they are there, so the
  `--workspace` gate lines compile the root crate as before.
- **On the software driver** a frame took 0.085 s at 200 characters, 0.37 s
  at 2,000, 2.4 s at 20,000 and 7.4 s at 65,535, the most one model
  animates. All of them reported `Playing`.
- **Never run:** the window, the up arrow, a real GPU, a browser.
- **It found an engine bug:** `Transform::look_at` and `look_to` give the
  inverse of the rotation they document (#1256). The demo aims its camera
  with its own yaw and pitch, and the `gpu_crowd` benchmark, whose camera had
  faced the sky, was fixed the same way in `cd28b1c`; its frames at 100
  characters went from 34 ms to 69 ms on the software driver once they held
  the crowd's rasterisation.
- **It also filed:** #1257, nothing tells the main world whether a `Playing`
  character is really animated; #1258, `StandardMaterial` has no roughness
  builder and `Time` no elapsed total.
- Spawning waits until `AssetServer::is_loading()` is false, or every
  character's first search falls on the frame the model lands.

## After the last task

The full done gate of `AGENTS.md`, then a `branch-reviewer` pass over the
branch against the spec.

**Where the work stood on 2026-12-25**, with Tasks 1 to 9 done and Task 10
not started. The gate below ran at `e927892`, before Task 8, which changed
only `crates/benches` and `docs/testing.md`:

- **The full done gate was run once**, from a clean build directory, on
  Mesa's software Vulkan driver. Every command passed but
  `cargo test --locked --workspace`, which failed three play-mode tests of
  `concerto-editor`: `mcp::play_answers_once…`, `mcp::play_runs_the_game…`
  and `mcp::send_input_hands_input…`. Their messages are those of #1209, word
  for word, so they are that issue and not this branch. Run without stopping
  at the first failing binary, the workspace passed 1,095 tests and failed
  those three. Run again with no adapter visible, as on a CI runner
  (`VK_DRIVER_FILES` naming a file that does not exist), all 1,098 passed:
  the three fail only where an adapter is, and the GPU scenarios of
  `concerto-render` and `concerto-lmm-gpu` print their `SKIPPED` line and
  pass.
- **No real GPU has run anything.** The first thing to do on one is
  `CONCERTO_REQUIRE_GPU=1 cargo test -p concerto-render palette_skinning` and
  `CONCERTO_REQUIRE_GPU=1 cargo test -p concerto-lmm-gpu`.
- **The `branch-reviewer` pass** read the branch at `b7a7436` and ran
  nothing. Its verdict was ready after fixes, with nothing blocking. It found
  every uploaded struct, bind group and dispatch right against the shaders,
  no two invocations of a dispatch writing one element, and the size clamps
  in place.
- **Twelve of its findings are fixed**, in `0eecda0` and `cfd0158`:
  - the scenario now films one character with a 64 by 64 camera and checks,
    on the frame it starts, that the picture is covered where the character
    stands and nowhere else, so the palette a frame draws is the one that
    frame's compute pass wrote;
  - `Relu` is decided on the sum's bits, and the least halflife is applied
    before the upload, so neither leans on how a driver treats a value that
    is not a number;
  - a status written by hand is put right at the next update;
  - an influence whose weight is not above 0 reads no palette matrix;
  - a palette growth is learned through change detection on `SkinPalettes`;
  - `GpuModel::matches` also compares the skeleton and the networks named;
  - a changed `model` restarts the character's search schedule, which the
    scenario now covers at frame 42, with the re-seat it causes;
  - a model whose weights do not fit one binding stays unprepared with one
    warning, checked only with the limit forced down;
  - `CharacterInput` lost its unused `search` word, and its `palette` moved
    from byte 96 to 92, in both twins;
  - the README's sentences on changing parts and on editing, a registry
    assertion in the statuses table, and a doc comment on a private field.
- **Four findings became issues**, each blocked by #1235: #1252, a crowd's
  passes run over its highest slot count ever and its Stepper rounds over
  every slot; #1253, a part with no material casts a shadow with no body;
  #1254, pipelines, weights, revalidation and growth paid for when unused;
  #1255, the motion matching tests that read private spring fields.
- **The review could not check**, and the owner's machine can: any real GPU,
  Metal and native GL above all; a `GpuSkeleton` under a camera and a light,
  its shadows in cascades and in point and spot maps, ambient occlusion,
  lighting on turned characters, a jump with no pop; the start pose in an
  edit `App`; the bind pose and its one warning in a browser; `set_property`,
  `list_push`, `list_remove`, `inspect` and the asset pickers on a
  `GpuSkeleton`.
- **A second pass of the `branch-reviewer`**, on the fixes, the benchmark and
  the demo at `7e14f4b`, again reading only: ready after fixes, nothing
  blocking, every one of the twelve fixes closing its finding, and no rule
  broken in the example or the benchmark. What it found was fixed in
  `c4ab875`, `02d7b37`, `2d4dc34` and `b79f1fc`:
  - a capture that ended within a second of wall time printed no characters,
    since the readout had not refreshed; the capture now counts them itself
    and the panel also refreshes every 60 frames;
  - the benchmark's frame of 16,666,667 ns sat on the edge between one
    Stepper round and two, and is now 16 ms; `docs/testing.md` says what a
    frame holds and that it holds no `KinematicSimulation`;
  - the example printed no warning, and now prints them by default;
  - `model.toml` holds how the trajectory is sampled, and each character's
    simulation uses it; the model's channels are still the engine's
    `reference_channels()`, so a change to that function means training
    again;
  - the example README's draw counts, this spec's words on the demo, and two
    sentences of `AGENTS.md`: the Python packages are also for the example's
    `--train`, and that flow is named beside the rule against saving under
    `examples/*`, which the owner should read.
- **The full done gate ran on the final tree**, `b79f1fc`, clean. Every
  command passed but the workspace tests on the software adapter, with the
  same three editor tests of #1209 failing and 1,095 passing; with no
  adapter all 1,098 passed.
- **For the owner to decide:** the three `.onnx` files of the example, 5.35
  MB, are plain blobs, since `.gitattributes` has no LFS rule for them; and
  whether the `AGENTS.md` sentence on the example's `--train` stays.
- **Still to do:** the issues for the spec's follow-ups, once the owner
  approves the spec. An issue
  that needs this work merged carries a `Blocked by #1235` line, or the
  pipeline takes it at once.
- **The owner's games** need `palette: false` in any `PhaseBindings { .. }`
  literal and `gpu_skinning` in any `RenderCapabilities { .. }` literal.
- **`master` is merged in** (`1a9646b`). #1238 was squashed onto `master`
  as the very tree this branch started from, so the merge changed no file,
  and a pull request from this branch holds this work alone.
- **#1235** is this work's issue. It is labelled `agent`, `agent:local` and
  `agent:spec`, and its body says `Blocked by #1232`. #1232 is still open
  after #1238 merged, so nothing takes #1235 yet; once #1232 closes, the
  local pipeline would start #1235 afresh, with questions and a spec of its
  own, unless the owner takes `agent` off it or a pull request from this
  branch closes it.
- Filed from this work: #1251, the test budget script counting a worktree
  nested in the checkout.
- **The dense kernel was rewritten on 2026-12-25** (#1261), after the first
  run on a real GPU showed that 98 % of the compute pass was `dense.wgsl`. A
  thread computed one output of one character; it now computes four outputs of
  sixteen. The `gpu_crowd` benchmark on an RTX 3060 Laptop GPU, in ms a frame
  with no search and with every character searching: 100 characters went from
  1.26 and 1.81 to 1.01 and 1.37, 1,000 from 6.24 and 11.68 to 1.92 and 2.76,
  and 10,000 from 57.0 and 109.5 to 12.5 and 24.3. A layer's last tile of
  rows reads and writes the buffer's last row again where the buffer ends
  inside it, so no thread writes past the characters the buffers hold.
