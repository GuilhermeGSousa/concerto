# Plan: learned motion matching

Spec: `.agents/specs/2026-12-20-learned-motion-matching-design.md` (approved
2026-12-20). Read the spec before any task; this plan says how the work is
split and fixes the names the tasks share. It does not repeat the spec's
behaviour.

Branch: `claude/serene-planck-2hvk1m`. Each task commits on it and does not
push. Tracking issue: #1232.

Tasks run in order. Task 1 can end the work: if `tract-onnx` cannot pass
`cargo deny check bans advisories` with `skip` entries alone, it reports
`BLOCKED` and nothing after it starts.

## Shared names

Every task must agree on these exactly.

### Crates, feature and modules

- `concerto-lmm`, in `crates/lmm`,
  engine layer. Modules: `network` (the `tract` wrapper), `model` (the asset
  and its trained part), `node`, `state`, `plugin`, `key` (the training key
  and freshness), `training` (export, import and the report; native only).
- `concerto-lmm-editor`, in
  `crates/lmm-editor`, editor layer, with a public
  `install(app: &mut App)`.
- Root feature `learned-motion-matching`; re-export
  `concerto::lmm`.
- Both crates carry `[lints] workspace = true`. The engine crate gets its
  `[workspace.dependencies]` entry in Task 9, the first task that depends on
  it: cargo warns about a workspace dependency nothing uses, and
  `CARGO_BUILD_WARNINGS=deny` makes that a failure. The editor crate gets no
  entry, since no workspace member depends on it.

### Types in `concerto-lmm`

| Name | What |
|---|---|
| `Network` | One `tract` plan for a batch of one. `from_onnx(bytes, input_width)`, `input_width()`, `output_width()`, `run(&self, input: &[f32], output: &mut [f32])`, the last two fallible |
| `OnnxNetworks` | The bytes of the three files: `decompressor`, `stepper`, `projector` |
| `LearnedMotionModel` | The asset: public `database` and `training`, private trained part and live networks. `with_trained(self, TrainedModel) -> Self`, `is_trained()`, `trained() -> Option<&TrainedModel>`, `report()`, and `decompress`, `step`, `project` over slices |
| `TrainingSettings` | `latent_dims`, `iterations`, `seed`, with `Default` 32, 500 000, 0 |
| `TrainedSource` | What `source.bin` holds: `model: AssetId`, `key: u64`, `skeleton: AssetHandle<Skeleton>`, `channels: Vec<FeatureChannelData>`, `trajectory: TrajectorySettings`, `rate: f32`, `offset: Vec<f32>`, `divisors: Vec<f32>` |
| `StartState` | `features: Vec<f32>`, `latent: Vec<f32>` |
| `TrainedModel` | `new(source: TrainedSource, start: StartState, networks: OnnxNetworks, report: TrainingReport)` |
| `ErrorStats` | `mean`, `p99`, `max`, all `f32` |
| `TrainingReport` | `frames`, `pose_error: ErrorStats`, `worst_bone: JointName`, `step_drift: ErrorStats`, `projection_error: ErrorStats`; `lines() -> Vec<String>` gives the three error lines of the spec |
| `Freshness` | `Untrained`, `Fresh`, `Stale`, `SourceMissing { reason: String }`; `line() -> String` gives the status line, and `needs_training()` is true for `Untrained` and `Stale` |
| `LearnedMotionMatchingNode`, `LearnedMotionMatchingState`, `LastProjection` | As the spec's "The node" and "State and inspection" |
| `LearnedMotionMatchingPlugin` | Registers the asset, the types and the node |
| `TRAINING_VERSION` | `pub const`, a `u32`, starting at 1 |

`ErrorStats::p99` is unused for `step_drift` and `projection_error` in the
printed lines, which show mean and max only, as the spec's examples do.

### Additions to `concerto-motion-matching`

