# GPU crowds: learned motion matching on the GPU

Status: awaiting the owner's approval.

A `LearnedMotionMatchingNode` (`concerto-lmm`) runs three small networks on
the CPU through `tract`. On the 4-core container the feature was built in,
that costs about 0.18 ms per character per frame, and 0.38 ms on a frame that
searches. That is fine for a few characters and too slow for a crowd.

This spec adds a second way to play a `LearnedMotionModel`: a separate kind of
skeleton whose whole animation runs in compute shaders. Its bone palette
never leaves the GPU, and its characters are drawn instanced. It is #1235's
GPU half.

## Goal

- **A `GpuSkeleton`:** one entity per character, naming a `LearnedMotionModel`
  and the skinned meshes it wears. It has no animation graph and no bone
  entities.
- **Every step of the learned node on the GPU:** the Stepper, the projection
  and its jump decision, the Decompressor, inertialization, forward kinematics
  and the palette. The CPU uploads inputs and never reads anything back, in a
  game or in the editor.
- **Instanced drawing.** Characters that share a mesh, a `StandardMaterial` and
  a model are drawn as one instanced call in the main pass, and as one call
  per mesh in the shadow passes and the ambient occlusion prepass.
- **A physics-free character simulation** that moves the entity and predicts
  the trajectory the search reads.
- **Hundreds of characters in a scene.**

## Decisions taken with the owner

| Question | Decision |
|---|---|
| What it is | A separate kind of skeleton. It plays a learned motion model only, and has no animation graph. |
| Readback | None, in games and in the editor. |
| Movement | Code-driven. The entity's `Transform` comes from the CPU simulation, and the learned pose is drawn relative to the simulation bone placed there. The network's root velocity is ignored, as `Synchronization` with `data_factor` 0 ignores root motion today. |
| Trajectory | A new physics-free simulation with the same springs as `CharacterSimulation`. Collisions and navigation are the game's. |
| Web and adapters without compute | Native only. Where the adapter lacks compute shaders or storage buffers in vertex shaders, as WebGL2 does, a GPU skeleton draws its meshes unanimated and logs one warning. |
| Attachments | None in the first version. |
| Spawning | One entity per character, with no scene and no bone entities. |
| Crate | A new engine crate, `concerto-lmm-gpu`, under the existing `learned-motion-matching` feature. `concerto-lmm` stays renderer-free. |
| Scale | Hundreds of characters, drawn instanced. |
| Culling | None at first: a GPU character is drawn in every view, as a skinned mesh is today. |
| Shadows | Cast, with `NotShadowCaster` to opt one out. |
| Characters in lockstep | Nothing in the first version. Characters diverge through their trajectories; only characters with identical inputs stay in sync. |
| Editor | A scene component, placed, edited and saved like any other. The existing scene tools reach it over MCP. |
| Weights | Stored in the model at import as plain arrays. The GPU crate reads no ONNX. |
| Materials | `StandardMaterial` only. |
| CI | GPU tests run in CI once #1239 installs Mesa's software Vulkan driver on the Ubuntu runner. |

## How others do it

Bevy animates on the CPU, like Concerto. It skins in the vertex shader from a
joint palette uploaded each frame, held in a storage buffer on platforms that
allow it. That is the binding this spec adds; I have not checked Bevy's source
for the details. Bevy has no GPU animation.

Unreal and Unity keep their animation graphs on the CPU and offer GPU skinning
and a skin cache. Their crowd tools cut the per-character CPU cost rather than
move animation to the GPU. Unreal's Mass uses animation sharing and vertex
animation textures. Running a learned motion matching model entirely in
compute shaders, with no CPU copy of the pose, has no equivalent in them that
I know of.

## What exists today

- **No compute code.** No compute pipeline, no storage binding and no
  `var<storage>` in any shader. Nothing checks `DownlevelFlags::COMPUTE_SHADERS`
  or `DownlevelFlags::VERTEX_STORAGE`. `RenderCapabilities` holds five flags,
  none about compute.
