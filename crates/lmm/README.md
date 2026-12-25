# concerto-lmm

Learned motion matching (Holden et al., SIGGRAPH 2020): three small networks,
trained from a `MotionDatabase`, that play its motion without the database or
its clips in memory. The networks are ONNX files run on the CPU by
[`concerto-neural`](../neural/README.md),
natively and on the web.

The design is in
[.agents/specs/2026-12-20-learned-motion-matching-design.md](../../.agents/specs/2026-12-20-learned-motion-matching-design.md),
except for the model, its settings and the editor, which this file describes.
This crate holds the model asset, the node that plays it, the export and import
of a training, and the script that trains the networks between the two. A game runs the export and the import through
[two flags of its own binary](#the-feature-and-the-flags), and
[`cargo concerto train`](../project/README.md#train) builds the game and runs
the export, the script and the import in turn.

`LearnedMotionMatchingPlugin` registers the asset, the types it and the node
name, and the node. The networks are assets of `concerto-neural`, whose
`NeuralPlugin` registers them. It adds no system, since the node runs inside the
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

With the feature, `concerto::lmm` is this crate and `concerto::lmm_gpu` is
`concerto-lmm-gpu`, `DefaultPlugins` registers `NeuralPlugin`,
`LearnedMotionMatchingPlugin` and `GpuSkeletonPlugin` right after
`MotionMatchingPlugin`, natively and on the web, and a native
`concerto::run` binary takes two more flags beside `--cook`. Each builds the
recipe's `App` with no window, as the cook does, with the project's
`content/` and `derived-cache/`, does its work and exits:

| Flag | Does | Prints to stdout | Exits with |
|---|---|---|---|
| `--export-training <out> --settings <file>` | [`export_training`](#export) of the [settings file](#the-settings-file) into `<out>` | the export's lines | 0 |
| `--import-training <dir>` | [`import_training`](#import) from `<dir>` | the import's lines | 0 |

An error of either function is printed to stderr as `error: <reason>` with exit
status 1. So is a flag with no value after it, or with another flag where its
value should be, and an export without `--settings`. The first of `--cook`,
`--export-training` and `--import-training` on the command line is the one that
runs.

Without the feature, a graph that holds a `LearnedMotionMatchingNode` loads
with that node as a placeholder and a warning, as any unregistered node type
does, and the two flags print
`error: this game was built without concerto's learned-motion-matching feature`
to stderr and exit with 1.

## The model

A `LearnedMotionModel` is what a training wrote, so a model that exists is a
trained one. Only the [import](#import) makes one; it is no `CreatableAsset`.
Its fields are public:

| Field | Holds |
|---|---|
| `networks` | `ModelNetworks`: handles to the `decompressor`, the `stepper` and the `projector`, each a `Network` asset in a file of its own |
| `skeleton` | the database's skeleton |
| `channels` | the database's feature channels, as they were |
| `trajectory`, `rate` | how the trajectory the channels see is sampled, and the frames per second of database time the Stepper was trained at |
| `normalisation` | the `offset` and the `divisors` of the database's normalisation |
| `start` | the `StartState`: the `features` and the `latent` of the database's first frame, where a node starts |

The channels are a copy and not a reference to the database: the networks are
valid only for the channels they were trained with, and playing a model must
not load its database. A model does not name its database. A raw feature vector
is normalised as `(raw - offset) / divisor` per dimension; a divisor is
infinite for a dimension that normalises to 0.

The fields are stored by name, as those of their nested types are, so a field
added later raises no version.

### The networks

`F` is `feature_dims()`, the length of `normalisation.offset`; `Z` is
`latent_dims()`, the length of `start.latent`; and `B` is the skeleton's bone
count.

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

Each network has its normalisation inside, so the engine handles only feature
vectors, latent vectors and poses. `Network` runs behind a shared reference, so
many characters play one model at once.

### Loading

Loading a model loads its networks and its skeleton. The load fails, with an
error naming what is wrong, when:

- a channel cannot be made live against the type registry, such as one whose
  type is not registered;
- `divisors` or `start.features` is not `F` long;
- the sum of the channels' `dims()` is not `F`.

A load does not see the networks and the skeleton it requested. The node checks
their widths and bone counts once they are loaded.

## The node

`LearnedMotionMatchingNode` plays a model. It goes in an animation
graph by hand where a `MotionMatchingNode` would: it reads the same
`MotionMatchingTrajectory` from the blackboard and gives a pose and root
motion. It loads the model, its networks and its skeleton, and never the
database or its clips.

Each node runs its networks on the CPU, which suits a few characters. For a
crowd, a `GpuSkeleton` of [`concerto-lmm-gpu`](../lmm-gpu/README.md) plays the
same model in compute shaders, with no graph and no bone entities.

In the editor, add it to an `AnimationGraph` in the graph tab and set its
`model`, or over MCP with `graph_add_node` and `set_property`. The model names
the three networks, so nothing else is set.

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

1. **Start.** The first update with the model, its networks and its skeleton loaded sets `x` and `z` to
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
| The model, one of its networks or its skeleton is missing or still loading | holds the pose it has, the rest pose at first, with no root motion |
| It plays, and the networks or the skeleton no longer fit the model, as between the reloads of a training's four files | the same, until they fit |
| When it would start, a network is not of the width the model gives it, the Decompressor's bone count is not its skeleton's, none of its bones is in the player's skeleton, or the model's `start` cannot be decompressed | logs an error and stops: `has_failed()` is true until the state is reset |
| A network fails to run, a step or a projection gives a value that is not finite, or the model was reloaded as another training wrote it, with another `start` or bone count | starts again from the model's `start` with one warning, blending from the pose it was showing |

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
| `playing()` | what the node plays, as a `Playing`; `None` before it starts and once it has failed |
| `has_failed()` | whether it stopped on a model it cannot play |

| Method of `Playing` | Gives |
|---|---|
| `features()` | `x` |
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
it did not jump, or `waiting for its model`, or
`waiting for its model to reload: <reason>`. It shows none for a node that has
stopped or has not searched yet.

## Training

A training has three steps: an export of the database's frames, a script that
trains the networks from them, and an import that writes the networks and the
model that plays them. The `training` module holds the first and the last. Both
read and write the project's files, so the module is native only. The script is
[`training/train.py`](training/train.py), which the export copies into the
training directory; see [The training script](#the-training-script).

Nothing says that a model is older than its database: train again when the
database, its clips or its weights change.

### The settings file

A TOML file says what to train. Keep one per model with the game, outside
`content/` so it never ships, for example `training/hero.toml`:

```toml
model = "content/hero/learned.gasset"
database = "content/hero/locomotion.gasset"
latent_dims = 32
iterations = 500000
seed = 0
```

| Key | Meaning | Default |
|---|---|---|
| `model` | the address the model is written to; its networks go beside it | required |
| `database` | the address of the `MotionDatabase` to train from | required |
| `latent_dims` | the width of the latent | 32 |
| `iterations` | the steps of each of the three trainings | 500 000 |
| `seed` | the seed of the training's random numbers | 0 |

`TrainingSettings::read` refuses a file with another key, a `latent_dims` or
`iterations` of 0, or a `model` that is not the address of a `.gasset` file
under `content/`.

### Running one

`cargo concerto train training/hero.toml` does all three steps. In code:

```rust
use concerto_lmm::training::{export_training, import_training};

let exported = export_training(&server, &types, &settings_file, &out)?;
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

`<out>` is one training. It holds the marker file `.concerto-training`, the
script `train.py` with its `requirements.txt`, four files the export writes and
four the script adds:

| File | Written by | Holds |
|---|---|---|
| `settings.toml` | export | a copy of the settings file. Only the import reads it, for the model's address |
| `manifest.json` | export | what the script needs to read the dataset; see below |
| `dataset.bin` | export | the arrays the manifest lists, one whole array after another, each `frames × width` little-endian `f32`, one row per frame |
| `source.bin` | export | a bincode of the database's skeleton, channels as its file stores them, trajectory settings, rate, `offset()` and `divisors()`. Only the import reads it |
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

`version` is 1, and rises when the files change so that an import would read
them wrong. `parents` holds -1 for a parentless bone. A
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

`export_training` reads the settings file, decodes the database from its file
and derives it with `MotionDatabase::derived_with` and the server's derived
cache, so an export that follows a load of the same database derives nothing.
It then empties `out` and writes the files above. `train.py` and
`requirements.txt` are embedded in this crate when it is built, so the script in
a training directory always reads the files that export wrote.

It returns an `ExportedTraining`, whose `lines()`, which `Display` joins, are
what a command prints:

```
exported content/hero/learned.gasset: 48210 frames, 65 bones, 27 features
  Clip events a learned node will not fire: 12
warning: content/hero/learned.gasset: a frame's scale differs from the rest pose's, and a learned node plays the rest pose's scale
```

The count is of the events on the database's clips, each clip once. The
warning shows when a bone's scale in any frame is more than `1e-4` from the
rest pose's.

It returns an error, and leaves `out` as it was, when the content root is not a
directory, when the settings file is refused, when no `MotionDatabase` is at
`database`, when it, its skeleton or a clip cannot be read, when it cannot be
derived, when none of its ranges bakes at least 20 frames, or when one of the four files the import would write holds another kind
of asset. It refuses an `out` that is not empty and holds no
`.concerto-training` file, so it never empties a directory it did not write.

### The training script

```sh
pip install -r <out>/requirements.txt
python3 <out>/train.py <out>
```

`train.py` takes the training directory. It needs Python 3 with `torch`, `numpy`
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

`import_training` reads the training directory, builds the networks, checks
them, measures [the report](#the-report), and writes four files. For the model
`content/hero/learned.gasset` they are `learned.decompressor.gasset`,
`learned.stepper.gasset` and `learned.projector.gasset` beside it, then the
model itself. A file already at one of the four addresses is replaced and keeps
its id, so a graph that names the model still does after another training.

The database is not read again: the model holds the channels and the
normalisation it was exported with. It returns an `ImportedTraining`, whose
`lines()` are:

```
trained content/hero/learned.gasset
  Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at LeftHand
  Step drift after 0.2 s: mean 0.03 · max 0.41
  Projection error: mean 0.01 · max 0.22
```

It returns an error, and writes nothing, when:

- the content root is not a directory;
- a file is missing, cannot be read or does not decode; the error names it;
- `manifest.json` has another `version`, or lists other arrays than this engine
  exports for its bone and feature counts;
- `dataset.bin` or `latent.bin` does not hold the number of values the
  manifest gives it;
- the skeleton is not in the registry or has another bone count than the
  dataset;
- a channel cannot be made live;
- a network has the wrong width, or the Decompressor writes another number of
  bones than the dataset has;
- a network gives a NaN or an infinity for a frame of the dataset; the error
  names the network and the frame;
- one of the four addresses holds another kind of asset.

Only a failure to write one of the four files can leave some of them written.

An open editor keeps the content registry it opened the project with, so a
model a first training wrote shows there once the project is opened again.

The import writes into `content/`. Do not run it against `examples/*` or a
sibling game repository; copy the project's `content/` somewhere disposable
first.

## The report

The report is a `TrainingReport`, which the import returns and prints and no
asset stores. The import measures the networks with `Network`, the runtime a game runs them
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

`tests/fixtures/make_fixtures.py` writes the eight ONNX files beside it, with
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

`narrow_decompressor.onnx`, `narrow_stepper.onnx` and `narrow_projector.onnx` are
the same three for a narrower latent, for a reload with other widths.

`fixture.rs` also holds `Project`, a project in a temporary directory with a
registry and three `.gasset` files under `content/`: the two-bone skeleton, a
two-second walk clip and a `MotionDatabase` of that clip with the fixtures' two
channels, which derives to 60 frames of five features. `write_settings(text)`
writes a settings file beside them, `model()` decodes the model an import wrote,
`server()` and `types()` give the `AssetServer` and the type registry an export
and an import take, and `derived_database()` derives the database on its own.
`TrainingDirectory` reads an exported directory as the script would, and writes
networks and a `latent.bin` into it in the script's place.