| Name | What |
|---|---|
| `MotionMatchingTrajectory` | Public, re-exported from the crate root, with public fields, a public `rescaled(play_rate)` and `MotionMatchingTrajectory::key() -> Name` in place of the free `trajectory_key()` |
| `SearchSettings` | `search_period`, `velocity_change_threshold`, `rotation_change_threshold`, built by each node from its own fields |
| `SearchSchedule` | `new(search_period)`, `restart()`, `tick(dt)`, `timer_due(&SearchSettings) -> bool`, `forced(&SearchSettings, first: &TrajectorySample, dt) -> bool`; in a new module `schedule` |
| `FeatureQuery::from_channels(channels)` | Builds a query from live channels with no database |
| `FeatureQuery::write_trajectory(&self, skeleton, settings: &TrajectorySettings, simulation, trajectory, raw: &mut [f32]) -> Result<(), BakeError>` | Writes every `Trajectory` channel's raw values into its range of `raw`; `TrajectoryTooShort` when such a channel exists and `trajectory` holds fewer than `settings.sample_count` samples |
| `MotionDatabase::trained_hash(&skeleton_bytes, &clip_bytes) -> u64` | `weightless_hash` plus each channel's top-level `weight` |
| `MotionDatabase::divisors()` | Public |
| `MotionDatabase::derived_with(self, inputs: &DerivedInputs, cache: Option<&DerivedDataCache>, progress) -> anyhow::Result<Self>` | Key, cached blob or derive and store, `apply_derived` |

### Files of a training directory

`<out>` is `<target>/training/<pkg>`. It holds the marker file
`.concerto-training`, `train.py`, `requirements.txt`, and one directory per
exported model named by the model's asset id.

`manifest.json`, read by the script:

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

- `version` is `TRAINING_VERSION`. `parents` uses -1 for a parentless bone.
  A span's `end` is exclusive.
- `dataset.bin` holds the arrays in that order, one whole array after
  another, each `frames × width` little-endian `f32`, one row per frame.
  Rotations are quaternions as `x, y, z, w`. Angular velocities are scaled
  axes in radians per database second.
- `source.bin` is a bincode `TrainedSource`. Only the import reads it.
- The script writes `decompressor.onnx`, `stepper.onnx`, `projector.onnx`
  and `latent.bin` (`frames × latent_dims` little-endian `f32`).

Every ONNX file: opset 17, one input named `input` and one output named
`output`, both `[batch, width]` with a symbolic first axis, normalisation
inside the graph.

| Network | Input | Output |
|---|---|---|
| Decompressor | `x` then `z` | translations (`3 B`), rotations (`6 B`: per bone, column 0 then column 1 of its matrix), linear velocities (`3 B`), angular velocities (`3 B`), root velocity (3), root angular velocity (3) |
| Stepper | `x` then `z` | the rate of `x` then of `z`, per database second |
| Projector | the query `x` | `x` then `z` |

`train.py` exits with 3 when a package is missing, and with 1 for any other
failure.

### Command line

- Game binary: `--export-training <out> [--model <address>] [--force]` and
  `--import-training <dir>`.
- Tool: `cargo concerto train [<dir>] [--model <address>] [--force] [--release] [--python <exe>]`.
- Export lines: `exported <address>: <n> frames, <b> bones, <f> features`,
  `fresh <address>`, `skipped <address>: <reason>`.
- Import lines: `trained <address>`, then `TrainingReport::lines()` indented
  by two spaces.
- Cook line: `warning: <address>: <message>`.

### Editor

- MCP tool `learned_model_status`, parameter `asset`; error codes
  `unknown_asset` and the new `wrong_kind`.
- The Training block and the tool both print
  `Source: <address>`, `Freshness::line()`, `Run: cargo concerto train
  <project dir>` when `needs_training()`, then `TrainingReport::lines()` when
  trained.

## Tasks

### Task 1: add `tract-onnx` and the `Network` wrapper

Crates: `concerto-lmm` (new), the root `Cargo.toml`,
`deny.toml`.

- Create the crate with `//!` at its root and the `network` module holding
  `Network`.
