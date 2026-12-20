# Learned motion matching

Status: approved by the owner on 2026-12-20.

`MotionMatchingNode` plays a `MotionDatabase` by searching the feature vector
of every baked frame and sampling the pose from the clips, so a game that
plays a database holds its features and all of its clips in memory. Learned
motion matching (Holden et al., SIGGRAPH 2020) replaces both with three small
networks trained from that same database, whose size does not grow with the
amount of animation.

The paper could not be opened from the session that wrote this spec, because
its host is outside the session's network. The method below is written from
knowledge of the paper and of orangeduck/Motion-Matching, its reference
implementation. Every number marked "reference value" must be checked against
those two before the training script is written.

## Goal

- A second animation graph node, `LearnedMotionMatchingNode`, that plays a
  trained model instead of a database: same trajectory input, same pose and
  root motion output, placed in a graph by hand where a `MotionMatchingNode`
  would go.
- A committed asset, `LearnedMotionModel`, holding the three networks as ONNX,
  run with `tract`. The node loads this asset and the skeleton, and never the
  database or its clips.
- `cargo concerto train`, which exports a database's frames, runs a PyTorch
  script, and writes the networks and an error report into the model asset.
- The classic node and the database stay as they are and stay the place where
  animation is tuned. The learned model is distilled from them.
- All of it behind a cargo feature that is off by default.

## Decisions taken with the owner

