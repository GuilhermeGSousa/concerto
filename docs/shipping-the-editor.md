# Shipping a game's editor to artists

An artist edits a game's `content/` with that game's editor, `<game>-editor`,
which compiles the engine and the game's code into one executable. They do not
install Rust. GitHub builds the editor for Windows on each code change and
publishes it as a release, and a launcher in the game's repository updates the
artist's checkout, downloads the build made for it, and opens the project.

The pieces:

| Where | File | What it does |
|---|---|---|
| Game | `engine-rev` | The engine commit CI builds the game against, a full SHA on one line. |
| Game | `.github/workflows/editor.yml` | Builds the editor on each pull request that changes a path it builds on, listed under setting up a game; on each such push to the default branch and on a manual run, publishes it as release `editor-<sha>`. |
| Game | `.github/workflows/engine-bump.yml` | Daily at 03:17 UTC and on a manual run, moves `engine-rev` to the engine's latest `master` when the game still builds there. |
| Game | `tools/editor.cmd`, `tools/editor.ps1` | The launcher the artist double-clicks. |
| Engine | `.github/actions/build-game-editor` | The composite action that checks out the game and its engine and builds the editor. |
| Engine | `.github/workflows/game-editor.yml`, `game-engine-bump.yml` | The reusable workflows the game's two workflows call, at `@master`. |

`cargo concerto` writes the game's files; the project tool's
[README](../crates/project/README.md#release-files) lists them and when they
are written. Only Windows is built.

## Owner: setting up a game

1. Keep the engine checkout beside the game, as in `concerto-dev/`, so the
   manifests name it by a relative path such as `../concerto`. CI checks the
   engine out from `GuilhermeGSousa/concerto` at `engine-rev`, so the commit
   the checkout is on must be pushed to that repository's `master`.
2. Write the files: `cargo concerto new <dir> --engine ../concerto` for a new
   game, `cargo concerto editor <dir> --engine ../concerto` for a game with no
   editor, or `cargo concerto editor <dir> --update` for one that has it. Read
   the report:
   - a note that starts `skipped the release files` names the condition that
     failed: the engine is the published crate, the game is not its own
     workspace or sits inside the engine checkout, the engine path is
     absolute, the game's `Cargo.toml` does not name `concerto` by that
     relative path (the note quotes what it names and the `path` to give it;
     change it and run `cargo concerto editor <dir> --update` again), or the
     checkout is not a git repository;
   - a warning that `engine-rev` pins a commit with uncommitted changes, or
     one that is not on the checkout's `origin/master` (a checkout with no
     `origin` gets it too), means CI cannot build that commit. Push the engine
     commit, or check out one that is pushed, delete `engine-rev`, and run
     `cargo concerto editor <dir> --update` again.
3. Make sure the game has a `Cargo.lock`: CI builds with `--locked`, and
   `cargo concerto new` writes none, so the first push would fail with
   "cannot create the lock file … because --locked was passed". With the
   engine checkout at the commit in `engine-rev`, run
   `cargo metadata --format-version 1 > /dev/null` in the game's directory,
   which writes the lockfile without compiling.
4. Commit `engine-rev`, `.github/`, `tools/` and `Cargo.lock`, and push the
   game to its GitHub repository. The repository may be private: the engine
   repository is public, so a private game can call its workflows.
5. In the game repository's Settings → Actions → General:
   - under Actions permissions, allow actions and reusable workflows from
     other repositories, at least `GuilhermeGSousa/concerto`,
     `actions/checkout`, `dtolnay/rust-toolchain` and `Swatinem/rust-cache`;
   - under Workflow permissions, tick "Allow GitHub Actions to create and
     approve pull requests", which the engine bump needs to open its pull
     request.
6. Run the Editor workflow once from the Actions tab (Run workflow, on the
   default branch), or push a code change. When it finishes, the repository
   has a release `editor-<sha>` holding `<game>-editor-windows.zip`.
7. Give each artist read access to the repository.

Windows runners count double against a private repository's Actions minutes,
and a cold build, Jolt included, is long. The editor workflow runs only when
`src/**`, `editor/**`, `build.rs`, `Cargo.toml`, `Cargo.lock`, `engine-rev` or
the workflow itself changed, so content commits cost nothing. Each build
downloads the game's LFS content, which counts against the LFS bandwidth
quota. The workflow keeps the newest 20 `editor-*` releases and deletes the
rest with their tags.

## Artist: one-time setup

On Windows, in a terminal (Windows Terminal or PowerShell):

1. Install Git, which includes Git LFS, and the GitHub CLI:

   ```powershell
   winget install --id Git.Git -e
   winget install --id GitHub.cli -e
   ```

   Close the terminal and open a new one, so both are on `PATH`.
2. Turn on Git LFS for your user:

   ```powershell
   git lfs install
   ```

3. Log in to GitHub. Choose GitHub.com, HTTPS, and answer yes to
   authenticating Git with your GitHub credentials:

   ```powershell
   gh auth login
   ```

4. Clone the game, using the owner and name the developer gives you:

   ```powershell
   gh repo clone <owner>/<game>
   ```

