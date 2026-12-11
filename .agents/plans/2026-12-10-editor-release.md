# Plan: shipping a game's editor to artists on Windows

Spec: `.agents/specs/2026-12-10-editor-release-design.md` (approved 2026-12-10).
Read the spec before any task; this plan says how the work is split and fixes
the names the tasks share. It does not repeat the spec's behaviour.

Branch: `ccr-c9bcc179-rk2i2h`. Each task commits on it and does not push.

## Shared names

Tasks 2 to 4 must agree on these exactly.

Engine repository, referenced from games by full path, because a step or job
inside a game's workflow resolves `./` against the game's repository:

- Composite action `GuilhermeGSousa/concerto/.github/actions/build-game-editor@master`.
  - Inputs: `editor-package` (required), `engine-path` (required) and
    `engine-rev` (optional, default empty, meaning "read `engine-rev`").
  - Outputs: `zip` (path to `<editor-package>-windows.zip`) and `log` (path to
    the build log).
- Reusable workflow `GuilhermeGSousa/concerto/.github/workflows/game-editor.yml@master`.
  - Inputs: `editor-package` (string, required), `engine-path` (string,
    required) and `release` (boolean, default `false`).
- Reusable workflow `GuilhermeGSousa/concerto/.github/workflows/game-engine-bump.yml@master`.
  - Inputs: `editor-package` and `engine-path` (strings, required).
- Release tag `editor-<full sha>`, asset `<editor-package>-windows.zip`.
- Bump branch `concerto/engine-bump`. The bump issue's title starts with
  `The game does not build on engine `.

Game repository, written by `cargo concerto`:

- `engine-rev`: one line, a full 40-character SHA, then a newline.
- `.github/workflows/editor.yml` and `.github/workflows/engine-bump.yml`.
- `tools/editor.cmd` and `tools/editor.ps1`.
- The template variables are `{{editor_package}}` (`<game>-editor`) and
  `{{engine_path}}` (the relative path from the game directory to the engine
  checkout's root, slashed, e.g. `../concerto`). `render` in
  `crates/project/src/lib.rs` replaces only `{{key}}` for known keys. Write
  GitHub expressions with inner spaces, `${{ github.ref }}`, so they never
  match a key.
- The templates live in `crates/project/templates/release/`, as
  `editor.yml`, `engine-bump.yml`, `editor.cmd` and `editor.ps1`.

`CONCERTO_EDITOR_VERSION` is the environment variable the action sets and
`concerto-editor` reads.

## Tasks

### Task 1: write engine dependency paths relative to the manifest

Crate: `concerto-project`.

- In `dependency` (`crates/project/src/lib.rs`, the free function near
  `fn relative`), write `relative(manifest_dir, &target)` whenever the two
  paths share a root. Fall back to the absolute `slashed(&target)` only when
  they do not, which on Windows means another drive. Plugin dependencies go
  through the same function; check that they follow.
- When the fallback is taken, add a report warning saying the engine path is
  absolute and CI cannot build the game.
- Test: in
  `new_writes_a_buildable_project_that_names_its_engine_by_version_or_checkout_path`,
  change the assertions for the project outside the checkout from the
  absolute path to the relative one (`../…` as computed from that project's
  manifest and its `editor/` manifest). The absolute fallback cannot be
  reached on Linux and gets no test.
- Docs: in `crates/project/README.md`, section "Engine dependencies", say that
  paths are relative to the manifest, and absolute only when no relative path
  exists.

### Task 2: write the CI caller files and `engine-rev`

Crate: `concerto-project`. Depends on Task 1.

- Add `templates/release/editor.yml` and `templates/release/engine-bump.yml`
  as the spec's "Release files" section describes.
  - `editor.yml`:
    - top-level `permissions: contents: read`;
    - triggers: `push` and `pull_request` with the spec's `paths` list, plus
      `workflow_dispatch`;
    - job `check`, if `github.event_name == 'pull_request'`, calls
      `game-editor.yml` with `release: false`;
    - job `release`, if not a pull request and
      `github.ref == format('refs/heads/{0}', github.event.repository.default_branch)`,
      sets `permissions: contents: write` and calls it with `release: true`.
  - `engine-bump.yml`: `schedule` with a fixed cron, minute 17 at hour 3 UTC,
    and `workflow_dispatch`. It grants `contents: write`,
    `pull-requests: write` and `issues: write`, and calls
    `game-engine-bump.yml`.
- Add a `release_files` step to `write_editor`'s callers (`add_editor`,
  `new_project` through it, and `update_editor`). It writes the files only
  when all four of the spec's conditions hold, and otherwise adds a report note
  naming the first condition that failed:
  - a checkout engine;
  - the game is its own workspace: `Workspace::of(dir)` is `None` and the
    game is not inside the checkout;
  - the relative path from Task 1;
  - `git -C <checkout> rev-parse HEAD` succeeds.