- The `tract` 0.23 calls, checked in a scratch crate: build with
  `tract_onnx::onnx().model_for_read(&mut Cursor::new(bytes))`,
  `.with_input_fact(0, f32::fact([1, width]).into())`, `.into_optimized()`,
  `.into_runnable()`. Feed
  `tract_ndarray::Array2::from_shape_vec((1, width), values)?.into_tensor()`
  through `plan.run(tvec!(tensor.into()))`, and read the result with
  `to_plain_array_view::<f32>()`. The plan is an `Arc<TypedSimplePlan>`; hold
  it as `tract` returns it and clone it nowhere.
- `Network::run` returns an error for a slice of the wrong length and for a
  `tract` error; it never panics.
- Run `cargo metadata --format-version 1 > /dev/null`, then
  `cargo deny check bans advisories`. Add a `skip` entry with a `reason`
  naming `tract-onnx` for each second version it reports. Candidates from a
  scratch resolve: `itertools`, `parking_lot`, `parking_lot_core`,
  `lock_api`, `walkdir`. If an advisory or a duplicate cannot be handled
  with `skip` or `cargo update -p`, report `BLOCKED` with the output.
- Also run
  `cargo build --locked --target wasm32-unknown-unknown -p concerto-lmm`
  and report it. `getrandom`'s `wasm_js` feature is already set by
  `crates/color/Cargo.toml`.
- Tests: none. Task 3's table is the first to run a network.
- `test-budget.toml`: add the crate's line at the count the script asks for.

Done in `01cb109`, with three findings the later tasks use:

- `Network`'s fallible functions are `from_onnx` and `run`. `from_onnx`
  refuses a model without exactly one `f32` input and output.
- `cargo deny` roots its graph at `concerto`, which does not reach the crate
  until Task 9, so Task 1 could not exercise the stop condition. Simulated
  with the root depending on the crate, advisories pass and bans reports
  four second versions, all from `tract`: `itertools` 0.14 and 0.15, `walkdir`
  2 and 3, `bit-set` 0.10 and 0.11, `bit-vec` 0.9 and 0.10.
- The crate carries its own wasm-only `getrandom` dependency with `wasm_js`,
  and `tract-onnx` is built with `default-features = false`, which drops
  `tract-transformers`.

### Task 2: the runtime seams in `concerto-motion-matching`

Crate: `concerto-motion-matching`. Independent of Task 1.

- Make `MotionMatchingTrajectory` public as Shared names says. Replace
  `trajectory_key()` at its three call sites (`node.rs`, `state.rs`,
  `systems.rs`).
- Move the search timing out of `MotionMatchingState` into `SearchSchedule`:
  the fields `search_timer`, `forced_search_timer`, `desired_velocity`,
  `desired_rotation`, `velocity_change` and `rotation_change`, and the logic
  of `forced_search` and of the timer in `run` (`state.rs`). `start_at`
  calls `restart()`. Behaviour must not change, including a due search being
  dropped at a play rate of 0 and the forced-search cooldown being spent.
- Add `FeatureQuery::from_channels` and `write_trajectory`, and rewrite
  `FeatureQuery::raw` (`query.rs`) as a copy of the frame's features followed
  by `write_trajectory`.
- Tests: none added. The scenarios in `src/state/tests.rs` and
  `tests/motion-matching/` cover the timer, the settle, rate 0 and the
  query; they must pass unchanged.
- Docs: `crates/motion-matching/README.md`: the public trajectory,
  `SearchSchedule` and `write_trajectory`.

Done in `fff3166`. What Tasks 3 and 4 use from it:

- Call order per update: `tick(dt)` once, then `forced(..)` only when a
  trajectory with a first sample is published, then `timer_due(..)`. Both
  mutate whether or not the node then searches. `new` makes the first timed
  search due one period later; `restart()` makes one due at once.
- `rescaled(0.0)` gives non-finite values; call it only above a rate of 0.
- `write_trajectory` lays channels out by cumulative `dims()`, leaves `raw`
  untouched on `TrajectoryTooShort`, and panics on a `raw` shorter than the
  channels' total. So the model must know that its `F` is the sum of its
  live channels' `dims()` before a node calls it.

### Task 3: the model asset

Crate: `concerto-lmm`. Depends on Task 1.