5. Open the clone's `tools` folder in Explorer and double-click `editor.cmd`.
   Pin it to Start or make a desktop shortcut to it if you like.

From then on, double-clicking `tools\editor.cmd` is all there is. Windows may
warn the first time the editor starts, because it is not signed: choose More
info, then Run anyway.

## What the launcher does

`tools\editor.cmd` runs `tools\editor.ps1` with PowerShell, passing on its
arguments, and works on the repository that holds it:

1. It checks that `git`, Git LFS and `gh` are installed and that `gh` is logged
   in, and each failure says what to install or run.
2. It runs `git pull --ff-only`, then `git lfs pull`. If either fails, because
   the artist has local commits, the branch diverged or the network is down,
   it warns in yellow and goes on with the commit that is checked out. It never
   touches the artist's changes.
3. It finds the newest commit that changed a path the editor workflow builds
   on, the code commit, and walks back from `HEAD` to it, taking the first
   commit with an `editor-<sha>` release. Commits above the code commit change
   content only, so the code commit's own build matches them. It never walks
   past the code commit to an older build, which would not match the code. If
   no release is found, it says the build for the code commit is pending or
   failed and links the repository's Editor workflow runs.
4. It downloads the release's zip into
   `%LOCALAPPDATA%\Concerto\<owner>-<repo>\editor-<sha>\` unless it is already
   there, and deletes all but the three most recently used builds in that
   folder.
5. It starts the editor with `--project` set to the repository's root. The
   window stays open after the editor exits until Enter is pressed, so a
   message can be read.

The window title reads `Concerto — <game sha>, engine <engine sha>`, and
`--version` prints the same: quote it when reporting a problem. The MCP
`status` reply has the same `build:` line. The executable in the cache started
on its own opens no project, because the project path built into it exists
only on the CI runner; start it through the launcher.

## Owner: keeping the game on a recent engine

The Engine bump workflow reads the head of the engine's `master` and stops when
the game already pins it, an open bump pull request already moves to it, or the
open bump issue already reports it. Otherwise it builds the editor against that
head:

- If the build passes, it writes `engine-rev` and the `Cargo.lock` the build
  produced to branch `concerto/engine-bump`, reset from the default branch, and
  opens or updates the pull request "Move to engine <short sha>", whose body links
  the engine changes. When the push to an open bump pull request's branch is
  refused, it closes that pull request with a comment, pushes the branch
  afresh and opens a new one. It closes an open bump issue. The pull request shows no
  checks, because GitHub runs no workflow for a pull request that the
  workflow's token opened; the bump's own build is the check. If a branch rule
  requires the Editor check, merge it with the rule bypassed. Merging it
  pushes to the default branch, which builds and releases the editor.
- If the build fails, it opens the issue "The game does not build on engine
  `<short sha>`", or updates the open one, with the engine changes and the tail of
  the build log. The run stays green: the issue is the report. A red run means
  the job itself failed, for example because `engine-rev` is missing.

It runs only on the default branch; started by hand on another branch, it
notes that and does nothing. To fix a game that does not build on the new
engine, check the engine out at that commit beside the game, fix the game,
delete `engine-rev`, run `cargo concerto editor <dir> --update` to pin the
checkout's `HEAD`, and commit the fix with `engine-rev` and `Cargo.lock`. Close
the bump issue by hand; the job closes it only when a bump of its own passes. A
bump pull request that conflicts with the default branch can be closed: the
next run that finds a new engine head opens a fresh one, and a manual run does
it at once.

## `asset_id!` and content-only commits

`asset_id!` reads an asset's id from its `.gasset` header when the game's code
compiles, so the editor executable holds the ids its code names as they were
at the last build. A commit that changes only `content/` builds nothing, and
the launcher keeps using the build of the last code commit. When such a commit
adds or re-imports an asset that code names with `asset_id!`, that build holds
an old id, or none. Run the Editor workflow by hand on the default branch
after pushing it: the release it makes is for the content commit, and the
launcher takes it, since it is the first build walking back from `HEAD`.
Committing the asset with the code that names it avoids the problem.

## When the build says `Cargo.lock does not match engine`

The Editor workflow builds with `--locked` against `engine-rev`, and fails with
"Cargo.lock does not match engine `<sha>`" when the committed `Cargo.lock` was
resolved against another engine commit, usually because the local `../concerto`
was on a different commit when cargo last wrote it. Resolve the lockfile
against the pinned engine and commit it:

```sh
cd ../concerto
git fetch origin
git checkout "$(cat ../<game>/engine-rev)"
cd ../<game>
cargo metadata --format-version 1 > /dev/null
git add Cargo.lock
git commit -m "Resolve Cargo.lock against engine-rev"
git push
cd ../concerto && git checkout master
```

`cargo metadata` resolves and rewrites the lockfile without compiling. If the
game is meant to move to the local engine's commit instead, pin that commit
once it is pushed: delete `engine-rev`, run `cargo concerto editor <dir>
--update`, and commit `engine-rev` with `Cargo.lock`.
