# concerto-learned-motion-matching

Learned motion matching (Holden et al., SIGGRAPH 2020): three small networks,
trained from a `MotionDatabase`, that play its motion without the database or
its clips in memory. The networks are ONNX files run on the CPU by `tract`,
natively and on the web.

The design is in
[.agents/specs/2026-12-20-learned-motion-matching-design.md](../../.agents/specs/2026-12-20-learned-motion-matching-design.md).
This crate holds the model asset so far; the node that plays it, the training
key, and the export and import of a training are not built yet.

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

## Test fixtures

`tests/fixtures/make_fixtures.py` writes the four ONNX files beside it, with
the `onnx` and `numpy` packages: `python3 make_fixtures.py`. The files are
committed, so no test needs Python. Each is one `Gemm` over two bones, five
features and two latent values, with the constants the script names:

| File | Computes |
|---|---|
| `decompressor.onnx` | the second bone's translation is `(latent[0], 1, 0)` and its rotation a quarter turn about Z; the root velocity is `(0, 0, latent[1])` and the root angular velocity `(0, 0.5, 0)`; everything else is the first bone at the origin, unrotated, and zero velocities |
| `stepper.onnx` | the constant rate `(0.25, -0.5, 1, 2, -1)` for the features and `(0.5, -0.25)` for the latent |
| `projector.onnx` | the query as the features, and the latent `(0.5, 2)` |
| `decompressor_wrong_width.onnx` | 35 zeros, which is no whole number of bones |
