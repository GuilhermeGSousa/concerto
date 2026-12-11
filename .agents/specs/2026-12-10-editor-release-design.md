# Shipping a game's editor to artists on Windows

Status: approved by the owner on 2026-12-10.

An artist edits a game's `content/` with that game's editor, `<game>-editor`,
which links the engine and the game's code into one executable. Today the only
way to get one is to install Rust and run `cargo run -p <game>-editor` from a
`concerto-dev/` checkout. Nothing records which engine commit a game builds
against, the project tool writes the engine's path as an absolute path on the
developer's machine, and a binary built on one machine opens a project path
that exists only there.

## Goal

Every game made with `cargo concerto` gets:

- a GitHub workflow that builds its editor for Windows and publishes it as a
  release on each code change;
- a daily job that moves the game to the latest engine commit, but only when
  the game still builds against it;
- a launcher that an artist double-clicks. It updates the game checkout,
  downloads the editor built for that commit, and opens the project.

The editor also reports which build it is, in its title, on the command line
and over MCP. Run without `--project` on a machine other than the one that
built it, it opens no project.

## Decisions taken with the owner

| Question | Decision |
|---|---|
| Where the build logic lives | In this repository: a composite action that builds, and two reusable workflows that call it. A game's own workflow files are short callers. |
| How a game pins its engine | An `engine-rev` file in the game repo holding a Concerto commit SHA. Local development is unchanged: `../concerto` stays whatever is checked out. |
| How the engine path is written | Relative to the manifest, e.g. `../concerto`, whenever one exists. This replaces today's absolute path for games outside the checkout. |
| How engine changes reach a game | A scheduled job in the game repo opens a bump PR. |
| How the bump proves the game builds | The job builds the editor against the new engine commit first, opens or updates the PR only if that build passes, and opens an issue with the error otherwise. A PR opened with `GITHUB_TOKEN` runs no workflows, so the build happens in the job itself. No secret is needed. |
| Bump frequency | Daily, plus a manual "Run workflow" button. |
| What the artist runs | `tools/editor.cmd`, which runs `tools/editor.ps1`. |
| Game repo visibility | Assume private. The launcher downloads with the GitHub CLI after a one-time `gh auth login`. The engine repo is public, so private games can call its workflows. |
| Where builds are stored | One GitHub Release per built commit, tagged `editor-<sha>`, keeping the newest 20. |
| Which ref games call the reusable workflows at | `@master`. The workflows and the action must keep building older engine commits a game is pinned to. |
| Which commands write the files | `cargo concerto editor` (and so `new`). `editor --update` rewrites them. |
| Content-only commits | Build nothing. A change to an asset that code names with `asset_id!` needs a manual run; the doc says so. |
| Version stamp | `concerto-editor` reads `CONCERTO_EDITOR_VERSION` at compile time and shows it in the title, on `--version`, and in the MCP `status` reply. |
| No `--project` and the built-in path missing | Open no project. |

## How Bevy, Unity and Unreal do it

Bevy has no editor and no distribution story; games ship their own binaries.
Unity and Unreal ship a prebuilt, game-independent editor. The game's code is
loaded into it as assemblies (Unity) or as modules (Unreal). Teams using
Unreal's source builds hand artists "precompiled binaries", which
UnrealGameSync syncs to the same changelist as the content. Concerto's editor
is compiled per game, so it is closest to Unreal's precompiled binaries, and
the launcher here plays UnrealGameSync's role: it keeps the code binary and
the content on the same revision.

## Project tool changes (`concerto-project`)

### Engine path

`new` and `editor` write every engine dependency path relative to the manifest
that holds it. Today that happens only for a project inside the checkout.
A `concerto-dev/<game>` gets `path = "../concerto"`. When no relative path
exists (another Windows drive), the tool writes the absolute path as today,
warns that CI cannot build it, and writes no release files. Plugin paths
already follow this rule. The project tool's README section "Engine
dependencies" changes to match.

### Release files

The tool writes these files when all of these hold:

- the engine is a checkout;
- the game's `Cargo.toml` is its own workspace root, not inside an enclosing
  workspace and not inside the engine checkout, because GitHub reads
  `.github/` only at a repository's root;
- the engine path is relative;
- `git -C <checkout> rev-parse HEAD` succeeds.

Otherwise the report says which condition failed and the files are skipped.
`editor --update` writes them once the conditions hold.

`editor` writes them all. `editor --update` rewrites them all except
`engine-rev`, which it only writes when missing; after that the bump job owns
it. If the command fails, it removes the release files it created in that run,
as it already removes `editor/`, so it can be run again.

- `engine-rev`: the checkout's `HEAD`. The report warns when the checkout has
  uncommitted changes, or when `HEAD` is not on its `origin/master`, because CI
  could not build that commit.
