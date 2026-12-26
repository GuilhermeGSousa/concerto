# 6. Rendering

The renderer draws, each frame, what the main world says is there: a camera,
lights, and entities with a mesh and a material. You describe the scene with
components; you do not call draw functions.

## Getting to the renderer

The renderer reads a copy of the scene kept in the render world (chapter 2).
An entity gets a copy only if it has `SyncWithRenderWorld`. Cameras, lights,
meshes, materials, UI nodes and the world grid require it, so spawning one adds
it and you never write it by hand:

```rust
cmd.spawn((light, transform));
```

An entity with none of these components has no copy. See
[required components](../required-components.md).

Removing a component such as `Light` from a living entity does not remove its
copy, so the light keeps shining. Despawn the entity instead. Meshes are the
exception: removing `MeshComponent` stops the mesh drawing.

## Cameras

A camera is an entity with a `Camera` and a `Transform`. It draws the scene to
the window from where its transform puts it, looking down its local −Z axis:

```rust
use concerto::render::components::camera::Camera;

fn spawn_camera(mut cmd: CommandQueue) {
    cmd.spawn((
        Camera::default(),
        Transform::from_translation(Vec3::new(0.0, 1.7, 5.0)),
    ));
}
```

Add `spawn_camera` to `Startup` and that is the whole of it. `Camera::default()`
draws to the main window with a 45° vertical field of view, sees from 0.1 to
100 units away, and keeps its aspect matched to the window as it resizes.
`fovy`, `znear`, `zfar` and `clear_color` are public fields, and
`Camera::perspective(fovy, aspect)` sets the first two. To move the camera,
change its `Transform` from your own system; nothing else moves it.

### The level's camera and the director

A cinematic game hands its camera to the **camera director** instead. The
level holds its camera: an entity with `MainCamera`, which brings a `Camera`.
Add `MainCamera` to an entity in the editor, or spawn one:

```rust
use concerto::director::MainCamera;

cmd.spawn((MainCamera, Transform::from_translation(Vec3::new(0.0, 1.7, 5.0))));
```

The camera director spawns no camera. With several `MainCamera`s it drives the
one with the lowest entity index and warns about the others. Its `Sky` and
`CameraEnvironment` are what the editor viewport shows while editing.

To move it, spawn a `VirtualCamera` with a `Transform`. The director
keeps a stack of virtual cameras and drives the main camera from the live one,
the highest priority that is enabled:

```rust
use concerto::director::VirtualCamera;

cmd.spawn((
    VirtualCamera::default(),
    Transform::from_translation_rotation(Vec3::new(0.0, 5.0, 14.0), Quat::from_rotation_x(-0.25)),
));
cmd.spawn((VirtualCamera::new(10), Transform::default()));
```

`VirtualCamera::new(priority)` sets its priority; with several, the director
switches to the highest. A camera looks down its local −Z axis. With no live
virtual camera, the main camera keeps its own pose; a parented main camera
still reaches each virtual camera's world pose.

A glTF's cameras import as disabled `VirtualCamera`s at priority 0, with the
file's lens: shots to enable, not window cameras. Content imported before this
keeps real `Camera`s until it is re-imported.

A plain `Camera` without `MainCamera`, as in the first example, is never
driven by the director, whatever virtual cameras exist.

### Split screen

A `Camera` draws to the whole of its target unless it has a `viewport`: a rect
given as `min` and `max` in fractions of the target's size, from its top-left
corner. It follows a window resize with no game code. Two players side by side:

```rust
use concerto::render::components::camera::{Camera, Viewport};

cmd.spawn((
    Camera::default().with_viewport(Viewport::new(Vec2::ZERO, Vec2::new(0.5, 1.0))),
    Transform::from_translation(Vec3::new(-2.0, 2.0, 8.0)),
));
cmd.spawn((
    Camera::default().with_viewport(Viewport::new(Vec2::new(0.5, 0.0), Vec2::ONE)),
    Transform::from_translation(Vec3::new(2.0, 2.0, 8.0)),
));
```

- A window camera's aspect follows its viewport, so each half stays
  undistorted.
- Each camera shows its `clear_color` only in its own rect. The window
  outside every viewport is black.
- Window cameras must not overlap: where two do, which one shows is undefined.
  A camera without a viewport covers the whole window and overlaps every other
  one, so a split-screen level either has no `MainCamera` or gives it a
  viewport too. The renderer warns once when it sees both kinds.
- A camera that renders to a texture keeps the `aspect` you give it, with a
  viewport or without one; setting it is yours.
