# concerto-learned-motion-matching

Learned motion matching (Holden et al., SIGGRAPH 2020): three small networks,
trained from a `MotionDatabase`, that play its motion without the database or
its clips in memory. The networks are ONNX files run on the CPU by `tract`,
natively and on the web.

The design is in
[.agents/specs/2026-12-20-learned-motion-matching-design.md](../../.agents/specs/2026-12-20-learned-motion-matching-design.md).
This crate holds the model asset, the node that plays it and the training key
so far; the export and import of a training are not built yet.

`LearnedMotionMatchingPlugin` registers the asset, the types it and the node
name, and the node. It adds no system, since the node runs inside the
animation player's update, and it needs an `AssetServer` and the
`AnimationPlugin`. The root `concerto` crate does not add it yet.

## The model

`LearnedMotionModel` is one asset: a definition an author edits, and a trained
part a training writes. It is a `CreatableAsset` whose `new_asset()` is its
`Default`, which is untrained, and it is `Reflect` over the definition only.

| Field | Meaning | Default |
|---|---|---|
| `database` | the `MotionDatabase` the model is trained from | none |
| `training` | `TrainingSettings`: `latent_dims` (32), `iterations` (500 000, for each of the three trainings) and `seed` (0) | see left |

`database` is only the identity of the source. It decodes as a weak handle, a
load does not load it, and nothing at runtime reads it.

`LearnedMotionModel` implements `Asset` by hand and stores its fields by name,
as its nested types do, so a field added later raises no version.

### The trained part

`TrainedModel::new(source, start, networks, report)` builds it, and
`model.with_trained(trained)` attaches it in place of any the model had. Its
fields are private; it is saved in the model's file with the definition and is
skipped by reflection, so an inspector never shows or edits it.

| Part | Holds |
|---|---|
| `TrainedSource` | what the networks are only valid with: the `model` id and training `key` of the export, the database's `skeleton`, its `channels` as they were, its `trajectory` settings and `rate`, and the `offset` and `divisors` of its normalisation |
| `StartState` | the `features` and `latent` of the database's first frame, where a node starts |
| `OnnxNetworks` | the bytes of `decompressor`, `stepper` and `projector` |
| `TrainingReport` | `frames`, `pose_error` in metres with its `worst_bone`, `step_drift` and `projection_error`, each an `ErrorStats` of `mean`, `p99` and `max` |

The channels are a copy and not a reference to the database: the networks are
valid only for the channels they were trained with, and playing a model must
not load its database. A raw feature vector is normalised as
`(raw - offset) / divisor` per dimension; a divisor is infinite for a
dimension that normalises to 0.

`TrainingReport::lines()` gives the report as three lines:

```
Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at LeftHand
Step drift after 0.2 s: mean 0.03 · max 0.41
Projection error: mean 0.01 · max 0.22
```

### The networks

`F` is the length of `offset`, `Z` the length of `start.latent`, and `B` the
skeleton's bone count.

| Network | Input | Output |
|---|---|---|
| Decompressor | the features, then the latent (`F + Z`) | the pose (`15 B + 6`) |
| Stepper | the features, then the latent (`F + Z`) | the rate of change of each per database second (`F + Z`) |
| Projector | a query (`F`) | the features, then the latent, of the nearest frame (`F + Z`) |

The pose holds, in the order of the skeleton's bones: the local translations
(`3 B`), the local rotations as column 0 then column 1 of each one's matrix
(`6 B`), the local linear velocities (`3 B`), the local angular velocities
(`3 B`), then the root velocity (3) and the root angular velocity (3) in the
simulation bone's frame. Scale is not in it.

Every ONNX file has one input named `input` and one output named `output`,
both `[batch, width]` values of `f32` with a symbolic first axis, and its
normalisation inside the graph, so the engine handles only feature vectors,
latent vectors and poses.

### Loading

A model loaded through the `AssetServer`, or given to `AssetServer::add`, is
finished in `on_load`:

- an untrained model loads as it is, with no networks;
- the skeleton is requested and held by a strong handle;
- each channel is made live against the type registry. A channel that cannot
  be, such as one whose type is not registered, stays stored with a warning,
  and the model then loads but `can_build_queries()` is `false`;
- each network is built once into a `Network`, for a batch of one.

The load fails, with an error naming what is wrong and both numbers, when:

- `divisors` or `start.features` is not `F` long;
- every channel is live and the sum of their `dims()` is not `F`;
- a network does not take its input width, or the Stepper or the Projector
  does not give `F + Z` values;
- the Decompressor's output is not `15 B + 6` for a whole `B`.

A load does not see the skeleton it requested, so comparing `bone_count()`
with the skeleton's is the caller's check.

### Reading a model

All of these are `None` while the model is untrained; `bone_count()` and
`pose_dims()` are also `None` until it is loaded.

| Method | Gives |
|---|---|
| `is_trained()`, `trained()`, `report()` | whether there is a trained part, the part, and its report |
| `feature_dims()`, `latent_dims()` | `F` and `Z` |
| `bone_count()`, `pose_dims()` | `B` and `15 B + 6`, from the Decompressor's output |
| `skeleton()` | the skeleton's handle |
| `live_channels()` | the live channels in feature order, `None` when one is not live |
| `can_build_queries()` | whether the model is loaded and every channel is live, so the channels are known to write `F` values |
| `trajectory()`, `rate()` | the trajectory settings and the frames per second the Stepper was trained at |
| `offset()`, `divisors()` | the normalisation |
| `start()` | the `StartState` |

Three methods run the networks. Each takes and fills `f32` slices, and
returns an error when the model is untrained or was not loaded, when a slice
has the wrong length, or when `tract` fails:

```rust
model.decompress(&features, &latent, &mut pose)?;
model.step(&features, &latent, &mut rate)?;
model.project(&query, &mut projected)?;
```

Nothing clones a network out of the asset, and nothing rebuilds one after the
load. `Network` is `Send + Sync`, so many characters read one model at once.
Each call builds its input and its run state, so it allocates.

## The node

`LearnedMotionMatchingNode` plays a trained model. It goes in an animation
graph by hand where a `MotionMatchingNode` would: it reads the same
`MotionMatchingTrajectory` from the blackboard and gives a pose and root
motion. It loads the model and the model's skeleton, and never the database or
its clips.

```rust
let node = LearnedMotionMatchingNode::new(model)
    .with_search_period(0.1)
    .with_play_rate_param(name!("speed"));
```

| Field | Meaning | Default |
|---|---|---|
| `model` | the `LearnedMotionModel` to play | none |
| `search_period` | seconds between searches, and the least time between two forced ones | 0.1 |
| `velocity_change_threshold`, `rotation_change_threshold` | the change of the trajectory's first sample whose settling forces a search | 50, 50 |
| `same_state_tolerance` | the squared distance, in normalised feature space, a projection must be from the node's features for the node to jump to it | 0.1 |
| `blend_halflife` | the halflife, in seconds, of the inertialization that hides a jump | 0.1 |
| `play_rate`, `play_rate_param` | how many times faster than trained the model plays, and the `f32` blackboard param it is multiplied by | 1, none |

Every field but `same_state_tolerance` means what it means on
`MotionMatchingNode`, and the searches are timed by the same `SearchSchedule`.
The bones of the model's skeleton are matched to the player's by bone id.

### One update

The node's state for a player is the model's normalised features `x` and
latent `z`. With `r` the effective play rate and `dt` the frame's delta:

1. **Start.** The first update with a trained model loaded sets `x` and `z` to
   the model's `start` and shows the pose decompressed from them. Nothing
   blends, nothing advances and the root does not move in that update. A
   search is due at the next one.