- `.github/workflows/editor.yml`: two jobs, both calling
  `game-editor.yml@master` with `editor-package` and `engine-path` filled in by
  the tool from the values it wrote in the manifests.
  - `check`: on `pull_request`, read-only, `release: false`.
  - `release`: on `push` and `workflow_dispatch`, with `contents: write` and
    `release: true`. It runs only when
    `github.ref == format('refs/heads/{0}', github.event.repository.default_branch)`,
    because the tool does not know whether the branch is `main` or `master`.

  Push and pull-request runs are limited to `src/**`, `editor/**`, `build.rs`,
  `Cargo.toml`, `Cargo.lock`, `engine-rev` and `.github/workflows/editor.yml`.
- `.github/workflows/engine-bump.yml`: daily at a fixed jittered minute and
  on manual runs, it calls `game-engine-bump.yml@master` with the same two
  inputs. It grants `contents: write`, `pull-requests: write` and
  `issues: write`.
- `tools/editor.cmd`: `powershell -NoProfile -ExecutionPolicy Bypass -File
  "%~dp0editor.ps1" %*`.
- `tools/editor.ps1`: the launcher, below.

YAML and PowerShell files carry no comments, per the code rules.

## Files in the engine repository

### `.github/actions/build-game-editor/action.yml`

A composite action, beside the existing `lfs-pull`. It builds a game's editor
for Windows. The two reusable workflows run it as a step.

Inputs: `editor-package`, `engine-path`, and `engine-rev`, which defaults to
the game's `engine-rev` file. Outputs: the zip's path and the build log's
path.

1. Check out the game with LFS, because its `build.rs` reads `content/`. The
   game goes at a path nested one directory per leading `..` of `engine-path`,
   so the engine path resolves inside the workspace.
2. Check out `GuilhermeGSousa/concerto` at `engine-rev`, at the resolved
   path, with submodules for Jolt and without LFS (the engine build reads no
   LFS file).
3. Set up stable Rust and `Swatinem/rust-cache` for the game's workspace.
4. Set `CONCERTO_EDITOR_VERSION` to `<game short sha>, engine <short rev>`.
5. Run `cargo build --release -p <editor-package>`, with `--locked` unless
   `engine-rev` was given as an input. Output goes to the log file. If
   `--locked` fails because the lockfile does not match, the step fails with:
   "Cargo.lock does not match engine `<rev>`: check out the engine at
   engine-rev, run `cargo metadata --format-version 1`, and commit
   Cargo.lock".
6. Zip the `.exe` into `<editor-package>-windows.zip`.

### `.github/workflows/game-editor.yml`

A reusable workflow on `windows-latest`. Its inputs are `editor-package`,
`engine-path` and `release` (default false).

It runs the action. If `release` is true, it then creates a release tagged
`editor-<full sha>`, marked prerelease and not latest, holding the zip. Finally
it deletes every `editor-*` release and its tag beyond the newest 20.

### `.github/workflows/game-engine-bump.yml`

A reusable workflow on `windows-latest`. Its inputs are `editor-package` and
`engine-path`.

1. Read engine `master`'s head with `git ls-remote`. Stop if any of these
   holds:
   - it equals `engine-rev`;
   - an open bump PR already targets it;
   - the open bump issue already reports it.
2. Run the action with `engine-rev` set to that head.
3. On success: write `engine-rev` and the `Cargo.lock` the build produced to
   branch `concerto/engine-bump`, reset from the default branch on each run.
   Then open the PR, or update it if one is open. The body links the engine
   commits between the two revisions (`compare/<old>...<new>`). If a bump issue
   is open, close it.
