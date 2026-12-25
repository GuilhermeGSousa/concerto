# concerto-lmm-gpu

GPU skeletons: characters that play a
[`LearnedMotionModel`](../lmm/README.md#the-model) with their whole animation
in compute shaders. A `GpuSkeleton` is one entity. It has no animation graph
and no bone entities, its bone palette is written on the GPU and never read
back, and the meshes of every such character are drawn instanced. It is made
for crowds.

The design is in
[.agents/specs/2026-12-21-gpu-crowds-design.md](../../.agents/specs/2026-12-21-gpu-crowds-design.md).

A game gets the crate through the root crate's
[`learned-motion-matching` feature](../lmm/README.md#the-feature-and-the-flags),
as `concerto::lmm_gpu`, and `DefaultPlugins` registers `GpuSkeletonPlugin`
with it. The plugin needs an `AssetServer` and `Time`, and to draw anything it
needs `RenderPlugin` and `MaterialPlugin<StandardMaterial>` registered before
it. It builds on every target, so a scene that holds a `GpuSkeleton` loads
everywhere; whether a character animates is decided by the adapter, as
[The fallback](#the-fallback) says.

## When to reach for it

A [`LearnedMotionMatchingNode`](../lmm/README.md#the-node) and a `GpuSkeleton`
play the same model and make the same decisions: the same Stepper, the same
searches, the same jumps and the same blend. They differ in where the pose
lives.

| | `LearnedMotionMatchingNode` | `GpuSkeleton` |
|---|---|---|
| Runs | on the CPU, inside an animation graph | in compute shaders, with no graph |
| Entities | a player and one entity a bone | one |
| The pose | in the bones' `Transform`s, for anything to read | on the GPU only |
| Blends with other nodes, IK, slots, events, root motion | yes | no |
| Drawn | one draw a mesh | one draw for every character that shares a mesh and a material |
| Suits | the player's character and the few beside it | a crowd |
| The web | plays | stands in its bind pose |

Reach for a `GpuSkeleton` when there are many characters and nothing on the
CPU needs to know where their bones are.

## The skeleton

```rust
let character = GpuSkeleton::new(model)
    .with_part(body, skin)
    .with_part(clothes, cloth)
    .with_search_period(0.2);
commands.spawn((character, Transform::from_translation(position)));
```

`GpuSkeleton` is a scene component. It requires `Transform`, and it comes
with a [`GpuSkeletonStatus`](#the-status).

| Field | Meaning | Default |
|---|---|---|
| `model` | the `LearnedMotionModel` to play | none |
| `parts` | the skinned meshes the character wears, each a `GpuMeshPart` | none |
| `search_period` | seconds between searches, and the least time between two forced ones | 0.1 |
| `velocity_change_threshold`, `rotation_change_threshold` | the change of the trajectory's first sample whose settling forces a search | 50, 50 |
| `same_state_tolerance` | the squared distance, in normalised feature space, a projection must be from the character's features for it to jump there | 0.1 |
| `blend_halflife` | the halflife, in seconds, of the inertialization that hides a jump | 0.1 |
| `play_rate` | how many times faster than trained the model plays; a rate that is negative or not finite plays at 0 | 1 |

`GpuSkeleton::new(model)` takes the defaults, each field after `parts` has a
`with_<field>`, and `with_part(mesh, material)` adds a part. The fields after
`parts` mean what they mean on the node. There is no `play_rate_param`: with
no graph there is no blackboard, so a game changes `play_rate` on the
component.

The character is drawn where its entity stands: its palette starts from the
entity's world matrix, and the model's pose is drawn from there. The root
velocity the Decompressor gives is not used. The game moves the entity, with a
[`KinematicSimulation`](../motion-matching/README.md#kinematic-characters),
which wants an entity with no parent, or with its own code.

### Parts

A `GpuMeshPart` is a `mesh` and the `material` it is drawn with. The entity
carries no `MeshComponent` and no `MaterialComponent`: its parts are drawn
only from its palette.

- The mesh is skinned to the model's skeleton, bone for bone: a vertex's bone
  indices are indices into that skeleton. A vertex with no bone weight follows
  bone 0.
- The material is a `StandardMaterial`, and it is opaque.
- Every part casts shadows, unless the entity has `NotShadowCaster`.

The parts of every `GpuSkeleton` that share a mesh and a material are one
instanced draw in each camera that draws layer 0, whatever models they play.
Those that cast shadows are one draw a mesh in every shadow map and depth
prepass. No part is culled.

## The status

`GpuSkeletonStatus` says what a character is doing. The plugin writes it in
`Update`, while editing too: for a character whose `GpuSkeleton` changed, and
for every character when a model, a network, a skeleton, a mesh or a standard
material is loaded or replaced. It is written only when it differs, the
inspector shows it, and MCP `inspect` answers with it. It is not saved with a
scene.

| Status | When |
|---|---|
| `Waiting` | `model` is unset, or the model, one of its networks, its skeleton, or the mesh or the material of a part is not loaded |
| `Playing` | everything it names is loaded and fits together |
| `Refused { reason }` | everything is loaded and it cannot be played |

A character is refused when:

- a network of its model is not the chain of dense layers that
  [`Network::dense`](../neural/README.md) reads, which is what the training
  writes;
- the networks' widths do not fit the model, or the Decompressor writes
  another number of bones than the model's skeleton has;
- a part's mesh weights a vertex to a bone the skeleton does not have;
- a part's material is blended or alpha-masked.

A character waits while anything is missing, and only then takes the first
refusal, the model's before a part's. Each time the status becomes a refusal
it does not already hold, one warning names the character and the reason.

## One frame

In a game, for each playing character:

1. In `Update`, something writes the entity's `PredictedTrajectory`: the
   `KinematicSimulation` it carries, or the game's own code. A character
   needs none; see the searches below.
2. In `LateUpdate`, the plugin takes the frame's delta and the play rate, and
   decides whether a search is due, with the same
   [`SearchSchedule`](../motion-matching/README.md) as the node. A search
   that is due takes the trajectory part of its query from the
   `PredictedTrajectory`, through the model's feature channels and its
   normalisation.
3. The extraction uploads that with the entity's world matrix: 112 bytes a
   character, and one row of features for each search.
4. One compute pass a model, in `RenderSet::Animate`, does the rest for every
   character of the model at once, and the passes that draw the frame read the
   palettes it wrote.

What the compute pass does is what
[one update of the node](../lmm/README.md#one-update) does:

- **Start.** A character on its first frame takes the model's start state and
  does nothing else that frame.
- **Step.** The Stepper advances the features and the latent by
  `dt * play_rate` seconds, cut into
  `clamp(ceil(dt * play_rate * rate), 1, 8)` equal substeps. A character with
  a `dt * play_rate` of 0 takes none.
- **Search.** The Projector runs for the characters whose search is due, and
  each jumps to what it finds under the node's rule: the candidate is nearer
  the query than the character's features, and farther from them than
  `same_state_tolerance`.
- **Decompress**, then **blend**: a jump is hidden by inertialization, from
  the pose the character showed and the velocity it showed it with.
- **Palette.** Each bone's world matrix, from the entity's matrix down the
  skeleton, times its inverse bind matrix.

### Searches

- The frame a character first plays has no search. The first comes on the
  next frame, and one every `search_period` after it. A change of the
  trajectory that settles forces one, as on the node. No search is due at a
  play rate of 0.
- With a `PredictedTrajectory`, the query is its trajectory, rescaled by the
  play rate, and the character's own pose features. Its sampling must be the
  model's: a trajectory with fewer samples than the model's `sample_count`
  skips the search.
- With no `PredictedTrajectory` component, the query is the character's own
  features, and only the tolerance decides the jump.

### When a number is not finite

A character restarts from its model's start, blending from the pose it
showed, when its features or latent are not finite after stepping, and when
any value the Projector gives is not finite. This happens on the GPU and
nothing tells the CPU, so the search schedule does not start again as the
node's does: the character's next search comes when it was already due.

## The fallback

A character that is not animated is still drawn: each part at the entity's
`Transform`, in its mesh's bind pose, with the material's ordinary pipeline.
That is how a character is drawn when:

- it waits or is refused;
- the adapter has no compute shaders, or no storage buffers in vertex
  shaders, which is every WebGL2 adapter, so every GPU skeleton of a web
  build. One warning names the adapter;
- its model changed under the running `App`; see
  [What it does not do](#what-it-does-not-do). One warning names the model;
- its model's networks take more bytes than the device binds in one buffer,
  128 MiB with wgpu's default limits. One warning names the model and the
  limit;
- the GPU has no room for it; see [How many](#how-many). One warning says so.

A character that comes back from the fallback starts again from its model's
start. So does one whose `model` is changed, and its searches are timed again
from that frame. Changing its parts does not restart it when the new mesh and
material are already loaded; while one of them is not, the character waits,
and it starts again once they are.

The CPU node is never used as a fallback.

## Editing

`GpuSkeleton` is placed, edited in the inspector and saved like any scene
component. `model`, and each part's `mesh` and `material`, are picked with the
asset pickers. Over MCP, `set_property`, `list_push` and `list_remove` reach
every field, and `inspect` shows the status. The status shows in the
inspector as any component does; a value written there, or over MCP, is put
right on the next frame, since the plugin decides it.

While editing, a character shows its model's start pose where it is placed
and does not move: the status is kept and the compute passes run, but nothing
times it. While the game plays, it animates as in a shipped game.

A character cannot be clicked in the viewport, since it has no mesh
component to pick. Select it in the hierarchy, or with MCP `select`.

## What it does not do

- **No pose on the CPU.** Nothing the networks compute is read back: no bone
  transform, no root motion, no event. To look at what a model does, put it on
  a `LearnedMotionMatchingNode`.
- **No attachments.** Nothing can be parented to a bone.
- **No culling.** Every character is drawn in every camera of layer 0 and in
  every shadow map.
- **No picking** in the viewport.
- **No blended or alpha-masked material**, and no material type but
  `StandardMaterial`.
- **No model trained again under a running `App`.** A model's networks are
  packed for the GPU once. When the model is replaced by one from another
  training, its characters fall back until the `App` is restarted. In the
  editor that is pressing play again for a game, and reopening the scene for
  its edit view.
- **No graph.** There is no blackboard, no blending with other animation, and
  no `MatchMode`.
- **No variety by itself.** Two characters given the same inputs from the
  same frame stay in step. They part through their trajectories.

## How many

A model's characters share buffers on the GPU, which start at 64 characters,
double as characters arrive, and keep their size when characters leave. Two
limits of the device stop the doubling, and a character past either is drawn
through the fallback:

- **The largest storage buffer a shader may bind**, 128 MiB with wgpu's
  default limits. A character takes 64 bytes a bone in each of three buffers:
  its blended pose and its blend state, which are its model's, and its
  palette, which every character of every model shares. So a model holds
  2,097,152 bones' worth of characters, which is 32,263 characters of 65
  bones, and all the characters of an `App` hold as many between them. A
  model with few bones and wide layers is held by its layers instead, at 4
  bytes for each output of its widest one.
- **The rows of one dispatch**, 65,535 by default, which is the most
  characters of one model whatever its bones.

Below those, the count is whatever the machine animates and draws in a frame.
On the CPU a character costs its 112 bytes of upload and, with a
`KinematicSimulation`, its springs. On the GPU it costs the three networks,
which are nearly all of the compute pass. A layer is one dispatch, whose
threads each compute four outputs of sixteen characters. A frame where a
character searches runs the Projector as well, so a crowd whose characters
all search on the same frames has frames about twice as dear as the rest:
the `gpu_crowd` benchmark's frame of 10,000 characters takes 12.5 ms on an
RTX 3060 Laptop GPU, and 24.3 ms when every character searches. Characters
that start on the same frame search on the same frames from then on, so
start a crowd over the time of one search period: a count of frames is that
time only at one frame rate.

## A crowd

The [`crowd` example](../../examples/crowd/README.md) is this section made
whole: `cargo run -p crowd --release` shows a crowd playing a model trained
from motion the example generates.

A `GpuSkeleton` and a `KinematicSimulation` on each entity, spawned over six
frames, which is one search period of 0.1 s at 60 frames a second, and a
system that tells each where to go:

```rust
const CROWD: u32 = 6_000;
const EACH_FRAME: u32 = CROWD / 6;

#[derive(Resource)]
struct Wardrobe {
    model: AssetHandle<LearnedMotionModel>,
    mesh: AssetHandle<Mesh>,
    material: AssetHandle<StandardMaterial>,
    spawned: u32,
}

#[derive(Component)]
struct Wanderer {
    heading: f32,
}

fn spawn_crowd(mut wardrobe: ResMut<Wardrobe>, mut commands: CommandQueue) {
    let last = (wardrobe.spawned + EACH_FRAME).min(CROWD);
    for index in wardrobe.spawned..last {
        let heading = index as f32 * 2.4;
        let facing = Quat::from_rotation_y(heading);
        let mut simulation = KinematicSimulation::new();
        simulation.restart(Vec3::ZERO, facing);
        commands.spawn((
            Wanderer { heading },
            GpuSkeleton::new(wardrobe.model.clone())
                .with_part(wardrobe.mesh.clone(), wardrobe.material.clone()),
            simulation,
            Transform::from_translation(Vec3::new(
                (index % 100) as f32 * 1.5,
                0.0,
                (index / 100) as f32 * 1.5,
            )),
        ));
    }
    wardrobe.spawned = last;
}

fn wander(time: Res<Time>, mut crowd: Query<(&mut Wanderer, &mut DesiredMotion)>) {
    for (mut wanderer, mut desired) in crowd.iter_mut() {
        wanderer.heading += 0.3 * time.delta().as_secs_f32();
        desired.rotation = Quat::from_rotation_y(wanderer.heading);
        desired.velocity = desired.rotation * Vec3::new(0.0, 0.0, 1.4);
    }
}

app.add_system(Update, spawn_crowd)
    .add_system(Update, wander.before(move_kinematic_characters));
```

`KinematicSimulation`'s `sample_dt` and `sample_count` must be the model's
`TrajectorySettings`, as their defaults are. A new simulation faces
`Quat::IDENTITY` whatever its `Transform` holds, so the example restarts each
one facing its heading.
