# Building a material's pipelines when it loads

Status: approved by the owner on 2026-12-24, before the GPU measurements were
in (see [Numbers](#numbers)).

Issue #434 says render pipelines are created on first use. They are not: all
but one are built in each plugin's `finish`. What a game pays for instead is
every variant of every registered material type, used or not.

This is based on #1249 (`6893e02`), which adds the double-sided variants. It
replaces three points of that change's spec,
`2026-12-24-double-sided-materials-design.md`: that its pipelines are built in
`finish`, the public `DoubleSidedPipelines` and `with_double_sided_pipelines`,
and the one `double_sided` flag that both stopped culling and lit the back.

## Goal

A material's pipelines are built when an asset that needs them has loaded.
Showing a material, a skinned mesh or an effect later builds nothing, and a
variant that no loaded material asks for is never built. What this repository
draws does not change; [Culling is per asset](#culling-is-per-asset) lists what
can change for a custom type.

## What happens today

Counted on `6893e02` with `DefaultPlugins`, through wgpu's own counters.

| Built in `finish` | Pipelines |
|---|---|
| `StandardMaterial`: 10 colour, 4 cutout depth | 14 |
| `WorldGridMaterial`, whether or not a grid exists | 4 |
| `UIMaterial`, at 1 and 4 samples; the UI draws only with 1 (`crates/ui/src/render.rs:196`) | 2 |
| Shadow pass and ambient occlusion prepass, each single- and double-sided | 4 |
| Sky, post effects, tonemapping, particles | 21 |
| **Total** | **45**, from 25 shader modules |

- One pipeline is built late: glyphon builds the text pipeline with the first
  `TextRenderer`, in the first frame that shows text
  (`crates/ui/src/render.rs:84`).
- The first opaque, masked, blended, double-sided and skinned mesh, steam,
  shadowed light, post effect and `Msaa` change each built none.
- No compute pipeline exists.
- Each `App` builds its own set. A second `App` on the same device built 45
  more, in the same time. In the editor this runs on a background thread
  (`crates/editor/src/hosted/mod.rs:446`).
- `StandardMaterial`'s vertex and fragment modules are composed separately from
  the same source and defs.

## Decisions taken with the owner

| Question | Decision |
|---|---|
| When a material's pipelines are built | As each material loads. The recommendation was to keep building everything at startup. |
| wgpu's pipeline cache | Not used. It is Vulkan only and unsafe to create, and Vulkan drivers keep a cache of their own. |
| A pipeline that isn't ready | Wait: build it on the spot and draw correctly. |
| Building on the editor's main thread | Accepted. See [Accepted costs](#accepted-costs). |
| A broken pipeline panicking later than startup | Accepted. See [Accepted costs](#accepted-costs). |
| Storage of the variants (2026-12-25) | As Bevy: a `HashMap` from a key, filled by `specialize`. |
| Material flags (2026-12-25) | As Bevy: `cull_mode` and `double_sided` are separate. |

**What this trades.** Startup gets cheaper, and the cost moves to the frame
that first prepares a material of a new variant. A game avoids that during play
by loading the material earlier, behind its loading screen. Loading it is
enough: no mesh has to use it. After that, no later material of the same type,
alpha mode and cull mode builds anything, until a camera brings a new sample
count.

## Accepted costs

**The editor's main thread.** The editor finishes each hosted `App`'s build on
a background thread, so today's pipelines don't hold up its frame. The new
system runs in `Render`, and the editor steps its hosted `App`s on the main
thread. Opening a scene or pressing Play builds that scene's variants there, in
the hidden warm-up steps. A preview has no warm-up (`start_warm_up`), so its
variants are built in frames the user sees. A scene needs a few variants, not
all 14. The alternative was a setting that builds every variant in `finish` for
hosted `App`s.

**A pipeline that fails to build.** Nothing in the engine handles a wgpu
validation error, so it panics. Today a custom material whose shader doesn't
match its layout panics at startup. Built on load, it panics when the first
asset of that variant is prepared, which can be during play, or in an `App` the
editor is showing, where a panic takes the editor down. A broken variant that
no asset uses goes unnoticed. It is a programming error, and showing the
material once finds it. The alternative was to catch it and draw the fallback
material.

## How Bevy does it

Bevy 0.19 specializes a pipeline per view, mesh and material key, and queues it
in `PipelineCache` when a visible mesh first needs it. It compiles on a
background task, or blocks on macOS and the web, and `SetItemPipeline` skips the
draw until it is ready. It does not use wgpu's pipeline cache.

`StandardMaterial` has `cull_mode`, which goes into the key, and `double_sided`,
which only lights the back. The prepass and the shadow pass use the same key.
Both are followed here.

Three things differ. We build when the asset is prepared instead of when a
mesh is visible, so turning a corner builds nothing. And we wait instead of
skipping, so a mesh is never late because of its pipeline and the web behaves
like native. Bevy can't list its variants ahead of time, with about 25 key
flags; we can. And a blended asset that culls neither side is two draws, its
back and then its front, where Bevy has one.

## Design

### Pipelines built once, on demand

`MaterialPipeline<M>` holds a `HashMap` from `MaterialPipelineKey`, which is a
pass, a cull mode and a sample count, to the pipeline. `specialize(key)` returns
the pipeline and builds it if the key is new. That is the "wait" rule, and it
makes drawing without a pipeline impossible.

The map sits in the resource that also holds what building needs: the device,
the pipeline layout, the shader modules and the target format. The systems that
draw take it as `ResMut` in place of `Res`, so `queue_material_meshes` keeps its
twelve parameters. Bevy keeps the map in a second resource, which would be a
thirteenth.

`DepthPassPipeline` works the same way with the cull mode as its key, and
`CutoutPipelines<M>` holds one for the shadow maps and one for the prepass. The
shader modules
that only masked assets use, the alpha-to-coverage fragment module and the two
cutout modules, are composed with the first pipeline that needs them. The
others are still composed in `finish`, once each: the vertex and fragment
stages share a module when their source and defs are the same.

### Culling is per asset

`Material::cull_mode` takes `&self`. `StandardMaterial` keeps its cull mode in
two bits of the uniform's flags, neither of which is set for `Some(Face::Back)`,
so a saved `.gasset` keeps its encoding and one from before this culls its back.
`flag_material_instances` copies the prepared material's cull mode to the mesh
instance, where the depth passes read it. The glTF importer sets both
`cull_mode` and `double_sided` from `doubleSided`, as Bevy's does, and `sides`
overrides both.

This changes what a custom type draws in three cases, none of which a material
in this repository draws. With `cull_mode = "none"` it also casts shadows from
both sides, where the shadow maps and the prepass used to cull the back. With
`"front"` they cull its front, where they used to cull the back. And a `Blend`
asset of a `"none"` type is drawn as its back and then its front, where it was
one draw.

### Building when a material loads

A new render-world system per material type, `build_material_pipelines::<M>`,
runs in `Render` after `assign_fallback_material` and before
`RenderSet::Queue`. For each prepared `RenderMaterial<M>` and each sample count
in use it builds:

| Asset | Colour | Shadow map and prepass |
|---|---|---|
| `Opaque` | opaque | shared depth pipelines |
| `Mask` | masked with alpha to coverage where the type has it and the count is 4, else opaque | the type's cutout pipelines, or the shared ones when it has no cutout shader |
| `Blend` | blended; one that culls neither side is a pipeline for its back and one for its front | none |

Each is built for the asset's own cull mode.

`ShadowPipeline`, `AmbientOcclusionPipelines` and `CutoutPipelines<M>` are
taken as `Option<ResMut<_>>`, and each is skipped when absent: the shadow plugin
may not be registered, ambient occlusion has no pipelines on an adapter without
float render targets, and a type may have no cutout shader. Without ambient
occlusion's pipelines the cutout prepass ones aren't built either.

Assets are prepared in `Extract`, before `Render` in the same frame, so the
pipelines exist before the first draw that could use them. `prepare_asset`
itself doesn't change. The system returns at once unless
`RenderAssets<RenderMaterial<M>>` changed or the sample counts in use differ
from its last run, which it keeps in a `SystemLocal`.

**Sample counts in use** are the `RenderCamera::msaa` of the cameras in the
render world, which `Extract` has already set, or `Msaa::default()` when there
is no camera. When a camera brings a new count, the variants of all loaded
materials are built for it in that frame. So a game that uses `Msaa::Off` keeps
such a camera alive while it loads; without one it builds the 4x set for
nothing, then the 1x set when its camera appears. Changing `Msaa` during play
also builds a set, which today it doesn't.

**The shared depth pipelines.** The single-sided shadow and prepass pipelines
stay in `finish`: a mesh whose material is still loading already draws with
them. The ones for another cull mode are built with the first material that has
it, by the table above, whether or not a light casts shadows or a camera has
ambient occlusion, so turning either on later builds nothing.

A material doesn't say whether the meshes that use it cast shadows. So the world
grid, which culls neither side and casts none, also builds that shadow and that
prepass pipeline, two that it doesn't draw with. Any material that culls neither
side shares them.

**The grey fallback material** is prepared today in the first frame of every
`App`, mesh or not. That would build the opaque pipeline everywhere, even in
the editor's own `App`, which draws no 3D. `assign_fallback_material` will
prepare it when the first mesh without a material appears.

### Outside materials

- `UIPlugin::finish` creates one `TextRenderer` and puts it in
  `TextRenderers::spare`, which builds the text pipeline at startup.
- `MaterialPlugin::pipeline_only()` builds its single-sample pipeline in
  `finish`. The 4-sample one is built only if something asks for it.
- The sky, post effects, tonemapping and particles stay in `finish`. A game
  turns them on at any time by adding a component, with no load to build them
  in.

### What it comes to

| | Now | After |
|---|---|---|
| At startup | 45 | 25 |
| Loading the first opaque material, one 4x camera | 0 | 1 |
| Loading the first masked material | 0 | 3 |
| Loading the first opaque material that culls neither side | 0 | 3 |
| Loading the first blended material that culls neither side | 0 | 2 |
| First text shown | 1 | 0 |

The "after" column is worked out from the design, not measured.

### The web

Nothing here uses a thread. WebGL2 builds the same pipelines in the same frame
as native.

### Counting creations, for #471

wgpu already counts every pipeline, shader module and bind group layout on a
device, glyphon's included: `Device::get_internal_counters().hal`, behind its
`counters` feature. A counter in `RenderDevice` would miss glyphon. #471 can
read this one, so no production code is added. It counts live objects, not
creations: one built and dropped between two reads doesn't show, and without
the feature it reads 0. The engine never drops a pipeline while an `App` runs.
The test below turns the feature on as a dev-dependency.

## API changes in `concerto-render`

- Removed: `DoubleSidedPipelines`, `MaterialPipeline::new`,
  `with_masked_pipeline` and `with_double_sided_pipelines`. They take finished
  pipelines, and only `MaterialPlugin` uses them in this repository.
- Added, crate-private: an iterator over `RenderAssets`.
- Removed: `pipeline`, `pipeline_for`, `blended_pipeline` and
  `blended_back_pipeline`. `MaterialPipeline::specialize(key)` replaces them:
  `pipeline(1)` is `specialize(MaterialPipelineKey::new(1))`, and takes the
  resource as `ResMut`.
- Added: `MaterialPipelineKey`, `MaterialPass`, `RenderMaterial::pipeline_keys`,
  and `StandardMaterial::cull_mode`, `set_cull_mode` and `with_cull_mode`.
- Changed: `Material::cull_mode` takes `&self`, and `#[material(cull_mode = ..)]`
  also takes a path. `RenderMaterial::cull_mode` replaces its `double_sided`.
- Removed: `Material::double_sided` and `#[material(double_sided = ..)]`.
  `StandardMaterial::double_sided` stays and only lights the back.
- Unchanged: `bind_group_layout`, `MaterialPlugin` and `ViewPipelines`.

## Numbers

Not measured yet on a real GPU. The timing tool is ready and needs the owner's
machine. The table is filled from the same machine before and after.

| | Before | After |
|---|---|---|
| Machine, adapter and driver | pending | pending |
| `finish_plugin_build`, cold and warm driver cache | pending | pending |
| Pipeline creation, cold and warm | pending | pending |
| Frame that loads the first opaque, masked and blended material | pending | pending |
| First draw against second draw, cold | pending | pending |
| Longest editor frame while opening a scene, pressing Play and opening a preview | pending | pending |

The timing tool doesn't cover the last row; it takes a Tracy capture of the
editor.

WebGL2 is not measured.

### What the numbers can still change

- **Startup is already cheap.** Then this moves a small cost into play for
  little gain, and the smaller change is better: the text pipeline, the shared
  module and the unused UI pipeline only.
- **The first draw stalls although its pipeline exists.** The driver then
  finishes compiling at the draw, and building earlier doesn't help. On the
  software adapter this happened: 131 ms for the first masked cube against
  8 ms for the second, with a cold cache. The fix would be a warm-up draw with
  each new pipeline, which this spec doesn't contain.

## Tests

- One new GPU scenario in the root crate, over the counters, with
  `DefaultPlugins`: loading a material of each kind with no mesh builds its
  variants, a second of the same kind builds none, a camera with another `Msaa`
  builds the missing count, and then drawing them all and showing text builds
  none.
- `test-budget.toml` goes up by one for it. Only the root crate has both the
  materials and the UI, and its present tests draw neither. It is a test and
  not a benchmark because it checks an exact count, not a time.
- Output stays covered by `double_sided`, `blended_materials`,
  `cutout_shadows`, `alpha_to_coverage`, `msaa` and `ambient_occlusion`, which
  must pass unchanged with `CONCERTO_REQUIRE_GPU=1`.

GPU tests skip in CI, so they run on a machine with an adapter.

## Documentation

- `material_plugin.rs`: the module docs, and the doc comments of
  `MaterialPipeline` and `MaterialPlugin::pipeline_only`.
- `docs/book/06-rendering.md`: when pipelines are built, and loading a material
  early, with a camera of the right `Msaa`, to avoid a hitch.
- `docs/profiling.md`: material pipelines show under
  `build_material_pipelines`, not `Plugin::finish`.
- `crates/editor/README.md`: what the build thread and the warm-up each do.
  This file and `docs/profiling.md` call the thread `hosted-build`; the code
  names it `self-build`. The docs' name is restored in the code.
- `.agents/reference/gotchas.md`: asking for a variant builds it, so a new variant
  must be added to `build_material_pipelines` or it hitches at first draw; and
  a pipeline that fails to build can now panic in a shown `App`.

## Out of scope

- Mesh and texture upload: #435.
- The CI guard: #471.
- Materials changed in place: #899.
- Mirrored single-sided meshes: #1246.
- Sharing pipelines between the editor's `App`s. Each still builds its own, but
  only the variants its scene loads.
