# GPU crowds: learned motion matching on the GPU

Status: the owner asked on 2026-12-24 for this work to start, and added a goal:
a short demo with as many animated characters on screen as possible. The spec
was written on 2026-12-21, before the last eight commits of #1238 restructured
`concerto-lmm`, and was brought up to date on 2026-12-24 and reviewed.
[Changes since 2026-12-21](#changes-since-2026-12-21) lists what moved, and
[Open questions](#open-questions) what the owner still has to decide. Every row
of [Decisions taken with the owner](#decisions-taken-with-the-owner) stands
except the one marked there.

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
- **As many characters as the machine allows.** The first target was hundreds.
  The owner's goal is now the largest crowd a machine can animate and draw, so
  a character costs the CPU a few springs and one upload each frame and nothing
  else, and the benchmark runs to 10,000.
- **A short demo** that shows it; see [The demo](#the-demo).

## Open questions

For the owner. The work started on the owner's word before these were
answered, so each names its default and the sections built on it. Those
sections are redone if the answer differs.

1. **Where the demo lives and what it plays.** The engine repository holds no
   character and no trained model, and a cloud session cannot see `tech-demo`.
   Which repository holds the demo, and which model, mesh and material does it
   use? Default: the engine work is built and tested first, and the demo scene
   last. No answer came, so the demo was built on the default the session
   announced: a self-contained example in the engine repository,
   `examples/crowd`, whose character, motion and model are all made in code.
   Built on it: [The demo](#the-demo). A demo in a game, on its own character,
   is still the owner's to ask for; the example stays as the one that needs no
   content.
2. **Where the weights live**, which the restructure of `concerto-lmm`
   reopened. Default: `concerto-neural` reads a network's dense layers from its
   ONNX when it loads, so no file changes and no model is trained again. Built
   on it: [The networks](#the-networks), a public API of `concerto-neural`, and
   through it [The model on the GPU](#the-model-on-the-gpu).
3. **How it is built.** Default: from a plan, one task per area, the renderer's
   seams first, as [Size](#size) says.
4. **A character past the ceiling.** wgpu's default limits stop a crowd at
   about 32,000 characters of 65 bones; see
   [How many characters](#how-many-characters). Default: a character with no
   room is drawn in its bind pose through the [fallback](#fallback), with one
   warning, rather than not drawn. Built on it: one branch of the extraction.
5. **Spreading a crowd's searches.** Characters that start on one frame search
   on the same frames from then on, so a frame where they all search costs
   about twice a frame where none does. Should `GpuSkeleton` carry a delay
   before its first search, 0 by default, so a game can spread a crowd over a
   search period? Default: no new field; the demo starts its crowd over the
   frames of one search period, and the benchmark times both kinds of frame.
6. **Where a kinematic character first faces.** A new `KinematicSimulation`
   faces `Quat::IDENTITY` whatever rotation its `Transform` holds, so a
   character placed in a scene turns to identity when the game starts, and
   code that spawns one calls `restart` with its facing. Should the simulation
   take the placed yaw as its first facing instead? Default: as built. Built
   on it: [The simulation](#the-simulation).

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
| Scale | Hundreds of characters, drawn instanced. On 2026-12-24 the owner raised it to as many as possible. |
| Culling | None at first: a GPU character is drawn in every view, as a skinned mesh is today. |
| Shadows | Cast, with `NotShadowCaster` to opt one out. |
| Characters in lockstep | Nothing in the first version. Characters diverge through their trajectories; only characters with identical inputs stay in sync. |
| Editor | A scene component, placed, edited and saved like any other. The existing scene tools reach it over MCP. |
| Weights | Stored in the model at import as plain arrays. The GPU crate reads no ONNX. **Reopened:** a model no longer stores its networks; see open question 2. |
| Materials | `StandardMaterial` only. |
| CI | GPU tests run in CI once #1239 installs Mesa's software Vulkan driver on the Ubuntu runner. |
| Demo | A short demo with as many animated characters on screen as possible (2026-12-24). |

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
- **Every depth target is listed.** Each shadow layer and each ambient
  occlusion prepass pushes a `DepthPassView`, and the cutout pass draws masked
  meshes into every one of them with `LoadOp::Load`, with a shadow and a
  prepass pipeline (`depth_pass.rs`).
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
  crate-private. Physics lives in the systems that drive a body. It is not a
  scene component.
- **A model names three `Network` assets.**
  - `LearnedMotionModel::networks` holds an `AssetHandle<Network>` for the
    decompressor, the stepper and the projector. A model that exists is a
    trained one.
  - A `Network` (`concerto-neural`) keeps its ONNX bytes beside a `tract`
    plan, and `tract` is private to that crate.
  - The pattern `train.py` writes: an optional input scaling (`Sub`, `Div`),
    `Gemm` and `Relu` per hidden layer, a final `Gemm`, and an optional output
    scaling (`Mul`, `Add`).
  - The three exported networks use `Relu` only. Their hidden layers are 512
    wide: one in the decompressor, two in the stepper, four in the projector.
    The decompressor has no input scaling.
- **CI builds the root crate for wasm with the `learned-motion-matching`
  feature**, so every crate under it builds there.

## Crates

| Crate | Layer | Change |
|---|---|---|
| `concerto-render` | engine | Compute support, a storage palette, and instanced palette-skinned draws with their fallback; see [The renderer](#the-renderer) |
| `concerto-render-macros` | engine | The derive's attribute for the new `Material` hook |
| `concerto-particles`, `concerto-skybox` | engine | The struct literals of `PhaseBindings` and `RenderCapabilities` they hold gain the new fields |
| `concerto-motion-matching` | engine | `KinematicSimulation` and `PredictedTrajectory`; see [The simulation](#the-simulation) |
| `concerto-neural` | engine | A network's dense layers as plain arrays; see [The networks](#the-networks) |
| `concerto-lmm` | engine | Three things made public for the GPU crate; see [The networks](#the-networks) |
| `concerto-lmm-gpu`, new, in `crates/lmm-gpu` | engine | `GpuSkeleton`, its inputs, the compute passes, `GpuModel`, and the plugin |
| `concerto-benches` | engine | The `gpu_crowd` benchmark |

The root crate's `learned-motion-matching` feature also enables
`concerto-lmm-gpu`. The root re-exports it as `concerto::lmm_gpu`, and
`DefaultPlugins` registers its plugin beside `LearnedMotionMatchingPlugin`.
The crate builds on every target, so a scene holding a `GpuSkeleton` loads
everywhere. Whether a character animates is decided at run time by the
adapter; see [Fallback](#fallback).

## The networks

`concerto-neural` gains these types:

```rust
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

**What a dense network computes.**
- Its input is `(x - input_offset) * input_scale`. The input scaling stays
  explicit because folding it into the first layer loses precision in `f32`:
  `train.py` divides by deviations as small as `1e-5`.
- The output scaling is folded into the last layer, which is exact enough.
- `weights` are row-major: `outputs` rows of `inputs` each.
- `DenseNetwork::run(input, output)` computes it on the CPU, so a test can
  hold the reading of a file against what `tract` computes from the same file.

**How a `Network` gets one.**
- `Network::from_onnx` also reads the file as a chain of dense layers and keeps
  the result. `Network::dense()` returns the `DenseNetwork`, or why the file is
  not such a chain.
- It accepts exactly the pattern `train.py` writes: `Gemm` with `alpha = beta
  = 1`, `transA = 0` and `transB = 1`.
- Anything else is not an error of the `Network`, which still runs through
  `tract`. `dense()` then names the operator or attribute it did not expect.
- Nothing is stored: the payload of a `Network` stays its ONNX bytes, so
  **`TRAINING_VERSION` stays 1 and no model is trained again**.

**What `concerto-lmm` makes public.** The GPU crate builds the trajectory part
of a query, and checks a model against its networks, as the node does:
- the model's live channels;
- `Normalisation::normalised`;
- the check of the three networks' widths against the model, which gives the
  bone count.

The CPU node keeps running the ONNX networks through `tract`. Moving it onto
the dense networks, which would drop `tract`, is a follow-up.

## The simulation

`concerto-motion-matching` gains two components.

**`PredictedTrajectory`** is a public component holding a
`MotionMatchingTrajectory`. A game may write it itself to drive a crowd from
its own steering, without `KinematicSimulation`.

**`KinematicSimulation`** requires `DesiredMotion`, `Transform` and
`PredictedTrajectory`. Unlike `CharacterSimulation` it is a scene component,
so a `GpuSkeleton` placed in a scene can be given one there.

| Field | Meaning | Default |
|---|---|---|
| `velocity_halflife`, `rotation_halflife` | as on `CharacterSimulation` | 0.27 s |
| `sample_dt`, `sample_count` | trajectory sampling; must match the model | 1/3 s, 3 |

Each `Update`, `move_kinematic_characters`, in this order:
- moves the entity's `Transform` translation by the integral of the velocity
  spring over the frame's delta, on the ground plane. `Spring::integral`
  integrates from the spring's state before it advances, so the move comes
  first;
- advances the velocity and facing springs toward `DesiredMotion` by the
  delta, and sets the entity's rotation to the facing;
- writes the predicted path into `PredictedTrajectory`, reusing its samples'
  allocation.

The springs are shared with `CharacterSimulation`, not copied. Both hold them
in a private `#[reflect(skip)]` struct whose `advance` and `predict` take the
halflives and the sampling as parameters.

There is no body, no collision and no fixed step; the height is whatever the
`Transform` holds. The system is unmarked, so it runs in a game and not in an
edit or preview `App`.

## The skeleton

`concerto-lmm-gpu` gains `GpuSkeleton`, a reflected scene component that
requires `Transform`, `SyncWithRenderWorld` and `GpuSkeletonStatus`:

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
  above it, since the palette is built from the model's skeleton alone. A
  vertex with no bone weight follows bone 0.
- **The play rate** is taken as the node takes its own: a negative value, or
  one that is not finite, plays at 0. There is no `play_rate_param`: with no
  graph there is no blackboard, so a game changes `play_rate` on the
  component.
- **No viewport picking.** A character has no `MeshComponent` or `Aabb`, so it
  cannot be clicked in the viewport. It is selected in the hierarchy, or with
  MCP `select`.
- **Removing the component** stops the character drawing: the plugin tracks
  `GpuSkeleton`'s removals, and the extraction clears the render mirror, as
  the renderer does for a mesh.

**`GpuSkeletonStatus`** is a public reflected component, not saved with a
scene, that says what the character is doing: `Waiting`, `Playing`, or
`Refused` with the reason. `validate_gpu_skeletons` writes it. The inspector
shows it, and MCP `inspect` answers with it, so a person or an agent learns
why a character stands still without reading the log.

### Inputs

One main-world system, `prepare_gpu_skeleton_inputs`, runs in `LateUpdate`, so
it reads this frame's `PredictedTrajectory` whoever wrote it in `Update`. It
is unmarked, so it does not run in an edit or preview `App`. For each
character whose status is `Playing` it writes a private component,
`GpuSkeletonInput`, holding:

- **`dt` and the play rate;**
- **whether a search is due.** A private `SearchSchedule` per character
  follows the CPU node's:
  - On the first frame the character plays, the schedule is created and
    restarted, and neither ticked nor asked. That frame has no search.
  - On every later frame it is ticked, asked whether a settled trajectory
    forces a search, and asked whether its timer is due, in that order.
  - A search is never due at a play rate of 0.
  - A character that stops playing loses its schedule, and starts a new one
    when it plays again.
- **the trajectory part of the query, or none.** The trajectory is first
  rescaled by the play rate, as the CPU node does. Its values come from the
  model's live channels through `FeatureQuery::write_trajectory`, and are
  normalised with the model's `Normalisation`. One `FeatureQuery` is built per
  model, not per character.
  - A character with no `PredictedTrajectory` has none, and every search uses
    its current features.
  - A trajectory with fewer samples than the model's `sample_count`
    (`TrajectoryTooShort`) also has none, and the search is skipped, as on the
    CPU node.

The extraction uploads `GpuSkeletonInput` with the character's
`GlobalTransform`, which it reads itself. A character whose input was never
written, as in an edit `App`, uploads `dt` 0 and no search.

**The character starts on the GPU in the frame it first plays.** A playing
character's model, networks and skeleton are loaded, so `GpuModel` is prepared
in that frame's extraction; it reports no byte length, so the upload budget
never defers it. Where the GPU start comes a frame later all the same, the
character's first search is dropped and the next comes one `search_period`
on. That is accepted.

### Refusals

`validate_gpu_skeletons` decides whether a character can play and writes its
`GpuSkeletonStatus`. It runs for a character when its `GpuSkeleton` changed,
and for every character when an asset store it reads changed. It checks each
distinct model, each distinct mesh against a skeleton, and each distinct
material once a run, not once a character: a mesh keeps no bone range, so that
check reads its vertices. It is marked `.at_edit_time()`, so it also runs
while editing.

A character **waits** while its `model` is unset or its model, a network, its
skeleton, a part's mesh or a part's material is still loading. A waiting
character draws its loaded parts through the [fallback](#fallback).

A character is **refused** when:
- a network of its model is not a chain of dense layers;
- the networks' widths do not fit the model, or the model's bone count differs
  from its skeleton's;
- a part's mesh weights a vertex to a bone index the skeleton does not have.
  An index that carries no weight is ignored, by this check and by the vertex
  shader, which never reads the palette for it;
- a part's material is blended or alpha-masked.

A refusal logs one warning naming the character and the reason, once until
the reason changes, and draws the character's parts through the fallback.

## The renderer

`concerto-render` gains the following. None of it knows about learned motion
matching. All of it exists only when `RenderCapabilities::gpu_skinning` is
true: no storage buffer, storage layout or `PALETTE_SKINNED` pipeline is
created on an adapter without it, so a WebGL2 game starts as it does today.
Every system that reaches a palette resource takes it as an `Option`, so it
still runs where there is none.

1. **`RenderCapabilities::gpu_skinning`.** True when the adapter has
   `DownlevelFlags::COMPUTE_SHADERS` and `DownlevelFlags::VERTEX_STORAGE`.
   `Gpu` requests no new feature: wgpu's default native limits allow 8 storage
   buffers per stage and 128 MiB per binding.
   - **A host may narrow the capabilities.** `RenderPlugin::finish` reads the
     adapter only when the render world holds no `RenderCapabilities` yet. A
     host that inserted one before the plugins finish renders with what it
     says, so a native test builds an `App` as WebGL2 would.
2. **`RenderSet::Animate`.** A public set configured with its own edges:
   `.after(RenderSet::Queue)`, `.before(RenderSet::Shadows)`,
   `.before(RenderSet::Prepass)` and `.before(RenderSet::Background)`. It is
   not added to the chain, so a game with no system in it keeps the chain's
   order (#867). A system in it records compute passes into the frame's
   encoder, and every later pass sees what it wrote.
3. **`SkinPalettes`.** A render-world resource owning one storage buffer of
   `mat4x4<f32>`.
   - `allocate(bones)` and `free(range)` hand out contiguous ranges. The
     buffer is public, so another crate binds it in a compute pass of its
     own.
   - The buffer grows by doubling and copies its contents. Its last growth
     goes to the device's limit, not past it; `allocate` then gives nothing.
   - A crate learns that the buffer was replaced through change detection on
     the resource, and rebuilds its bind groups.
   - A palette holds world-space matrices, as the uniform palette does.
4. **`PaletteSkinnedInstances`.** A render-world component on a render
   entity's mirror, one per character. It holds the character's palette range,
   or none, its world matrix, and `parts: Vec<PaletteSkinnedPart>`. A part has
   `mesh`, `material` and `casts_shadows`. The parts of one character share its
   palette.
   - **Binning.** One system bins every part once a frame, in
     `RenderSet::Queue`, into instance buffers that every view draws from.
     With no culling the bins are the same in every view.
   - **Main pass:** a part is binned by `(material, mesh)` in bins of its own,
     beside the existing ones, and drawn in the opaque phase.
   - **Per-instance data** is the palette's first index, a `u32`, in an
     instance buffer of its own, in place of the model matrix.
   - **`StandardMaterial`'s pipeline** gains a `PALETTE_SKINNED` variant
     through a new `Material` hook, `supports_palette_skinning()`, false by
     default. Under the shader def, `shader.wgsl`'s vertex shader reads its
     bones from the storage buffer at `palette + bone_index`. The storage
     palette takes group 3 in place of the uniform palette, since native
     allows 4 bind groups. Lighting and fragment code stay one copy.
   - **Shadow maps and the ambient occlusion prepass:** each part that casts
     shadows is binned by mesh, and one system draws those bins into every
     `DepthPassView`, as the cutout pass does, in `PrepassSet::Cutout`. It has
     a shadow and a prepass pipeline, built from `shadow.wgsl` under the same
     shader def with the storage palette at group 1. `ShadowPipeline` and
     `AmbientOcclusionPipelines` are unchanged.
   - **`PhaseBindings`** gains the storage palette's bind group beside the
     uniform one.
   - **Cameras.** A part has no `RenderLayers`, so it is on layer 0: the
     cameras that draw layer 0 draw it, in the main pass and in the ambient
     occlusion prepass. Every shadow map takes it.
   - **Lifecycle.** The component's `on_remove` hook frees its palette range.
   - **The fallback.** A character with no palette range, and every character
     without `gpu_skinning`, has each part binned as an ordinary instance
     with the world matrix the component carries, and drawn with the
     material's ordinary opaque pipeline, whatever its alpha mode. Slot 0 of
     the uniform palette is identity, so the mesh shows its bind pose; see
     [Fallback](#fallback).
5. **Normals of a skinned vertex.** The vertex shader takes a skinned vertex's
   normal matrix from the palette alone and drops the instance's rotation.
   That is right for today's skinned meshes, whose instance matrix is the
   identity, and wrong for the fallback, where the instance matrix places the
   character. The skinned branch multiplies the two, which changes nothing for
   an identity instance.

The existing uniform palette, `SkeletonComponent` and every current skinned
mesh are otherwise unchanged.

## The passes

`concerto-lmm-gpu` records these in `RenderSet::Animate`, each frame, for each
model that has characters. They follow the CPU node step by step;
`crates/lmm/src/state.rs` is the reference, with
`crates/lmm/src/decompressed.rs` for the pose and
`crates/animation/src/playback.rs` and `inertialization.rs` for the blend.

1. **Start.** A character on its first frame, or restarting, takes the model's
   start state. It does nothing else that frame: no step, no search. A
   restart blends from the pose it was showing.
2. **Step.** The Stepper over the other characters, with `dt * play_rate`
   seconds of animation cut into `clamp(ceil(dt * play_rate * rate), 1, 8)`
   equal substeps. A character with `dt * play_rate` of 0 takes none, as on
   the CPU, so nothing steps in an edit `App`. A substep may exceed `1 / rate`
   when the frame is long. A character with fewer substeps than the model's
   most sits out the rest. `x` and `z` integrate the Stepper's rate.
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
   columns as `TwoColumns::rotation` does, identity for a column that cannot
   be normalised and for parallel columns, and inertialization runs, ported
   from `Inertializer`.
   - **The velocity kept.** The pass keeps one velocity per bone and a flag
     saying whether it was measured. Each time it shows a pose after a delta
     above 0, it keeps the finite difference from the pose shown before, and
     sets the flag. On a character's start frame that difference is zero.
     Until a frame with a delta above 0 has been shown, it keeps the velocity
     it just decompressed, and the flag stays clear.
   - **On a jump,** the transition starts from the current blended pose. Its
     source velocity is the kept one: as it is when measured, and times the
     play rate when not, which is the node's fallback. The destination
     velocity is the new pose's, times the play rate.
   - Every frame the offsets then decay with `blend_halflife`.
   - Scale is the rest pose's.
6. **Palette.** One thread per character walks its bones in order, parents
   before children, as the `Skeleton` asset guarantees, and writes each bone's
   world matrix, `character_world × model_space`, into the character's palette
   range. A second dispatch, one thread per bone, multiplies each by its
   inverse bind matrix in place, so the walk needs no buffer of its own.

**Implementation notes:**
- A dense layer is one dispatch. A thread computes four outputs of sixteen
  characters, as four products of 4 × 4 matrices for each `vec4` of inputs, so
  it reads each row of weights once for the sixteen characters and each input
  once for the four outputs; a workgroup is 8 by 4 threads. The first kernel
  had a thread compute one output of one character, and took four and a half
  times as long for 10,000 characters. Activations ping-pong between two scratch
  buffers per model.
- Root velocities are computed and dropped, since the Decompressor outputs
  them.

**Numerical failure.** The character restarts on the GPU when a value of `x`
or `z` is not finite after its last substep, and when any value of the
Projector's output is not finite, which is checked before the jump rule
whether or not the candidate would be taken, as the node checks it. The GPU
cannot tell the CPU, so the character's `SearchSchedule` does not restart,
where the CPU node's does; the search timing then differs until its next
search.

**Per-character state** lives in per-model storage buffers, in slots the CPU
allocates when a character's model is ready. It holds `x`, `z`, the blended
local pose, the kept velocity and its flag, the inertializer's offsets, and
the started and jumped flags.
- The buffers grow by doubling and copy their contents.
- Editing a character's `model` frees its slot and its palette range and
  allocates new ones, so it starts again.
- A despawned character frees both through the render components' `on_remove`
  hooks, and so does a character whose `GpuSkeleton` is removed.

### How many characters

wgpu's default limits allow 128 MiB per storage binding. Three buffers hold 64
bytes a bone and reach it together, at 32,263 characters of 65 bones: the
palette, which every model shares, and a model's blended poses and its
offsets, which are bound apart for that reason. Two things hold the count
there:

- no binding holds more than 64 bytes a bone;
- a buffer's last growth goes to the limit, where doubling from 16,384
  characters would pass it.

A character there is no room for is drawn through the fallback, and one
warning is logged; see [open question 4](#open-questions).

## The model on the GPU

`GpuModel` is a `RenderAsset` of `LearnedMotionModel`. It holds:

- the three networks' input scaling, weights and biases in storage, with each
  layer's widths and activation;
- the start state, and which features the trajectory channels write;
- the skeleton's parents, rest scales and inverse bind poses.

Preparation returns `NotReady` until the model's networks and skeleton have
loaded. For a model that cannot be played, because a network is not a chain of
dense layers or does not fit the model, it also returns `NotReady`, which the
render-asset system retries silently. The character's warning comes from
`validate_gpu_skeletons` in the main world.

**A model reloaded under a running `App`.** A render asset is never prepared
again, while the main world validates and builds queries from the model as it
now is. The editor reloads a retrained model's files in every `App` but a
playing game's.
- The extraction compares the model with what `GpuModel` was prepared from:
  its start state, and with it the feature and latent widths; the width of
  its channels; and the skeleton and the three networks it names. When one
  differs, the model's characters draw through the fallback and one warning
  says the model changed and the `App` must be restarted to play it.
- A game that is running keeps its old networks. The editor hosts a game in
  its own `App`, so pressing play again picks up the new ones, and reopening
  a scene does the same for its edit `App`.

## Fallback

When `RenderCapabilities::gpu_skinning` is false, which includes every WebGL2
adapter, no compute pass runs and none of the renderer's palette resources
exist. Each part is drawn through the ordinary mesh path at the entity's
transform, so the character shows its meshes' bind pose. One warning is
logged, naming the adapter. The same fallback draws a character that
[waits or is refused](#refusals), one whose
[model changed under it](#the-model-on-the-gpu), and one there is
[no room for](#how-many-characters). The CPU node is not used as a fallback.

## Editing

- **A scene component.** `GpuSkeleton` is placed, edited in the inspector and
  saved with the scene. `model`, and each part's `mesh` and `material`, are
  picked with the existing asset pickers. No new MCP tool is needed:
  `set_property`, `list_push` and `list_remove` reach every field, and
  `inspect` shows the status.
- **While editing.** The render world runs everything, so the passes run in
  the edit `App` too. `prepare_gpu_skeleton_inputs` does not, so every
  character gets `dt` 0 and no search. It shows the model's start pose and
  does not move.
- **While the game plays,** it animates as in a shipped game.
- **What can be inspected.** A character's settings and its
  `GpuSkeletonStatus`. Nothing the networks compute is read back: to debug
  that, put the same model on a `LearnedMotionMatchingNode`.

## The demo

The owner's goal is a short demo with as many animated characters on screen
as possible. What the engine gives it:

- a `GpuSkeleton` and a `KinematicSimulation` per character, spawned by the
  demo's own code, since a crowd of thousands is not placed by hand;
- a system of the demo's that sets each character's `DesiredMotion`, so the
  crowd wanders;
- the benchmark, which says how many characters fit a frame on the machine.

The demo starts its crowd over the frames of one search period, so the
characters' searches do not all fall on the same frames; see
[open question 5](#open-questions).

Where it lives and what it plays was [open question 1](#open-questions). It
was built as `examples/crowd`. The engine repository has no character, no
motion data and no trained model, so the example makes all three in code: a
mannequin of boxes, its gaits, and a model trained from them with the
engine's own training. `examples/crowd/README.md` says what is on screen and
how each part is made.

## Tests

The GPU scenarios skip in CI until #1239 lands, as GPU tests do today, and run
locally on a machine with an adapter, including Mesa's software driver.

- **A new fixture.** `make_fixtures.py` writes a second set of three networks
  as `train.py` builds them. The bare-`Gemm` fixtures exercise no scaling, no
  folding, no ping-pong and no layer wider than a tile of 64 outputs.
  - A Decompressor with output scaling and no input scaling, and one hidden
    `Relu` layer of 70, which is wider than a tile and not a whole number of
    `vec4`s.
  - A Stepper with both scalings and two hidden layers.
  - A Projector with both scalings and four hidden layers.
- **`concerto-neural`.** One table: for each fixture network, `dense()` gives
  layers whose `run` matches `tract`'s output within `1e-5` on several inputs;
  and a file with an operator outside the pattern still runs, while `dense()`
  names the operator.
- **`concerto-lmm-gpu` scenario.** One scenario on the GPU, side by side with
  `LearnedMotionMatchingNode`s fed the same inputs.
  - Three characters on the new fixture model, each with its own trajectory,
    and one search due every few frames, for 60 frames. Every palette matrix
    matches the one built on the CPU from the blended pose the node's player
    writes to its bones, within `1e-3`. A jump taken on a different frame
    would fail this, and at least one character must jump during the run.
  - One character on a model whose Stepper returns a value that is not a
    number. It restarts every frame on both sides, for the same 60 frames.
  - One character on a model whose Projector does. It restarts at its first
    search on both sides, and is compared up to that frame; after it the two
    schedules differ, as "Numerical failure" says.
  - One refused character, which has no palette and draws through the
    fallback.
  - It reads the palette through `SkinPalettes`' public buffer. No game or
    editor path reads it.
- **`concerto-lmm-gpu` edge cases.** One table, run without an adapter, of
  the statuses: a character that waits, one that plays, and one row for each
  refusal, asserted on `GpuSkeletonStatus`.
- **`concerto-render`.** One scenario with `ShadowPipelinePlugin` and a light:
  - ranges of `SkinPalettes` do not overlap, a freed range is handed out
    again, and matrices survive a growth;
  - palette-skinned parts sharing a mesh and a material draw in one main-pass
    call;
  - a part is drawn where its palette puts it, read back from the camera's
    target;
  - a part with `casts_shadows: false` is left out of the shadow views;
  - a character with no palette draws as an ordinary instance;
  - an `App` built with `gpu_skinning` false has no palette resource and
    draws the same parts as ordinary instances.
  The ambient occlusion prepass records no draw statistics, so it has nothing
  to assert.
- **`concerto-motion-matching`.** One scenario: a `KinematicSimulation` whose
  `DesiredMotion` is held passes, sample by sample, through the trajectory it
  predicted on its first frame, in position, velocity and facing.
- **`test-budget.toml`.**
  - `crates/lmm-gpu` is new at 2: the scenario and the table.
  - `crates/render`, `crates/motion-matching` and `crates/neural` rise by 1
    each, for the new scenarios and the table.
- **`concerto-benches`.** One benchmark, a frame of 100, 1,000 and 10,000
  characters on the reference network sizes, timed on the CPU around a submit
  and a wait for the GPU, with no new device feature. It times a frame where
  no character searches and one where every character does. It skips without
  an adapter and does not run in CI.

## What the owner checks

1. On a machine with a GPU, the benchmark's numbers: they say how large the
   demo's crowd can be.
2. With a trained model, the demo: characters walking on varied trajectories.
   Compare a few by eye with the same model on a `LearnedMotionMatchingNode`,
   using `visual-verification`. Check the shadows, the ambient occlusion, and
   that nothing swims or pops on a search.
3. The same scene in a browser: every character in its bind pose, lit as it
   is turned, and one warning.

## Documentation

- `crates/lmm-gpu/README.md`, new: the skeleton, its parts, its status, the
  inputs, the refusals, the fallback, editing, what it does not do, and how to
  spawn a crowd.
- `crates/neural/README.md`: dense layers, and what `dense()` accepts.
- `crates/lmm/README.md`: a pointer to the GPU skeleton.
- `crates/motion-matching/README.md`: `KinematicSimulation` and
  `PredictedTrajectory`.
- `docs/book/06-rendering.md`: `RenderSet::Animate`, `SkinPalettes`,
  `PaletteSkinnedInstances`, `gpu_skinning`, narrowing the capabilities, and
  the fallback.
- `docs/scheduling.md`: `RenderSet::Animate`, in the list of the set's
  variants.
- `.agents/reference/gotchas.md`: a palette-skinned part draws at its palette,
  not at a transform, and `RenderSet::Animate` sits outside the chain.
- `docs/testing.md`: the new benchmark.
- `docs/book/07-animation.md`, `docs/book/11-crate-map.md`,
  `.agents/reference/architecture.md` and `AGENTS.md` (Read when relevant):
  the new crate.

## Follow-ups

Agreed with the owner, or left out above. Each becomes an issue once this spec
is approved.

- Culling, with bounds measured at import. With no culling every character is
  drawn into every shadow cascade, so this is the first one to take if drawing
  limits the crowd.
- Attachments: a rigid mesh that names a bone of a GPU skeleton.
- Breaking lockstep between characters with identical inputs.
- Blended and alpha-masked materials, and materials other than
  `StandardMaterial`.
- Update levels of detail for distant characters.
- The CPU node running the dense networks, which drops `tract`.
- Preparing a render asset again when its source changes, so a retrained
  model plays without a restart.
- Picking GPU characters in the viewport.
- Raising the device's limits past wgpu's defaults, which cap a crowd at
  about 32,000 characters of 65 bones.
- The simulation and the query on worker threads or on the GPU, if their cost
  per character limits the crowd.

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
- **Performance is unmeasured.** On the reference networks a character costs
  about 855,000 multiply-adds on a frame with no search, and about 1,686,000
  on a frame where it searches; at 60 frames a second with a search every
  tenth of a second that averages a million. Ten thousand characters are ten
  billion a frame. A desktop GPU should manage thousands; how many is
  untested, and the palette pass is sequential per character. The frame where
  a whole crowd searches sets the crowd that holds a frame time, unless its
  searches are spread. Drawing may limit the crowd before animation does:
  with no culling each character is drawn in the main pass, the ambient
  occlusion prepass and every shadow cascade. The benchmark and the demo
  decide.
- **The CPU's share grows with the crowd.** `KinematicSimulation` measured
  about 0.75 microseconds a character a frame on one thread in an unoptimised
  build, 7.9 ms for 10,000, before the input and the extraction are counted.
  The follow-up that moves the simulation off the main thread is the answer
  if that limits the crowd before the GPU does.
- **Only a software GPU so far.** The work is built and tested on Mesa's
  software Vulkan driver, which proves the passes compute what the CPU node
  does and says nothing about speed or looks on real hardware.
- **CI coverage depends on #1239.** Until it lands, everything here runs only
  where there is an adapter.

## Size

Large: one new crate, a foundational renderer change, a new reading of a
network's file and a new simulation component. It is built from a plan, one
task per area, with the renderer's seams first.

## Changes since 2026-12-21

The spec was written against `concerto-lmm` as it stood at `6704aee`. The
eight commits that followed in #1238 changed what it describes:

| Was | Now |
|---|---|
| A model held its networks as ONNX bytes in a `TrainedModel` | A model names three `Network` assets of `concerto-neural`; `TrainedModel` is gone |
| `DenseNetworks` stored in `TrainedModel` at import; `TRAINING_VERSION` 2; a retraining | `Network::dense()` reads the dense layers from the ONNX at load; `TRAINING_VERSION` stays 1; open question 2 |
| The import checked the dense networks against `tract` on the dataset | A table in `concerto-neural` checks `DenseNetwork::run` against `tract` |
| `crates/lmm/src/key.rs` | Gone; nothing here needs it |
| `concerto-lmm-editor` named the model in the editor's `AssetServer` | Gone; the existing asset pickers are enough |
| A model could be untrained | A model that exists is trained, so that refusal is gone |
| The node restarted on a value of `x` or `z` that is not finite | It also restarts on any value of the Projector's output that is not finite, before the jump rule (`e2cd825`); "Numerical failure" follows it |
| A reloaded model was not mentioned beyond "keeps its old networks" | The editor now reloads a retrained model's files, so the extraction notices a model that no longer matches its `GpuModel` |
| Scale: hundreds; benchmark to 1,000 | As many as possible; benchmark to 10,000, on both kinds of frame; a ceiling of 32,263 characters of 65 bones from wgpu's default limits, stated |
| No demo | A demo, whose home and content are open question 1 |

Corrections found while reading the code for the plan and in the spec's
review:

- A part does not carry its own palette: a character's parts share one range.
- The extraction reads `GlobalTransform` itself, so an edit `App`, where
  `prepare_gpu_skeleton_inputs` does not run, still draws a character where it
  is placed.
- A character whose assets are still loading waits without a warning; only a
  real refusal warns.
- `GpuSkeletonStatus` is new: validation had no result but a log line, which
  no test and no agent could read.
- `validate_gpu_skeletons` runs on change, and checks each distinct asset
  once.
- A character with `dt * play_rate` of 0 takes no substep, and a negative play
  rate plays at 0, as on the node.
- When a character's `SearchSchedule` starts is stated, with the accepted case
  of a GPU start one frame late.
- The palette pass is two dispatches, so the walk down the bones needs no
  scratch buffer.
- The transition's fallback velocity is the one decompressed the frame
  before, as the node's is. The state keeps one velocity and a flag in place
  of the previous blended pose.
- `KinematicSimulation` moves by the integral of the spring, before it
  advances, so the predicted path is where it goes. It is a scene component.
- Palette-skinned shadow casters are drawn by one system over
  `DepthPassViews`, as cutouts are, which leaves `render_shadow_maps`, already
  at eleven parameters, and the two existing pipelines alone.
- A part is on layer 0, not in every camera.
- A skinned vertex's normal takes the instance's rotation as well as the
  palette's, which the fallback needs.
- A host may narrow `RenderCapabilities`, so the path a WebGL2 adapter takes
  is tested natively.
- A removed `GpuSkeleton` stops drawing.
- `SkinPalettes` exposes its buffer, not a bind group layout for writing.

## Changes after the branch review, 2026-12-25

The review of the branch found the code and this spec apart in two places
where the code's choice was kept, and the text above now says what is built:

- **A stray bone index refuses a character only where a vertex is weighted to
  it.** Meshes carry leftover indices in influences of weight 0, and refusing
  those would refuse meshes that skin correctly.
- **A reloaded model is compared by its start state, its channel width and
  the assets it names**, not by every width, which would need the skeleton
  and the networks' stores in the extraction for a case the start state
  already catches: a retrained model has another start.