| Question | Decision |
|---|---|
| ONNX runtime | `tract` (`tract-onnx` 0.23), pure Rust, CPU, native and wasm. |
| How learned playback is selected | A separate node, `LearnedMotionMatchingNode`. `MotionMatchingNode` and `MotionDatabase` gain no setting. |
| What the node names | A `LearnedMotionModel` asset, which records the database and the key it was trained from. |
| Moving from classic to learned | By hand: the author replaces the node in the graph, or keeps both. Nothing swaps automatically. Fields that mean the same thing have the same name on both nodes. |
| Features that need a frame index | The full method, three networks. A learned node fires no clip events in this version, has no `FromDrawnPose` mode, and has no `ignore_surrounding`, `ignore_range_end` or `same_frame_tolerance`. |
| Where training runs | A PyTorch script kept in this repository, run by `cargo concerto train <dir>`. |
| Where the networks live | In the model's `.gasset` under `content/`, committed through LFS, so a machine without PyTorch, CI included, can build and cook. |
| A stale model | It still plays. The editor's status and the cook's report say it is stale and what to run. A cook does not fail for it. |
| Who compiles `tract` | A `learned-motion-matching` feature on `concerto`, off by default. |
| Memory | The node loads no database and no clips, so runtime memory drops. The clip files still ship in the package; leaving them out is a follow-up. |
| Training in the editor | Status only. Starting a training stays on the command line. |
| Crowds | Not in this spec. The design keeps room for it; see [Room for crowds](#room-for-crowds). |

## How Bevy and Unreal do it

Bevy has no motion matching and no inference runtime in the engine. Unreal's
Pose Search plugin is classic motion matching, with a search over stored
features, and as far as I know no engine ships the learned method built in.
The model here is the paper and orangeduck's implementation, which this
follows for the three networks, the training losses and the runtime steps.
Three things differ:

- orangeduck writes the layers by hand and loads raw weights. Here the
  networks are ONNX files run by `tract`, as the owner asked.
- orangeduck normalises network inputs and outputs in the runtime. Here the
  normalisation is exported inside each ONNX graph, so the engine handles only
  feature vectors, latent vectors and poses.
- orangeduck's features are fixed. Here they are the database's
  `FeatureChannel`s, so the model keeps a copy of the channels it was trained
  with.

## What was checked before writing

In a scratch crate, outside the workspace:

- `tract-onnx` 0.23.12 loaded an ONNX file written by the Python `onnx`
  package, with a symbolic batch axis and the operators the networks need
  (`Sub`, `Div`, `Gemm`, `Relu`, `Elu`, `Mul`, `Add`), and its output matched
  numpy to `1e-5`.
- The same crate built for `wasm32-unknown-unknown`, once `getrandom` had its
  `wasm_js` feature, which `crates/color/Cargo.toml` already sets for the
  workspace.
- A release build of that crate for wasm, with no `wasm-opt`, is 17.5 MB. That
  is the reason for the feature.
- `tract-onnx` brings 31 packages the lockfile does not have. Resolved alone
  it picks `itertools` 0.15, `parking_lot` 0.13 with `lock_api` 0.5 and
  `parking_lot_core` 0.10, and `walkdir` 3, where the workspace has older
  ones. Whether those end as second versions inside the workspace is only
  known once the dependency is added.

## The method, in Concerto's terms

| Paper | Concerto |
|---|---|
| X, the features | `MotionDatabase::normalised_features(frame)`, `feature_dims()` floats |
| Y, the pose | `MotionDatabase::pose(frame, ..)`, the pose velocities between two frames, and the simulation bone's `body_motion(frame)` |
| Z, the latent | Nothing today. A vector of `latent_dims` floats per frame that exists only during training; at runtime only the playing character's current one exists |
| The frame index | `MotionMatchingState::frame`. The learned state has none; it holds the current features `x` and latent `z` |

The three networks, with `F = feature_dims()`, `Z = latent_dims` and `B` the
skeleton's bone count:

| Network | Input | Output | Replaces |
|---|---|---|---|
| Decompressor | `x`, `z` (`F + Z`) | the pose (`15 B + 6`, see [The pose vector](#the-pose-vector)) | `MotionDatabase::pose` and `body_motion` |
| Stepper | `x`, `z` (`F + Z`) | the rate of change of `x` and `z` per database second (`F + Z`) | advancing the frame index |
| Projector | a query `x̂` (`F`) | the `x` and `z` of the nearest frame (`F + Z`) | `MotionDatabase::search` |

A fourth network, the Compressor, maps a pose to its `z`. It is used only by
the training script and is never exported.

`x` is always the database's normalised feature vector, as the classic search
compares it and as `MotionDatabase::normalise` computes it, with each
channel's weight in it. A trained model therefore has one weighting baked in,
and a weight change needs a retrain.

### The pose vector

All in the order of the database skeleton's bones, as `MotionDatabase::pose`
gives them, so each parentless bone is relative to the simulation bone:

| Part | Floats | From |
|---|---|---|
| local translations | `3 B` | `pose(frame)` |
| local rotations | `6 B` | the first two columns of each rotation's matrix |
| local linear velocities | `3 B` | `PoseVelocity::between` of two frames, per database second, as `Sources::sample` computes it |
| local angular velocities | `3 B` | the same |
| root velocity | 3 | `body_motion(frame).velocity` turned by the inverse of `simulation_bone(frame)`'s rotation |
| root angular velocity | 3 | `body_motion(frame).angular_velocity`, turned the same way |

The two root values are what `MotionMatchingState::root_delta` multiplies by
the step's time today, so the learned node's root motion is
`translation = root_velocity * dt * r` and
`rotation = from_scaled_angle_axis(root_angular_velocity * dt * r)`.

Scale is not learned: each bone takes its scale from the skeleton's rest pose.
The export warns when a database frame's scale differs from the rest pose's.

## Crates and the feature

| Crate | Layer | Holds |
|---|---|---|
| `concerto-learned-motion-matching`, in `crates/learned-motion-matching` | engine | the asset, the node, the plugin, the export and the import |
| `concerto-learned-motion-matching-editor`, in `crates/learned-motion-matching-editor` | editor | the model's tab and the MCP tool |

`concerto-learned-motion-matching` depends on `concerto-motion-matching` and
on `tract-onnx`. Both crates are workspace members, so every `--workspace`
command compiles `tract` and tests both crates whatever the feature. The
feature spares a game's build, not the engine's own.

The root `concerto` crate gets:

```toml
[features]
learned-motion-matching = ["dep:concerto-learned-motion-matching"]
```

With the feature, `concerto::learned_motion_matching` re-exports the crate,
`DefaultPlugins` registers `LearnedMotionMatchingPlugin`, and `concerto::run`
accepts the two training flags below. The plugin registers the asset with
`register_inspected_asset` and the node with `register_animation_node`.

Without the feature, `tract` is not compiled into the game. A graph that
holds a `LearnedMotionMatchingNode` then loads with that node as a
placeholder and a warning, as any unregistered node type does, and the two
flags answer with an error that names the feature.

A game's editor gets the tab by listing the editor crate under
`[package.metadata.concerto.editor]`, as it does for
`concerto-motion-matching-editor`. The editor crate depends on the engine
crate directly, so the tab and the tool work for a game built without the
feature; that game's graphs still show the node as a placeholder.

## Changes to `concerto-motion-matching`

The learned node must build the same query and search at the same moments as
the classic one, and the export must derive a database outside a load. Six
things they need are private or missing today:

- `MotionMatchingTrajectory`, its `rescaled(play_rate)` and the blackboard key
  it is published under become public, so another crate's node can read the
  trajectory `publish_trajectory` writes.
- The search timing moves out of `MotionMatchingState` into a public
  `SearchSchedule`: the search timer, the forced-search timer, and the
  tracking of the first sample's velocity and facing that fires a search once
  a change settles. `MotionMatchingState` uses it, with no change in
  behaviour.
- `FeatureQuery` gets `from_channels(channels)` and
  `write_trajectory(&simulation, &trajectory, &mut raw)`, which writes the raw
  values of every `Trajectory` channel into its range of `raw` and leaves the
  rest. `FeatureQuery::raw` is rewritten on top of it, so both nodes extract
  the trajectory with one piece of code.
- `MotionDatabase::trained_hash(&skeleton_bytes, &clip_bytes)`: what
  `weightless_hash` covers, plus each channel's top-level `weight` field.
- `MotionDatabase::divisors()` becomes public: what `normalise` divides each
  feature dimension by. It is infinite for a group whose deviation is below
  `1e-6`, so such a group normalises to 0, which `scales()` does not say.
- A public method that derives a database from its inputs and a
  `DerivedDataCache` without a load: read the inputs with
  `DerivedInputs::read`, compute `derived_key`, take the cached blob or
  `derive` and store it, `apply_derived`, and decode the skeleton and the
  clips from the inputs. The database editor's derive worker does exactly
  this by hand today (`crates/motion-matching-editor/src/derive.rs`) and
  calls the method instead.

## The asset

```rust
pub struct LearnedMotionModel {
    pub database: AssetHandle<MotionDatabase>,
    pub training: TrainingSettings,
    // private: the trained part, and the networks built from it at load
}

pub struct TrainingSettings {
    pub latent_dims: usize,   // 32
    pub iterations: usize,    // 500 000 for each of the three trainings
    pub seed: u64,            // 0
}
```

`LearnedMotionModel` is a `CreatableAsset`, a `LoadableAsset` and `Reflect`.
`database` and `training` are what an author edits. `database` is only the identity of the source: it
decodes as a weak handle, `on_load` does not load it, and nothing at runtime
reads it.

The trained part is stored in the same file, is skipped by reflection, and is
written only by the import step. It holds:

| Field | Meaning |
|---|---|
| `key` | the training key the networks were trained from; see [The training key](#the-training-key) |
| `skeleton` | the database's skeleton, loaded with a strong handle in `on_load` |
| `channels` | the database's `FeatureChannelData`s as they were at training |
| `trajectory` | the database's `TrajectorySettings` |
| `rate` | the database's frames per second |
| `offset`, `divisors` | per feature dimension, as `MotionDatabase::offset()` and `divisors()` gave them at training; `normalised = (raw - offset) / divisor` |
| `start` | the `x` and `z` of the database's first frame, where a node starts |
| `decompressor`, `stepper`, `projector` | the bytes of the three ONNX files |
| `report` | a `TrainingReport`; see [The report](#the-report) |

The channels are a copy and not a reference because the networks are valid
only for the channels they were trained with, and because the node must not
load the database.

`on_load` requests the skeleton, makes the channels live with the type
registry as `MotionDatabase::on_load` does, and builds one `tract` plan per
network for a batch of one. It checks each network's input and output widths
against `F` and `Z`, and that the Decompressor's output is `15 B + 6` for a
whole `B`; a mismatch fails the load with an error naming the network and
both widths. `on_load` does not see the skeleton it requested, so comparing
`B` with the skeleton's bone count is the node's check. After that, runtime
code reads only the live networks, through three methods that take and fill
`f32` slices: `decompress`, `step` and `project`.

A `tract` plan is an `Arc` by construction: `into_runnable` returns
`Arc<TypedSimplePlan>` and `run` takes `&Arc<Self>`. The asset holds the
three of them as `tract` gives them, under the foreign-API exception of the
`Arc` rule; nothing clones one out of the asset. The plan is `Send + Sync`,
so many characters read one model at once. Each `run` builds its own run
state and allocates its tensors, and a character makes up to about eleven
calls a frame; the benchmark below says whether that is acceptable, and a
cheaper call path is not designed here.

An untrained model, one with no trained part, loads and has no networks.

`LearnedMotionModel` implements `Asset` by hand and stores its fields by
name, as `MotionDatabase` does. The trained part, `TrainingSettings` and
`TrainingReport` derive `Tagged`, so a field added later raises no version.

### The training key

A `u64`, FNV-1a as `weightless_hash` is, over:

- `TRAINING_VERSION`, a constant of the crate, raised when the export or the
  training script changes what a training produces;
- `MotionDatabase::DERIVED_VERSION`;
- the stored `TrainingSettings`;
- `database.trained_hash(&skeleton_bytes, &clip_bytes)`.

One function computes the key, always from the database's record decoded
without `on_load`, so its channels are hashed as the file stores them. A live
channel hashes its full reflected value, which differs from the stored one
for a file saved before the channel's type gained a field, so a key taken
from a derived database could differ from the one the editor computes. The
manifest's key is this function's value.

`LearnedMotionModel::freshness` compares the key with the trained part's and
returns one of:

| State | When |
|---|---|
| `Untrained` | the model has no trained part |
| `Fresh` | the keys are equal |
| `Stale` | they differ |
| `SourceMissing { reason }` | the model names no database, or the database, its skeleton or one of its clips is not in the registry or cannot be read; the reason names which |

It reads the database's record, then the skeleton and the clips the database
names with `DerivedInputs::read`, as the database's own derive does. It is
native only, and three callers use it: the export, the editor and the cook.
A trained model whose source is missing still plays; it cannot be retrained.

As with a derived key, the code of a game's own `FeatureChannel` is in no key.

### The report

`TrainingReport` is computed by the import step with the engine's own
runtime, so it measures what the game will run, including the ONNX export:

| Field | Meaning |
|---|---|
| `frames` | the database's frame count at training |
| `pose_error` | mean, 99th percentile and maximum, in metres, of the distance between each bone's model-space position in the decompressed pose and in the database's, over every frame and bone |
| `worst_bone` | the `JointName` of the bone with the maximum |
| `step_drift` | mean and maximum distance, in normalised feature space, between the Stepper's `x` after 0.2 s of steps and the database's, from every tenth frame that has 0.2 s left in its span |
| `projection_error` | mean and maximum distance between every tenth frame's `x` and the Projector's output for that `x` as the query |

The pose error is exhaustive: the Decompressor only ever reconstructs frames
of this database. The other two are samples of the two networks that meet
inputs they were not trained on.

## The node

```rust
pub struct LearnedMotionMatchingNode {
    pub model: AssetHandle<LearnedMotionModel>,
    pub search_period: f32,              // 0.1
    pub velocity_change_threshold: f32,  // 50
    pub rotation_change_threshold: f32,  // 50
    pub same_state_tolerance: f32,       // 0.1, reference value, tuned in the tech demo
    pub blend_halflife: f32,             // 0.1
    pub play_rate: f32,                  // 1
    pub play_rate_param: Option<Param<f32>>,
}
```

`new(model)` takes the defaults and every other field has a `with_<field>`.
`search_period`, the two thresholds, `blend_halflife`, `play_rate` and
`play_rate_param` mean what they mean on `MotionMatchingNode`.
`same_state_tolerance` takes the place of `same_frame_tolerance`: a
projection whose squared distance from the current `x` is at most this is
ignored.

Its `UpdateInput` is the stores of `LearnedMotionModel` and `Skeleton`. The
player's skeleton comes from the graph context, and bones are matched to the
player's by bone id, as the classic node does.

### One update

With `r` the effective play rate and `dt` the frame's delta:

1. **Start.** On the first update with a trained model loaded, `x` and `z`
   are the model's `start`, the pose is decompressed from them, and nothing
   blends.
2. **Advance.** `x` and `z` move by the Stepper's output times `dt * r`, in
   `ceil(dt * r * rate)` equal substeps, at most 8, because the Stepper is
   trained on steps of `1 / rate`. At `r == 0` nothing advances.
3. **Search**, when the `SearchSchedule` says one is due and `r > 0`. The
   query is `x` with the `Trajectory` channels' ranges replaced: they are
   extracted from the published trajectory, rescaled by `r` as the classic
   node rescales it, and normalised with the model's `offset` and
   `divisors`. The Projector maps the query to a candidate `x*`, `z*`. A
   published trajectory with fewer samples than the model's
   `trajectory.sample_count` skips the search and clears `last_projection()`,
   as the classic node does for `TrajectoryTooShort`; the built-in channels
   would otherwise write zeros for the missing samples.
4. **Jump**, when the candidate is nearer the query than `x` is and its
   squared distance from `x` is above `same_state_tolerance`. The inertializer
   takes the transition from the blended pose to the candidate's decompressed
   pose, with velocities scaled by `r`, and `x`, `z` become the candidate.
5. **Decompress** `x`, `z` into the pose, its velocities and the root
   velocities. Rotations are rebuilt from their two columns by
   orthonormalising them. The inertializer blends, the root motion is set as
   above, and the pose is copied to the player's bones.

With no published trajectory, as in a preview `App`, step 3 uses `x`
unchanged as the query, and step 4's rule is only the second half: the node
jumps when the candidate's squared distance from `x` is above
`same_state_tolerance`. The classic node plays its current span to the last
frame and holds there in that case; the learned one has no span to end, and
projecting its own state pulls the Stepper back when it drifts off the data.

A search that is due while `r == 0` is dropped, as on the classic node.

Three things restart the state from the model's `start`, with one warning
each time: a `tract` error from any network, a NaN or an infinity in `x` or
`z` after a step or a projection, and a model that was reloaded with other
widths than the state's `x` and `z`. A restart blends from the pose the node
was showing.

### What it does not do

- It fires no clip events. The export prints how many events the source
  clips carry, so the loss is visible when the model is made.
- It has no `MatchMode`. A get-up matched from the drawn pose stays a
  `MotionMatchingNode` with `FromDrawnPose`.
- It has no frame, so no `frame()`, no span and no clip time. At the end of a
  clip the Stepper keeps going and the next projection decides where to.
- It reproduces no animated scale.

### State and inspection

`LearnedMotionMatchingState` is the node's per-player state, with private
fields. Other crates read `is_initialised()`, `has_failed()`, `features()`
(the current `x`), `pose()` and `last_projection()`, which holds the last
search's raw query, the raw projected features, the simulation transform and
trajectory it was built from, the distance and whether it jumped.

The node holds the rest pose with `RootMotion::IDENTITY` while its model or
the model's skeleton is missing or not loaded, or the model is untrained, and
logs one warning for an untrained one. A model whose `B` differs from its
skeleton's bone count, or none of whose bones is in the player's skeleton,
marks the state failed, as on the classic node.

`EditorAnimationNode::describe` gives `graph_inspect` one line:
`projected 0.04 s ago · distance 0.031 · jumped`, or `waiting for its model`,
or `its model is not trained`.

## Training

```sh
cargo concerto train [<dir>] [--model <address>] [--force] [--release] [--python <exe>]
```

1. Builds the game natively.
2. Runs `<game> --export-training <target>/training/<pkg>`, passing `--model`
   and `--force` through.
3. Runs `<python> train.py <model dir>` for every model directory the export
   left in that directory. `<python>` is `python3` unless `--python` names
   another.
4. Runs `<game> --import-training <target>/training/<pkg>`.

The game binary prints the lines of steps 2 and 4, and the tool's own report
lists the model files under `content/` that changed.

The two flags on the game binary are separate so that the middle step can
run on another machine: export here, copy the directory to a machine with a
GPU, train there, copy it back, import here.

`train.py` exits with 3 when Python lacks one of its packages, before it
reads any data, and the tool then says to run
`pip install -r <dir>/requirements.txt`. Any other failure is a failed
training, reported with the script's own output. A `<python>` that cannot be
started gets the same advice.

### Export

`--export-training <out>` builds the recipe's `App` headless, as `--cook`
does, with the project's `content/` and `derived-cache/`. That `App` runs no
schedule, so nothing is loaded through the `AssetServer`: the export derives
each database with the new method above and makes its channels live with
`load_channels` and the `App`'s type registry.

It first empties `<out>`, refusing a non-empty directory that holds no
marker file from an earlier export, as the cook does for its own output. So
the directories in `<out>` afterwards are exactly the models this run
exported, and a model skipped as fresh is not trained again from an old
export.

For each `LearnedMotionModel` in the registry, or only the one `--model`
names, it reads the model's freshness and:

- skips a `Fresh` one with the line `fresh <address>`, unless `--force`;
- skips a `SourceMissing` one, or one whose database fails to derive, with
  `skipped <address>: <reason>`;
- otherwise derives the database and writes `<out>/<model id>/` with
  `exported <address>: 48210 frames, 65 bones, 27 features`.

It also writes `train.py` and `requirements.txt` into `<out>`. Both are
embedded in the crate with `include_str!`, so the script always matches the
engine the game was built with.

A model's directory holds three files:

- `manifest.json`, what the script reads: the frame, bone and feature
  counts, the rate, each bone's parent and name, each span's frame range,
  the `TrainingSettings`, and the order and shape of the arrays in
  `dataset.bin`.
- `dataset.bin`: those arrays as little-endian `f32`, frame-major: the
  normalised features, then the parts of
  [the pose vector](#the-pose-vector), with rotations as quaternions.
- `source.bin`, which only the import reads: the model's id, the training
  key, and the trained part's `skeleton`, `channels`, `trajectory`, `rate`,
  `offset` and `divisors`, in the engine's own encoding. The import copies
  them from here and never reads the database again, so the networks are
  always stored beside the channels and normalisation they were trained
  with.

### The training script

`crates/learned-motion-matching/training/train.py`, PyTorch, with no
comments, per the code rules. It needs `torch`, `numpy` and `onnx`, uses
a CUDA GPU when PyTorch finds one, and takes the model directory. The
Projector's nearest neighbour is an exact search in PyTorch, so no other
package is needed. The Stepper trains on windows of 20 frames, so a
database with no span that long cannot be trained. All of the following are reference values:

| Network | Hidden layers | Trained on |
|---|---|---|
| Compressor | 4 of 512, ELU | with the Decompressor |
| Decompressor | 1 of 512, ReLU | windows of 2 consecutive frames within a span |
| Stepper | 2 of 512, ReLU | windows of 20 frames, fed its own output after the first |
| Projector | 4 of 512, ReLU | a frame's features plus noise of a random scale, against the nearest neighbour of the noisy features |

- **Autoencoder losses**, L1: the pose in local space; the pose in character
  space after forward kinematics; the difference between the window's two
  frames, in both spaces; and on `z`, an L2 term, an L1 term and the
  difference between the two frames.
- **Stepper losses**, L1: `x` and `z` at every frame of the rollout, and
  their frame-to-frame differences.
- **Projector losses**, L1: `x` and `z` against the nearest neighbour's, and
  the distance from the query to the output against the distance from the
  query to the nearest neighbour.
- **Optimiser**: RAdam at 0.001 with an exponential decay, batches of 32,
  `iterations` steps for each of the three trainings.

The script writes `decompressor.onnx`, `stepper.onnx` and `projector.onnx`,
each with its input and output normalisation inside the graph and a symbolic
batch axis, and `latent.bin`, the Compressor's `z` for every frame, which
only the import reads.

### Import

`--import-training <dir>` takes every model directory in `<dir>`. It builds
the `tract` plans, computes the report from `dataset.bin` and `latent.bin`,
and rewrites the model's `.gasset` in `content/`: the definition as the file
holds it at that moment, and a new trained part built from `source.bin`, the
three networks and the report. If the database changed while the training
ran, the model therefore reads `Stale` straight away, which is true. It
prints, for each model:

```
trained characters/hero/locomotion-learned.gasset
  Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at LeftHand
  Step drift after 0.2 s: mean 0.03 · max 0.41
  Projection error: mean 0.01 · max 0.22
```

A directory with a missing or unreadable file, or a network of the wrong
width, fails with an error naming the file, and the model's `.gasset` is not
touched.

The import writes into `content/`. No test and no agent runs the training
flow against `examples/*` or a sibling game repository; they copy the
project's `content/` somewhere disposable first, as the constraints say.

## The cook

A model's file has no uncooked section and is not derived, so a cook does
not rewrite it. It ships as the copy of `content/` the build already makes.

The stale warning needs no new seam in `concerto-foundation`.
`concerto::cook` already holds the server, the registry and the project
root, and the root crate already has code under the feature for the two
flags. Under the feature, after `server.cook(out)`, it reads the freshness
of every `LearnedMotionModel` in the registry and adds a warning for each
that is not `Fresh`. `CookReport` gets one field, `warnings`, a list of
`CookWarning { address, message }`, and `report_cook` prints them after the
`cooked N files` line:

```
warning: characters/hero/locomotion-learned.gasset: trained from an older locomotion.gasset; run cargo concerto train <dir>
```

`Stale`, `Untrained` and `SourceMissing` are all warnings, each with its own
message, and the exit status is unchanged. A model file that cannot be
decoded fails the cook, as an unreadable file does today. A general cook
check that any kind can register is not built for one user.

The cooked package still holds every clip. See [Follow-ups](#follow-ups).

## The editor

`concerto_learned_motion_matching_editor::install`:

- registers `LearnedMotionModelEditor` for the kind. It builds on
  `InspectedAssetEditor`, so the tab is the generic form with `database` and
  `training`, opened, edited, saved and discarded by `InspectedAssetPlugin`.
- registers the model's types in the editor's `App`, as the ragdoll editor
  does for its asset.
- names `LearnedMotionModel` in the editor's `AssetServer` with `name_asset`,
  so a node's `model` can be picked in an animation graph's tab and set with
  `set_property`, and names `MotionDatabase` when nothing has registered it,
  as `concerto-motion-matching-editor` does, so the model's `database` can be
  set in a game that lists only this crate.
- adds the MCP tool below.

The tab's `inspector` host holds a Training block above the form:

```
Source: characters/hero/locomotion.gasset
Stale: the database, its clips or its weights changed since training.
Run: cargo concerto train <project dir>
Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at LeftHand
Step drift after 0.2 s: mean 0.03 · max 0.41
Projection error: mean 0.01 · max 0.22
```

The second line reads `Fresh`, `Stale: …`, `Not trained` or
`Source missing: <reason>`; the `Run:` line shows for `Stale` and
`Not trained`; the three error lines show once the model is trained. A
worker thread reads the file's trained part and computes the freshness on
open, after each save, when an `AssetsWritten` names the database, its
skeleton or one of its clips, and when **Refresh**, a button in the block,
is pressed. A training rewrites the file from outside the editor, which
sends no event, so Refresh is how the block catches up; an agent needs none,
because the tool reads the file on every call. The document holds
`BackgroundWork` while the worker runs.

The editor never owns the trained part. A training can rewrite the file
while its tab is open, and a save from that tab must not write the old
networks back. The tab holds the whole decoded asset and the generic save
writes all of it, so the merge happens inside the save: `InspectedAsset` is
a `Copy` struct of function pointers, and `LearnedMotionModelEditor::build`
hands `InspectedAssetEditor` a record whose `save` reads the trained part
from the file and writes the tab's definition with it. Every path to a save,
Ctrl+S, the unsaved-changes prompt and the MCP `save` tool, goes through
that function.

### MCP

Creating and editing a model needs no new tool: `create_asset` with the kind
`LearnedMotionModel`, `open_asset`, `set_property` on `database` or
`training.iterations`, and `save`. A node is added and pointed at a model
with the animation graph tools.

One new tool, read-only, needing a project:

| Tool | Parameters | Reply |
|---|---|---|
| `learned_model_status` | `asset`, an address or an id from `list_assets` | The address and kind, then the lines of the Training block. It reads the file, so the model need not be open. An asset that does not exist answers `unknown_asset`, and one of another kind answers `wrong_kind`, a new error code, naming its kind |

The panel and the tool build their lines with one function.

## Room for crowds

Crowds are a likely later feature and nothing here builds them. Four choices
keep the way open:

- The model is one shared asset. A character's own state is `x`, `z` and its
  pose buffers.
- The ONNX files carry a symbolic batch axis, so the same files can run a
  batch of characters in one call.
- The networks are reached only through `decompress`, `step` and `project`,
  which take and fill slices, so a batched form can be added beside them.
- Nothing in the trained part is specific to the CPU.

What a crowd feature would add is a system that steps many characters
outside the per-player graph walk, and perhaps GPU inference feeding
skinning. The web target is WebGL2, which has no compute shaders, so the CPU
path here stays the one every platform has.

## The gate

The root crate's code under the feature is compiled by no `--workspace`
command, and `tract` reaches wasm only through the feature. Four lines join
the done gate, in `AGENTS.md` and in `ci.yml`, beside the Rapier ones:

```sh
CARGO_BUILD_WARNINGS=deny cargo clippy --locked -p concerto --features learned-motion-matching -- -D warnings
RUSTDOCFLAGS="-D warnings" CARGO_BUILD_WARNINGS=deny cargo doc --locked --no-deps -p concerto --features learned-motion-matching
cargo test --locked -p concerto --features learned-motion-matching
cargo build --locked --target wasm32-unknown-unknown --features learned-motion-matching
```

The task that adds `tract-onnx` runs `cargo deny check bans advisories`
first. Each crate it brings a second version of gets a `skip` entry in
`deny.toml` naming `tract-onnx`. Those entries, and the compile time of the
31 packages in every `--workspace` command, are a cost to the engine's own
development whatever the feature. If an advisory or a duplicate cannot be
handled that way, the work stops and comes back to the owner before anything
else is built.

## Tests

The networks in tests are small ONNX files committed under
`crates/learned-motion-matching/tests/fixtures/`, written by a script kept
beside them. Each is an affine map with known constants, so every outcome
below is an exact number. The training script is not run by `cargo test` or
by CI, since neither has PyTorch.

`concerto-learned-motion-matching`:

- One scenario that plays a node on the fixture model through a graph and
  asserts, in order: the first pose is the decompressed `start`; an update
  advances `x` by the Stepper's rate times `dt * r`; a projection within
  `same_state_tolerance` changes nothing; one beyond it jumps and the pose
  blends from the old one; the root motion is the decompressed velocity
  times `dt * r`; a play rate of 0 holds the pose with identity root motion;
  the query's trajectory ranges are the published trajectory's features.
- One table of refusals and recoveries: no model, an untrained model, a
  network of the wrong width, a model whose bones are not the player's, a
  trajectory with too few samples, and a network that returns a NaN.
- One scenario that exports a small baked database and asserts the
  manifest's counts and that frame `k` of the dataset is
  `database.pose(k)`, then imports the fixture networks and asserts the model
  reads `Fresh`, that its report's numbers are the expected ones, and that
  changing a channel's weight makes it `Stale`.
- A unit test of rebuilding a rotation from two columns, since it is maths.

The model's encoding gets no round trip of its own: its fields are stored by
name, and `docs/testing.md` gives such an asset type none.

`concerto-motion-matching`: `trained_hash` joins the rows of the existing
test of what changes the staleness hash. The `SearchSchedule` move and the
derive method add no test; the existing scenarios cover them.

`concerto-project`: the existing plan table gains rows for `train`,
asserting its steps and that `--model` and `--force` reach the export.

`concerto-learned-motion-matching-editor`: one scenario through MCP: create
a model, read `learned_model_status` as untrained, set its `database` and
save, put the fixture's trained part in the file, read it as fresh with its
error lines, set `training.seed` in the still-open tab and save, assert the
file holds the new seed and the trained part, change the database and read
the model as stale.

`concerto` with the feature: one test that a graph holding the node loads
live, and that a cook of a project with a stale model succeeds with the
warning in its report.

`test-budget.toml` gets a line for each new crate, and the root package goes
from 3 to 4. The cases for `concerto-motion-matching` and `concerto-project`
are rows in existing tests and change no count.

`concerto-benches` gets one benchmark, listed in `docs/testing.md` with the
others: an update of the node for one character on networks of the reference
sizes.

## What the owner checks

No test says whether the result looks right. After the last task, on a
disposable copy of the tech demo's `content/`:

1. Run `cargo concerto train` on a model whose `iterations` is 100 and
   whose database is one short clip. Nothing else ever runs `train.py`, so
   this is what shows, in minutes, that the export, the script and the
   import still agree on the files between them.
2. Train a model from the locomotion database at the default settings and
   read the report.
3. Put both nodes in one graph, switched by a parameter, and compare them on
   the same input, with the `visual-verification` skill: walking, turning,
   stopping, and running past the end of a clip.

The training's hours and the comparison are the owner's, or a local
session's; a cloud session has no display and no GPU.

## Documentation

- `crates/learned-motion-matching/README.md`: the asset, the node, training,
  the report, and what the node does not do.
- `crates/learned-motion-matching-editor/README.md`: the tab and the tool.
- `crates/motion-matching/README.md`: the public trajectory, `SearchSchedule`,
  `FeatureQuery::write_trajectory`, `trained_hash`, `divisors()`, the derive
  method, and a pointer to the learned node.
- `crates/project/README.md` and the tool's `USAGE` text: `train`.
- `docs/asset-importing.md`: cook warnings, under Cooking.
- `docs/testing.md`: the benchmark.
- `crates/editor/README.md`: `learned_model_status` in the tool list.
- `AGENTS.md`: the four gate lines, `train` under Commands, and Python with
  the script's packages under Prerequisites as needed for training only.
- `.agents/reference/architecture.md` and `docs/book/11-crate-map.md`: the
  two crates; `docs/book/07-animation.md`: a section on the learned node.

## Follow-ups

Agreed with the owner as later work, and filed. Each is blocked by #1232,
the tracking issue for this spec, so the issue pipeline leaves them alone
until the feature is on `master`:

- #1233: clip events on a learned node, as extra Decompressor outputs
  trained from the clips' events.
- #1234: a cook that leaves out the clips and databases that only a learned
  model's training reads, so the package shrinks as the memory does.
- #1235: crowds, with batched stepping of many characters and GPU inference.
- #1236: a gizmo that draws a learned node's query beside its projection,
  from `last_projection()`.
- #1237: a Train button and MCP tool in the editor, running `train` as
  background work.

## Risks

- **Fidelity.** The report measures pose error exhaustively, and Stepper and
  Projector error only by sample. Foot sliding and drift past clip ends are
  expected and are judged by eye in the owner's check.
- **Reference values.** Network sizes, losses, the optimiser and
  `same_state_tolerance` are from memory of the paper and the reference. A
  wrong one costs training quality, not correctness of the engine side.
- **Inference cost.** Each network call allocates its run state and its
  tensors. The benchmark measures it; if it is too slow, a cheaper call path
  is its own piece of work.
- **Dependency weight.** 31 new packages in the engine's lockfile and in
  every `--workspace` build. Only the large wasm binary is confined to games
  that turn the feature on.
- **Play rate.** The Stepper is trained at one step size. Substeps keep each
  step at or below it, but a play rate far from 1 is still an approximation,
  as the classic node's rescaled trajectory already is.