- Add the `model` module with every type of the Shared names table from
  `OnnxNetworks` to `TrainingReport`. `TrainedModel`, `TrainingSettings` and
  `TrainingReport` derive `Tagged`. `LearnedMotionModel` implements `Asset`
  by hand with its fields stored by name, as `MotionDatabase` does
  (`crates/motion-matching/src/database.rs`), and is `Reflect` with the
  trained part and the live networks under `#[reflect(skip)]`, as `NavMesh`
  is (`crates/navigation/src/asset.rs`).
- `on_load`: as the spec's "The asset". The skeleton is requested with
  `server.load`; the channels are loaded as `MotionDatabase::on_load` loads
  its own; the three `Network`s are built and their widths checked.
- `decompress`, `step` and `project` return an error when the model is
  untrained.
- `on_load` also fails, naming both numbers, when every channel is live and
  the sum of their `dims()` is not `F`, or when `offset` or `divisors` is
  not `F` long. A model with a channel that could not be made live loads
  with a warning, as a database does, and reports through a method that it
  cannot build queries, which Task 4's node treats as a failed state.
- Fixtures: `tests/fixtures/make_fixtures.py`, using the `onnx` package, and
  the three files it writes, committed. Two bones, five features (one
  `TrajectoryPositions` sample and one `BonePositions` bone), two latent
  dimensions: a Decompressor of 7 to 36, a Stepper of 7 to 7 and a Projector
  of 5 to 7. Each is one `Gemm` whose weights and bias the script names as
  constants, chosen so that the scenario of Task 4 gets exact numbers: a
  Stepper with a constant rate, a Decompressor whose root velocity and one
  bone's translation read `z`, and a Projector that returns the query as `x`
  with a constant `z`. A fourth file, a Decompressor of the wrong width,
  serves the table. The script has no comments.
- Tests: start the table of refusals in `tests/` with the rows that need no
  node: an untrained model loads and `decompress` refuses, and a model with
  the wrong-width network fails its load naming the network. Build the small
  skeleton as `crates/motion-matching/tests/motion-matching/bake.rs` builds
  its own.
- Docs: start `crates/lmm/README.md` with the asset.

Done in `fdf3869`. What the later tasks use from it:

- The fixtures, with B = 2, F = 5, Z = 2, and the helpers in
  `tests/lmm/fixture.rs` (`Stage`, `skeleton()`,
  `networks()`, `trained(skeleton, networks)`, `ErrorLog`). The README's
  fixtures section says what each file computes.
- The Stepper fixture ignores its input and the Projector is the identity
  on the query, so neither can produce a NaN; Task 4 writes a fifth fixture
  for that row.
- A failing `on_load` is visible only as a `log::error!` and a handle that
  never resolves. Task 7's import needs the same width checks as an error
  it can return, so Task 7 moves them into a public
  `TrainedModel::validate()` that `on_load` and the import both call.
- `TrainedModel`'s fields are private and it has no accessor for the key;
  Task 6 adds `TrainedModel::key()`.
- A decoded trained part does not equal the one saved while that one holds
  a strong skeleton handle. Compare after a decode on both sides, or by
  field.
- `TrainingReport::lines()` gives capitalised lines, and the import prints
  them as they are, indented.

### Task 4: the node

Crate: `concerto-lmm`. Depends on Tasks 2 and 3.

- Add `node`, `state` and `plugin`. The state's update follows the spec's
  "One update" step by step and uses `SearchSchedule`,
  `MotionMatchingTrajectory` and `FeatureQuery::write_trajectory` from
  Task 2. The classic state (`crates/motion-matching/src/state.rs`) is the
  model for bone matching by id (`prepare`, `scatter`), for the inertializer
  calls in `run`, and for `write_output` and `delta`.
- Rebuilding a rotation from two columns is a method on a small private
  type or an associated function, not a free helper beside the state.
- The plugin calls `register_inspected_asset::<LearnedMotionModel>()`,
  registers the reflected types, and `register_animation_node`.
- `EditorAnimationNode::describe` gives the spec's three lines.
- Tests:
  - the scenario of the spec's Tests section, one test, through a graph and
    an `AnimationPlayer`, with the trajectory written to the blackboard under
    `MotionMatchingTrajectory::key()`;
  - the remaining rows of Task 3's table: no model, a model whose bones are
    not the player's, a trajectory with too few samples, and a network that
    returns a NaN (a fifth fixture, or a query value that makes the affine
    Stepper overflow);
  - one unit test of the rotation rebuild.