- Culling is per camera. A point or spot light's shadow map is shared by every
  camera; a directional light's is fitted to each camera, see
  [Shadow cascades](#shadow-cascades).
- Without a `MainCamera`, the director drives no camera: virtual cameras still
  stack, but nothing follows them. Move your cameras' `Transform`s yourself,
  from your own controllers.

### HDR, exposure and tonemapping

A camera draws its scene into its own HDR texture, its *view target*, in linear
light with no upper limit, so a lamp can be many times brighter than a white
wall. After the blended surfaces are drawn, the frame is multiplied by the
camera's exposure, mapped to the displayable range by its tonemapping curve and
written to the camera's target: the window, or its texture. Debug gizmos and
the UI draw on the target afterwards, so neither is exposed or tonemapped.

Both settings are components on the camera's entity, and both are optional:

```rust
use concerto::render::{Exposure, Tonemapping};

cmd.spawn((
    Camera::default(),
    Tonemapping::Aces,
    Exposure::new(-1.0),
    Transform::IDENTITY,
));
```

- `Tonemapping` is `Aces`, the default, or `None`, which clamps the light at 1
  and shows it as it is.
- `Exposure` is in photographic stops: `Exposure::new(1.0)` doubles the scene's
  brightness before the curve and `-1.0` halves it. A camera without one shows
  the scene unscaled.
- `clear_color` is the colour shown, whatever the curve and exposure: the view
  target is cleared to the scene light they display as that colour.
- Where the adapter can't render to a float texture, as WebGL2 without
  `EXT_color_buffer_float`, the view target is 8-bit and scene light is clamped
  at 1 before exposure.

### Eye adaptation

`AutoExposure` on a camera makes its exposure follow what it sees, as an eye
or a camera's auto-exposure does: walking from a lamp-lit room into daylight,
the picture darkens over a moment instead of burning out. `AutoExposurePlugin`
does it, and `DefaultPlugins` registers it.

```rust
use concerto::render::AutoExposure;

cmd.spawn((Camera::default(), AutoExposure::default(), Transform::IDENTITY));
```

- Each frame the scene's average brightness is measured, as the mean of the
  logarithm of its luminance over the camera's rect, and the exposure moves
  toward the one that shows that average as middle grey.
- `min_stops` and `max_stops`, -4 and 4 by default, bound how far it goes down
  for a bright scene and up for a dark one.
- `speed`, 2 by default, is how quickly it follows; a new camera starts
  adapted.
- `Exposure` still applies on top, as a compensation: `Exposure::new(-1.0)`
  keeps the picture a stop under what the adaptation picks.
- Under `AutoExposure`, `clear_color` is no longer exactly the colour shown,
  since the exposure it is shown at is only known on the GPU.
- It needs float render targets; on an adapter without them the component has
  no effect and the plugin says so once.

### Anti-aliasing

A camera draws its scene with four samples a pixel, so the edges of geometry
are smoothed. `Msaa` on the camera's entity sets it: `Msaa::Sample4`, the
default, or `Msaa::Off`.

```rust
use concerto::render::Msaa;

cmd.spawn((Camera::default(), Msaa::Off, Transform::IDENTITY));
```

- The view target's colour and depth are multisampled, and the colour is
  resolved into the single-sampled HDR texture after the blended surfaces,
  before bloom and tonemapping.
- It smooths the edges of triangles, and the cutout edge of a
  `StandardMaterial` in `AlphaMode::Mask`, which is drawn with alpha to
  coverage on a multisampled camera: each sample is kept or dropped by how far
  the alpha is past the cutoff. A specular highlight and a line of debug
  gizmos, which are drawn after the resolve, stay as they were.
- Shadow maps and the ambient occlusion prepass are single-sampled.
- A pass of your own that draws into a view target needs a pipeline for each
  sample count; `ViewPipelines` builds and picks them.

### Depth of field

`DepthOfField` on a camera keeps what is at one distance sharp and softens what
is nearer and farther, as a lens does. `DepthOfFieldPlugin` draws it, before
bloom, and `DefaultPlugins` registers it.

```rust
use concerto::render::DepthOfField;

cmd.spawn((
    Camera::default(),
    DepthOfField::at(3.0).with_f_stop(1.4),
    Transform::IDENTITY,
));
```

- `focus_distance` is the distance in focus, in world units.
- `f_stop` is the aperture: a lower number blurs more and narrows the range in
  focus. The blur follows a real lens of that aperture on a 24 mm tall sensor
  with the camera's field of view, so a long lens blurs more than a wide one.
- `max_blur`, 0.015 by default, caps the blur as a fraction of the picture's
  height; at 0 the pass is skipped.
- A virtual camera carries one in `VirtualCamera::focus`. While it is live the
  main camera takes it, and the director blends it with the rest of the pose:
  between two focuses, or opening the blur from nothing when the outgoing
  camera has none. `None` keeps whatever focus the main camera has.
- A sharp surface in front of a blurred one keeps its edge. A blurred surface
  in front of a sharp one does not yet spread over it.
- It needs float render targets, and on GL it needs `Msaa::Off` on the camera,
  where multisampled depth can't be read; the plugin says so once.

### Bloom

`Bloom` on a camera makes the bright parts of its scene glow: the HDR frame is
blurred through a chain of ever smaller textures and the blur is put back over
the frame, before exposure and tonemapping. `BloomPlugin` draws it, and
`DefaultPlugins` registers it.

```rust
use concerto::render::Bloom;

cmd.spawn((Camera::default(), Bloom::default(), Transform::IDENTITY));
```

- `intensity`, 0.15 by default, is how much of the blur is shown. At 0 the
  pass is skipped and the frame is unchanged.
- `threshold` is 0 by default: everything glows a little, and the blur is mixed
  into the frame, so the frame keeps its brightness and nothing flickers as a
  texel crosses a limit. Above 0, only light brighter than the threshold glows
  and the glow is added on top, the stylised look.
- What glows is what is bright in scene light: an emissive factor well above 1,
  a strong light on a pale wall, the sun's disk. A `clear_color` near white is
  bright too.

### Ambient occlusion

`ScreenSpaceAmbientOcclusion` on a camera darkens the standard material's
ambient light where nearby surfaces block it: room corners, the foot of a wall,
the ground under a character's feet. Light from lamps and the sun is not
touched. `AmbientOcclusionPlugin` draws it, and `DefaultPlugins` registers it.

```rust
use concerto::render::ScreenSpaceAmbientOcclusion;

cmd.spawn((
    Camera::default(),
    ScreenSpaceAmbientOcclusion::default(),
    Transform::IDENTITY,
));
```

- `radius`, 0.5 by default, is how far a surface looks for what blocks it, in
  world units. `intensity`, 1 by default, scales the result; at 0 the passes
  are skipped and the frame is unchanged.
- It is computed from a depth prepass of the camera's view, drawn only for
  cameras that have the component: every mesh that casts a shadow and is not
  blended is drawn once more, depth only. A mesh with `NotShadowCaster` neither
  occludes nor is drawn there.
- A `Mask` surface occludes as the shape its cutout leaves, as it casts its
  shadow. A material that moves vertices in its own shader occludes from where
  the mesh was.
- A custom material reads the result from `@group(1) @binding(3)`, a
  `texture_2d<f32>` the size of the camera's target, white where the camera has
  no occlusion; `screen_occlusion` in the standard shader shows how.
- It needs float render targets; on an adapter without them the component has
  no effect and the plugin says so once.

### Layers

A camera draws a mesh when the two share a layer. `RenderLayers` goes on
either: `RenderLayers::layer(1)` is layer 1 alone, and `with(n)` and
`without(n)` add and drop one. There are 32, numbered from 0, and an entity or
camera without the component is on layer 0. It is not inherited: a mesh under
a parent with layers is still on layer 0 unless it carries its own.

```rust
use concerto::render::components::visibility::RenderLayers;

cmd.spawn((body_mesh, body_material, RenderLayers::layer(1)));
cmd.spawn((Camera::default(), RenderLayers::DEFAULT));
cmd.spawn((Camera::default(), RenderLayers::DEFAULT.with(1)));
```

The first camera never draws the body and the second does, which is how a
first-person player's own body is hidden from their view and shown to
everyone else. Layers decide only what a camera draws: a mesh still casts
shadows whatever its layers.

## Lights

```rust
use concerto::render::components::light::{Light, LightType};

cmd.spawn((
    Light {
        color: Color::rgba(1.0, 0.95, 0.9, 1.0),
        intensity: 1.0,
        light_type: LightType::Directional,
        range: 0.0,
        shadowmaps_enabled: true,
    },
    Transform::from_translation_rotation(Vec3::new(0.0, 8.0, 4.0), Quat::from_rotation_x(-0.8)),
));
```

`LightType` is `Point`, `Spot { cone_angle }` or `Directional`. A directional
light shines along its transform's −Z. `shadowmaps_enabled` makes it cast
shadows; it and `light_type` can be changed at any time and take effect on the
next frame.

A `LightTint` on the light's entity multiplies its color. A `Sun`, from
`concerto::skybox`, keeps it up to date with the light that crosses the
atmosphere, warmer and dimmer as the sun sets, and it is not saved with the
scene.

Only the lights a camera sees are drawn and cast shadows. A point or spot
light with a `range` is seen when the sphere of that radius around it touches
some camera's view; a directional light, and a light whose `range` is 0, is
always seen, so give a light a range wherever it has one. With no camera, no
light is seen. Up to 128 seen lights are drawn; the later ones in entity order
are left out, with a warning.

Spot and directional lights share 128 shadow map layers. A spot light takes
one, and a directional light one for each of its cascades for each camera,
eight with the default four cascades and two cameras; a light whose layers no
longer fit, the later ones in entity order, lights without shadows. A point light
casts into a cube map that reaches as far as its `range`, or 20 metres when
the range is 0. Up to 42 seen point lights cast shadows at once, six layers
each of the 256 texture array layers the renderer asks the GPU for; the
others, the later ones in entity order, light without shadows. A browser
without cube map arrays casts from one point light.

### Shadow cascades

A directional light's shadow follows each camera. The distance from the camera
is split into ranges, and each range has its own 1024 pixel map fitted around
that slice of the camera's view, so a shadow is sharp near the camera, still
there far from it, and the same wherever the camera is in the world.
`ShadowCascades` on the light's entity sets the split; without it the light
uses the defaults.

```rust
use concerto::render::components::light::{Light, ShadowCascades};

cmd.spawn((
    Light::directional_light().with_shadows(),
    ShadowCascades::new().with_max_distance(80.0),
    Transform::from_rotation(Quat::from_rotation_x(-1.0)),
));
```

- `count`, 4 by default and at most 4, is how many maps cover the distance.
  Each one is another pass over the meshes it holds, for each camera.
- `first_far`, 10 by default, is where the first map ends. The others end at
  distances that grow by a constant factor up to `max_distance`: 10, 25, 61
  and 150 with the defaults.
- `max_distance`, 150 by default, is where shadows end, fading out. The
  camera's `zfar` ends them sooner. A shorter distance sharpens every map.
- A map moves in steps of one of its texels, so a shadow's edge does not crawl
  as the camera moves, and neighbouring maps blend where they meet.
- A mesh up to 200 units towards the light from a map still casts into it.
- A material with its own shader that declares the `Light` struct declares
  `shadow_cascades: u32` as its last field, and reads a directional light's
  shadow as `cascaded_shadow_visibility` in `shader.wgsl` does.

## Meshes and materials

An imported model brings its meshes and materials with it. To build one in
code, fill a `Mesh` with vertices and triangle indices and add it to the asset
server:

```rust
use concerto::{
    mesh::MeshComponent,
    render::{
        MaterialComponent,
        assets::{material::StandardMaterial, mesh::Mesh, vertex::Vertex},
    },
};

fn spawn_triangle(mut cmd: CommandQueue, assets: Res<AssetServer>) {
    let normal = [0.0, 0.0, 1.0];
    let mut mesh = Mesh {
        vertices: vec![
            Vertex { pos_coords: [-1.0, 0.0, 0.0], normal, ..Vertex::default() },
            Vertex { pos_coords: [1.0, 0.0, 0.0], normal, ..Vertex::default() },
            Vertex { pos_coords: [0.0, 1.5, 0.0], normal, ..Vertex::default() },
        ],
        indices: vec![0, 1, 2],
    };
    mesh.compute_tangents();

    let material = StandardMaterial::new(None, None)
        .with_base_color_factor(Color::rgba(0.9, 0.3, 0.2, 1.0));

    cmd.spawn((
        MeshComponent { handle: assets.add(mesh) },
        MaterialComponent { handle: assets.add(material) },
        Transform::default(),
    ));
}
```

`StandardMaterial` is a physically based material. `new` takes an optional base
color texture and normal map; the `with_*` methods add a color factor,
metallic-roughness, emissive and occlusion textures, an alpha mode and a UV
scale. Share one mesh or material handle between many entities by cloning the
handle.

The alpha mode, from `concerto::render::assets::material::AlphaMode`, says what
the base color's alpha does:

- `Opaque`, the default, ignores it: the surface hides what is behind it;
- `Mask { cutoff }` discards the fragments whose alpha is below `cutoff` and
  draws the rest opaque, for leaves and fences. Its shadow and its ambient
  occlusion are cut to the same shape, and under MSAA its edge is smoothed;
- `Blend` blends the surface over what is behind it by its alpha, for glass and
  decals.

```rust
use concerto::render::assets::material::AlphaMode;

let glass = StandardMaterial::new(None, None)
    .with_base_color_factor(Color::rgba(0.6, 0.8, 1.0, 0.3))
    .with_alpha_mode(AlphaMode::Blend);
```

The glTF importer maps a material's `alphaMode` to these: `OPAQUE`, `MASK`
with its `alphaCutoff` (0.5 when absent), and `BLEND`.

`Mesh` builds the common shapes, with normals, tangents
and texture coordinates: `Mesh::plane` on the XZ plane facing up, `Mesh::cuboid`,
`Mesh::uv_sphere`, and `Mesh::capsule` and `Mesh::cylinder` along Y. Each is centred on the
origin, and sizes must be positive. A capsule's `half_height` is half the length of its cylinder,
so its full height is `2.0 * (half_height + radius)`, and 0 or less gives a
sphere. That is the same measure as
`Collider::capsule`, but the arguments are the other way round: the mesh takes
`radius` first. `cuboid` takes the full size, where `Collider::cuboid` takes
half extents. A cylinder is `2.0 * half_height` tall, with a flat cap on each
end.

```rust
use concerto::mesh::Mesh;

let mesh = assets.add(Mesh::capsule(0.3, 0.6, 8, 16));
```

## Batching and culling

Entities that share a mesh and a material are drawn together, in one draw call
per camera. Each camera draws only the meshes whose bounds, their `Aabb`, lie
at least partly inside its view, and each shadow-casting light draws into its
shadow map, or each face of its cube map, only the meshes inside that view. A mesh
gets its `Aabb` from its vertices a frame or so after the mesh loads, and is
drawn everywhere until then.

Two components from `concerto::render::components` opt a mesh out:

- `NoFrustumCulling` draws it in every view, whatever its bounds;
- `NotShadowCaster` keeps it out of every shadow map.

Skinned meshes are never culled, and each one takes its own draw call. A mesh
whose shader ignores its vertices or its model matrix needs both components,
or it is culled whenever its vertices' box is out of view. The world grid requires both already.

Blended surfaces, those whose material's alpha mode is `Blend`, are drawn
after every opaque surface of their material type, farthest from the camera
first, measured to the centre of each mesh's `Aabb`, or to its position while
it has none; a skinned mesh with no `Aabb` is measured from the world origin.
They are culled like any
other mesh, but two of them merge into one draw call only when they share a
mesh and a material and come one after the other in that order. They
receive shadows but cast none.

## Characters skinned on the GPU

A skinned mesh takes its bones from the CPU and a draw call of its own, which
is too much for a crowd. The renderer has a second way to skin, for a crate
that animates its characters on the GPU: the bones of every such character sit
in one storage buffer, and the characters are drawn instanced. The renderer
does not know what animates them. A game uses none of this directly; it is
what such a crate builds on, and the one that does is `concerto-lmm-gpu`,
whose [GPU skeletons](07-animation.md#gpu-skeletons) a game spawns.

- `SkinPalettes`, a render-world resource in `concerto::render::skin_palette`,
  owns the buffer, one `mat4x4<f32>` per bone. `allocate` hands out a range of
  matrices, a **palette**, and `free` takes one back. A palette's matrices take
  a vertex from its mesh's bind pose to world space, as a skeleton's do.
  Whoever allocated a palette writes it, through the queue or from a compute
  pass over `buffer()`.
- `RenderSet::Animate` is where that compute pass is recorded. It runs after
  `Queue` and before the shadow maps, the depth prepass and the scene, so what
  it writes is what the same frame draws.
- `PaletteSkinnedInstances` is a render-world component, one per character,
  which an extract system puts on a render entity. It holds the character's
  palette, its world matrix, and its `parts`: each a mesh, a material and
  whether it casts shadows. A mesh's bone indices count from the start of the
  palette, and a vertex with no bone weight follows the first bone. An
  influence whose weight is 0 reads no matrix, whatever bone it names.

```rust
use concerto::render::{
    device::RenderDevice,
    queue::RenderQueue,
    skin_palette::{PaletteSkinnedInstances, PaletteSkinnedPart, SkinPalettes},
};

fn dress(
    palettes: Option<ResMut<SkinPalettes>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut cmd: CommandQueue,
) {
    let palette = palettes.and_then(|mut palettes| palettes.allocate(&device, &queue, BONES));
    cmd.insert(
        PaletteSkinnedInstances {
            palette,
            transform: world,
            parts: vec![PaletteSkinnedPart { mesh, material, casts_shadows: true }],
        },
        render_entity,
    );
}
```

Parts that share a mesh and a material are one draw call for each camera,
however many characters wear them, and the parts that cast shadows are one
call per mesh in each shadow map and in the ambient occlusion prepass. A part
is on layer 0, is never culled, and is drawn in the opaque phase whatever its
material's alpha mode. Removing the component, or despawning its entity, frees
the palette; inserting the component again over itself does not.

A palette that does not fit grows the buffer, which replaces `buffer()` and
`bind_group()`. `SkinPalettes` reads as changed after any `allocate` or `free`,
so a system that keeps a bind group of its own over the buffer builds it again
when `is_changed()` is true. `allocate` returns `None` when the largest buffer
the device allows is full.

All of it needs compute shaders and storage buffers in vertex shaders.
`RenderCapabilities::gpu_skinning` says whether the adapter has both; WebGL2
has neither, so it is `false` in a browser. Without it there is no
`SkinPalettes`, which is why a system takes it as an `Option`, and no
character has a palette.

A character without a palette is drawn by the **fallback**: each part at the
component's `transform`, as an ordinary instance, in its mesh's bind pose. It
is lit and shadowed as any mesh is, and still drawn in one call with the parts
like it. The fallback also draws a character whose crate could not give it a
palette, because the buffer is full or its data is not ready.

To see the fallback on a machine that has GPU skinning, narrow the
capabilities before the plugins finish. `RenderPlugin` reads them from the
adapter only when the render world holds none:

```rust
use concerto::render::capabilities::RenderCapabilities;

app.render_mut().insert_resource(RenderCapabilities {
    gpu_skinning: false,
    ..RenderCapabilities::from_adapter(&gpu.adapter)
});
```

Only turn a capability off. Turning on one the adapter lacks makes the renderer
create what the device refuses.

`StandardMaterial` is the one material that draws palette-skinned parts. A
material of your own does when it says `palette_skinning = true` in
`#[material(...)]`; see [Custom materials](#custom-materials).

## The world grid and the sky

`WorldGrid::default()`, from `concerto::world_grid`, draws an infinite ground
grid that fades with distance; its fields set the cell size, colors and fade.

The sky comes from `concerto::skybox`, whose `SkyboxPlugin` is part of
`DefaultPlugins`. Mark one directional light `Sun` and its rotation sets the
time of day; put `Sky` on the level's `MainCamera`, name the sun in its `sun`
field, and that camera draws a physically based sky behind the scene:

```rust
use concerto::{director::MainCamera, ecs::component::scene::SceneEntityRef, skybox::{Sky, Sun}};

let sun = cmd.spawn((
    Sun::default(),
    Light::directional_light().with_intensity(2.0),
    Transform::from_rotation(Quat::from_rotation_x(-0.8)),
)).entity();
cmd.spawn((
    MainCamera,
    Sky::default().with_sun(SceneEntityRef::Entity(sun)),
    Transform::from_translation(Vec3::new(0.0, 1.7, 5.0)),
));
```

The sun sits where the light comes from, so turning the light moves it across
the sky through dawn, noon, sunset and night. The sky's brightness follows the
light's color and intensity. Under a `Sky`, the camera's ambient light comes
from the sky instead of `CameraEnvironment::ambient`, and its fog takes the
sky's color in the direction you look instead of `Fog::color`. `Sky`'s
`night_color` and `night_ambient` keep night from going black. The air itself,
Earth's by default, is `Sun::atmosphere`. A scene with neither component draws
as it did before; see `crates/skybox/README.md` for the details.

The standard material also reflects the sky. A smooth metal shows the horizon
and the sky above it, a rough one a blur of it, and every surface gains a sheen
at grazing angles. The reflection is the sky alone: it does not show the scene
around a surface, and it is not blocked by a roof, only dimmed by ambient
occlusion where a camera has it. Without a `Sky`, a surface reflects
`CameraEnvironment::ambient`, the same from every direction.

`UnlitView` on a camera draws the standard material by its base colour and
emission alone: no lights, shadows, ambient light, occlusion or fog. The
editor's viewport puts it on its camera when you switch the viewport to Unlit.

## Particles

`ParticleEmitter`, from `concerto::particles`, emits soft round billboards from
its entity's transform; `ParticlesPlugin` is part of `DefaultPlugins`. Three
starting points cover the common cases, and every field is public:

```rust
use concerto::particles::ParticleEmitter;

cmd.spawn((
    ParticleEmitter::snow(Vec3::new(20.0, 0.5, 20.0)),
    Transform::from_translation(Vec3::new(0.0, 8.0, 0.0)),
));
cmd.spawn((
    ParticleEmitter::steam().with_rate(60.0),
    Transform::from_translation(Vec3::new(2.0, 1.0, 0.0)),
));
cmd.spawn((ParticleEmitter::embers(), Transform::IDENTITY));
```

- A particle appears in a box of half-size `extent` around the emitter, with
  `velocity` plus up to `velocity_spread` on each axis, both in the emitter's
  space. From then on it lives in the world: `acceleration` and `drag` move
  it, and moving the emitter leaves it behind as a trail.
- Over its `lifetime` it goes from `start_size` to `end_size` and from
  `start_color` to `end_color`; the colour's alpha is how opaque it is.
- `rate` is particles a second, and `capacity` the most alive at once: emission
  waits while it is reached. A rate of 0 lets the living ones die out.
- `lit` particles take the ambient light and every light that reaches them,
  without shadows, so steam glows by a stove. Unlit ones show their colour as
  it is; with values above 1, as embers have, they glow under bloom.
- `additive` particles add their light to what is behind them; the others
  cover it. Both are drawn in the transparent phase, the emitter sorted by its
  distance among the other blended surfaces.
- It is a scene component: an emitter can be added and tuned in the inspector,
  and it runs in the editor's scene view.

The living particles are the `Particles` component on the same entity. They
are simulated on the CPU in `Update`, with no allocation once an emitter has
reached its capacity. Particles within one emitter are not sorted, they do not
fade where they meet a surface, and they take no fog.

## Debug drawing

`concerto-debug-gizmos` draws lines and shapes for one frame. It is not
re-exported by `concerto`, so add it to your `Cargo.toml`, with the path to
your Concerto checkout:

```toml
concerto-debug-gizmos = { path = "<checkout>/crates/debug-gizmos" }
```

Then register `DebugGizmosPlugin` and take a `DebugGizmos` parameter:

```rust
use concerto_debug_gizmos::{DebugGizmos, DebugGizmosPlugin};

app.register_plugin(DebugGizmosPlugin);

fn draw_targets(mut gizmos: DebugGizmos, targets: Query<&GlobalTransform, With<Enemy>>) {
    for transform in targets.iter() {
        gizmos.sphere(transform.translation(), 0.5, Color::rgba(1.0, 0.2, 0.2, 1.0));
    }
}
```

Gizmos are immediate mode: draw them every frame you want them seen.

A skeleton without a mesh shows in the editor through the `Skeleton` component
gizmo, `SkeletonGizmo` in `concerto-debug-gizmos`: while the entity holding the
`SkeletonComponent`, or one of its ancestors, is selected, it draws a line from
each bone to its parent bone and a sphere at each joint. The clip, graph and
motion-matching previews draw every skeleton's bones this way, unasked. A game
does not draw them.

`MotionMatchingGizmos`, from the `concerto-motion-matching-gizmos` crate, draws
what motion matching compares on a running character: the simulation bone, the
last search's query, the frame it matched, and the path behind it. Register
`MotionMatchingGizmosPlugin` after `DefaultPlugins` and put the component on the
entity with `CharacterLink`. Its
[README](../../crates/motion-matching-gizmos/README.md) says what each toggle
draws.

`FootLockGizmos`, from the `concerto-procedural-animation-gizmos` crate, draws
each foot lock of a `FootLockNode`: a green ring and cross where a planted foot
is held, an amber ring and a line back to the animated foot while a lock
releases, and a grey cross at a free foot. Register
`ProceduralAnimationGizmosPlugin` after `DefaultPlugins` and put the component
on the entity with the `AnimationPlayer`. Its
[README](../../crates/procedural-animation-gizmos/README.md) says more.

`NavigationGizmosPlugin`, from the `concerto-navigation-gizmos` crate, draws
the nav graph, the route each agent is following, and each loaded navmesh; see
[Navigation](08-physics-gameplay.md#drawing-the-graph).

## Custom materials

A material is an asset whose fields become shader bindings. Derive `Asset` and
`AsBindGroup`, name the shaders in `#[material(...)]`, then register a
`MaterialPlugin` for it:

```rust
use concerto::{
    foundation::assets::{Asset, LoadableAsset, handle::AssetHandle},
    render::{AsBindGroup, MaterialPlugin, assets::texture::Texture},
};

#[derive(Asset, AsBindGroup, serde::Serialize, serde::Deserialize)]
#[material(
    vertex_shader = include_str!("glow.wgsl"),
    fragment_shader = include_str!("glow.wgsl"),
    blend = "alpha",
)]
struct Glow {
    #[uniform(0)]
    color: [f32; 4],
    #[texture(1)]
    #[sampler(2)]
    texture: Option<AssetHandle<Texture>>,
}

impl LoadableAsset for Glow {}

app.register_plugin(MaterialPlugin::<Glow>::new());
```

Entities then use `MaterialComponent::<Glow>`. The material's own bindings
are in bind group 0; the camera, lighting and skeleton groups (1, 2 and 3) are
added when the material asks for them. The comments at the top of
`crates/render/src/material_plugin.rs` describe the convention. The fragment
shader returns linear scene light, which may exceed 1; the camera exposes and
tonemaps it afterwards, so a shader must not tonemap or gamma-encode its
result.

Two settings blend a material. `blend = "alpha"` in `#[material(...)]` blends
every asset of the type in the type's one pass, unsorted and writing depth
unless `depth_stencil` says otherwise, as the world grid does. Marking one field
`#[alpha_mode]` lets each asset choose: the derive reads
`Material::alpha_mode()` from that field, and an asset whose mode is `Blend` is
drawn after every opaque surface, without writing depth, in one pass with the
blended assets of every other material type, the farthest first. The field is an `AlphaMode`, or any type `AlphaMode` converts from by
reference, as `StandardMaterial`'s uniform is. Only one field may carry it;
without one, every asset is `Opaque`.

```rust
#[derive(Asset, AsBindGroup, serde::Serialize, serde::Deserialize)]
#[material(fragment_shader = include_str!("tint.wgsl"))]
struct Tint {
    #[uniform(0)]
    color: [f32; 4],
    #[alpha_mode]
    alpha_mode: AlphaMode,
}
```

A masked asset of a material of your own casts the shadow of its whole mesh
until the material has a cutout shader: a fragment shader the shadow maps and
the depth prepass run for its `Mask` assets, with the material's bind group at
group 2 and the mesh's UV at location 0. It discards what the cutout removes
and returns nothing.

```rust
#[material(
    fragment_shader = include_str!("tint.wgsl"),
    cutout_shader = include_str!("tint_cutout.wgsl"),
)]
```

```wgsl
@group(2) @binding(0)
var<uniform> color: vec4<f32>;

@fragment
fn fs_cutout(@location(0) tex_coords: vec2<f32>) {
    if color.a < 0.5 {
        discard;
    }
}
```

The edge of a masked asset of your own material is smoothed under MSAA when
the material says `alpha_to_coverage = true` in `#[material(...)]`. Its `Mask`
assets are then drawn on a multisampled camera by a pipeline with alpha to
coverage on, from the fragment shader compiled with `ALPHA_TO_COVERAGE`
defined; under that def the shader returns in its alpha how much of the pixel
the surface covers instead of discarding, as `shader.wgsl` does:

```wgsl
#ifdef ALPHA_TO_COVERAGE
    let coverage = clamp((alpha - cutoff) / max(fwidth(alpha), 0.0001) + 0.5, 0.0, 1.0);
#else
    if alpha < cutoff {
        discard;
    }
#endif
```

A material draws the parts of
[characters skinned on the GPU](#characters-skinned-on-the-gpu) when it says
`palette_skinning = true` in `#[material(...)]`. It must use the standard
vertex inputs and take the camera and lighting groups. Where the adapter has
`gpu_skinning`, its shaders are compiled a second time with `PALETTE_SKINNED`
defined, for the pipeline that draws the parts that have a palette. Under that
def the instance is one `u32` at location 7, the first matrix of its palette,
in place of the model matrix, and group 3 is the storage buffer of palettes in
place of the skeleton:

```wgsl
#ifdef PALETTE_SKINNED
struct PaletteInput {
    @location(7) palette: u32,
};

@group(3) @binding(0)
var<storage, read> palette: array<mat4x4<f32>>;
#endif
```

A vertex then takes the weighted sum of
`palette[instance.palette + bone_index]` over its influences whose weight is
above 0, or `palette[instance.palette]` when its weights sum to 0, as
`shader.wgsl` does. A part without a palette goes through the material's
ordinary pipeline.

### Drawing without a material plugin

A material plugin draws nothing itself. Each frame it queues its meshes in the
camera's `ViewPhase`, and the renderer draws each camera's phases in one pass
each: `opaque` in `RenderSet::Draw`, in the order queued, and `transparent` in
`RenderSet::Transparent`, sorted farthest first whoever queued the items. A
plugin of your own that draws into a camera's scene, as the particles do,
queues `PhaseItem`s the same way, from a render system in `RenderSet::Queue`
ordered `.after(clear_view_phases)`:

```rust
use concerto::render::view_phase::{PhaseItem, ViewPhases};

fn queue_trails(mut phases: ResMut<ViewPhases>, cameras: Query<(Entity, &RenderCamera)>) {
    for (camera, render_camera) in cameras.iter() {
        phases.view_mut(camera).transparent.push(PhaseItem { /* … */ });
    }
}
```

An item holds everything its draw needs: a pipeline for the view target's
format, sample count and depth, its bind group for group 0, which of the
camera, lighting and skeleton groups it takes, or the storage buffer of
palettes in the skeleton's place, a mesh, and a range of an instance buffer
bound at vertex slot 1.

Next: [Animation](07-animation.md).
