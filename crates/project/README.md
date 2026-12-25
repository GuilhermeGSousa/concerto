# cargo concerto

The project tool. It creates Concerto game projects, adds the editor crate to
an existing game, builds or runs a game with its derived data cooked, and
trains a game's learned motion model. It is a Cargo subcommand, a binary named
`cargo-concerto`.

```sh
cargo install --path crates/project
cargo concerto new <dir> [--engine <path>]
cargo concerto editor <dir> [--engine <path>]
cargo concerto editor <dir> --update [--engine <path>]
cargo concerto build [<dir>] [--cook] [--release] [--target wasm32-unknown-unknown] [--public-url <url>] [--dist <dir>]
cargo concerto run [<dir>] [--cook] [--release] [-- <game args>]
cargo concerto train <settings.toml> [--release] [--python <exe>]
```

## `new`

Creates `<dir>` and a game in it, then does what `editor` does. It refuses a
directory that exists and is not empty. The package is named after the
directory; a name Cargo would reject (anything but letters, digits, `-` and
`_`, a leading digit, a Rust keyword, `test`, or a Cargo build directory name:
`build`, `deps`, `examples`, `incremental`) is refused, and so is the name of an
engine crate the project depends on (`concerto`, `concerto-editor`,
`concerto-asset-build`, `concerto-animation-editor`, `concerto-texture-editor`).

It writes:

- `Cargo.toml`: the game package, with a `[lib]` of the default crate type, a
  `[[bin]]` named after the package, and a `[package.metadata.concerto.editor]`
  table listing `concerto-animation-editor` and `concerto-texture-editor`, so
  the project's editor has the clip editor and the texture tab and calls
  `run_with`; see Editor plugins.
- `src/lib.rs`: the recipe, `pub fn game(app: &mut App)`, which registers
  `DefaultPlugins`.
- `src/main.rs`: `concerto::run(<crate>::game, concerto::content_registry!())`.
  `content_registry!()` embeds the asset registry and the project root, and a
  native game keeps derived data in `<project>/derived-cache/`.
- `build.rs`: tracks `content/`, writes the asset registry the binary embeds,
  and copies `content/` next to the binary.
- `content/.gitkeep`, so `content/` exists.
- `index.html` and `Trunk.toml`, so `trunk serve` runs the game in a browser.
- `.gitignore`: `/target`, `/dist`, `content/.registry.toml`, so a registry
  file from an older engine is never committed, and `derived-cache/`, the
  local cache of derived data.

There is no scene and no startup scene.

## `editor`

Adds `<dir>/editor/`, a crate named `<game>-editor` that depends on the game
and on `concerto-editor`. Its `main` is one call:

```rust
fn main() {
    concerto_editor::run(my_game::game, concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
}
```

So the editor opens its own game's project by default; `--project <dir>`
overrides that. A binary moved to a machine where that built-in path does not
exist opens no project. `editor` requires `<dir>/Cargo.toml` and `<dir>/src/lib.rs`,
refuses if `<dir>/editor` exists, and says that it assumes the recipe is
`<crate>::game`. Run the editor with `cargo run -p <game>-editor`. A game that
lists editor plugins gets a `run_with` call instead; see Editor plugins. The
editor crate has a `tracy` feature that turns on `concerto-editor/tracy`; see
[profiling.md](../../docs/profiling.md).

`editor` also writes `<dir>/.mcp.json` when the game has none. It registers the
editor with Claude Code as the `concerto` MCP server, so a Claude Code session
started in the game's directory can drive that game's editor:

```json
{
  "mcpServers": {
    "concerto": {
      "command": "cargo",
      "args": ["run", "-q", "-p", "my-game-editor", "--", "--mcp"]
    }
  }
}
```

The entry compiles the editor before it starts, which can outlast the client's
connect timeout, so build it once first with `cargo build -p <game>-editor`. An
existing `.mcp.json` is never changed; a game that has one adds the entry
itself.

`editor` also writes the release files when the game qualifies for them; see
Release files.

If `editor` fails after writing `editor/`, it removes that directory and the
release files and `.mcp.json` it created in that run, with any directory that leaves empty,
such as `.github/`, so the command can be run again once the cause is fixed. If
`new` fails after writing, for example because the enclosing workspace's
`members` is not an array, it removes the project directory it created, or
empties the one it was given.

## Editor plugins

A game names the crates that extend its editor in its own `Cargo.toml`. They
are data there, so the game gains no dependency on them:

```toml
[package.metadata.concerto.editor]
plugins = [{ package = "concerto-motion-matching-editor", install = "concerto_motion_matching_editor::install" }]
```