- Docs: the README's node section, including "What it does not do".

Done in `da1b233`. What the later tasks use from it, and what it decided
where the spec was silent:

- The update that starts a state only starts: it shows the start pose with
  identity root motion and neither advances nor searches.
- A start that cannot be decompressed stops the node, since there is
  nothing to restart to.
- A NaN in the Decompressor's output is not checked at runtime. Task 7's
  import refuses a model whose networks give a non-finite value on the
  dataset, which is where such a model would come from.
- The plugin registers no feature channel types; a model's channels become
  live only beside `MotionMatchingPlugin`, which `DefaultPlugins` has.
- The test `Stage` runs `Update` and `LateUpdate` by hand on a
  single-threaded executor so that `ErrorLog` sees the node's log lines,
  and passes the `AssetServer` to `make_live` so the model stays alive.

### Task 5: the offline seams in `concerto-motion-matching`

Crates: `concerto-motion-matching`, `concerto-motion-matching-editor`.
Independent of Tasks 1 to 4.

- Add `trained_hash` beside `weightless_hash` (`staleness.rs`), sharing its
  code, and make `divisors()` public (`database.rs`).
- Add `derived_with`, and make `DeriveInput::derived_database` in
  `crates/motion-matching-editor/src/derive.rs` call it. The editor keeps
  its progress line by passing the callback, and its
  `discarding the cached … blob` warning moves into the method.
- Tests: add `trained_hash` rows to the existing staleness table
  (`tests/motion-matching/staleness.rs`): a weight change changes
  `trained_hash` and not `weightless_hash`, and every row that changes
  `weightless_hash` changes `trained_hash`. No new test.
- Docs: the README's sections on the derived key and on normalisation.

Done in `9e6e386`. What Tasks 6 and 7 use from it:

- `derived_with(self, inputs, cache, progress: &mut dyn FnMut(usize, usize))`
  needs live channels, so a database decoded without `on_load` must have
  `load_channels` run first. It returns only the database; the caller reads
  the inputs and decodes the skeleton and the clips from them.
- `trained_hash` reads channels through their stored value, so a stored and
  a live channel of the same value hash the same.
- `divisors()` returns `Option<Vec<f32>>`, `None` where `scales()` is.

### Task 6: the training key and freshness

Crate: `concerto-lmm`. Depends on Tasks 3 and 5.

- Add the `key` module, native only: the one function that computes the key
  from the database's stored record, `Freshness`, and
  `LearnedMotionModel::freshness`. It takes the content root and the
  registry, reads the database's record and decodes it without `on_load`,
  and reads the skeleton and clips with `DerivedInputs::read`.
- `Freshness::line()` gives `Fresh`, `Stale: the database, its clips or its
  weights changed since training.`, `Not trained` and
  `Source missing: <reason>`.
- Tests: start the export scenario in `tests/` with the freshness half, on a
  project in a temporary directory: an untrained model is `Untrained`; with
  a trained part whose key is the computed one it is `Fresh`; after a
  channel weight in the database file changes it is `Stale`; with the clip
  removed from the registry it is `SourceMissing` naming the clip.
- Docs: the README's key and freshness section.

Done in `d2808cf`. What Tasks 7, 9 and 11 use from it:

- `LearnedMotionModel::training_key(&root, &registry) -> anyhow::Result<u64>`
  is the one key function; the export writes its value into `source.bin`.
  `freshness(&root, &registry) -> Freshness` never fails. Both are native
  only.
- An untrained model is `Untrained` whatever its source. The export learns
  that an untrained model's source cannot be read from `training_key`'s
  error.
- Only the database is decoded for the key; the skeleton and clips are
  hashed as bytes. A clip that reads but does not decode is found by the
  export's derive.
- `TrainingSource`, the database with its `DerivedInputs`, is private in
  `key.rs`; Task 7 makes it reachable for the export's derive instead of
  reading the files a second time.