4. On failure: open the issue "The game does not build on engine `<short
   rev>`", or edit the open one, with the tail of the build log and the
   compare link. The issue names the head, which step 1 checks.

## The launcher

`tools/editor.ps1`, run from anywhere, works on the repository that holds it:

1. Check that `git`, `git lfs` and `gh` are installed, and that `gh` is logged
   in. Each failure names what to install or run (`gh auth login`) and exits.
2. Run `git pull --ff-only`, then `git lfs pull`. If the pull fails (local
   commits, or a branch that diverged), warn and go on with the current
   commit. The launcher never touches the artist's changes.
3. Find the build:
   1. Let `code` be `git rev-list -1 HEAD --` over the same paths `editor.yml`
      filters on: the newest commit that changed what the editor is built
      from.
   2. List `editor-*` releases once, with an explicit `--limit 100`.
   3. Walk `git rev-list HEAD` back to `code` and take the first commit that
      has a release. Commits above `code` change content only, and `code`
      itself is the build that matches.
   4. If none is found before `code`, say that the build for `code` is
      pending or failed, link the repository's Actions page, and exit.
4. Download that release's zip into
   `%LOCALAPPDATA%\Concerto\<owner>-<repo>\editor-<sha>\` unless it is
   already there, and delete all but the newest three cached builds.
5. Start the editor with `--project <repository root>`, passing on any
   arguments the launcher was given.

## Editor changes (`concerto-editor`)

- **Version.** `concerto-editor` reads `option_env!("CONCERTO_EDITOR_VERSION")`.
  When it is set:
  - the window title (`crates/editor/src/dock.rs:496`) is
    `Concerto — <version>`;
  - `--version` prints the version;
  - the MCP `status` reply gains a `build` line with it.

  Otherwise they show `dev`, and the title stays `Concerto`. The usage line
  gains `[--version]`. Rustc records the variable, so cargo rebuilds a checkout
  `concerto-editor` when it changes. For a game on the published crates, cargo
  may keep a cached build, so the stamp can be stale. No current game uses the
  published crates, and the release files are not written for one.
- **Project fallback.** `run` and `run_with` keep their signatures. The editor
  opens, in order:
  1. `--project`;
  2. the `project_root` it was given, if that directory exists;
  3. no project (`EditorPlugin.project: None`), leaving the editor's usual
     open-project flow to the person.

  A developer running `cargo run -p <game>-editor` sees no change.

## Tests

Per `docs/testing.md`, no new tests, and `test-budget.toml` is unchanged:

- `new_writes_a_buildable_project_that_names_its_engine_by_version_or_checkout_path`:
  - its assertion for a project outside the checkout changes from the
    absolute path to the relative one;
  - its fake checkout runs `git init` and commits once;
  - it gains assertions that the outside project gets `engine-rev`, both
    workflows (with the relative `engine-path` and `editor-package`) and both
    launcher files;
  - it gains assertions that the inside project and the published engine get
    none of them.
- `update_rewrites_only_the_editors_two_files_from_the_plugin_list_keeping_or_taking_its_engine`
  gains an assertion that `--update` rewrites the workflow and launcher files
  and keeps an edited `engine-rev`. It is renamed to match.
- The editor's version flag, stamp and fallback are command-line parsing,
  which `docs/testing.md` rules out testing. The workflows and the launcher
  have no automated tests. All of them are checked by the run below.

## Verification

The owner, or a session with push access to a throwaway private repository,
checks:

1. `cargo concerto new` a game beside a pushed engine checkout. Its manifest
   names `../concerto`. Push it: the editor workflow publishes `editor-<sha>`.
   Push again with no change: the build is cached and takes minutes, not a
   cold build. This checks that rust-cache keeps the engine and Jolt, which
   lie outside the game's workspace.
2. On Windows, clone it with Git and LFS, then run `tools\editor.cmd`. The
   editor opens the clone, its title shows both SHAs, and `--version` prints
   them.
3. Commit content only and push. No build runs, and the launcher still opens
   the same build. Push a code change and run the launcher before its build
   finishes: it says the build is pending.
4. Run the engine bump manually after an engine commit: a PR appears. Break
   the game against the engine and run it again: an issue appears. Run it a
   third time: nothing is built.
5. Run the exe directly from its download folder: it opens no project.

## Documentation

- `crates/project/README.md`:
  - relative engine paths;
  - the release files, their conditions, and when `editor --update` rewrites
    them.
- `crates/editor/README.md`: `--version`, the title, the `status` build line,
  and the project fallback.
- New `docs/shipping-the-editor.md`, with a row in the AGENTS.md "Read when
  relevant" table:
  - the artist's one-time setup: Git with LFS, GitHub CLI and `gh auth
    login`, clone, then `tools\editor.cmd`;
  - the owner's setup: enable Actions, and allow workflows to create PRs
    under Settings → Actions → General;
  - the `asset_id!` limitation;
  - how to fix the `Cargo.lock` mismatch.

## Costs and risks

- Windows runners count double against a private repo's Actions minutes. A
  cold build with Jolt is long, and each bump builds once in the job and again
  when merged. The path filters and the bump's stop conditions keep the rest
  free.
- Each build downloads the game's LFS content, which counts against the LFS
  bandwidth quota. If that bites, cache `.git/lfs` between runs.
- The action and the reusable workflows at `@master` must keep building any
  engine commit a game is still pinned to.
- A content-only commit that adds or re-imports an asset named by `asset_id!`
  leaves the released editor with an old id until someone runs the workflow by
  hand.
- Binaries are unsigned, so SmartScreen warns on first run.

## Out of scope

- macOS and Linux builds: a matrix later, once Windows works.
- A shipped standalone game binary for the artist (`cargo concerto build
  --cook --release`). Play inside the editor covers playtesting.
- Code signing.