`editor` writes each package into `editor/Cargo.toml` and calls `run_with`
instead of `run`:

```rust
fn main() {
    concerto_editor::run_with(
        my_game::game,
        concat!(env!("CARGO_MANIFEST_DIR"), "/.."),
        &[concerto_motion_matching_editor::install],
    );
}
```

With no list, or an empty one, the generated files are as above.

`new` writes two entries, the clip editor and the texture tab, and a project
that doesn't want one removes it and runs `editor --update`:

```toml
[package.metadata.concerto.editor]
plugins = [
    { package = "concerto-animation-editor", install = "concerto_animation_editor::install" },
    { package = "concerto-texture-editor", install = "concerto_texture_editor::install" },
]
```

`editor` adds nothing to a game's list, so a game without an entry has no clip
tab, or no texture tab, until it adds the entry and runs `editor --update`.

An entry has these keys, and no others:

- `package`: the Cargo package. It cannot be the game or `concerto-editor`, and
  it appears once.
- `install`: the `fn(&mut App)` to call, as a Rust path of at least two
  segments.
- `version`, `path`: where the package comes from. A `path` is relative to the
  game's `Cargo.toml`, and is rewritten for `editor/Cargo.toml`.

A package named `concerto-<dir>` with neither `version` nor `path` is the engine
crate `crates/<dir>`, and resolves as `concerto-editor` does; see Engine
dependencies. Any other package must give `version` or `path`.

## `editor --update`

Rewrites `editor/Cargo.toml` and `editor/src/main.rs` from the game's list, and
the release files when the game qualifies for them, and nothing else, so run it
after changing the list. Anything written by hand in those files is lost, except
in `engine-rev` and `.mcp.json`, which it writes only when they are missing; see
Release files. A game made before `.mcp.json` was generated gets one this way.
It refuses a missing `editor/`.

Its engine is the one `editor/Cargo.toml` already names, so it never swaps a
path dependency for the published crate; `--engine` replaces it. It refuses an
`editor/Cargo.toml` it can't read an engine from, unless `--engine` is given:
one with no `concerto-editor`, one that inherits it from the workspace, one that
takes it from a git repository or another registry, or one whose path doesn't
end in `crates/editor`.

`editor` and `editor --update` validate the whole list before writing anything.
A malformed entry is quoted in the error.

## Release files

`editor`, and so `new`, writes the files that let GitHub build the game's
editor for Windows and keep the game on a recent engine:

- `engine-rev`: the engine checkout's `HEAD`, a full commit SHA on one line.
  It is the engine commit CI builds the game against.
- `.github/workflows/editor.yml`: builds the editor on each pull request, and
  on each push to the default branch, and on a manual run, publishes it as a
  release tagged `editor-<sha>`. Pushes and pull requests run it only when
  `src/**`, `editor/**`, `build.rs`, `Cargo.toml`, `Cargo.lock`, `engine-rev`
  or the workflow itself changed. It calls the reusable workflow
  `GuilhermeGSousa/concerto/.github/workflows/game-editor.yml@master`.
- `.github/workflows/engine-bump.yml`: daily at 03:17 UTC, and on a manual
  run, calls `GuilhermeGSousa/concerto/.github/workflows/game-engine-bump.yml@master`,
  which opens a pull request moving `engine-rev` to the engine's latest
  `master` when the game still builds against it.