- The test `Project` in `fixture.rs` is a temporary project with a
  skeleton, a clip, a database (60 frames, B = 2, F = 5, matching the
  fixture networks) and an untrained model. Task 7 adds saving a model into
  it and whatever server or registry the export needs.

### Task 7: export and import

Crate: `concerto-lmm`. Depends on Task 6.

- Add the `training` module, native only, with two public functions that
  take the `AssetServer`, the type registry and a directory, and return
  reports of named structs, one entry per model, that print as the lines in
  Shared names. The export takes the `--model` filter and the force flag in
  an options struct.
- Export: as the spec's "Export". It empties `<out>` behind
  `.concerto-training` as `concerto::cook` does behind its own marker
  (`src/lib.rs`), derives each database with `derived_with` and
  `load_channels`, and writes the three files. The pose parts come from
  `MotionDatabase::pose`, `PoseVelocity::between` of two frames at
  `1 / rate` as `Sources::sample` pairs them, `body_motion` and
  `simulation_bone`. It warns once per model when a frame's scale differs
  from the rest pose's, and prints the count of events on the source clips.
- Move the load's width checks into a public `TrainedModel::validate()`,
  called by `on_load` and by the import, so a directory with a network of
  the wrong width fails with a returned error.
- Import: as the spec's "Import" and "The report". It reads `source.bin`,
  the networks and `latent.bin`, computes the report through `Network`,
  builds the `TrainedModel`, and rewrites the model's file with the
  definition the file holds now. A model directory that fails leaves its
  file untouched, and one whose networks give a NaN or an infinity for any
  frame of the dataset fails, naming the network.
- Neither function writes `train.py`; Task 8 adds that.
- Tests: extend Task 6's scenario: export a small baked database and assert
  the manifest's counts and that frame `k` of `dataset.bin` is
  `database.pose(k)`; write the fixture networks and a `latent.bin` into the
  directory, import, and assert the model is `Fresh` and its report holds
  the numbers the fixtures give. The temporary project is the only content
  the test writes to.
- Docs: the README's training and report sections.

Done in `e503824`. What Tasks 8 to 11 use from it:

- `training::export_training(server, types, out, &ExportOptions)` and
  `training::import_training(server, types, directory)`, both returning
  reports with `lines()` and `Display`. `types` is the reflect
  `TypeRegistry`; the derived cache is the server's own.
- An address is the registry's `AssetEntry::location()`, so it carries the
  `content/` prefix, and `--model` must equal it.
- Lines beyond the ones in Shared names: after `exported …`, always
  `  Clip events a learned node will not fire: <n>`, and for animated scale
  `warning: <address>: a frame's scale differs from the rest pose's, and a
  learned node plays the rest pose's scale`; and `failed <address>:
  <reason>` for a model directory the import refuses.
- The import refuses a manifest whose `version` is not `TRAINING_VERSION`,
  arrays other than this layout, and files of the wrong length, and runs
  all three networks on every frame to find a non-finite value.
- `AssetServer::content_root()` is new and public in `concerto-foundation`.
- The README says the script and the commands are not built yet; Tasks 8 to
  10 update that sentence as they land.

### Task 8: the training script

Files: `crates/lmm/training/train.py` and
`requirements.txt`, and the export in `training`.

- Before writing, read the paper and `train_decompressor.py`,
  `train_stepper.py` and `train_projector.py` in orangeduck/Motion-Matching.
  Where they differ from the spec's reference values, follow them and report
  each difference. If neither can be reached, write from the spec's values
  and say so under `CONCERNS`.
- The script takes a model directory, reads `manifest.json` and
  `dataset.bin`, and writes the four files of Shared names. It checks its
  imports first and exits with 3 when one is missing. It seeds from
  `settings.seed`, uses a GPU when PyTorch finds one, and prints its
  progress and final losses. Windows never cross a span. No comments.
- The export writes both files into `<out>` from `include_str!`.
- Tests: none; nothing in CI has PyTorch. Where PyTorch can be installed,
  run the script by hand on the directory Task 7's scenario exports, with
  `iterations` at 50, then run the import on the result, and report both.
  Where it cannot, report that as not run.