2. **Advance.** `x` and `z` move by the Stepper's rates times `dt * r`, in
   `ceil(dt * r * rate)` equal substeps, at most 8, since the Stepper is
   trained on steps of `1 / rate`. At `r == 0` nothing advances.
3. **Search**, when the `SearchSchedule` says one is due and `r > 0`. The
   query is `x` with the ranges of the `Trajectory` channels replaced by the
   published trajectory's values, rescaled by `r` and normalised with the
   model's `offset` and `divisors`. The Projector maps the query to a
   candidate. A search due while `r == 0` is dropped.
4. **Jump**, when the candidate is nearer the query than `x` is and its
   squared distance from `x` is above `same_state_tolerance`. The inertializer
   takes the transition from the blended pose to the candidate's pose, and `x`
   and `z` become the candidate.
5. **Decompress** `x` and `z` into the pose, its velocities and the root's.
   Each rotation is rebuilt from its two columns by orthonormalising them, and
   each scale is the rest pose's. The inertializer blends, and the root
   motion is the root velocity times `dt * r` and the turn of the root angular
   velocity times `dt * r`.

With no published trajectory, as in a preview, the query is `x` itself and the
node jumps whenever the candidate's squared distance from `x` is above the
tolerance, so projecting its own state pulls the Stepper back when it drifts
off the data. A published trajectory with fewer samples than the model's
`trajectory.sample_count` skips the search.

### When it cannot play

| What | The node |
|---|---|
| The model or its skeleton is missing or still loading | holds the pose it has, the rest pose at first, with no root motion |
| The model is untrained | the same, with one warning |
| The Decompressor's bone count is not its skeleton's, none of its bones is in the player's skeleton, a channel of the model is not live, or the model's `start` cannot be decompressed | logs an error and stops: `has_failed()` is true until the state is reset |
| A network fails to run, `x` or `z` stops being finite after a step or a jump, or the model was reloaded with other widths or another bone count | starts again from the model's `start` with one warning, blending from the pose it was showing |

### What it does not do

- It fires no clip events.
- It has no `MatchMode`. A get-up matched from the drawn pose stays a
  `MotionMatchingNode` with `FromDrawnPose`.
- It has no frame, so no `frame()`, no span and no clip time, and none of
  `ignore_surrounding`, `ignore_range_end` and `same_frame_tolerance`. At the
  end of a clip the Stepper keeps going and the next projection decides where
  to.
- It reproduces no animated scale.

### Inspecting it

`LearnedMotionMatchingState` is the node's state for one player, read through
`AnimationPlayer::for_each_state::<LearnedMotionMatchingNode>`:

| Method | Gives |
|---|---|
| `is_initialised()` | whether the node has started and plays |
| `has_failed()` | whether it stopped on a model it cannot play |
| `features()` | `x`; empty until the node starts |
| `pose()` | the decompressed pose on the model's skeleton, before blending |
| `last_projection()` | the last search as a `LastProjection`; `None` before the first, and after one skipped for a short trajectory |

A `LastProjection` holds the search's raw `query` and the raw `projected`
features, both before normalisation and in channel order, the `simulation`
transform and the rescaled `trajectory` the query was built from (the identity
and none when no trajectory was published), the `distance` from the query to
the projected features in normalised feature space, and whether the node
`jumped`.

`graph_inspect` shows one line for the node:
`projected 0.04 s ago · distance 0.031 · jumped`, without the last part when
it did not jump, or `waiting for its model`, or `its model is not trained`. It
shows none for a node that has stopped or has not searched yet.

## Training key and freshness

The `key` module says whether a model's networks are still the ones a training
would produce. It reads the project's files, so it is native only: `key`,
`Freshness` and `TRAINING_VERSION` do not exist on `wasm32`.

```rust
let key: u64 = model.training_key(&root, &registry)?;
let freshness: Freshness = model.freshness(&root, &registry);
```

Both take the `ContentAssetRoot` and the `AssetRegistry` that
`DerivedInputs::read` takes, and both are synchronous and read files, so they
are called from a command, a cook or a worker thread, never from a frame.