- `tools/editor.cmd` and `tools/editor.ps1`: the launcher an artist
  double-clicks on Windows. It checks that `git`, Git LFS and `gh` are
  installed and that `gh` is logged in, runs `git pull --ff-only` and
  `git lfs pull` (warning and going on when the pull fails), and finds the
  newest `editor-<sha>` release between `HEAD` and the last commit that changed
  the paths `editor.yml` builds on. It downloads that release's
  `<game>-editor-windows.zip` into
  `%LOCALAPPDATA%\Concerto\<owner>-<repo>\editor-<sha>\`, keeps the three most
  recently used builds there, and starts the editor with `--project` set to
  the repository root, passing on its own arguments. When no such release
  exists, it says the build is pending or failed and links the workflow's
  Actions page. `editor.cmd` has CRLF line endings.

Both workflows pass `editor-package`, the `<game>-editor` package, and
`engine-path`, the engine checkout's path relative to the game's directory, as
the manifests name it.

The files are written only when all of these hold, and otherwise the report
has a note naming the first that does not:

1. the engine is a checkout, not the published crate;
2. the game's `Cargo.toml` is its own workspace root, and the game is not
   inside the engine checkout, because GitHub reads `.github/` only at a
   repository's root;
3. the engine path is relative; see Engine dependencies;
4. the game's `Cargo.toml` names its `concerto` dependency by that path, as
   `new` writes it, so CI builds the game against the checkout it puts there.
   A game that names the engine by version or by absolute path gets a note
   quoting its dependency and the `path` to give it; `editor --update` never
   rewrites the game's `Cargo.toml`;
5. `git -C <checkout> rev-parse HEAD` succeeds.

When it writes `engine-rev`, the tool warns if the checkout has uncommitted
changes, or if `HEAD` is not on its `origin/master`, which a checkout with no
`origin` never is: CI could not build that commit.

`editor --update` rewrites the two workflows and the launcher, and writes
`engine-rev` only when it is missing: after that, the engine bump job owns it.
A game that did not qualify gets the files from `editor --update` once it does.

## `build`

Builds the game in `<dir>`, `.` by default. Without `--cook` it is a plain
build: `cargo build` of the game's binary natively, or `trunk build` with
`--target wasm32-unknown-unknown`. With `--cook` it also cooks the game's
derived data and stages the cooked files over the build, so the game applies
each derived blob at load instead of deriving it.

The package is the `[package] name` in `<dir>/Cargo.toml`, and the binary is
the bin target of the same name. The target directory is the one
`cargo metadata` reports. The `cargo` it runs is `$CARGO` when set, so under
`cargo concerto` it is the toolchain that ran the command.

The steps, each run only when the options call for it:

1. Cargo: `cargo build --manifest-path <dir>/Cargo.toml -p <pkg> --bin <pkg>`,
   with `--release` when given. Diagnostics stream as usual; the executable is
   the one cargo reports for that bin. A web cook builds this native binary
   too, in the same profile, because the cook runs natively.
2. Cook: runs `<exe> --cook <target>/cooked/<pkg>`. Every game that calls
   `concerto::run` accepts `--cook <out>`: it builds the game's `App` with no
   window and no GPU and writes each derived asset to `<out>/<address>`, its
   committed file plus the derived blob, and each file that holds uncooked
   data without it, then prints `cooked <n> files`. A derive that fails fails the build,
   naming the asset. The cook refuses an `<out>` that is not empty and was not
   written by an earlier cook, which leaves a `.concerto-cook` file in it.
3. Trunk: `trunk build` in `<dir>`, with `--release` and `--public-url <url>`
   when given, and always `--dist <dist>`. `<dist>` is `--dist` resolved
   against the working directory, or `<dir>/dist`. `trunk` must be on `PATH`;
   install it with `cargo install trunk`. A web build checks for it before
   any step runs, so a missing `trunk` fails at once rather than after the
   native build and cook.
4. Overlay: copies each cooked file over the file at the same relative path,
   in `<exe dir>/<exe stem>-content/` natively, beside the executable cargo
   reported, so a `build.target` in cargo's config is followed, and in
   `<dist>` for the web. Only files the build already has are replaced; a
   cooked asset the build doesn't ship, such as one the web build's
   `index.html` doesn't copy, is skipped and listed as a note.

A step that fails stops the build and names its command line and exit status.
The report lists each cooked file as written and each replaced file as edited.

The staged files only exist in a build directory or dist the command just
built. A later plain `cargo build` that changed `content/` reruns `build.rs`,
which copies the raw content back over the cooked files, and the game derives at
load again; one that changed nothing leaves the cooked files, which match the
content. A load applies a cooked blob without checking its key, so a change to
derive code that doesn't raise `DERIVED_VERSION` is not caught: cook again after
one.

## `run`

Does what a native `build` does with the same `<dir>`, `--cook` and
`--release`, then runs the executable cargo reported and waits for it to exit.
Everything after `--` is passed to the game, so
`cargo concerto run ../tech-demo --cook -- --sanatorium` builds, cooks and
stages the tech demo, then opens the sanatorium. The game runs in the working
directory the command was run from, and finds its content beside its executable
as a plain run does. A game that exits with a failure fails the command.
`--target`, `--public-url` and `--dist` are refused: `run` is native only.

## `train`

Trains the learned motion model a settings file asks for, and writes it with its
networks into the game's `content/`. The file names the model and the database
it is trained from; see
[the settings file](../lmm/README.md#the-settings-file). Keep it with the game,
outside `content/`:

```sh
cargo concerto train ../my-game/training/hero.toml --release
```

The game is the nearest directory above the file that holds a `Cargo.toml`. It
must be built with concerto's `learned-motion-matching` feature. The training
directory `<out>` is `<target>/training/<pkg>/<name of the settings file>`, in
the target directory `cargo metadata` reports, so trainings of settings
files with other names are left alone, and two files of the same name in
different directories share one. The steps:

1. Cargo: the native build of `build`, with `--release` when given.
2. Export: runs `<exe> --export-training <out> --settings <settings.toml>`,
   which empties `<out>` and writes what the script reads.
3. Training: runs `<python> <out>/train.py <out>`. `<python>` is `python3`, or
   the interpreter `--python` names, such as a virtual environment's
   `.venv/bin/python`. The script's output shows as it runs.
4. Import: runs `<exe> --import-training <out>`, which writes the three
   networks and the model.

It always trains, whether or not the model exists. A model or network already at
its address is replaced and keeps its id. The game prints the lines of the
export and the import itself. The report lists, as written, each `.gasset` under
`content/` whose bytes the import changed.

A failing step stops the command:

- A failing export or import fails with an error naming the step and its
  command line. The game has already printed its own `error:` line, such as
  the one a game built without the feature prints.
- A failing command prints no report, so an import that fails after it
  rewrote some of the `.gasset` files ends its error with
  `the import still rewrote: <path>, <path>`, naming each file whose bytes
  changed.
- An interpreter that cannot be started, and a script that exits with 3
  because Python lacks one of its packages, fail with the advice to run
  `pip install -r <out>/requirements.txt`, naming the interpreter tried.
- Any other failure of the script fails the command, and the error names
  `<out>`; the script's own output above says why. Nothing is imported.

`--engine`, `--cook`, `--target`, `--public-url` and `--dist` are refused.

### Training on another machine

The game's two flags can be run by hand, so the script can run on a machine
with a GPU:

```sh
cargo build -p <pkg> --bin <pkg>
target/debug/<pkg> --export-training <out> --settings <settings.toml>
pip install -r <out>/requirements.txt
python3 <out>/train.py <out>
target/debug/<pkg> --import-training <out>
```

The binary reads the project at the path built into it, so the export and the
import run on the machine that built it. Copy `<out>` to the other machine,
install the packages and run the script there, copy `<out>` back, and run the
import.

## Engine dependencies

`new` and `editor` take the checkout from the `CONCERTO_ENGINE` environment
variable when `--engine` is absent, so `export CONCERTO_ENGINE=~/concerto`
points every project they create at that checkout. `--engine` wins over it, and
`editor --update` ignores it, keeping the engine `editor/Cargo.toml` names.

Without `--engine` or `CONCERTO_ENGINE`, each engine dependency is the tool's
own version:

```toml
concerto = "0.1.0"
```

That form builds only against a release on crates.io that contains this work,
and the published 0.1.0 does not, so the tool warns when neither names a
checkout.

With `--engine <path>` or `CONCERTO_ENGINE`, a Concerto checkout resolved against the working
directory, each dependency also names its own crate in that checkout: `.` for
`concerto`, `crates/asset-build` for `concerto-asset-build`, `crates/editor` for
`concerto-editor`, and `crates/<dir>` for a plugin package `concerto-<dir>`.

```toml
concerto = { version = "0.1.0", path = "../.." }
```

The path is relative to the manifest it is written into, so a game at
`concerto-dev/<game>` beside a checkout at `concerto-dev/concerto` names
`../concerto`. It is absolute only when no relative path exists, which on
Windows means the game and the checkout are on different drives; the tool then
warns that CI cannot build the game. Cargo uses the path to build and the
version to publish.

## Workspace edits

The tool makes the crates it creates members of the workspace they belong to,
editing that manifest with `toml_edit` so its formatting and comments are kept,
and lists every manifest it edited. Those manifests are the only files it
writes that it did not create.

- The workspace is the game's own `Cargo.toml` if it has a `[workspace]`
  table, and otherwise the first `Cargo.toml` with one found walking up from
  the game's parent directory.
- A member pattern that already matches a crate leaves it alone.
- If a member glob of the form `P/*` covers the game, the editor crate is added
  as `P/*/editor`, such as `"examples/*/editor"`. Otherwise
  the crate's own path is added.
- A game under the workspace's `exclude`, or under no workspace, is its own
  workspace: `editor` appends `[workspace] members = [".", "editor"]` to the
  game's `Cargo.toml`, and `new` writes that table into the manifest it
  creates, with a `dev` profile at `opt-level = 1` that builds every
  dependency, the engine included, at `opt-level = 3`.