- Raise nothing in `test-budget.toml`.

Done in `7e48c2d`. The script was run end to end here on the fixture
database with PyTorch 2.16 on a CPU: export, 50 iterations of each
training, import, and the model read `Fresh`. A second check recomputed
the report in Python from the written files and got the import's numbers
exactly. What that leaves open:

- Neither the paper nor the reference repository could be reached, so every
  training value is from the spec and from memory, as named constants at
  the top of the script. Frame-to-frame terms are compared as rates
  (divided by `dt`); if the reference compares raw differences, those
  weights are far too strong.
- No GPU run, no real database, no timing of a real training.
- The script needs `torch`, `numpy` and `onnx` only, and counts only CUDA
  as a GPU. It needs one span of at least 20 frames.
- A run that dies part-way leaves the earlier files, and the import then
  names the missing one. There is no resume.

### Task 9: the feature, the flags and the cook warning

Crates: `concerto` (root), `concerto-foundation`, `.github/workflows/ci.yml`,
`AGENTS.md`. Depends on Task 7.

- Root `Cargo.toml`: the crate's `[workspace.dependencies]` entry, the
  optional dependency and the feature. `src/lib.rs`: the re-export and the
  plugin in `DefaultPlugins`, both under the feature.
- `deny.toml`: with the feature in place, run
  `cargo deny --all-features check bans advisories` and add a `skip` entry
  naming `tract-onnx` for each second version it reports; Task 1 expects
  `itertools`, `walkdir`, `bit-set` and `bit-vec`. CI's `cargo-deny-action`
  is reported to run with `--all-features` by default while the line in
  `AGENTS.md` does not, so the local line cannot see a feature that is off
  by default. Confirm that from the action's inputs, and if it holds, change
  the `AGENTS.md` line to `cargo deny --all-features check bans advisories`
  and say so in the report. If a duplicate or an advisory cannot be handled
  with `skip` or `cargo update -p`, report `BLOCKED`.
- Replace `CookArg` (`src/lib.rs`) with one parse of the three modes, cook,
  export and import, each with its directory, and the export's `--model`
  and `--force`. Without the feature the two training flags print
  `this game was built without concerto's learned-motion-matching feature`
  and exit 1. With it they build the headless `App` as `cook` does and call
  Task 7's functions.
- `CookReport` (`crates/foundation/src/assets/derived.rs`) gets `warnings`,
  a list of the new `CookWarning { address, message }`. `concerto::cook`,
  under the feature, adds one for each model that is not `Fresh`, and
  `report_cook` prints them after the `cooked N files` line.
- Tests: one new root test under the feature, in the existing `cook_tests`
  module: a graph holding the node loads live, and a cook of a project with
  a stale model succeeds with the warning in its report. The existing table
  for the cook flag gains rows for the two new flags. Root budget 3 to 4.
- Gate: add the four lines of the spec's "The gate" to `ci.yml`, each beside
  its Rapier counterpart, and to the done gate in `AGENTS.md`.
- Docs: `docs/asset-importing.md`, cook warnings under Cooking.

Done in `f927941`. What Tasks 10 to 12 use from it:

- A native game binary takes `--export-training <out> [--model <address>]
  [--force]` and `--import-training <dir>`. Both print their report's lines
  to stdout. The export exits 0 also when a model is `fresh` or `skipped`;
  the import exits 1 after printing every line when any model `failed`. A
  returned error, and a game built without the feature, print
  `error: <reason>` to stderr and exit 1.
- The cook's warnings come from `training::cook_warnings(server)` in the
  learned crate; the root only appends them to `CookReport::warnings`.
- `deny.toml` has four `skip` entries for `tract-onnx`, and the gate's deny
  line is `cargo deny --all-features check bans advisories`, which is what
  CI's action runs.
- The disk is nearly full. Builds from here on run with
  `CARGO_INCREMENTAL=0`, and `target/debug/incremental` and
  `target/wasm32-unknown-unknown/debug/incremental` can be deleted whenever
  space runs low.

### Task 10: `cargo concerto train`

