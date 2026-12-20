# concerto-learned-motion-matching

Learned motion matching (Holden et al., SIGGRAPH 2020): three small networks,
trained from a `MotionDatabase`, that play its motion without the database or
its clips in memory. The networks are ONNX files run on the CPU by `tract`,
natively and on the web.

The design is in
[.agents/specs/2026-12-20-learned-motion-matching-design.md](../../.agents/specs/2026-12-20-learned-motion-matching-design.md).
This crate holds the model asset, the node that plays it, the training key, the
export and import of a training, and the script that trains the networks
between the two. A game runs the export and the import through
[two flags of its own binary](#the-feature-and-the-flags), and
[`cargo concerto train`](../project/README.md#train) builds the game and runs
the export, the script and the import in turn.

`LearnedMotionMatchingPlugin` registers the asset, the types it and the node
name, and the node. It adds no system, since the node runs inside the
animation player's update, and it needs an `AssetServer` and the
`AnimationPlugin`. It registers no feature channel type; those come from the
`MotionMatchingPlugin`.

## The feature and the flags

A game gets all of this through the root crate's `learned-motion-matching`
feature, which is off by default so that a game that does not use it does not
compile `tract`:

```toml
concerto = { path = "../concerto", features = ["learned-motion-matching"] }
```

With the feature, `concerto::learned_motion_matching` is this crate,
`DefaultPlugins` registers `LearnedMotionMatchingPlugin` right after
`MotionMatchingPlugin`, natively and on the web, and a native
`concerto::run` binary takes two more flags beside `--cook`. Each builds the
recipe's `App` with no window, as the cook does, with the project's
`content/` and `derived-cache/`, does its work and exits:

| Flag | Does | Prints to stdout | Exits with |
|---|---|---|---|
| `--export-training <out> [--model <address>] [--force]` | [`export_training`](#export) into `<out>`; `--model` is `ExportOptions::model` and `--force` is `ExportOptions::force` | the export's lines | 0 |
| `--import-training <dir>` | [`import_training`](#import) from `<dir>` | the import's lines | 0, or 1 when a model directory failed, after every line is printed |

An error of either function, such as a `--model` that names no model or an
`<out>` that the export may not empty, is printed to stderr as
`error: <reason>` with exit status 1. So is a flag with no value after it, or
with another flag where its value should be. `--model` and `--force` mean
something only beside `--export-training`, and the first of `--cook`,
`--export-training` and `--import-training` on the command line is the one
that runs.

Without the feature, a graph that holds a `LearnedMotionMatchingNode` loads
with that node as a placeholder and a warning, as any unregistered node type
does, and the two flags print
`error: this game was built without concerto's learned-motion-matching feature`
to stderr and exit with 1.

With the feature, `concerto::cook` also warns of every model that is not
`Fresh`; see [Cook warnings](#cook-warnings).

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

`TrainedModel::validate()` makes the same checks outside a load and returns
the same errors. It builds the three networks and drops them, so it costs what
a load costs. The import of a training calls it before it writes a model.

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

### Cook warnings

`training::cook_warnings(&server)` reads the freshness of every
`LearnedMotionModel` of the registry, in address order, and returns a
`CookWarning { address, message }` of `concerto-foundation` for each that is
not `Fresh`. `concerto::cook` adds them to its `CookReport` under the
`learned-motion-matching` feature, and `--cook` prints each as
`warning: <address>: <message>` after its `cooked <n> files` line. None of
them fails the cook, since such a model still ships as it is.

| State | Message |
|---|---|
| `Stale` | `trained from an older <database address>; run cargo concerto train <project dir>` |
| `Untrained` | `not trained, so a LearnedMotionMatchingNode holds its pose in place of playing it; run cargo concerto train <project dir>` |
| `SourceMissing { reason }` | `what it was trained from cannot be read, so it plays as it is and cannot be checked or trained again: <reason>` |

`<project dir>` is the server's content root. Each model is decoded from its
file without being loaded, and one whose file cannot be read or decoded is an
error, which fails the cook. Like the export, it is native only and needs a
content root that is a directory.

## Training

A training has three steps: an export of the database's frames, a script that
trains the networks from them, and an import that writes the networks into the
model's file. The `training` module holds the first and the last. Both read and
write the project's files, so the module is native only. The script is
[`training/train.py`](training/train.py), which the export copies into the
training directory; see [The training script](#the-training-script).

```rust
use concerto_learned_motion_matching::training::{
    export_training, import_training, ExportOptions,
};

let exported = export_training(&server, &types, &out, &ExportOptions::default())?;
println!("{exported}");
let imported = import_training(&server, &types, &out)?;
println!("{imported}");
```

`server` is an `AssetServer` whose content root is the project's directory,
with the project's registry and derived cache, as `concerto::cook` sets one
up. Neither function loads anything through it or runs a schedule. `types` is
the `App`'s `TypeRegistry`, which makes the feature channels live. A game
built with the `learned-motion-matching` feature calls both through
[the flags of its binary](#the-feature-and-the-flags).

### The training directory

`<out>` holds the marker file `.concerto-training`, the script `train.py` with
its `requirements.txt`, and one directory per exported model, named by the
model's asset id. The export writes three files into a model's directory, and
the script adds four:

| File | Written by | Holds |
|---|---|---|
| `manifest.json` | export | what the script needs to read the dataset; see below |
| `dataset.bin` | export | the arrays the manifest lists, one whole array after another, each `frames × width` little-endian `f32`, one row per frame |
| `source.bin` | export | a bincode `TrainedSource`: the model's id, the training key, and the database's skeleton, channels as its file stores them, trajectory settings, rate, `offset()` and `divisors()`. Only the import reads it |
| `decompressor.onnx`, `stepper.onnx`, `projector.onnx` | script | the three networks, as [The networks](#the-networks) describes them |
| `latent.bin` | script | the latent of every frame: `frames × latent_dims` little-endian `f32` |

```json
{
  "version": 1,
  "frames": 48210,
  "bones": 65,
  "features": 27,
  "rate": 60.0,
  "parents": [-1, 0, 1],
  "bone_names": ["Hips", "Spine", "Spine1"],
  "spans": [{ "start": 0, "end": 1200 }],
  "settings": { "latent_dims": 32, "iterations": 500000, "seed": 0 },
  "arrays": [
    { "name": "features", "width": 27 },
    { "name": "translations", "width": 195 },
    { "name": "rotations", "width": 260 },
    { "name": "linear_velocities", "width": 195 },
    { "name": "angular_velocities", "width": 195 },
    { "name": "root_velocity", "width": 3 },
    { "name": "root_angular_velocity", "width": 3 }
  ]
}
```

`version` is `TRAINING_VERSION`. `parents` holds -1 for a parentless bone. A
span is a continuous run of frames of one clip, and its `end` is exclusive; a
training window never crosses one. The arrays, in the order of the skeleton's
bones:

| Array | Width | A frame's row |
|---|---|---|
| `features` | `F` | `MotionDatabase::normalised_features(frame)` |
| `translations` | `3 B` | the local translations of `MotionDatabase::pose(frame)`, each parentless bone relative to the simulation bone |
| `rotations` | `4 B` | the local rotations of the same pose, as quaternions `x, y, z, w` |
| `linear_velocities` | `3 B` | `PoseVelocity::between` this frame's pose and the next one's, per database second; the last frame of a span has the velocity of the one before it |
| `angular_velocities` | `3 B` | the same, as scaled axes in radians per database second |
| `root_velocity` | 3 | `body_motion(frame).velocity`, turned by the inverse of `simulation_bone(frame)`'s rotation |
| `root_angular_velocity` | 3 | `body_motion(frame).angular_velocity`, turned the same way |

Scale is in no array: a learned node plays each bone at its rest pose's scale.

### Export

`export_training` empties `out` first. It refuses a directory that is not
empty and holds no `.concerto-training` file, so it never empties a directory
it did not write, and afterwards the directories in `out` are exactly the
models this call exported. It then writes the marker, `train.py` and
`requirements.txt`. The last two are embedded in this crate when it is built,
so the script in a training directory always reads the files that export
wrote.

It then takes every `LearnedMotionModel` of the registry in address order, or
only the one whose address `ExportOptions::model` gives, and returns an
`ExportReport` with one `ExportedModel` for each. Its `lines()`, which
`Display` joins, are what a command prints:

| Outcome | When | Line |
|---|---|---|
| `Exported` | the model's directory was written | `exported <address>: <n> frames, <b> bones, <f> features` |
| `Fresh` | the model's trained part has the key a training would have now, and `ExportOptions::force` is not set | `fresh <address>` |
| `Skipped { reason }` | the model cannot be trained | `skipped <address>: <reason>` |

A model is skipped when its file does not decode, when `training_key` fails
for it, so its database, its skeleton or a clip is missing or unreadable, when
a channel of the database cannot be made live or has an invalid weight, or
when the database does not derive. The database is decoded from its file and
derived with `MotionDatabase::derived_with` and the server's derived cache, so
an export that follows a load of the same database derives nothing.

An exported model has one or two more lines:

```
exported content/hero/locomotion-learned.gasset: 48210 frames, 65 bones, 27 features
  Clip events a learned node will not fire: 12
warning: content/hero/locomotion-learned.gasset: a frame's scale differs from the rest pose's, and a learned node plays the rest pose's scale
```

The count is of the events on the database's clips, each clip once. The
warning shows when a bone's scale in any frame is more than `1e-4` from the
rest pose's.

`export_training` returns an error, and no report, when the content root is
not a directory, when `ExportOptions::model` is the address of no
`LearnedMotionModel`, when `out` is not one it may empty, or when a file cannot
be written.

### The training script

```sh
pip install -r <out>/requirements.txt
python3 <out>/train.py <out>/<model id>
```

`train.py` takes one model directory. It needs Python 3 with `torch`, `numpy`
and `onnx`, which `requirements.txt` lists, and uses a CUDA GPU when PyTorch
finds one and the CPU otherwise. It reads `manifest.json` and `dataset.bin`,
and writes `decompressor.onnx` and `latent.bin` when the first training ends,
`stepper.onnx` when the second does and `projector.onnx` when the third does.
It prints the mean of each loss term every 1000 iterations and at the end of
each training.

| Exit code | When |
|---|---|
| 0 | the four files are written |
| 3 | Python lacks one of the packages; the message names it. Nothing was read |
| 1 | anything else: no directory given, a file that is missing or is not what the manifest says, a manifest of another `version`, a span layout no window fits, a loss that is not finite |

Everything it needs from the model is in the manifest's `settings`:
`latent_dims` is the width of the latent, `iterations` is the number of steps
of each of the three trainings, and `seed` seeds Python's, numpy's and
PyTorch's generators before anything is drawn. A run on a GPU is not
guaranteed to repeat bit for bit.

It trains four networks of fully connected layers, 512 wide:

| Network | Hidden layers | Input | Output |
|---|---|---|---|
| Compressor | 4, ELU | a frame's pose in local space and in character space | the latent |
| Decompressor | 1, ReLU | the features, then the latent | the pose |
| Stepper | 2, ReLU | the features, then the latent | their rate of change per database second |
| Projector | 4, ReLU | a query | the features, then the latent |

The Compressor is used only while training and is not written. Character
space is the pose after forward kinematics from the parentless bones, which
the dataset holds relative to the simulation bone. A predicted rotation is
rebuilt from its two columns as the engine rebuilds it, before the forward
kinematics.

The three trainings run one after another, each with RAdam at a learning rate
of 0.001 that is multiplied by 0.99 every 1000 iterations, on batches of 32.
Every loss is a mean absolute difference times a weight:

1. **Compressor and Decompressor together**, on windows of 2 consecutive
   frames. The Decompressor's pose is compared with the dataset's in local
   space and in character space, and so is the change between the window's two
   frames divided by `1 / rate`. The latent pays for its square, its absolute
   value and its change between the two frames. `latent.bin` is the
   Compressor's output for every frame.
2. **Stepper**, on windows of 20 consecutive frames. It starts from the first
   frame's features and latent and is fed its own output, each step adding its
   rate times `1 / rate`, as a node does. The features and the latent of every
   frame of the rollout are compared with the dataset's, and so are their
   frame-to-frame changes.
3. **Projector**, on frames drawn at random. The query is a frame's features
   plus Gaussian noise scaled by a number drawn between 0 and 1 for each
   query. The target is the features and latent of the exact nearest frame to
   the noisy query, found by distance over every frame, as the classic search
   compares features. The distance from the query to the output is also
   compared with the distance from the query to that frame.

The features in `dataset.bin` are already normalised and weighted, and the
script adds the noise, searches the nearest frame and measures every feature
loss in that space. A window never crosses a span. A span shorter than a
training's window is left out of that training with a printed note, and the
script fails when no span is long enough: a database needs one span of at
least 20 frames.

Each ONNX file is written from the trained layers with the `onnx` package, as
opset 17: a `Gemm` for each layer with `Relu` between, a `Sub` and a `Div`
before them where the network normalises its input, and a `Mul` and an `Add`
after them for its output. The Decompressor's input is not normalised again;
the Stepper and the Projector normalise theirs by each value's mean and
standard deviation over the dataset. A standard deviation below `1e-5`, as of
a feature that never changes, counts as 1.

The loss weights, the layer counts and the other numbers above are named
constants at the top of the script. They are reference values that no real
training has tuned yet.

### Import

`import_training` takes every directory in the training directory, in name
order, as a model's. For each it reads the seven files, builds the networks,
checks them with `TrainedModel::validate()` with the channels made live,
measures [the report](#the-report), and rewrites the model's `.gasset`: the
definition the file holds at that moment, with a new trained part made of
`source.bin`, the networks, the report, and the features and latent of frame 0
as the `StartState`. The file keeps its id. The database is not read again, so
the networks are stored beside the channels and the normalisation they were
trained with, and a model whose database changed while the training ran reads
`Stale` straight away.

It returns an `ImportReport` with one `ImportedModel` for each directory:

```
trained content/hero/locomotion-learned.gasset
  Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at LeftHand
  Step drift after 0.2 s: mean 0.03 · max 0.41
  Projection error: mean 0.01 · max 0.22
failed content/hero/crouch-learned.gasset: failed to read '<out>/<id>/latent.bin': No such file or directory (os error 2)
```

A failed directory leaves its model's file untouched, and the directories
after it are still imported. A `failed` line shows the directory's name when
the model's address is not known. The import refuses a directory when:

- one of its files is missing, cannot be read or does not decode; the reason
  names the file;
- `manifest.json` has another `version` than `TRAINING_VERSION`, or lists
  other arrays than this engine exports for its bone and feature counts;
- `dataset.bin` or `latent.bin` does not hold the number of values the
  manifest gives it;
- the model `source.bin` names is not a `LearnedMotionModel` of the registry,
  or the skeleton it names is not in the registry or has another bone count
  than the dataset;
- a channel cannot be made live;
- `TrainedModel::validate()` fails: a network of the wrong width, for one;
- the Decompressor writes another number of bones than the dataset has;
- a network gives a NaN or an infinity for a frame of the dataset; the reason
  names the network and the frame.

`import_training` returns an error, and no report, only when the content root
is not a directory or the training directory cannot be read.

The import writes into `content/`. Do not run it against `examples/*` or a
sibling game repository; copy the project's `content/` somewhere disposable
first.

## The report

The import measures the networks with `Network`, the runtime a game runs them
with, so the numbers include what the ONNX export did to them. Every frame of
the dataset goes through all three networks, with its features from
`dataset.bin` and its latent from `latent.bin`.

| Field | Measured |
|---|---|
| `frames` | the dataset's frame count |
| `pose_error` | the distance in metres between a bone's model-space position in the Decompressor's pose and in the dataset's pose, for every frame and bone. Both poses go through forward kinematics over the skeleton, under the simulation bone, with the rest pose's scales |
| `worst_bone` | the bone of the largest of those distances |
| `step_drift` | the Euclidean distance, in normalised feature space, between the dataset's features `round(0.2 × rate)` frames after a frame and the features the Stepper reaches from that frame's features and latent in as many steps of `1 / rate`. It is taken from every frame whose index is a multiple of 10 and whose span holds the later frame |
| `projection_error` | the Euclidean distance between a frame's features and the features the Projector gives for them as the query, from every frame whose index is a multiple of 10 |

Each error is an `ErrorStats`: the `mean`, the `max`, and `p99`, the value at
rank `ceil(0.99 n)` of the `n` samples in ascending order. An error with no
sample, such as the step drift of a database whose spans are all shorter than
0.2 s, is all zeros. `TrainingReport::lines()` prints the mean and the maximum
of each, and the 99th percentile of the pose error only.

The pose error is exhaustive, since the Decompressor only ever reconstructs
frames of this database. The other two are samples of the two networks that
meet inputs they were not trained on.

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
`LearnedMotionModel` of it with two latent dimensions. `save_database(weight)`
writes the database again with another weight on its trajectory channel,
`model()` decodes the model from its file, `server()` and `types()` give the
`AssetServer` and the type registry an export and an import take, and
`derived_database()` derives the database on its own. `TrainingDirectory` reads
a model's exported directory as the script would, and writes networks and a
`latent.bin` into it in the script's place.