- `engine-rev`: write the SHA only when the file is missing. Warn when
  `git -C <checkout> status --porcelain` is not empty, or when
  `git -C <checkout> merge-base --is-ancestor HEAD origin/master` fails. A
  checkout with no `origin` gets that warning too.
- Rollback: `add_editor` and `new_project` remove the release files and
  `engine-rev` that this run created, as `add_editor` removes `editor/`, and
  remove `.github/workflows`, `.github` and `tools` if that leaves them empty.
  `update_editor` rewrites in place and needs no rollback.
- Tests, assertions only, no new test:
  - In the `new_…` scenario, the fake checkout becomes a git repository with
    one commit: run `git init`, `git -c user.name=t -c user.email=t@t commit
    --allow-empty -m x`. The outside project gets `engine-rev` equal to that
    commit's SHA, and both workflow files containing
    `editor-package: <name>-editor` and `engine-path: ../…`. The inside
    project and the published-engine project get neither file and get a note.
  - In the `update_…` scenario: hand-edit `engine-rev` and a workflow file,
    run `--update`, and assert that the workflow is restored and
    `engine-rev` is kept. Rename the test to say that it also rewrites the
    release files and keeps the pin.
- Docs: in `crates/project/README.md`, describe the files, their conditions,
  `--update`'s handling of `engine-rev`, and the rollback.

### Task 3: the launcher

Crate: `concerto-project`. Depends on Task 2.

- Add `templates/release/editor.cmd`, the one line in the spec, with CRLF line
  endings. Make `render`'s output keep them for this file only: render it
  without the `\r\n` normalisation, or write it through a variant of
  `write_file`.
- Add `templates/release/editor.ps1`, implementing the spec's "The launcher"
  steps 1 to 5 exactly:
  - the code paths list matches `editor.yml`'s `paths`;
  - releases are listed with `gh release list --limit 100 --json tagName`;
  - downloads use `gh release download <tag> --pattern '*-windows.zip'`;
  - the cache lives under `$env:LOCALAPPDATA\Concerto\<owner>-<repo>\`;
  - the owner and repo are read with `gh repo view --json owner,name`;
  - `$ErrorActionPreference = 'Stop'`;
  - each error is written with `Write-Host -ForegroundColor Red`, followed by
    `exit 1`;
  - it ends with `Read-Host` so a double-clicked window stays readable.
  - No comments.
- Release files gain `tools/editor.cmd` and `tools/editor.ps1`.
- Tests: extend Task 2's assertion in the `new_…` scenario to list both
  launcher files. Where `pwsh` is on PATH, check the script's syntax by hand
  with `pwsh -NoProfile -Command "[System.Management.Automation.Language.Parser]::ParseFile(...)"`
  and report the result. This is not a test, and saying so is enough when
  `pwsh` is absent.

### Task 4: the composite action and the reusable workflows

Engine repository CI files only. Independent of Tasks 1 to 3, apart from the
shared names.

- `.github/actions/build-game-editor/action.yml`: the spec's steps 1 to 6.
  - Compute the nesting from the number of leading `../` in `engine-path`.
    Check out the game at `w/<n segments>/game` and the engine at the resolved
    path, both with `actions/checkout`.
  - The game is checked out with `lfs: true` and the engine with
    `submodules: true`. Use `dtolnay/rust-toolchain@stable` and
    `Swatinem/rust-cache@v2` with `workspaces` set to the game's path.
  - Build in `shell: pwsh` or `shell: bash`; Git Bash is on `windows-latest`.
    Tee the output to `build.log`.
  - Recognise the lockfile mismatch by cargo's message, which contains
    `--locked` and `needs to be updated`, and fail with the spec's message.
- `.github/workflows/game-editor.yml`: `on: workflow_call`, `windows-latest`,
  then the action. If `inputs.release`, create the release with
  `gh release create editor-${{ github.sha }} <zip> --prerelease --latest=false --title …`,
  then prune with `gh release list --limit 200 --json tagName,createdAt`,
  keeping the newest 20 `editor-*` and deleting the rest with
  `gh release delete <tag> --cleanup-tag --yes`. Use `GH_TOKEN: ${{ github.token }}`.
- `.github/workflows/game-engine-bump.yml`: the spec's steps 1 to 4.
  - The head comes from
    `git ls-remote https://github.com/GuilhermeGSousa/concerto refs/heads/master`.
  - Find the open PR with `gh pr list --head concerto/engine-bump --json
    number,body`, and the open issue with `gh issue list --search "in:title
    \"The game does not build on engine\"" --state open --json
    number,title,body`. The issue names the full head SHA in its body, so step
    1 can match it.
  - Build with the action's `engine-rev` input, `continue-on-error: true`,
    then branch on its outcome.
  - On success, commit as `github-actions[bot]` and push with `--force` to
    `concerto/engine-bump`. That is a CI bot branch, not the owner's history.