Crate: `concerto-project`. Depends on Task 9 for the flag names only.

- Add `Command::Train` and its options, parsed as `parse_build` parses its
  own, and three steps beside the existing ones in `BuildStep`: the export,
  the training and the import. The training step lists the directories in
  `<out>` when it runs, since the plan is built before the export.
- An exit code of 3 from the script, or a `<python>` that cannot be started,
  prints the `pip install -r` advice; any other failure prints the script's
  output.
- Add `train` to `USAGE`.
- Tests: rows in
  `each_build_and_run_plans_its_cargo_cook_trunk_overlay_and_run_steps` for
  `train`, with and without `--model` and `--force`. No new test.
- Docs: `crates/project/README.md`.

Done in `f72c17b`. `cargo concerto train` prints `note: nothing to train:
the export left no model in <out>` and exits 0 when everything is fresh or
skipped, lists the `.gasset` files the import changed as `wrote <path>`, and
fails with an error naming the step otherwise. It was checked against a
stand-in game binary, not a real game built with the feature.

### Task 11: the editor crate

Crate: `concerto-lmm-editor` (new). Depends on Tasks 4
and 6.

- `install`: as the spec's "The editor", following
  `crates/motion-matching-editor/src/lib.rs` for `name_asset` and
  `crates/ragdoll-editor/src/tab.rs` for registering the asset's types.
- `LearnedMotionModelEditor::build` calls `InspectedAssetEditor { record }`
  with a record copied from `InspectedAsset::of::<LearnedMotionModel>()`
  whose `save` is replaced: it reads the trained part from the file at the
  address and saves the tab's definition with it.
- The Training block, its worker, `BackgroundWork` and Refresh, built from
  the lines in Shared names. The block and the tool call one function for
  their text.
- `learned_model_status`, added with `add_tool` and
  `McpTool::read_only(..).needs(Needs::Project)`.
- Tests: the spec's one MCP scenario. No widget test.
- Docs: the crate's README, and the tool in `crates/editor/README.md`.
- `test-budget.toml`: the crate's line.

Done in `9d22188`. The tab, the Training block with Refresh, the save that
keeps the file's trained part, and `learned_model_status` with the new
`wrong_kind` error. The MCP scenario runs only where a GPU adapter exists,
so it skips in CI like the editor's other MCP tests; it was run here on
lavapipe. The block's look in a running editor is not checked.

### Task 12: the benchmark and the remaining documents

Crates: `concerto-benches`, Markdown.

- One benchmark, `learned_motion_matching`: an update of the node for one
  character on networks of the reference sizes, generated at bench time
  with random weights by a small ONNX writer in the bench, or read from
  files written by a script beside it.
- Docs: `docs/testing.md` (the benchmark), `AGENTS.md` (`train` under
  Commands, Python and the script's packages under Prerequisites as needed
  for training only, a row for the crate's README in "Read when relevant"),
  `.agents/reference/architecture.md` and `docs/book/11-crate-map.md` (the
  two crates), `docs/book/07-animation.md` (the learned node).

Done in `7b86f5e` and `ac07ed8`. The benchmark, on networks of the
reference sizes with random weights and one character, on the 4-core
container this branch was built in: 0.18 ms for an update with no search and
0.38 ms for one that searches. The networks dominate, as batch-1
matrix-vector work limited by memory. That settles the spec's inference-cost
risk for a few characters and leaves it open for crowds (#1235).

The crates were renamed afterwards, at the owner's request, to
`concerto-lmm` (`crates/lmm`) and `concerto-lmm-editor` (`crates/lmm-editor`),
with the re-export `concerto::lmm`, in `df5d5b4`. The feature, the types and
the tool kept their names.

A node whose model goes missing after it has played keeps its last pose rather
than snapping to the rest pose, as the classic node does; the spec now says so.

## After the last task

Run the full done gate from `AGENTS.md`, including its four new lines, then
run `branch-reviewer` over the branch against the spec. List for the owner
the three steps of the spec's "What the owner checks", which need PyTorch,
hours of training and a display. #1232 tracks this plan and blocks the
follow-up issues #1233 to #1237; it is closed when the branch merges.
