# crowd

A crowd of [GPU skeletons](../../crates/lmm-gpu/README.md) wandering a plain:
as many animated characters on screen as the machine draws in a frame.

Nothing in it is captured or authored by hand. The character, its motion and
the model that plays the motion are all made by this example's code; see
[What is procedural](#what-is-procedural).

```sh
cargo run -p crowd --release
cargo run -p crowd --release -- --characters 5000
```

`--characters` is the size of the crowd, 1,000 without it and 65,535 at most,
which is the most characters one model animates; see "How many" in the
[GPU skeletons README](../../crates/lmm-gpu/README.md#how-many).

## What is on screen

Mannequins in four colours stand, walk and run on a disc of ground under a
sky, with a camera that circles them slowly from above. Each one holds a
speed and a heading for three to seven seconds and then picks another: a
quarter stand, half walk and a quarter run. One that leaves the disc is turned
back to its centre. The disc has 4 m² a character, so its radius grows with
the square root of the count, and the camera backs away with it.

The panel in the top left corner shows:

- how many characters there are, and how many are `Playing`, which is their
  [`GpuSkeletonStatus`](../../crates/lmm-gpu/README.md#the-status);
- the time a frame took, averaged over the last second of wall time, and the
  frames a second that makes;
- the key.

Where the adapter has no GPU skinning, as in a browser on WebGL2, every
character stands in its bind pose and slides along the ground, and the panel
says so in a fourth line. The characters still count as `Playing`: the status
says a character is fit to play, not that this adapter animates it.

## Keys

| Key | What it does |
|---|---|
| Up arrow | Doubles the crowd |

No key makes the crowd smaller. A model's compute passes run over the most
characters it has ever had (#1252), so the frame time would not come down and
the numbers on screen would mislead. For a smaller crowd, start again with a
smaller `--characters`.

A crowd is spawned over six frames, the first one and each doubling alike. A
character searches for the first time on the frame after it starts and every
tenth of a second from then on, and a frame where a character searches runs
one more network for it. Six frames are a tenth of a second at 60 frames a
second, so the searches of the crowd are spread over the frames and no frame
pays for all of them.

## The largest crowd a machine holds

Start at the default and press the up arrow until the frame time passes what
you allow a frame, 16.7 ms for 60 frames a second. The crowd before that is
about the largest; start again with `--characters` to try sizes between the
two.

The frame time is the whole frame's: the kinematic simulation and the upload
of each character on the CPU, the compute passes, one instanced draw a
colour in the camera, and one draw of the whole crowd in each of the two
shadow cascades. `cargo bench -p concerto-benches --features run --bench gpu_crowd`
times a crowd with no window, as [docs/testing.md](../../docs/testing.md)
says.

The model's rate is 30, so a frame of up to 1/30 s steps every character
once. A longer frame steps them twice or more, up to eight times, so past
33 ms the frame time grows faster than the crowd.

The engine's warnings are printed: a character that is refused, a crowd with
no room left, an adapter with no GPU skinning. `RUST_LOG` changes what is
printed, as for any program that logs through `env_logger`.

## Capturing without a window

```sh
cargo run -p crowd --release -- --capture <dir> --characters 200 --frames 600 --every 1
```

`--capture <dir>` runs the same demo with no window, at a fixed sixtieth of a
second a frame, and writes pictures of it into `<dir>`, which it creates.

| Flag | Meaning | Default |
|---|---|---|
| `--frames K` | how many frames to run | 120 |
| `--every E` | writes frame `E`, `2E` and so on, and the last one; without it, only the last | none |
| `--size WxH` | the size of the pictures | `640x360` |

A picture is `frame_<number>.png`, with the number in five digits, and holds
what the window would show, the panel included. The panel's frame time is
wall time here too, so on a software driver it reads far above a sixtieth of
a second while the characters still move a sixtieth of a second a frame. When
it ends, the capture prints the counts and the seconds a frame took.

It needs a GPU adapter and no display. Mesa's software Vulkan driver,
lavapipe, is one: it draws a few hundred characters in a tenth of a second a
frame. A sequence written with `--every 1` is what a clip is made from, for
example with `ffmpeg -framerate 60 -i <dir>/frame_%05d.png crowd.mp4`.

## The model

`model/` holds the trained model: `decompressor.onnx`, `stepper.onnx` and
`projector.onnx`, and `model.toml` with the model's rate, how its trajectory
is sampled, the normalisation of its features and the state a character
starts from. The model's feature channels are not in the file: they are the
engine's `reference_channels()`, so a change to that function means training
again. The build embeds the four
files, and the demo builds its
[`LearnedMotionModel`](../../crates/lmm/README.md#the-model) from them when it
starts. Without `model/` the example still builds, and running it says how to
make the model.

```sh
cargo run -p crowd --release -- --train <work dir>
```

`--train <work dir>` makes the model again, with the engine's training as
[crates/lmm/README.md](../../crates/lmm/README.md#training) describes it:

1. It writes the mannequin's skeleton, the clips below and a `MotionDatabase`
   of them into `<work dir>/content`, with a settings file beside it.
2. `export_training` writes the training data into `<work dir>/training`.
3. `train.py` trains the three networks there. It needs Python 3 with `torch`,
   `numpy` and `onnx`; `pip install -r <work dir>/training/requirements.txt`
   installs them.
4. `import_training` checks and measures the networks, writes the model into
   `<work dir>/content/learned`, and prints its report.
5. The three ONNX files and the model's numbers are copied into `model/`.

| Flag | Meaning | Default |
|---|---|---|
| `--iterations N` | the steps of each of the three trainings | 13,000 |
| `--python <exe>` | the Python to run `train.py` with | `python3` |

`<work dir>` is a scratch directory: keep it out of the repository. Build
again after training, so the new files are embedded.

The committed model was trained with the default, which took nine minutes on
four CPU cores and ended with these losses and this report:

```
decompressor final loss 0.56036 (local 0.18818, character 0.12258, local rate 0.15063, character rate 0.08812, latent 0.01085)
stepper final loss 0.22980 (features 0.06188, latent 0.04247, features rate 0.05630, latent rate 0.06914)
projector final loss 0.18587 (features 0.08145, latent 0.07873, distance 0.02568)
trained content/learned/crowd.gasset
  Pose error: mean 0.5 cm · p99 1.6 cm · max 3.1 cm at LeftHand
  Step drift after 0.2 s: mean 0.19 · max 1.69
  Projection error: mean 0.36 · max 2.13
```

That is a short training: the script's own default is 500,000 iterations, and
its learning rate has barely fallen after 13,000. On a machine with a CUDA GPU
or more patience, train longer for cleaner motion.

## What is procedural

- **The mannequin** (`src/mannequin.rs`): a skeleton of 19 bones, 1.78 m
  tall, facing `+Z`, and a mesh of one box a bone, each vertex weighted to its
  bone alone. It has 228 triangles. Four materials give the crowd its
  colours, so the camera draws the crowd in four instanced draws, and a
  shadow cascade in one.
- **The motion** (`src/gait.rs`): ten clips, 152.5 s in all, keyed 30 times a
  second. Each is made from a list of orders, a speed and a turning rate held
  for some seconds, covering standing, steady walks and runs, a sweep of
  speed from 0 to 4 m/s and back, circles, quarter turns, and starts and
  stops, straight and turning. The orders go through the same springs a
  [`KinematicSimulation`](../../crates/motion-matching/README.md#kinematic-characters)
  moves a character with, so the paths in the data are the paths the crowd's
  characters take. A foot is planted where the body will pass over it, rolls
  from heel to toe while it stands, and swings to its next print; the legs
  reach their feet through the engine's two-bone IK, and the hips ride as
  high as both legs allow.
- **The model**: trained from those clips, as above.

The database has a rate of 30, so the model has too. At 60 frames a second a
character then takes one step of the Stepper a frame; a model of rate 60
would take two on every frame a hair longer than a sixtieth of a second.

It is a crude gait, there to give the crowd something to play. A game's crowd
plays a model trained from its own motion data.