- No comments in YAML. Check each file with `actionlint` if it can be
  installed (`go install github.com/rhysd/actionlint/cmd/actionlint@latest`
  or its release binary), and report the result. The files cannot run here;
  the spec's Verification section covers them.
- Docs: none in this task; Task 6 writes them.

### Task 5: version stamp and project fallback in the editor

Crate: `concerto-editor`. Independent of Tasks 1 to 4.

- Add one `pub(crate) fn build() -> Option<&'static str>` (or a `const`)
  holding `option_env!("CONCERTO_EDITOR_VERSION")`, in `run.rs` or a small
  module beside it.
- `--version`: in `parse_args`, return a new `ArgsError::Version` variant.
  `run_with` prints the build or `dev` and returns. Add `[--version]` to
  `usage`.
- Title: at `crates/editor/src/dock.rs:496`, `Concerto — <build>` when it is
  set, otherwise `Concerto`.
- MCP: in `describe` (`crates/editor/src/mcp/observe.rs`), add a
  `build: <build or dev>` line to the `status` reply. Update the `status`
  description in the editor README's Agents (MCP) section.
- Fallback: `parse_args` keeps the given root. `run_with` passes
  `Some(project)` to `EditorPlugin` when `--project` was given or the root is
  a directory, and `None` otherwise. Check that `crate::mcp::editor(...)`
  handles a missing project the same way, and change its parameter to
  `Option<PathBuf>` if it does not.
- Tests: none (the spec: command-line parsing). If an existing test asserts
  the whole `status` reply text, update it for the new line. That counts as
  keeping a test, not adding one.
- Docs: `crates/editor/README.md`: `--version`, the title, the `build` line
  and the fallback order.

### Task 6: the shipping guide

Markdown only. Run after Tasks 1 to 5.

- New `docs/shipping-the-editor.md`, with the contents the spec's
  "Documentation" section lists. Use the names from this plan's "Shared
  names" section, and give the artist's steps as a numbered list with exact
  commands, for example `winget install Git.Git GitHub.cli` and
  `git lfs install`.
- Add a row to the "Read when relevant" table in `AGENTS.md`:
  `docs/shipping-the-editor.md`, read when "Giving a game's editor to an
  artist, or changing the release workflows or the launcher".

## After the last task

Run the full done gate from `AGENTS.md`, then run `branch-reviewer` over the
branch against the spec. List for the owner the spec's Verification steps,
which need a throwaway private repository and a Windows machine.