- **One pipeline per material and sample count.** The vertex shader branches
  on the bone weights. The palette is a uniform buffer bound with a dynamic
  offset per skinned draw, at group 3 in `shader.wgsl` and group 1 in
  `shadow.wgsl`. `shadow.wgsl` also serves the ambient occlusion and cutout
  prepasses.
- **Batching.** Skinned meshes are never batched or culled, because each needs
  its own offset. Static meshes are drawn instanced, with the model matrix as
  per-instance vertex data. The main pass bins by `(material, mesh)`; the
  shadow and ambient occlusion prepasses bin by mesh only, each with one
  pipeline of its own.
- **The render schedule is a fixed chain of sets:**
  `Lights → Queue → Shadows → Background → Draw → Transparent → Tonemap →
  Overlay`.
  - `Prepass` and `PostProcess` hang off it with their own edges.
  - An empty set in a chain silently drops its neighbours' ordering
    (`.agents/reference/gotchas.md`, #867).
  - All of it records into one command encoder per frame, submitted in
    `LateRender`.
- **Rendering is not pipelined.** Main update, extract and render run in turn
  on one thread.
- **The render world runs every system in every role.** Only the main world
  filters systems by `.at_edit_time()`.
- **A render asset is prepared once** and never prepared again.
  `AssetPreparationError` has one variant, `NotReady`, retried every frame.
- **WebGL2's limits allow no storage buffer in any shader stage**, and wasm
  requests those limits.
- **`CharacterSimulation` has no physics in it.** Its springs are
  crate-private. Physics lives in the systems that drive a body.
- **A model holds its networks only as ONNX bytes.**
  - The pattern `train.py` writes: an optional input scaling (`Sub`, `Div`),
    `Gemm` and `Relu` per hidden layer, a final `Gemm`, and an optional output
    scaling (`Mul`, `Add`).
  - The three exported networks use `Relu` only.
  - `train.py` carries its own copy of `TRAINING_VERSION` and refuses a
    manifest of any other version.

## Crates

| Crate | Layer | Change |
|---|---|---|
| `concerto-render` | engine | Compute support, a storage palette, and instanced palette-skinned draws with their fallback; see [The renderer](#the-renderer) |
| `concerto-motion-matching` | engine | `KinematicSimulation` and `PredictedTrajectory`; see [The simulation](#the-simulation) |
| `concerto-lmm` | engine | The import stores each network's dense layers; see [The model](#the-model) |
| `concerto-lmm-gpu`, new, in `crates/lmm-gpu` | engine | `GpuSkeleton`, its inputs, the compute passes, `GpuModel`, and the plugin |

The root crate's `learned-motion-matching` feature also enables
`concerto-lmm-gpu`. The root re-exports it as `concerto::lmm_gpu`, and
`DefaultPlugins` registers its plugin beside `LearnedMotionMatchingPlugin`.
The crate builds on every target, so a scene holding a `GpuSkeleton` loads
everywhere. Whether a character animates is decided at run time by the
adapter; see [Fallback](#fallback).

## The model

`concerto-lmm` gains these types, all deriving `Tagged`:

```rust
pub struct DenseNetworks { pub decompressor: DenseNetwork, pub stepper: DenseNetwork, pub projector: DenseNetwork }
pub struct DenseNetwork {
    pub input_offset: Vec<f32>,
    pub input_scale: Vec<f32>,
    pub layers: Vec<DenseLayer>,
}
pub struct DenseLayer {
    pub inputs: usize,
    pub outputs: usize,
    pub weights: Vec<f32>,
    pub bias: Vec<f32>,
    pub activation: Activation,
}
pub enum Activation { Relu, Identity }
```

**What a network computes.**
- Its input is `(x - input_offset) * input_scale`. The input scaling stays
  explicit because folding it into the first layer loses precision in `f32`:
  `train.py` divides by deviations as small as `1e-5`.
- The output scaling is folded into the last layer, which is exact enough.
- `weights` are row-major: `outputs` rows of `inputs` each.

**How the import reads it.**
- `DenseNetwork::from_onnx(bytes)` reads the file with
  `tract_onnx::onnx().proto_model_for_read` and `tract_onnx::tensor::load_tensor`.
- It accepts exactly the pattern `train.py` writes: `Gemm` with `alpha = beta
  = 1`, `transA = 0` and `transB = 1`.
- It refuses anything else with an error naming the network and the operator
  or attribute it did not expect.
- The function is public, so tests convert their fixtures with it.

**How the model stores it.**
- `TrainedModel` gains `dense: Option<DenseNetworks>` with
  `#[tagged(default)]`, so a model stored before still loads.
- `with_dense(DenseNetworks)` sets it, and `dense_networks()` reads it. The
  five callers of `TrainedModel::new` stay as they are.

**The import's check.** On every tenth frame of the dataset, each dense
network's output must match `tract`'s within `1e-4` relative to the output's
deviation in the dataset. A model that fails is refused, naming the network
and the frame.

**`TRAINING_VERSION` goes from 1 to 2,** in `crates/lmm/src/key.rs` and in
`train.py`'s own constant together.
- A model trained before reads as `Stale` and is trained again.
- No model has been trained for real yet, so nothing is lost. When the owner
  took this decision I said it meant a re-import; it means a retraining.
- The rule for raising the version, in `crates/lmm/README.md` and in the
  learned motion matching spec, now reads: raise it when the export, the
  script or the import changes what a trained model holds.

The CPU node keeps running the ONNX networks through `tract`. Moving it onto
the dense networks, which would drop `tract`, is a follow-up.

## The simulation

`concerto-motion-matching` gains two components.

**`PredictedTrajectory`** is a public component holding a
`MotionMatchingTrajectory`. A game may write it itself to drive a crowd from
its own steering, without `KinematicSimulation`.

**`KinematicSimulation`** requires `DesiredMotion`, `Transform` and
`PredictedTrajectory`.

| Field | Meaning | Default |
|---|---|---|
| `velocity_halflife`, `rotation_halflife` | as on `CharacterSimulation` | 0.27 s |
| `sample_dt`, `sample_count` | trajectory sampling; must match the model | 1/3 s, 3 |

Each `Update`, `move_kinematic_characters`:
- advances the velocity and facing springs toward `DesiredMotion` by the
  frame's delta;
- moves the entity's `Transform` translation by the spring's velocity times
  the delta, on the ground plane, and sets its rotation to the facing;
- writes the predicted path into `PredictedTrajectory`.

The springs are shared with `CharacterSimulation`, not copied. Both hold them
in a private `#[reflect(skip)]` struct whose `advance` and `predict` take the
halflives and the sampling as parameters.

There is no body, no collision and no fixed step; the height is whatever the
`Transform` holds. The system is unmarked, so it runs in a game and not in an
edit or preview `App`.

## The skeleton

`concerto-lmm-gpu` gains `GpuSkeleton`, a reflected scene component that
requires `Transform` and `SyncWithRenderWorld`:

| Field | Meaning | Default |
|---|---|---|
| `model` | the `LearnedMotionModel` to play | none |
| `parts` | `GpuMeshPart { mesh, material }`: the skinned meshes the character wears, each with a `StandardMaterial` | empty |
| `search_period`, `velocity_change_threshold`, `rotation_change_threshold`, `same_state_tolerance`, `blend_halflife`, `play_rate` | as on `LearnedMotionMatchingNode` | as there |

It has `new(model)`, a `with_<field>` builder per field, and
`with_part(mesh, material)`.

- **No mesh components.** A `GpuSkeleton` entity carries no `MeshComponent`
  or `MaterialComponent`: its parts are drawn only through the palette path.
- **The meshes must be skinned to the model's skeleton, bone for bone.** As on
  the CPU motion matching path, the skeleton's root must have no transform
  above it, since the palette is built from the model's skeleton alone.
- **No `play_rate_param`.** With no graph there is no blackboard, so a game
  changes `play_rate` on the component.
- **No viewport picking.** A character has no `MeshComponent` or `Aabb`, so it
  cannot be clicked in the viewport. It is selected in the hierarchy, or with
  MCP `select`.

### Inputs

One main-world system, `prepare_gpu_skeleton_inputs`, runs in `LateUpdate`, so
it reads this frame's `PredictedTrajectory` whoever wrote it in `Update`. It
is unmarked, so it does not run in an edit or preview `App`. For each
character it writes a private component, `GpuSkeletonInput`, holding:

- **`dt` and the play rate**, and the world transform;
- **whether a search is due.** A private `SearchSchedule` per character is
  ticked as the CPU node ticks it, including its forced searches. A search is
  never due at a play rate of 0.
- **the trajectory part of the query, or none.** The trajectory is first
  rescaled by the play rate, as the CPU node does. Its values come from the
  model's live channels through `FeatureQuery::write_trajectory`, and are
  normalised with the model's `offset` and `divisors`.
  - A character with no `PredictedTrajectory` has none, and every search uses
    its current features.
  - A trajectory with fewer samples than the model's `sample_count`
    (`TrajectoryTooShort`) also has none, and the search is skipped, as on the
    CPU node.

The extraction uploads `GpuSkeletonInput`. When the component is missing, it
uploads `dt` 0 and no search, which is what an edit `App` gives.

### Refusals

Each refusal logs one warning naming the character and draws its parts through
the [fallback](#fallback):
- the model is missing, still loading, untrained, or has no dense networks;
- a channel of the model is not live;
- the model's bone count differs from its skeleton's;
- a part's mesh names a bone index the skeleton does not have;
- a part's material is blended or alpha-masked.

`validate_gpu_skeletons` runs these checks. It is marked `.at_edit_time()`, so
the warnings also show while editing.

## The renderer

`concerto-render` gains the following. None of it knows about learned motion
matching. All of it exists only when `RenderCapabilities::gpu_skinning` is
true: no storage buffer, storage layout or `PALETTE_SKINNED` pipeline is
created on an adapter without it, so a WebGL2 game starts as it does today.

1. **`RenderCapabilities::gpu_skinning`.** True when the adapter has
   `DownlevelFlags::COMPUTE_SHADERS` and `DownlevelFlags::VERTEX_STORAGE`.
   `Gpu` requests no new feature: wgpu's default native limits allow 8 storage
   buffers per stage and 128 MiB per binding.
2. **`RenderSet::Animate`.** A public set configured with its own edges:
   `.after(RenderSet::Queue)`, `.before(RenderSet::Shadows)`,
   `.before(RenderSet::Prepass)` and `.before(RenderSet::Background)`. It is
   not added to the chain, so a game with no system in it keeps the chain's
   order (#867). A system in it records compute passes into the frame's
   encoder, and every later pass sees what it wrote.
3. **`SkinPalettes`.** A render-world resource owning one storage buffer of
   `mat4x4<f32>`.
   - `allocate(bones)` and `free(range)` hand out contiguous ranges, and a
     public bind group layout lets another crate write the buffer from a
     compute shader.
   - The buffer grows by doubling and copies its contents.
   - A crate learns that the buffer was replaced through change detection on
     the resource, and rebuilds its bind groups.
   - A palette holds world-space matrices, as the uniform palette does.
4. **`PaletteSkinnedInstances`.** A render-world component on a render
   entity's mirror, one per character, holding `parts:
   Vec<PaletteSkinnedPart>`. A part has `mesh`, `material`, `palette` (the
   first matrix of its range) and `casts_shadows`.
   - **Main pass:** a part is binned by `(material, mesh)` in bins of its own,
     beside the existing ones.
   - **Per-instance data** is the palette's first index, a `u32`, in an
     instance buffer of its own, in place of the model matrix.
   - **`StandardMaterial`'s pipeline** gains a `PALETTE_SKINNED` variant
     through a new `Material` hook, `supports_palette_skinning()`, false by
     default. Under the shader def, `shader.wgsl`'s vertex shader reads its
     bones from the storage buffer at `palette + bone_index`. The storage
     palette takes group 3 in place of the uniform palette, since native
     allows 4 bind groups. Lighting and fragment code stay one copy.
   - **Shadow and ambient occlusion prepasses:** each part that casts
     shadows is binned by mesh. `ShadowPipeline` and
     `AmbientOcclusionPipelines` gain the same variant, from the same shader
     def in `shadow.wgsl`, with the storage palette at group 1.
   - **`PhaseBindings`** gains the storage palette's bind group beside the
     uniform one.
   - **Cameras.** Parts have no render layers and are drawn in every camera.
   - **Lifecycle.** The component's `on_remove` hook frees its palette ranges.
   - **The fallback.** Without `gpu_skinning`, each part is binned as an
     ordinary unskinned instance with the world matrix the component carries.
     Slot 0 of the uniform palette is identity, so the mesh shows its bind
     pose; see [Fallback](#fallback).

The existing uniform palette, `SkeletonComponent` and every current skinned
mesh are unchanged.

## The passes

`concerto-lmm-gpu` records these in `RenderSet::Animate`, each frame, for each
model that has characters. They follow the CPU node step by step;
`crates/lmm/src/state.rs` is the reference.

1. **Start.** A character on its first frame, or restarting, takes the model's
   start state. It does nothing else that frame: no step, no search. A
   restart blends from the pose it was showing.
2. **Step.** The Stepper over the other characters, with `dt * play_rate`
   seconds of animation cut into `clamp(ceil(dt * play_rate * rate), 1, 8)`
   equal substeps. A substep may exceed `1 / rate` when the frame is long, as
   on the CPU. A character with fewer substeps than the model's most sits out
   the rest. `x` and `z` integrate the Stepper's rate.
3. **Project.** The Projector over the characters whose search is due, from a
   compacted list the CPU uploads.
   - The jump rule compares squared distances, as the CPU node does: the
     candidate must be nearer the query than `x`, and farther from `x` than
     `same_state_tolerance`. With no trajectory part, only the second test
     applies.
   - A taken candidate replaces `x` and `z`, and marks the character as having
     jumped.
4. **Decompress.** The Decompressor over every character, writing its pose,
   pose velocities and root velocities.
5. **Pose.** One thread per bone. The rotation is rebuilt from its two
   columns, and inertialization runs, ported from `Inertializer`.
   - On a jump, the transition starts from the current blended pose. Its
     source velocity is the finite difference from the previous blended pose
     over the last frame's delta, or the decompressed velocity times the play
     rate when that delta was 0. The destination velocity is the new pose's,
     times the play rate.
   - Every frame the offsets then decay with `blend_halflife`.
   - Scale is the rest pose's.
6. **Palette.** One thread per character walks its bones in order, parents
   before children, as the `Skeleton` asset guarantees. It writes
   `character_world × model_space × inverse_bind` into the character's
   palette range.

**Implementation notes:**
- A dense layer is one dispatch, with one workgroup per character and tile of
  outputs. Activations ping-pong between two scratch buffers per model.
- Root velocities are computed and dropped, since the Decompressor outputs
  them.

**Numerical failure.** A NaN or an infinity in `x` or `z` after a step or a
projection restarts the character on the GPU. The GPU cannot tell the CPU,
so the character's `SearchSchedule` does not restart, where the CPU node's
does; the search timing then differs until its next search.

**Per-character state** lives in per-model storage buffers, in slots the CPU
allocates when a character's model is ready. It holds `x`, `z`, the blended
local pose, the previous blended pose, the last frame's delta, the
inertializer's offsets, and the started and jumped flags.
- The buffers grow by doubling and copy their contents.
- Editing a character's `model` or `parts` frees its slot and its palette
  ranges and allocates new ones, so it starts again.
- A despawned character frees both through the render component's
  `on_remove` hook.
- A character whose `GpuSkeleton` is removed keeps drawing until it is
  despawned, as other extracted components do.

## The model on the GPU

`GpuModel` is a `RenderAsset` of `LearnedMotionModel`. It holds:

- one storage buffer per network, with its input scaling, its layers' weights
  and biases, and their widths and activations;
- the start state;
- the skeleton's parents, rest pose and inverse bind poses.

Preparation returns `NotReady` until the model's skeleton has loaded. For a
model that cannot be played (untrained, or with no dense networks), it also
returns `NotReady`, which the render-asset system retries silently. The
character's warning comes from `validate_gpu_skeletons` in the main world.

A render asset is never prepared again. A model retrained while a game runs
keeps its old networks until the game restarts. The editor hosts a game in
its own `App`, so pressing play again picks up the new networks.

## Fallback

When `RenderCapabilities::gpu_skinning` is false, which includes every WebGL2
adapter, no compute pass runs and none of the renderer's palette resources
exist. Each part is drawn through the ordinary mesh path at the entity's
transform, so the character shows its meshes' bind pose. One warning is
logged, naming the adapter. The same fallback draws a character that a
[refusal](#refusals) names. The CPU node is not used as a fallback.

## Editing

- **A scene component.** `GpuSkeleton` is placed, edited in the inspector and
  saved with the scene. `model`, and each part's `mesh` and `material`, are
  picked with the existing asset pickers; `concerto-lmm-editor` already names
  `LearnedMotionModel` in the editor's `AssetServer`. No new MCP tool is
  needed: `set_property`, `list_push` and `list_remove` reach every field.
- **While editing.** The render world runs everything, so the passes run in
  the edit `App` too. `prepare_gpu_skeleton_inputs` does not, so every
  character gets `dt` 0 and no search. It shows the model's start pose and
  does not move.
- **While the game plays,** it animates as in a shipped game.
- **No inspection.** The editor shows only a character's inputs and settings,
  and the model's training report. To debug what the networks do, put the
  same model on a `LearnedMotionMatchingNode`.

## Tests

The GPU scenarios skip in CI until #1239 lands, as GPU tests do today, and run
locally on a machine with an adapter, including Mesa's software driver.

- **A new fixture.** `make_fixtures.py` writes a second set of three networks
  in exactly `train.py`'s pattern: input scaling, one hidden `Relu` layer of 8,
  and output scaling. The bare-`Gemm` fixtures do not exercise the input
  scaling, the folding or the ping-pong.
- **`concerto-lmm-gpu` scenario.** One scenario with three characters on the
  new fixture model, each with its own trajectory, and one search due every
  few frames.
  - It runs 60 frames on the GPU and, side by side, on three
    `LearnedMotionMatchingNode`s fed the same inputs.
  - It asserts that every palette matrix matches the one built on the CPU
    from the node's pose, within `1e-3`. A jump taken on a different frame
    would fail this.
  - It reads the palette through `SkinPalettes`' public buffer. No game or
    editor path reads it.
- **`concerto-lmm-gpu` edge cases.** One table, run without an adapter, of
  the refusals: each logs one warning and draws through the fallback.
- **`concerto-render`.** One scenario with `ShadowPipelinePlugin` and a light:
  - palette-skinned parts sharing a mesh and a material draw in one main-pass
    call;
  - a part with `casts_shadows: false` is left out of the shadow views;
  - without `gpu_skinning`, the parts draw as ordinary instances.
  The ambient occlusion prepass records no draw statistics, so it has nothing
  to assert.
- **`concerto-motion-matching`.** One scenario: a `KinematicSimulation` given a
  desired velocity moves its `Transform` and writes a `PredictedTrajectory`
  equal to what `CharacterSimulation`'s springs predict for the same input.
- **`concerto-lmm`.** The training scenario gains one assertion: an ONNX file
  with an operator the import does not expect is refused, naming the network.
- **`test-budget.toml`.**
  - `crates/lmm-gpu` is new at 2: the scenario and the table.
  - `crates/render` and `crates/motion-matching` rise by 1 each, for the new
    scenarios.
- **`concerto-benches`.** One benchmark, a frame of 100, 500 and 1,000
  characters on the reference network sizes, timed on the CPU around a submit
  and a wait for the GPU, with no new device feature. It skips without an
  adapter and does not run in CI.

## What the owner checks

1. On a machine with a GPU, the benchmark's numbers.
2. With a trained model, a few hundred characters walking on varied
   trajectories in a test scene. Compare them by eye with the same model on a
   `LearnedMotionMatchingNode`, using `visual-verification`. Check the
   shadows, the ambient occlusion, and that nothing swims or pops on a search.
3. The same scene in a browser: every character in its bind pose, and one
   warning.

## Documentation

- `crates/lmm-gpu/README.md`, new: the skeleton, its parts, the inputs, the
  refusals, the fallback, editing, and what it does not do.
- `crates/lmm/README.md`: dense networks, `TRAINING_VERSION` 2 and the amended
  rule, and a pointer to the GPU skeleton.
- `crates/lmm/training/train.py`: its `TRAINING_VERSION`.
- `crates/motion-matching/README.md`: `KinematicSimulation` and
  `PredictedTrajectory`.
- `docs/book/06-rendering.md`: `RenderSet::Animate`, `SkinPalettes`,
  `PaletteSkinnedInstances`, `gpu_skinning`, and the fallback.
- `.agents/reference/gotchas.md`: a palette-skinned part draws at its palette,
  not at a transform, and `RenderSet::Animate` sits outside the chain.
- `docs/testing.md`: the new benchmark.
- `docs/book/07-animation.md`, `docs/book/11-crate-map.md`,
  `.agents/reference/architecture.md` and `AGENTS.md` (Read when relevant):
  the new crate.

## Follow-ups

Agreed with the owner, or left out above. Each becomes an issue once this spec
is approved.

- Culling, with bounds measured at import.
- Attachments: a rigid mesh that names a bone of a GPU skeleton.
- Breaking lockstep between characters with identical inputs.
- Blended and alpha-masked materials, and materials other than
  `StandardMaterial`.
- Update levels of detail for distant characters.
- The CPU node running the dense networks, which drops `tract`.
- Preparing a render asset again when its source changes.
- Picking GPU characters in the viewport.

## Risks

- **A foundational change to the renderer.** A compute set, a storage palette
  and a new instanced draw path touch three phases and two shaders. The seams
  are kept generic, and every current path stays as it is.
- **Silent failure.** With no readback, a character that hits a NaN restarts
  on the GPU and nobody is told. The equivalence scenario is the guard, and
  the CPU node is the place to debug.
- **GPU numerics differ from the CPU's.** Floating-point order and the GPU's
  `exp` and `atan2` give small differences, which compound through the
  Stepper's feedback. The scenario compares 60 frames, not forever. A jump on
  a different frame would be a real divergence.
- **Performance is unmeasured.** Hundreds of characters with three networks of
  512-wide layers is a few hundred million multiply-adds a frame. That should
  be comfortable on a desktop GPU but is untested, and the palette pass is
  sequential per character. The benchmark decides.
- **CI coverage depends on #1239.** Until it lands, everything here runs only
  on the owner's machine. Whether lavapipe reports `VERTEX_STORAGE` is not yet
  checked.

## Size

Large: one new crate, a foundational renderer change, a model format change
and a new simulation component. It is built from a plan, one task per area,
with the renderer's seams first.