### The key

`LearnedMotionModel::training_key` is the one place the key is computed. It is
a `u64`, FNV-1a and so stable across builds and platforms, over:

- `TRAINING_VERSION`, a constant of this crate, starting at 1. Raise it when
  the export or the training script changes what a training produces; every
  trained model then reads as stale;
- `MotionDatabase::DERIVED_VERSION`;
- the model's `TrainingSettings`, as reflection stores them;
- `database.trained_hash(&skeleton_bytes, &clip_bytes)`, which covers
  everything a bake reads and each channel's top-level `weight`.

The database is decoded from its file and never loaded, so its channels are
hashed as the file stores them; a derived database's live channels can hash
differently for a file saved before a channel's type gained a field. The
skeleton's and the clips' bytes come from `DerivedInputs`, in the order the
database's own `derived_key` passes them: the skeleton, then the clip of each
entry. As with a derived key, the code of a game's own `FeatureChannel` is in
no key.

An export records this value in the trained part's `TrainedSource::key`, and
`TrainedModel::key()` reads it back.

`training_key` returns an error when the model's `database` is not set, when
the database, its skeleton or one of its clips is not in the registry, when
one of their files cannot be read, or when the database's file does not
decode. The skeleton and the clips are hashed as bytes and not decoded. The
message names the asset, by its address when the registry holds it and by its
id otherwise:

```
the model names no database
the clip 5f0c2d9e4b7a4c1e9a3b6d8f0e1c2a3b is not in the content registry
the database content/hero/locomotion.gasset cannot be read: no content asset at 'content/hero/locomotion.gasset'
entry 2 of the database content/hero/locomotion.gasset has no clip
```

### Freshness

`LearnedMotionModel::freshness` compares the key with the trained part's and
never fails:

| State | When | `line()` | `needs_training()` |
|---|---|---|---|
| `Untrained` | the model has no trained part, whatever its source | `Not trained` | yes |
| `Fresh` | the keys are equal | `Fresh` | no |
| `Stale` | they differ | `Stale: the database, its clips or its weights changed since training.` | yes |
| `SourceMissing { reason }` | the model is trained and `training_key` returned an error, which is the reason | `Source missing: <reason>` | no |

A trained model whose source is missing still plays; it cannot be trained
again until the source is back. An untrained model reads `Untrained` even when
its source is missing, so code that is about to train one, such as the export,
calls `training_key` itself and reports its error.

## Test fixtures

`tests/fixtures/make_fixtures.py` writes the five ONNX files beside it, with
the `onnx` and `numpy` packages: `python3 make_fixtures.py`. The files are
committed, so no test needs Python. Each is one `Gemm` over two bones, five
features and two latent values, with the constants the script names:

| File | Computes |
|---|---|
| `decompressor.onnx` | the second bone's translation is `(latent[0], 1, 0)` and its rotation a quarter turn about Z; the root velocity is `(0, 0, latent[1])` and the root angular velocity `(0, 0.5, 0)`; everything else is the first bone at the origin, unrotated, and zero velocities |
| `stepper.onnx` | the constant rate `(0.25, -0.5, 1, 2, -1)` for the features and `(0.5, -0.25)` for the latent |
| `stepper_nan.onnx` | a rate that is not a number for every value |
| `projector.onnx` | the query as the features, and the latent `(0.5, 2)` |
| `decompressor_wrong_width.onnx` | 35 zeros, which is no whole number of bones |

`fixture.rs` also holds `Project`, a project in a temporary directory with a
registry and four `.gasset` files under `content/`: the two-bone skeleton, a
two-second walk clip, a `MotionDatabase` of that clip with the fixtures' two
channels, which derives to 60 frames of five features, and an untrained
`LearnedMotionModel` of it. `save_database(weight)` writes the database again
with another weight on its trajectory channel, and `model()` decodes the model
from its file.
