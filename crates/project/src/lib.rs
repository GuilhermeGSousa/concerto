//! `cargo concerto`: creating a game project, adding or updating its editor crate, building
//! and running the game, natively or for the web, and training its learned motion models.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};
use std::process::{self, Stdio};

use anyhow::{bail, ensure, Context, Result};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const GAME_MANIFEST_TEMPLATE: &str = include_str!("../templates/game/Cargo.toml.template");

const GAME_FILES: &[(&str, &str)] = &[
    ("Cargo.toml", GAME_MANIFEST_TEMPLATE),
    ("src/lib.rs", include_str!("../templates/game/src/lib.rs")),
    ("src/main.rs", include_str!("../templates/game/src/main.rs")),
    ("build.rs", include_str!("../templates/game/build.rs")),
    (
        "content/.gitkeep",
        include_str!("../templates/game/content/.gitkeep"),
    ),
    ("index.html", include_str!("../templates/game/index.html")),
    ("Trunk.toml", include_str!("../templates/game/Trunk.toml")),
    (".gitignore", include_str!("../templates/game/gitignore")),
];

const EDITOR_MANIFEST: &str = include_str!("../templates/editor/Cargo.toml.template");
const EDITOR_MAIN: &str = include_str!("../templates/editor/src/main.rs");
const EDITOR_MAIN_WITH_PLUGINS: &str = include_str!("../templates/editor/src/main_with_plugins.rs");

const RELEASE_FILES: &[(&str, &str)] = &[
    (
        ".github/workflows/editor.yml",
        include_str!("../templates/release/editor.yml"),
    ),
    (
        ".github/workflows/engine-bump.yml",
        include_str!("../templates/release/engine-bump.yml"),
    ),
    (
        "tools/editor.cmd",
        include_str!("../templates/release/editor.cmd"),
    ),
    (
        "tools/editor.ps1",
        include_str!("../templates/release/editor.ps1"),
    ),
];
const ENGINE_REV: &str = "engine-rev";
const RELEASE_SKIPPED: &str =
    "skipped the release files (.github/workflows/editor.yml, .github/workflows/engine-bump.yml, tools/editor.cmd, tools/editor.ps1, engine-rev)";

const PLUGIN_KEYS: &[&str] = &["package", "install", "version", "path"];
const ARRAY_WIDTH: usize = 60;

const WASM_TARGET: &str = "wasm32-unknown-unknown";
const COOK_MARKER: &str = ".concerto-cook";
const MISSING_PACKAGE: i32 = 3;
const TRUNK_MISSING: &str = "trunk is not on PATH; install it with `cargo install trunk`";

const OWN_WORKSPACE: &str = "\n[workspace]\nmembers = [\".\", \"editor\"]\n\n[profile.dev]\nopt-level = 1\n\n[profile.dev.package.\"*\"]\nopt-level = 3";

const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

const RESERVED: &[&str] = &[
    "test",
    "build",
    "deps",
    "examples",
    "incremental",
    "concerto",
    "concerto_editor",
    "concerto_asset_build",
    "concerto_animation_editor",
    "concerto_texture_editor",
];

/// How to run the tool.
pub const USAGE: &str = "usage: cargo concerto new <dir> [--engine <path>]\n       cargo concerto editor <dir> [--update] [--engine <path>]\n       cargo concerto build [<dir>] [--cook] [--release] [--target wasm32-unknown-unknown] [--public-url <url>] [--dist <dir>]\n       cargo concerto run [<dir>] [--cook] [--release] [-- <game args>]\n       cargo concerto train [<dir>] [--model <address>] [--force] [--release] [--python <exe>]";

/// Where a generated project's engine dependencies come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Engine {
    /// The engine crates from crates.io, at this tool's version.
    Published,
    /// The engine crates by path from the engine checkout at this directory.
    Checkout(PathBuf),
}

impl Engine {
    fn of_editor(editor: &Path) -> Result<Self> {
        let manifest = editor.join("Cargo.toml");
        let unknown = || {
            format!(
                "{} does not say which engine it uses; pass --engine <path>",
                manifest.display()
            )
        };
        let document = read_manifest(&manifest)?.with_context(unknown)?;
        let dependency = document
            .get("dependencies")
            .and_then(|dependencies| dependencies.get("concerto-editor"))
            .with_context(unknown)?;
        if dependency.is_str() {
            return Ok(Self::Published);
        }
        let table = dependency.as_table_like().with_context(unknown)?;
        let Some(path) = table.get("path") else {
            ensure!(
                table.contains_key("version")
                    && !["git", "registry"]
                        .iter()
                        .any(|key| table.contains_key(key)),
                unknown()
            );
            return Ok(Self::Published);
        };
        let path = absolute(&editor.join(path.as_str().with_context(unknown)?))?;
        ensure!(path.ends_with("crates/editor"), unknown());
        let checkout = path.parent().and_then(Path::parent).with_context(unknown)?;
        Ok(Self::Checkout(checkout.to_path_buf()))
    }

    fn resolve(self) -> Result<Option<PathBuf>> {
        match self {
            Self::Published => Ok(None),
            Self::Checkout(path) => {
                let path = absolute(&path)?;
                ensure!(
                    path.is_dir(),
                    "the engine checkout {} does not exist",
                    path.display()
                );
                Ok(Some(path))
            }
        }
    }

    /// Creates a game project in `dir`, with its editor crate, and makes both workspace members.
    ///
    /// On failure it removes what it wrote.
    ///
    /// # Errors
    ///
    /// Fails when `dir` has no usable name, is not a valid package name, or exists
    /// and is not empty; when the engine checkout cannot be resolved; and when a file
    /// or the enclosing workspace's manifest cannot be written.
    pub fn new_project(self, dir: impl AsRef<Path>) -> Result<Report> {
        let dir = absolute(dir.as_ref())?;
        let name = dir
            .file_name()
            .and_then(|name| name.to_str())
            .with_context(|| format!("{} has no usable directory name", dir.display()))?
            .to_string();
        validate_name(&name)?;
        if dir.exists() {
            ensure!(
                dir.is_dir() && fs::read_dir(&dir)?.next().is_none(),
                "{} exists and is not empty",
                dir.display()
            );
        }
        let created = !dir.exists();
        let checkout = self.resolve()?;
        let workspace = Workspace::of(&dir)?;
        let own_root = workspace.is_none();
        let own_workspace = if workspace.is_some() {
            ""
        } else {
            OWN_WORKSPACE
        };
        let crate_name = name.replace('-', "_");
        let vars = [
            ("name", name.as_str()),
            ("crate", crate_name.as_str()),
            ("concerto", &dependency(checkout.as_deref(), "", &dir)),
            (
                "concerto_asset_build",
                &dependency(checkout.as_deref(), "crates/asset-build", &dir),
            ),
            ("workspace", own_workspace),
        ];
        let manifest: DocumentMut = render(GAME_MANIFEST_TEMPLATE, &vars)
            .parse()
            .context("the game template is not valid TOML")?;
        let game = Game {
            dir: dir.clone(),
            name: name.clone(),
            crate_name: crate_name.clone(),
            plugins: EditorPlugin::list(&manifest, &name)?,
        };
        let mut report = Report::default();
        let written = GAME_FILES
            .iter()
            .try_for_each(|(path, template)| {
                write_file(&dir.join(path), &render(template, &vars), &mut report)
            })
            .and_then(|()| game.write_editor(checkout.as_deref(), &mut report))
            .and_then(|()| game.write_release_files(checkout.as_deref(), own_root, &mut report))
            .and_then(|()| match workspace {
                Some(workspace) => {
                    workspace.join(&dir, &[dir.clone(), dir.join("editor")], &mut report)
                }
                None => Ok(()),
            });
        if let Err(error) = written {
            return Err(match remove_project(&dir, created) {
                Ok(()) => error,
                Err(cleanup) => error.context(format!(
                    "and {} could not be cleaned up: {cleanup}",
                    dir.display()
                )),
            });
        }
        warn_if_published(checkout.as_deref(), &mut report);
        Ok(report)
    }

    /// Adds the generated `editor/` crate to the game in `dir` and makes it a workspace member.
    ///
    /// It also writes the release files, the CI workflows, the Windows launcher and `engine-rev`,
    /// when the game is its own workspace beside a git checkout of the engine and its `Cargo.toml`
    /// names that checkout by its relative path; the report says why when it does not.
    /// On failure it removes the `editor/` directory and the release files it created.
    ///
    /// # Errors
    ///
    /// Fails when `dir` holds no game with a readable `Cargo.toml` and a
    /// `src/lib.rs`, when `editor/` already exists, when the engine checkout cannot
    /// be resolved, and when a file or a workspace manifest cannot be written.
    pub fn add_editor(self, dir: impl AsRef<Path>) -> Result<Report> {
        let dir = absolute(dir.as_ref())?;
        let game = Game::read(&dir)?;
        ensure!(
            !dir.join("editor").exists(),
            "{} already exists; --update rewrites its generated files",
            dir.join("editor").display()
        );
        let checkout = self.resolve()?;
        let workspace = Workspace::of(&dir)?;
        let own_root = workspace
            .as_ref()
            .is_none_or(|workspace| workspace.root == dir);
        let absent = game.absent_release_files();
        let mut report = Report::default();
        let added = game
            .write_editor(checkout.as_deref(), &mut report)
            .and_then(|()| game.write_release_files(checkout.as_deref(), own_root, &mut report))
            .and_then(|()| match workspace {
                Some(workspace) => workspace.join(&dir, &[dir.join("editor")], &mut report),
                None => declare_own_workspace(&dir, &mut report),
            });
        if let Err(error) = added {
            let editor = dir.join("editor");
            let cleaned =
                fs::remove_dir_all(&editor).and_then(|()| game.remove_release_files(&absent));
            return Err(match cleaned {
                Ok(()) => error,
                Err(cleanup) => error.context(format!(
                    "and {} and the release files could not be removed: {cleanup}",
                    editor.display()
                )),
            });
        }
        report.notes.push(format!(
            "the editor calls `{}::game`; the game's library must export `pub fn game(app: &mut App)`",
            game.crate_name
        ));
        warn_if_published(checkout.as_deref(), &mut report);
        Ok(report)
    }

    /// Rewrites `editor/Cargo.toml` and `editor/src/main.rs` from the game in `dir`, and the
    /// release files when the game qualifies for them.
    ///
    /// The engine is `engine`, or else the one the existing `editor/Cargo.toml` names. An existing
    /// `engine-rev` is kept; only a missing one is written.
    ///
    /// # Errors
    ///
    /// Fails when `dir` holds no game with a readable `Cargo.toml` and a
    /// `src/lib.rs`, when `editor/` does not exist, when its engine cannot be read
    /// or resolved, and when a file cannot be written.
    pub fn update_editor(dir: impl AsRef<Path>, engine: Option<Engine>) -> Result<Report> {
        let dir = absolute(dir.as_ref())?;
        let game = Game::read(&dir)?;
        let editor = dir.join("editor");
        ensure!(
            editor.is_dir(),
            "{} does not exist; `cargo concerto editor` without --update creates it",
            editor.display()
        );
        let engine = match engine {
            Some(engine) => engine,
            None => Engine::of_editor(&editor)?,
        };
        let checkout = engine.resolve()?;
        let own_root = Workspace::of(&dir)?.is_none_or(|workspace| workspace.root == dir);
        let mut report = Report::default();
        game.write_editor(checkout.as_deref(), &mut report)?;
        game.write_release_files(checkout.as_deref(), own_root, &mut report)?;
        warn_if_published(checkout.as_deref(), &mut report);
        Ok(report)
    }
}

/// A parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `new <dir>`: creates a game project in the directory.
    New(PathBuf, Engine),
    /// `editor <dir>`: adds an editor crate to the game in the directory.
    Editor(PathBuf, Engine),
    /// `editor <dir> --update`: regenerates the game's editor crate, on the engine given or, with
    /// `None`, the one it already uses.
    UpdateEditor(PathBuf, Option<Engine>),
    /// `build`: builds the game.
    Build(BuildOptions),
    /// `run`: builds the game natively and runs it.
    Run(RunOptions),
    /// `train`: builds the game natively and trains its learned motion models.
    Train(TrainOptions),
}

impl Command {
    fn parse_build(command: &str, mut args: impl Iterator<Item = String>) -> Result<Command> {
        let run = command == "run";
        let mut game_args = Vec::new();
        let mut dir = None;
        let mut cook = false;
        let mut release = false;
        let mut wasm = false;
        let mut public_url = None;
        let mut dist = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--" if run => {
                    game_args.extend(args.by_ref());
                    break;
                }
                "--target" | "--public-url" | "--dist" if run => {
                    bail!("{arg} applies to `build`; `run` builds and runs natively")
                }
                "--cook" => cook = true,
                "--release" => release = true,
                "--target" => {
                    let target = args.next().context("--target needs a target triple")?;
                    ensure!(
                        target == WASM_TARGET,
                        "`build` builds natively or for --target {WASM_TARGET}, not `{target}`"
                    );
                    wasm = true;
                }
                "--public-url" => {
                    public_url = Some(args.next().context("--public-url needs a URL")?)
                }
                "--dist" => {
                    dist = Some(PathBuf::from(
                        args.next().context("--dist needs a directory")?,
                    ))
                }
                "--engine" => bail!("--engine applies to `new` and `editor`, not `{command}`"),
                _ if arg.starts_with('-') => bail!("unknown option `{arg}`"),
                _ if dir.is_none() => dir = Some(PathBuf::from(arg)),
                _ => bail!("unexpected argument `{arg}`"),
            }
        }
        ensure!(
            wasm || public_url.is_none(),
            "--public-url applies only with --target {WASM_TARGET}"
        );
        ensure!(
            wasm || dist.is_none(),
            "--dist applies only with --target {WASM_TARGET}"
        );
        let options = BuildOptions {
            dir: dir.unwrap_or_else(|| PathBuf::from(".")),
            cook,
            release,
            wasm,
            public_url,
            dist,
        };
        Ok(if run {
            Command::Run(RunOptions {
                build: options,
                args: game_args,
            })
        } else {
            Command::Build(options)
        })
    }

    fn parse_train(mut args: impl Iterator<Item = String>) -> Result<Command> {
        let mut dir = None;
        let mut options = TrainOptions {
            dir: PathBuf::from("."),
            model: None,
            force: false,
            release: false,
            python: "python3".to_string(),
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--model" => {
                    options.model = Some(args.next().context("--model needs a model's address")?)
                }
                "--force" => options.force = true,
                "--release" => options.release = true,
                "--python" => {
                    options.python = args.next().context("--python needs an interpreter")?
                }
                "--engine" => bail!("--engine applies to `new` and `editor`, not `train`"),
                _ if arg.starts_with('-') => bail!("unknown option `{arg}`"),
                _ if dir.is_none() => dir = Some(PathBuf::from(arg)),
                _ => bail!("unexpected argument `{arg}`"),
            }
        }
        if let Some(dir) = dir {
            options.dir = dir;
        }
        Ok(Command::Train(options))
    }

    /// Parses the arguments after the program name, skipping the `concerto` Cargo passes first.
    ///
    /// `default_engine` is the checkout `new` and `editor` use without `--engine`.
    ///
    /// # Errors
    ///
    /// Fails on a missing or unknown command, an unknown option, an option missing
    /// its value or given to a command it does not apply to, an extra argument, and
    /// a `new` or `editor` without a directory.
    pub fn parse<I, S>(args: I, default_engine: Option<PathBuf>) -> Result<Command>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut args = args.into_iter().map(Into::into).peekable();
        if args.peek().is_some_and(|arg| arg == "concerto") {
            args.next();
        }
        let command = args.next().context("missing a command")?;
        if command == "build" || command == "run" {
            return Command::parse_build(&command, args);
        }
        if command == "train" {
            return Command::parse_train(args);
        }
        ensure!(
            command == "new" || command == "editor",
            "unknown command `{command}`"
        );
        let mut dir = None;
        let mut engine = None;
        let mut update = false;
        while let Some(arg) = args.next() {
            if arg == "--engine" {
                let path = args.next().context("--engine needs a path")?;
                engine = Some(Engine::Checkout(PathBuf::from(path)));
            } else if arg == "--update" && command == "editor" {
                update = true;
            } else if arg.starts_with('-') {
                bail!("unknown option `{arg}`");
            } else if dir.is_none() {
                dir = Some(PathBuf::from(arg));
            } else {
                bail!("unexpected argument `{arg}`");
            }
        }
        let dir = dir.with_context(|| format!("`{command}` needs a directory"))?;
        if update {
            return Ok(Command::UpdateEditor(dir, engine));
        }
        let engine = engine
            .or(default_engine.map(Engine::Checkout))
            .unwrap_or(Engine::Published);
        Ok(match command.as_str() {
            "new" => Command::New(dir, engine),
            _ => Command::Editor(dir, engine),
        })
    }

    /// Runs a parsed command.
    ///
    /// # Errors
    ///
    /// Fails as the function the command runs does: [`Engine::new_project`], [`Engine::add_editor`],
    /// [`Engine::update_editor`], [`BuildOptions::build`], [`RunOptions::run`] or
    /// [`TrainOptions::train`].
    pub fn run(self) -> Result<Report> {
        match self {
            Command::New(dir, engine) => engine.new_project(dir),
            Command::Editor(dir, engine) => engine.add_editor(dir),
            Command::UpdateEditor(dir, engine) => Engine::update_editor(dir, engine),
            Command::Build(options) => options.build(),
            Command::Run(options) => options.run(),
            Command::Train(options) => options.train(),
        }
    }
}

/// What `build` was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildOptions {
    /// The game's directory, which holds its `Cargo.toml`.
    pub dir: PathBuf,
    /// Whether to cook the game's derived data and stage it beside the build (`--cook`).
    pub cook: bool,
    /// Whether to build with Cargo's release profile (`--release`).
    pub release: bool,
    /// Whether to build for `wasm32-unknown-unknown` with `trunk` instead of natively.
    pub wasm: bool,
    /// The URL the web build is served from, passed to `trunk` (`--public-url`); web only.
    pub public_url: Option<String>,
    /// Where the web build is written (`--dist`), `dist` in the game's directory when `None`; web
    /// only.
    pub dist: Option<PathBuf>,
}

/// What `run` was asked for: a native build, and the arguments the game is run with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOptions {
    /// How the game is built; never for the web.
    pub build: BuildOptions,
    /// The arguments after `--`, passed to the game.
    pub args: Vec<String>,
}

impl BuildOptions {
    /// Turns `options` into the steps that build `package`, whose Cargo target directory is `target_dir`.
    pub fn plan(&self, package: &str, target_dir: &Path) -> BuildPlan {
        let cooked = target_dir.join("cooked").join(package);
        let mut steps = Vec::new();
        if self.cook || !self.wasm {
            let mut args = vec![
                "build".to_string(),
                "--manifest-path".to_string(),
                self.dir.join("Cargo.toml").display().to_string(),
                "-p".to_string(),
                package.to_string(),
                "--bin".to_string(),
                package.to_string(),
            ];
            if self.release {
                args.push("--release".to_string());
            }
            args.push("--message-format=json-render-diagnostics".to_string());
            steps.push(BuildStep::Cargo { args });
        }
        if self.cook {
            steps.push(BuildStep::Cook {
                out: cooked.clone(),
            });
        }
        if self.wasm {
            let dist = self.dist.clone().unwrap_or_else(|| self.dir.join("dist"));
            let mut args = vec!["build".to_string()];
            if self.release {
                args.push("--release".to_string());
            }
            if let Some(url) = &self.public_url {
                args.push("--public-url".to_string());
                args.push(url.clone());
            }
            args.push("--dist".to_string());
            args.push(dist.display().to_string());
            steps.push(BuildStep::Trunk {
                dir: self.dir.clone(),
                args,
            });
            if self.cook {
                steps.push(BuildStep::Overlay {
                    from: cooked,
                    onto: OverlayTarget::Dir(dist),
                });
            }
        } else if self.cook {
            steps.push(BuildStep::Overlay {
                from: cooked,
                onto: OverlayTarget::BuiltContent,
            });
        }
        BuildPlan { steps }
    }

    /// Builds the game in `options.dir`, cooking and staging its derived data when asked.
    ///
    /// # Errors
    ///
    /// Fails when the directory holds no readable package, when a wasm build finds
    /// no `trunk`, when Cargo, the cook or `trunk` fails, and when the cooked files
    /// cannot be copied.
    pub fn build(self) -> Result<Report> {
        execute(self, Self::plan)
    }
}

impl RunOptions {
    /// The steps of [`BuildOptions::plan`] for `self.build`, then one that runs the built `package` with `self.args`.
    pub fn plan(&self, package: &str, target_dir: &Path) -> BuildPlan {
        let mut plan = self.build.plan(package, target_dir);
        plan.steps.push(BuildStep::Run {
            args: self.args.clone(),
        });
        plan
    }

    /// Builds the game as [`BuildOptions::build`] does, then runs it with `options.args` and waits for it to exit.
    ///
    /// # Errors
    ///
    /// Fails as [`BuildOptions::build`] does, and when the game cannot start or exits with a failure.
    pub fn run(self) -> Result<Report> {
        let args = self.args;
        execute(self.build, |build, package, target_dir| {
            let options = RunOptions {
                build: build.clone(),
                args: args.clone(),
            };
            options.plan(package, target_dir)
        })
    }
}

/// What `train` was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainOptions {
    /// The game's directory, which holds its `Cargo.toml`.
    pub dir: PathBuf,
    /// The address of the one model to train (`--model`), every model that needs it when `None`.
    pub model: Option<String>,
    /// Whether to train a model that is already fresh (`--force`).
    pub force: bool,
    /// Whether to build with Cargo's release profile (`--release`).
    pub release: bool,
    /// The Python interpreter that runs the training script (`--python`), `python3` by default.
    pub python: String,
}

impl TrainOptions {
    fn build_options(&self) -> BuildOptions {
        BuildOptions {
            dir: self.dir.clone(),
            cook: false,
            release: self.release,
            wasm: false,
            public_url: None,
            dist: None,
        }
    }

    /// The native Cargo step of [`BuildOptions::plan`], then the export, the training and the
    /// import, all in `<target_dir>/training/<package>`.
    pub fn plan(&self, package: &str, target_dir: &Path) -> BuildPlan {
        let out = target_dir.join("training").join(package);
        let mut plan = self.build_options().plan(package, target_dir);
        plan.steps.push(BuildStep::ExportTraining {
            out: out.clone(),
            model: self.model.clone(),
            force: self.force,
        });
        plan.steps.push(BuildStep::Train {
            out: out.clone(),
            python: self.python.clone(),
        });
        plan.steps.push(BuildStep::ImportTraining { out });
        plan
    }

    /// Builds the game natively, exports the training of its models, trains each exported model
    /// with the script and imports the networks into the models' files under `content/`.
    ///
    /// When the export leaves no model to train, the report says so and nothing is trained or
    /// imported.
    ///
    /// # Errors
    ///
    /// Fails when the directory holds no readable package, when Cargo, the export or the import
    /// fails, when the interpreter cannot be started or lacks a package the script needs, and
    /// when the training of a model fails.
    pub fn train(self) -> Result<Report> {
        execute(self.build_options(), |build, package, target_dir| {
            let options = TrainOptions {
                dir: build.dir.clone(),
                ..self.clone()
            };
            options.plan(package, target_dir)
        })
    }
}

/// The steps `build` runs, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPlan {
    /// The steps, in the order they run.
    pub steps: Vec<BuildStep>,
}

/// One step of a [`BuildPlan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildStep {
    /// Runs Cargo, building the game's executable.
    Cargo {
        /// The arguments to Cargo.
        args: Vec<String>,
    },
    /// Runs the built executable with `--cook`, writing its cooked data.
    Cook {
        /// The directory the cooked data is written to.
        out: PathBuf,
    },
    /// Runs `trunk`, building the game for the web.
    Trunk {
        /// The directory `trunk` runs in, the game's.
        dir: PathBuf,
        /// The arguments to `trunk`.
        args: Vec<String>,
    },
    /// Copies the cooked data over a build's files.
    Overlay {
        /// The directory of cooked data.
        from: PathBuf,
        /// Where it is copied.
        onto: OverlayTarget,
    },
    /// Runs the built executable.
    Run {
        /// The arguments the game is run with.
        args: Vec<String>,
    },
    /// Runs the built executable with `--export-training`, writing a directory per model to train.
    ExportTraining {
        /// The training directory.
        out: PathBuf,
        /// The address of the one model to export (`--model`), when given.
        model: Option<String>,
        /// Whether a fresh model is exported too (`--force`).
        force: bool,
    },
    /// Runs the training script on every model directory the export left in `out`.
    Train {
        /// The training directory.
        out: PathBuf,
        /// The Python interpreter that runs the script.
        python: String,
    },
    /// Runs the built executable with `--import-training`, writing the trained networks into the
    /// models' files.
    ImportTraining {
        /// The training directory.
        out: PathBuf,
    },
}

/// Where an overlay step copies the cooked files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayTarget {
    /// The `<executable>-content` directory beside the native executable.
    BuiltContent,
    /// A directory, the web build's output.
    Dir(PathBuf),
}

/// The files a command wrote, the manifests it edited, and what it has to say.
#[derive(Debug, Default)]
pub struct Report {
    /// The files written, printed as `wrote <path>`.
    pub written: Vec<PathBuf>,
    /// The manifests edited, printed as `edited <path>`.
    pub edited: Vec<PathBuf>,
    /// What the user should know, printed as `note: <note>`.
    pub notes: Vec<String>,
    /// What may need the user's attention, printed as `warning: <warning>`.
    pub warnings: Vec<String>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for path in &self.written {
            writeln!(f, "wrote {}", path.display())?;
        }
        for path in &self.edited {
            writeln!(f, "edited {}", path.display())?;
        }
        for note in &self.notes {
            writeln!(f, "note: {note}")?;
        }
        for warning in &self.warnings {
            writeln!(f, "warning: {warning}")?;
        }
        Ok(())
    }
}

fn execute(
    options: BuildOptions,
    plan: impl FnOnce(&BuildOptions, &str, &Path) -> BuildPlan,
) -> Result<Report> {
    let options = BuildOptions {
        dir: absolute(&options.dir)?,
        dist: options.dist.as_deref().map(absolute).transpose()?,
        ..options
    };
    if options.wasm {
        require_trunk("trunk".as_ref())?;
    }
    let package = package_name(&options.dir)?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target_dir = target_directory(&cargo, &options.dir)?;
    let plan = plan(&options, &package, &target_dir);
    let mut report = Report::default();
    let mut executable = None;
    for step in &plan.steps {
        match step {
            BuildStep::Cargo { args } => {
                let mut command = process::Command::new(&cargo);
                command.args(args);
                executable = Some(run_cargo(command, &package)?);
            }
            BuildStep::Cook { out } => {
                let executable = executable
                    .as_ref()
                    .context("the cook needs the executable a cargo step builds")?;
                let mut command = process::Command::new(executable);
                command.arg("--cook").arg(out);
                run_step(command)?;
                report.written.extend(
                    files_under(out)?
                        .into_iter()
                        .filter(|file| file.as_path() != Path::new(COOK_MARKER))
                        .map(|file| out.join(file)),
                );
            }
            BuildStep::Trunk { dir, args } => {
                let mut command = process::Command::new("trunk");
                command.args(args).current_dir(dir);
                run_trunk(command)?;
            }
            BuildStep::Overlay { from, onto } => {
                let onto = match onto {
                    OverlayTarget::Dir(dir) => dir.clone(),
                    OverlayTarget::BuiltContent => executable
                        .as_deref()
                        .and_then(built_content_dir)
                        .context("staging the cook needs the executable a cargo step builds")?,
                };
                overlay(from, &onto, &mut report)?
            }
            BuildStep::Run { args } => {
                let executable = executable
                    .as_ref()
                    .context("running the game needs the executable a cargo step builds")?;
                let mut command = process::Command::new(executable);
                command.args(args);
                run_step(command)?;
            }
            BuildStep::ExportTraining { out, model, force } => {
                let executable = executable
                    .as_ref()
                    .context("the export needs the executable a cargo step builds")?;
                let mut command = process::Command::new(executable);
                command.arg("--export-training").arg(out);
                if let Some(model) = model {
                    command.arg("--model").arg(model);
                }
                if *force {
                    command.arg("--force");
                }
                run_step(command).context("the export of the training failed")?;
            }
            BuildStep::Train { out, python } => {
                if !train_models(out, python)? {
                    report.notes.push(format!(
                        "nothing to train: the export left no model in {}",
                        out.display()
                    ));
                    break;
                }
            }
            BuildStep::ImportTraining { out } => {
                let executable = executable
                    .as_ref()
                    .context("the import needs the executable a cargo step builds")?;
                let content = options.dir.join("content");
                let before = gasset_hashes(&content)?;
                let mut command = process::Command::new(executable);
                command.arg("--import-training").arg(out);
                let imported = run_step(command);
                let rewritten: Vec<PathBuf> = gasset_hashes(&content)?
                    .into_iter()
                    .filter(|(file, hash)| before.get(file) != Some(hash))
                    .map(|(file, _)| content.join(file))
                    .collect();
                if let Err(error) = imported {
                    return Err(import_failure(error, &rewritten));
                }
                report.written.extend(rewritten);
            }
        }
    }
    Ok(report)
}

fn import_failure(error: anyhow::Error, rewritten: &[PathBuf]) -> anyhow::Error {
    if rewritten.is_empty() {
        return error.context("the import of the training failed");
    }
    let shown: Vec<String> = rewritten
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    error.context(format!(
        "the import of the training failed; the import still rewrote: {}",
        shown.join(", ")
    ))
}

fn train_models(out: &Path, python: &str) -> Result<bool> {
    let mut models = Vec::new();
    for entry in fs::read_dir(out).with_context(|| format!("reading {}", out.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            models.push(entry.path());
        }
    }
    models.sort();
    let requirements = out.join("requirements.txt");
    for model in &models {
        let status = process::Command::new(python)
            .arg(out.join("train.py"))
            .arg(model)
            .status();
        let status = match status {
            Ok(status) => status,
            Err(error) => bail!(
                "could not start `{python}`: {error}; install Python 3 and the packages the training needs with `pip install -r {}`, or name another interpreter with --python",
                requirements.display()
            ),
        };
        ensure!(
            status.code() != Some(MISSING_PACKAGE),
            "`{python}` lacks a package the training needs, named above; install them with `pip install -r {}`",
            requirements.display()
        );
        ensure!(
            status.success(),
            "the training of {} failed with {status}; its output is above",
            model.display()
        );
    }
    Ok(!models.is_empty())
}

fn gasset_hashes(content: &Path) -> Result<BTreeMap<PathBuf, u64>> {
    let mut hashes = BTreeMap::new();
    if !content.is_dir() {
        return Ok(hashes);
    }
    for file in files_under(content)? {
        if file
            .extension()
            .is_some_and(|extension| extension == "gasset")
        {
            let path = content.join(&file);
            let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            let mut hasher = DefaultHasher::new();
            hasher.write(&bytes);
            hashes.insert(file, hasher.finish());
        }
    }
    Ok(hashes)
}

fn package_name(dir: &Path) -> Result<String> {
    let manifest_path = dir.join("Cargo.toml");
    let manifest: DocumentMut = fs::read_to_string(&manifest_path)
        .with_context(|| format!("{} has no Cargo.toml", dir.display()))?
        .parse()
        .with_context(|| format!("{} is not valid TOML", manifest_path.display()))?;
    Ok(manifest
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(Item::as_str)
        .with_context(|| format!("{} has no package name", manifest_path.display()))?
        .to_string())
}

fn target_directory(cargo: &std::ffi::OsStr, dir: &Path) -> Result<PathBuf> {
    let mut command = process::Command::new(cargo);
    command
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(dir.join("Cargo.toml"))
        .stderr(Stdio::inherit());
    let shown = command_line(&command);
    let output = command
        .output()
        .with_context(|| format!("could not run `{shown}`"))?;
    ensure!(
        output.status.success(),
        "`{shown}` failed with {}",
        output.status
    );
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("`{shown}` printed something that is not JSON"))?;
    let target = metadata
        .get("target_directory")
        .and_then(serde_json::Value::as_str)
        .with_context(|| format!("`{shown}` printed no target_directory"))?;
    Ok(PathBuf::from(target))
}

fn command_line(command: &process::Command) -> String {
    std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|part| part.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn run_step(mut command: process::Command) -> Result<()> {
    let shown = command_line(&command);
    let status = command
        .status()
        .with_context(|| format!("could not run `{shown}`"))?;
    ensure!(status.success(), "`{shown}` failed with {status}");
    Ok(())
}

fn run_trunk(mut command: process::Command) -> Result<()> {
    let shown = command_line(&command);
    let status = match command.status() {
        Ok(status) => status,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            bail!(TRUNK_MISSING)
        }
        Err(error) => return Err(error).with_context(|| format!("could not run `{shown}`")),
    };
    ensure!(status.success(), "`{shown}` failed with {status}");
    Ok(())
}

fn require_trunk(trunk: &std::ffi::OsStr) -> Result<()> {
    let mut command = process::Command::new(trunk);
    command
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match command.status() {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => bail!(TRUNK_MISSING),
        Err(error) => {
            Err(error).with_context(|| format!("could not run `{}`", command_line(&command)))
        }
    }
}

fn run_cargo(mut command: process::Command, package: &str) -> Result<PathBuf> {
    let shown = command_line(&command);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("could not run `{shown}`"))?;
    let stdout = child
        .stdout
        .take()
        .context("cargo's output was not captured")?;
    let mut executable = None;
    for line in BufReader::new(stdout).lines() {
        if let Some(found) = executable_of(&line?, package) {
            executable = Some(found);
        }
    }
    let status = child.wait()?;
    ensure!(status.success(), "`{shown}` failed with {status}");
    executable.with_context(|| format!("`{shown}` reported no executable for the bin `{package}`"))
}

fn executable_of(line: &str, package: &str) -> Option<PathBuf> {
    let message: serde_json::Value = serde_json::from_str(line).ok()?;
    if message.get("reason")?.as_str()? != "compiler-artifact" {
        return None;
    }
    let target = message.get("target")?;
    let is_bin = target
        .get("kind")?
        .as_array()?
        .iter()
        .any(|kind| kind.as_str() == Some("bin"));
    if !is_bin || target.get("name")?.as_str()? != package {
        return None;
    }
    message.get("executable")?.as_str().map(PathBuf::from)
}

fn built_content_dir(executable: &Path) -> Option<PathBuf> {
    let stem = executable.file_stem()?.to_string_lossy();
    Some(executable.parent()?.join(format!("{stem}-content")))
}

fn files_under(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let dir = root.join(&relative);
        for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn overlay(from: &Path, onto: &Path, report: &mut Report) -> Result<()> {
    for file in files_under(from)? {
        if file.as_path() == Path::new(COOK_MARKER) {
            continue;
        }
        let target = onto.join(&file);
        if target.is_file() {
            fs::copy(from.join(&file), &target)
                .with_context(|| format!("copying over {}", target.display()))?;
            report.edited.push(target);
        } else {
            report.notes.push(format!(
                "skipped {}: {} has no such file",
                slashed(&file),
                onto.display()
            ));
        }
    }
    Ok(())
}

fn remove_project(dir: &Path, created: bool) -> std::io::Result<()> {
    if created {
        return fs::remove_dir_all(dir);
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

struct Game {
    dir: PathBuf,
    name: String,
    crate_name: String,
    plugins: Vec<EditorPlugin>,
}

impl Game {
    fn read(dir: &Path) -> Result<Game> {
        let manifest_path = dir.join("Cargo.toml");
        let manifest: DocumentMut = fs::read_to_string(&manifest_path)
            .with_context(|| format!("{} has no Cargo.toml", dir.display()))?
            .parse()
            .with_context(|| format!("{} is not valid TOML", manifest_path.display()))?;
        let name = manifest
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(Item::as_str)
            .with_context(|| format!("{} has no package name", manifest_path.display()))?
            .to_string();
        let crate_name = manifest
            .get("lib")
            .and_then(|lib| lib.get("name"))
            .and_then(Item::as_str)
            .map_or_else(|| name.replace('-', "_"), str::to_string);
        ensure!(
            dir.join("src/lib.rs").is_file(),
            "{} has no library: the editor calls the game's recipe from src/lib.rs",
            dir.display()
        );
        let plugins = EditorPlugin::list(&manifest, &name)
            .with_context(|| format!("the editor plugins in {}", manifest_path.display()))?;
        Ok(Game {
            dir: dir.to_path_buf(),
            name,
            crate_name,
            plugins,
        })
    }

    fn write_editor(&self, checkout: Option<&Path>, report: &mut Report) -> Result<()> {
        let dir = &self.dir;
        let editor = dependency(checkout, "crates/editor", &dir.join("editor"));
        let mut plugin_dependencies = String::new();
        for plugin in &self.plugins {
            let dependency = plugin.dependency(dir, checkout)?;
            plugin_dependencies.push_str(&format!("\n{} = {dependency}", plugin.package));
        }
        let plugins = plugin_list(&self.plugins);
        let vars = [
            ("name", self.name.as_str()),
            ("crate", self.crate_name.as_str()),
            ("concerto_editor", editor.as_str()),
            ("plugin_dependencies", plugin_dependencies.as_str()),
            ("plugins", plugins.as_str()),
        ];
        let main = if self.plugins.is_empty() {
            EDITOR_MAIN
        } else {
            EDITOR_MAIN_WITH_PLUGINS
        };
        for (path, template) in [
            ("editor/Cargo.toml", EDITOR_MANIFEST),
            ("editor/src/main.rs", main),
        ] {
            write_file(&dir.join(path), &render(template, &vars), report)?;
        }
        warn_if_absolute(checkout, dir, report);
        Ok(())
    }

    fn write_release_files(
        &self,
        checkout: Option<&Path>,
        own_root: bool,
        report: &mut Report,
    ) -> Result<()> {
        let Some(checkout) = checkout else {
            report.notes.push(format!(
                "{RELEASE_SKIPPED}: the engine is the published crate; pass --engine <path to a Concerto checkout>"
            ));
            return Ok(());
        };
        let head = match self.engine_head(checkout, own_root) {
            Ok(head) => head,
            Err(reason) => {
                report.notes.push(format!("{RELEASE_SKIPPED}: {reason}"));
                return Ok(());
            }
        };
        let editor_package = format!("{}-editor", self.name);
        let engine_path = relative(&self.dir, checkout);
        let vars = [
            ("editor_package", editor_package.as_str()),
            ("engine_path", engine_path.as_str()),
        ];
        for (path, template) in RELEASE_FILES {
            let mut text = render(template, &vars);
            if path.ends_with(".cmd") {
                text = text.replace('\n', "\r\n");
            }
            write_file(&self.dir.join(path), &text, report)?;
        }
        let pin = self.dir.join(ENGINE_REV);
        if !pin.exists() {
            write_file(&pin, &format!("{head}\n"), report)?;
            warn_if_unbuildable(checkout, &head, report);
        }
        Ok(())
    }

    fn engine_head(&self, checkout: &Path, own_root: bool) -> Result<String, String> {
        if !own_root {
            return Err("the game is a member of an enclosing workspace, and GitHub reads .github/ only at a repository's root".to_string());
        }
        if self.dir.starts_with(checkout) {
            return Err(format!(
                "the game is inside the engine checkout {}, and GitHub reads .github/ only at a repository's root",
                slashed(checkout)
            ));
        }
        if !shares_root(&self.dir, checkout) {
            return Err("the engine path is absolute, so CI cannot find the engine".to_string());
        }
        self.names_engine_at(&relative(&self.dir, checkout))?;
        git(checkout, &["rev-parse", "HEAD"]).ok_or_else(|| {
            format!(
                "`git -C {} rev-parse HEAD` failed, so there is no engine commit to pin; commit in the checkout and run `editor --update`",
                slashed(checkout)
            )
        })
    }

    fn names_engine_at(&self, engine_path: &str) -> Result<(), String> {
        let document = read_manifest(&self.dir.join("Cargo.toml"))
            .map_err(|error| format!("{error:#}"))?
            .unwrap_or_default();
        let named = document
            .get("dependencies")
            .and_then(|dependencies| dependencies.get("concerto"));
        let path = named
            .and_then(|item| item.get("path"))
            .and_then(Item::as_str);
        if path.is_some_and(|path| parts(path) == parts(engine_path)) {
            return Ok(());
        }
        let found = match named {
            Some(item) => format!(
                "names the engine as `concerto = {}`",
                item.to_string().trim()
            ),
            None => "has no `concerto` dependency".to_string(),
        };
        Err(format!(
            "the game's Cargo.toml {found}, but CI builds the game against the checkout at the engine path, \"{engine_path}\"; change the dependency to `concerto = {{ version = \"{VERSION}\", path = \"{engine_path}\" }}` and run `editor --update`"
        ))
    }

    fn absent_release_files(&self) -> Vec<PathBuf> {
        RELEASE_FILES
            .iter()
            .map(|(path, _)| *path)
            .chain([ENGINE_REV])
            .map(|path| self.dir.join(path))
            .filter(|path| !path.exists())
            .collect()
    }

    fn remove_release_files(&self, created: &[PathBuf]) -> std::io::Result<()> {
        for file in created.iter().filter(|file| file.exists()) {
            fs::remove_file(file)?;
            for parent in file
                .ancestors()
                .skip(1)
                .take_while(|parent| *parent != self.dir)
            {
                if fs::read_dir(parent)?.next().is_some() {
                    break;
                }
                fs::remove_dir(parent)?;
            }
        }
        Ok(())
    }
}

fn git(checkout: &Path, args: &[&str]) -> Option<String> {
    let output = process::Command::new("git")
        .arg("-C")
        .arg(checkout)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn warn_if_unbuildable(checkout: &Path, head: &str, report: &mut Report) {
    if git(checkout, &["status", "--porcelain"]).is_some_and(|status| !status.is_empty()) {
        report.warnings.push(format!(
            "engine-rev pins {head}, but the checkout {} has uncommitted changes, which CI does not build",
            slashed(checkout)
        ));
    }
    if git(
        checkout,
        &["merge-base", "--is-ancestor", "HEAD", "origin/master"],
    )
    .is_none()
    {
        report.warnings.push(format!(
            "engine-rev pins {head}, which is not on origin/master of {}; CI cannot check it out until it is pushed",
            slashed(checkout)
        ));
    }
}

struct EditorPlugin {
    package: String,
    install: String,
    version: Option<String>,
    path: Option<String>,
}

impl EditorPlugin {
    fn list(manifest: &DocumentMut, game: &str) -> Result<Vec<EditorPlugin>> {
        let Some(list) = manifest
            .get("package")
            .and_then(|package| package.get("metadata"))
            .and_then(|metadata| metadata.get("concerto"))
            .and_then(|concerto| concerto.get("editor"))
            .and_then(|editor| editor.get("plugins"))
        else {
            return Ok(Vec::new());
        };
        let list = list
            .as_array()
            .context("`plugins` must be an array of `{ package, install }` tables")?;
        let mut taken = vec![game.to_string(), "concerto-editor".to_string()];
        let mut plugins = Vec::new();
        for entry in list {
            let plugin = Self::parse(entry, &taken)?;
            taken.push(plugin.package.clone());
            plugins.push(plugin);
        }
        Ok(plugins)
    }

    fn parse(entry: &Value, taken: &[String]) -> Result<Self> {
        let shown = entry.to_string();
        let shown = shown.trim();
        let table = entry
            .as_inline_table()
            .with_context(|| format!("`{shown}` is not a `{{ package, install }}` table"))?;
        if let Some((key, _)) = table.iter().find(|(key, _)| !PLUGIN_KEYS.contains(key)) {
            bail!("`{shown}` has an unknown key `{key}`");
        }
        let text = |key: &str| {
            table
                .get(key)
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .with_context(|| format!("`{shown}` has a `{key}` that is not a string"))
                })
                .transpose()
        };
        let package = text("package")?.with_context(|| format!("`{shown}` has no `package`"))?;
        let install = text("install")?.with_context(|| format!("`{shown}` has no `install`"))?;
        let version = text("version")?;
        let path = text("path")?;
        ensure!(
            is_package_name(&package),
            "`{shown}` does not name a Cargo package"
        );
        ensure!(
            !taken.contains(&package),
            "`{shown}` names `{package}`, which the editor already depends on"
        );
        ensure!(
            is_rust_path(&install),
            "`{shown}` has an `install` that is not a Rust path such as `{}::install`",
            package.replace('-', "_")
        );
        ensure!(
            version.is_some() || path.is_some() || engine_crate(&package).is_some(),
            "`{shown}` is not a `concerto-<dir>` package, so it must give `version` or `path`"
        );
        Ok(Self {
            package,
            install,
            version,
            path,
        })
    }

    fn dependency(&self, game: &Path, checkout: Option<&Path>) -> Result<String> {
        let editor = game.join("editor");
        if let (None, None, Some(crate_dir)) =
            (&self.version, &self.path, engine_crate(&self.package))
        {
            return Ok(dependency(checkout, &crate_dir, &editor));
        }
        let mut table = InlineTable::new();
        if let Some(version) = &self.version {
            table.insert("version", version.as_str().into());
        }
        if let Some(path) = &self.path {
            let written = if Path::new(path).has_root() {
                path.clone()
            } else {
                relative(&editor, &absolute(&game.join(path))?)
            };
            table.insert("path", written.as_str().into());
        }
        table.fmt();
        Ok(table.to_string())
    }
}

fn is_rust_path(path: &str) -> bool {
    let segments: Vec<&str> = path.split("::").collect();
    segments.len() > 1 && segments.into_iter().all(is_identifier)
}

fn is_identifier(segment: &str) -> bool {
    segment != "_"
        && !segment.is_empty()
        && !segment.starts_with(|c: char| c.is_ascii_digit())
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !KEYWORDS.contains(&segment)
}

fn engine_crate(package: &str) -> Option<String> {
    package
        .strip_prefix("concerto-")
        .filter(|dir| !dir.is_empty())
        .map(|dir| format!("crates/{dir}"))
}

fn plugin_list(plugins: &[EditorPlugin]) -> String {
    let installs: Vec<&str> = plugins
        .iter()
        .map(|plugin| plugin.install.as_str())
        .collect();
    let line = installs.join(", ");
    if installs.len() == 1 || line.len() <= ARRAY_WIDTH {
        format!("&[{line}]")
    } else {
        format!(
            "&[\n            {},\n        ]",
            installs.join(",\n            ")
        )
    }
}

fn warn_if_absolute(checkout: Option<&Path>, game: &Path, report: &mut Report) {
    if let Some(checkout) = checkout.filter(|checkout| !shares_root(game, checkout)) {
        report.warnings.push(format!(
            "the engine dependencies name the checkout {} by absolute path, because no relative path leads to it from {}; CI cannot build the game that way, so put the game and the checkout on one drive",
            slashed(checkout),
            slashed(game)
        ));
    }
}

fn warn_if_published(checkout: Option<&Path>, report: &mut Report) {
    if checkout.is_none() {
        report.warnings.push(format!(
            "the engine dependencies name version {VERSION} from crates.io; the project builds only against a published release that contains this work, so until one exists pass --engine <path to a Concerto checkout> or set CONCERTO_ENGINE to one"
        ));
    }
}

fn validate_name(name: &str) -> Result<()> {
    let crate_name = name.replace('-', "_");
    let valid = is_package_name(name)
        && !KEYWORDS.contains(&crate_name.as_str())
        && !RESERVED.contains(&crate_name.as_str());
    ensure!(
        valid,
        "`{name}` cannot be a package name: use letters, digits, `-` and `_`, do not start with a digit, and do not use a Rust keyword, `test`, a Cargo build directory name (`build`, `deps`, `examples`, `incremental`), or the name of an engine crate the project depends on"
    );
    Ok(())
}

fn is_package_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit())
}

fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut text = template.replace("\r\n", "\n");
    for (key, value) in vars {
        text = text.replace(&format!("{{{{{key}}}}}"), value);
    }
    format!("{}\n", text.trim_end())
}

fn write_file(path: &Path, contents: &str, report: &mut Report) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents).with_context(|| format!("writing {}", path.display()))?;
    report.written.push(path.to_path_buf());
    Ok(())
}

fn dependency(checkout: Option<&Path>, crate_dir: &str, manifest_dir: &Path) -> String {
    let Some(checkout) = checkout else {
        return Value::from(VERSION).to_string();
    };
    let target = if crate_dir.is_empty() {
        checkout.to_path_buf()
    } else {
        checkout.join(crate_dir)
    };
    let path = if shares_root(manifest_dir, &target) {
        relative(manifest_dir, &target)
    } else {
        slashed(&target)
    };
    dependency_value(&path)
}

fn shares_root(from: &Path, to: &Path) -> bool {
    from.components().next() == to.components().next()
}

fn dependency_value(path: &str) -> String {
    let mut table = InlineTable::new();
    table.insert("version", VERSION.into());
    table.insert("path", path.into());
    table.fmt();
    table.to_string()
}

fn absolute(path: &Path) -> Result<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normal = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    let mut existing = normal.as_path();
    let mut missing = Vec::new();
    while !existing.exists() {
        let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
            return Ok(normal);
        };
        missing.push(name.to_os_string());
        existing = parent;
    }
    let mut resolved = simplified(existing.canonicalize()?);
    resolved.extend(missing.iter().rev());
    Ok(resolved)
}

fn relative(from: &Path, to: &Path) -> String {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let parts: Vec<String> = std::iter::repeat_n("..".to_string(), from.len() - common)
        .chain(
            to[common..]
                .iter()
                .map(|part| part.as_os_str().to_string_lossy().into_owned()),
        )
        .collect();
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

fn simplified(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(strip_verbatim) {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

fn strip_verbatim(path: &str) -> Option<String> {
    if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{share}"));
    }
    let rest = path.strip_prefix(r"\\?\")?;
    let drive = rest.as_bytes();
    (drive.len() >= 2 && drive[0].is_ascii_alphabetic() && drive[1] == b':')
        .then(|| rest.to_string())
}

fn manifest_path(path: &str) -> String {
    strip_verbatim(path)
        .unwrap_or_else(|| path.to_string())
        .replace('\\', "/")
}

fn slashed(path: &Path) -> String {
    manifest_path(&path.to_string_lossy())
}

struct Workspace {
    root: PathBuf,
    manifest: PathBuf,
    document: DocumentMut,
}

impl Workspace {
    fn of(game: &Path) -> Result<Option<Self>> {
        let own = game.join("Cargo.toml");
        if let Some(document) = read_manifest(&own)? {
            if workspace_table(&document).is_some() {
                return Ok(Some(Self {
                    root: game.to_path_buf(),
                    manifest: own,
                    document,
                }));
            }
        }
        for root in game.ancestors().skip(1) {
            let manifest = root.join("Cargo.toml");
            let Some(document) = read_manifest(&manifest)? else {
                continue;
            };
            let Some(table) = workspace_table(&document) else {
                continue;
            };
            let game_path = slashed(game.strip_prefix(root)?);
            let game_parts = parts(&game_path);
            let excluded = strings(table.get("exclude"))
                .iter()
                .any(|path| game_parts.starts_with(&parts(path)));
            if excluded {
                return Ok(None);
            }
            return Ok(Some(Self {
                root: root.to_path_buf(),
                manifest,
                document,
            }));
        }
        Ok(None)
    }

    fn join(mut self, game: &Path, crates: &[PathBuf], report: &mut Report) -> Result<()> {
        let table = self
            .document
            .get_mut("workspace")
            .and_then(Item::as_table_like_mut)
            .context("the workspace table vanished")?;
        if table.get("members").is_none() {
            table.insert("members", toml_edit::value(Array::new()));
        }
        let members = table
            .get_mut("members")
            .and_then(Item::as_array_mut)
            .with_context(|| {
                format!(
                    "the workspace's members in {} are not an array",
                    self.manifest.display()
                )
            })?;
        let mut patterns = members
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>();
        let game_path = slashed(game.strip_prefix(&self.root)?);
        let mut changed = false;
        for path in crates {
            let path = slashed(path.strip_prefix(&self.root)?);
            if patterns.iter().any(|pattern| matches(pattern, &path)) {
                continue;
            }
            let member = patterns
                .iter()
                .find_map(|pattern| {
                    let parent = pattern.strip_suffix("/*")?;
                    let covers = !parent.contains(['*', '?', '['])
                        && matches(pattern, &game_path)
                        && path == format!("{game_path}/editor");
                    covers.then(|| format!("{pattern}/editor"))
                })
                .unwrap_or(path);
            push_member(members, &member);
            patterns.push(member);
            changed = true;
        }
        if changed {
            fs::write(&self.manifest, self.document.to_string())?;
            report.edited.push(self.manifest);
        }
        Ok(())
    }
}

fn read_manifest(path: &Path) -> Result<Option<DocumentMut>> {
    if !path.is_file() {
        return Ok(None);
    }
    let document = fs::read_to_string(path)?
        .parse()
        .with_context(|| format!("{} is not valid TOML", path.display()))?;
    Ok(Some(document))
}

fn workspace_table(document: &DocumentMut) -> Option<&dyn TableLike> {
    document.get("workspace").and_then(Item::as_table_like)
}

fn declare_own_workspace(game: &Path, report: &mut Report) -> Result<()> {
    let manifest = game.join("Cargo.toml");
    let mut document = read_manifest(&manifest)?.context("the game has no Cargo.toml")?;
    let mut members = Array::new();
    members.push(".");
    members.push("editor");
    let mut table = Table::new();
    table.insert("members", toml_edit::value(members));
    table.decor_mut().set_prefix("\n");
    document.insert("workspace", Item::Table(table));
    fs::write(&manifest, document.to_string())?;
    report.edited.push(manifest);
    Ok(())
}

fn push_member(members: &mut Array, member: &str) {
    let prefix = members.iter().last().map(|last| {
        let prefix = last
            .decor()
            .prefix()
            .and_then(|prefix| prefix.as_str())
            .unwrap_or("");
        match prefix.rfind('\n') {
            Some(newline) => prefix[newline..].to_string(),
            None => " ".to_string(),
        }
    });
    members.push(member);
    if let (Some(prefix), Some(value)) = (prefix, members.iter_mut().last()) {
        value.decor_mut().set_prefix(prefix);
    }
}

fn strings(item: Option<&Item>) -> Vec<String> {
    item.and_then(Item::as_array)
        .map(|array| {
            array
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect()
}

fn matches(pattern: &str, path: &str) -> bool {
    let pattern = parts(pattern);
    let path = parts(path);
    pattern.len() == path.len()
        && pattern
            .iter()
            .zip(&path)
            .all(|(pattern, part)| glob(pattern.as_bytes(), part.as_bytes()))
}

fn glob(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|skip| glob(rest, &text[skip..])),
        Some((b'?', rest)) => !text.is_empty() && glob(rest, &text[1..]),
        Some((c, rest)) => text.first() == Some(c) && glob(rest, &text[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION: &str = env!("CARGO_PKG_VERSION");

    fn read(path: impl AsRef<Path>) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn write(path: impl AsRef<Path>, contents: &str) {
        let path = path.as_ref();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    const GAME_MANIFEST: &str = "[package]\nname = \"g\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n# the game\n[dependencies]\n";

    fn write_game(dir: &Path) {
        write_game_with_plugins(dir, "");
    }

    fn write_game_with_plugins(dir: &Path, plugins: &str) {
        write(dir.join("Cargo.toml"), &format!("{GAME_MANIFEST}{plugins}"));
        write(dir.join("src/lib.rs"), "pub fn game() {}\n");
    }

    fn plugin_list(entries: &str) -> String {
        format!("\n[package.metadata.concerto.editor]\nplugins = [{entries}]\n")
    }

    const PLUGINS: &str = "\n[package.metadata.concerto.editor]\nplugins = [{ package = \"concerto-motion-matching-editor\", install = \"concerto_motion_matching_editor::install\" }]\n";

    const PLAIN_MAIN: &str = "fn main() {\n    concerto_editor::run(g::game, concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/..\"));\n}\n";

    const MOTION_MAIN: &str = "fn main() {\n    concerto_editor::run_with(\n        g::game,\n        concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/..\"),\n        &[concerto_motion_matching_editor::install],\n    );\n}\n";

    fn editor_manifest(dependency: &str) -> String {
        format!(
            "[package]\nname = \"g-editor\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[features]\ntracy = [\"concerto-editor/tracy\"]\n\n[dependencies]\ng = {{ path = \"..\" }}\nconcerto-editor = \"{VERSION}\"\n{dependency}"
        )
    }

    fn git_checkout(dir: &Path) -> String {
        fs::create_dir_all(dir).unwrap();
        let git = |args: &[&str]| {
            let output = process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "x",
        ]);
        git(&["rev-parse", "HEAD"])
    }

    const WORKFLOWS: [&str; 2] = [
        ".github/workflows/editor.yml",
        ".github/workflows/engine-bump.yml",
    ];

    #[test]
    fn new_writes_a_buildable_project_that_names_its_engine_by_version_or_checkout_path() {
        let tmp = tempfile::tempdir().unwrap();
        let checkout = tmp.path().join("engine");
        let head = git_checkout(&checkout);
        let published = tmp.path().join("my-game");
        let outside = tmp.path().join("projects/g");
        let inside = checkout.join("examples/g");

        let published_report = Engine::Published.new_project(&published).unwrap();
        let outside_report = Engine::Checkout(checkout.clone())
            .new_project(&outside)
            .unwrap();
        let inside_report = Engine::Checkout(checkout.clone())
            .new_project(&inside)
            .unwrap();

        for file in [
            "Cargo.toml",
            "src/lib.rs",
            "src/main.rs",
            "build.rs",
            "content/.gitkeep",
            "index.html",
            "Trunk.toml",
            ".gitignore",
            "editor/Cargo.toml",
            "editor/src/main.rs",
        ] {
            assert!(published.join(file).is_file(), "{file} was not written");
        }
        let manifest = read(published.join("Cargo.toml"));
        assert!(manifest.contains("name = \"my-game\""));
        assert!(manifest.contains(&format!("concerto = \"{VERSION}\"")));
        assert!(manifest.contains(&format!("concerto-asset-build = \"{VERSION}\"")));
        assert!(manifest.contains("[workspace]\nmembers = [\".\", \"editor\"]\n"));
        assert!(manifest.contains(
            "[profile.dev]\nopt-level = 1\n\n[profile.dev.package.\"*\"]\nopt-level = 3\n"
        ));
        assert!(read(published.join("src/main.rs"))
            .contains("concerto::run(my_game::game, concerto::content_registry!());"));
        let ignored = read(published.join(".gitignore"));
        assert!(ignored.lines().any(|line| line == "content/.registry.toml"));
        assert!(ignored.lines().any(|line| line == "derived-cache/"));
        let editor = read(published.join("editor/Cargo.toml"));
        assert!(editor.contains("name = \"my-game-editor\""));
        assert!(editor.contains("my-game = { path = \"..\" }"));
        assert!(editor.contains(&format!("concerto-editor = \"{VERSION}\"")));
        assert_eq!(
            read(published.join("editor/src/main.rs")),
            "fn main() {\n    concerto_editor::run_with(\n        my_game::game,\n        concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/..\"),\n        &[\n            concerto_animation_editor::install,\n            concerto_texture_editor::install,\n        ],\n    );\n}\n"
        );
        assert!(!published_report.warnings.is_empty());

        assert!(read(outside.join("Cargo.toml")).contains(&format!(
            "concerto = {{ version = \"{VERSION}\", path = \"../../engine\" }}"
        )));
        assert!(read(outside.join("editor/Cargo.toml")).contains(&format!(
            "concerto-animation-editor = {{ version = \"{VERSION}\", path = \"../../../engine/crates/animation-editor\" }}"
        )));
        assert!(read(outside.join("editor/Cargo.toml")).contains(&format!(
            "concerto-texture-editor = {{ version = \"{VERSION}\", path = \"../../../engine/crates/texture-editor\" }}"
        )));
        assert_eq!(read(outside.join("engine-rev")), format!("{head}\n"));
        for workflow in WORKFLOWS {
            let text = read(outside.join(workflow));
            assert!(text.contains("editor-package: g-editor\n"), "{workflow}");
            assert!(text.contains("engine-path: ../../engine\n"), "{workflow}");
        }
        assert_eq!(
            read(outside.join("tools/editor.cmd")),
            "powershell -NoProfile -ExecutionPolicy Bypass -File \"%~dp0editor.ps1\" %*\r\n"
        );
        assert!(outside.join("tools/editor.ps1").is_file());
        assert_eq!(
            outside_report.warnings.len(),
            1,
            "only that the checkout has no origin/master: {:?}",
            outside_report.warnings
        );
        assert!(read(inside.join("Cargo.toml")).contains(&format!(
            "concerto-asset-build = {{ version = \"{VERSION}\", path = \"../../crates/asset-build\" }}"
        )));
        assert!(read(inside.join("editor/Cargo.toml")).contains(&format!(
            "concerto-editor = {{ version = \"{VERSION}\", path = \"../../../crates/editor\" }}"
        )));
        for project in [&inside, &published] {
            assert!(!project.join("engine-rev").exists());
            assert!(!project.join(".github").exists());
            assert!(!project.join("tools").exists());
        }
        assert!(!inside_report.notes.is_empty());
        assert!(!published_report.notes.is_empty());
    }

    #[test]
    fn new_joins_an_enclosing_workspace_and_leaves_nothing_behind_when_it_cannot() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let unusable = "[workspace]\nmembers = \"g\"\n";
        write(ws.join("Cargo.toml"), unusable);
        let created = ws.join("g");
        let existing = ws.join("h");
        fs::create_dir_all(&existing).unwrap();

        assert!(Engine::Published.new_project(&created).is_err());
        assert!(Engine::Published.new_project(&existing).is_err());

        assert!(!created.exists());
        assert!(fs::read_dir(&existing).unwrap().next().is_none());
        assert_eq!(read(ws.join("Cargo.toml")), unusable);

        write(
            ws.join("Cargo.toml"),
            "[workspace]\nmembers = [\"tools\"]\n",
        );
        let dir = ws.join("games/g");
        Engine::Published.new_project(&dir).unwrap();

        assert_eq!(
            read(ws.join("Cargo.toml")),
            "[workspace]\nmembers = [\"tools\", \"games/g\", \"games/g/editor\"]\n"
        );
        let manifest = read(dir.join("Cargo.toml"));
        assert!(!manifest.contains("[workspace]"));
        assert!(!manifest.contains("[profile"));
    }

    #[test]
    fn new_refuses_a_directory_in_use_or_a_name_cargo_or_the_engine_owns() {
        let tmp = tempfile::tempdir().unwrap();
        let in_use = tmp.path().join("g");
        write(in_use.join("notes.txt"), "mine");

        assert!(Engine::Published.new_project(&in_use).is_err());
        assert_eq!(read(in_use.join("notes.txt")), "mine");
        assert!(!in_use.join("Cargo.toml").exists());

        for name in ["1game", "test", "concerto-editor"] {
            let dir = tmp.path().join(name);
            assert!(Engine::Published.new_project(&dir).is_err(), "{name}");
            assert!(!dir.exists(), "{name}");
        }
    }

    struct Membership {
        name: &'static str,
        workspace: Option<&'static str>,
        game: &'static str,
        game_manifest: &'static str,
        workspace_after: Option<String>,
        game_after: String,
    }

    #[test]
    fn the_editor_joins_the_workspace_that_holds_the_game_or_gives_the_game_its_own() {
        let own = format!("{GAME_MANIFEST}\n[workspace]\nmembers = [\".\", \"editor\"]\n");
        let globbed = "[package]\nname = \"root\"\n\n[workspace]\n# every engine crate and example\nmembers = [\"crates/*\", \"examples/*\"] # globs\n\n[workspace.package]\nversion = \"0.1.0\"\n";
        let covered =
            "[workspace]\nmembers = [\"crates/*\", \"examples/*\", \"examples/*/editor\"]\n";
        let excluded = "[workspace]\nmembers = [\"examples/*\"]\nexclude = [\"examples/g\"]\n";
        let multi_line =
            "[workspace]\nmembers = [\n    \"tools\",\n    # the game\n    \"games/g\",\n]\n";
        let own_with_tools = "[package]\nname = \"g\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\nmembers = [\".\", \"tools\"]\nresolver = \"2\"\n";
        let memberships = [
            Membership {
                name: "an enclosing workspace with globs and comments",
                workspace: Some(globbed),
                game: "examples/g",
                game_manifest: GAME_MANIFEST,
                workspace_after: Some(globbed.replace(
                    "\"examples/*\"]",
                    "\"examples/*\", \"examples/*/editor\"]",
                )),
                game_after: GAME_MANIFEST.to_string(),
            },
            Membership {
                name: "a multi-line member list",
                workspace: Some(multi_line),
                game: "games/g",
                game_manifest: GAME_MANIFEST,
                workspace_after: Some(
                    "[workspace]\nmembers = [\n    \"tools\",\n    # the game\n    \"games/g\",\n    \"games/g/editor\",\n]\n".to_string(),
                ),
                game_after: GAME_MANIFEST.to_string(),
            },
            Membership {
                name: "a member already covered",
                workspace: Some(covered),
                game: "examples/g",
                game_manifest: GAME_MANIFEST,
                workspace_after: Some(covered.to_string()),
                game_after: GAME_MANIFEST.to_string(),
            },
            Membership {
                name: "an excluded game",
                workspace: Some(excluded),
                game: "examples/g",
                game_manifest: GAME_MANIFEST,
                workspace_after: Some(excluded.to_string()),
                game_after: own.clone(),
            },
            Membership {
                name: "a standalone game",
                workspace: None,
                game: "g",
                game_manifest: GAME_MANIFEST,
                workspace_after: None,
                game_after: own.clone(),
            },
            Membership {
                name: "a game that is its own workspace",
                workspace: None,
                game: "g",
                game_manifest: own_with_tools,
                workspace_after: None,
                game_after: own_with_tools.replace("[\".\", \"tools\"]", "[\".\", \"tools\", \"editor\"]"),
            },
        ];
        for membership in memberships {
            let tmp = tempfile::tempdir().unwrap();
            let ws = tmp.path().join("ws");
            if let Some(workspace) = membership.workspace {
                write(ws.join("Cargo.toml"), workspace);
            }
            let game = ws.join(membership.game);
            write(game.join("Cargo.toml"), membership.game_manifest);
            write(game.join("src/lib.rs"), "pub fn game() {}\n");

            Engine::Published.add_editor(&game).unwrap();

            assert_eq!(
                read(game.join("editor/src/main.rs")),
                PLAIN_MAIN,
                "{}",
                membership.name
            );
            assert_eq!(
                read(game.join("Cargo.toml")),
                membership.game_after,
                "{}",
                membership.name
            );
            if let Some(after) = membership.workspace_after {
                assert_eq!(read(ws.join("Cargo.toml")), after, "{}", membership.name);
            }
        }
    }

    struct Refusal {
        name: &'static str,
        workspace: &'static str,
        manifest: String,
        checkout: bool,
        editor_notes: bool,
        library: bool,
    }

    #[test]
    fn the_editor_refuses_or_rolls_back_leaving_the_game_and_its_workspace_as_they_were() {
        let refusals = [
            Refusal {
                name: "an editor directory in use",
                workspace: "[workspace]\nmembers = [\"g\"]\n",
                manifest: String::new(),
                checkout: false,
                editor_notes: true,
                library: true,
            },
            Refusal {
                name: "a game without a library",
                workspace: "[workspace]\nmembers = [\"g\"]\n",
                manifest: String::new(),
                checkout: false,
                editor_notes: false,
                library: false,
            },
            Refusal {
                name: "a workspace that cannot be read",
                workspace: "name = {{bad}}\n",
                manifest: String::new(),
                checkout: false,
                editor_notes: false,
                library: true,
            },
            Refusal {
                name: "a workspace that cannot take the member",
                workspace: "[workspace]\nmembers = \"g\"\n",
                manifest: String::new(),
                checkout: false,
                editor_notes: false,
                library: true,
            },
            Refusal {
                name: "a plugin install that is not a path",
                workspace: "[workspace]\nmembers = [\"g\"]\n",
                manifest: plugin_list("{ package = \"concerto-a\", install = \"a::b(); evil()\" }"),
                checkout: false,
                editor_notes: false,
                library: true,
            },
            Refusal {
                name: "a game workspace that cannot take the member, after the release files",
                workspace: "[workspace]\nmembers = [\"g\"]\n",
                manifest:
                    "concerto = { path = \"../../engine\" }\n\n[workspace]\nmembers = \"g\"\n"
                        .to_string(),
                checkout: true,
                editor_notes: false,
                library: true,
            },
        ];
        for refusal in refusals {
            let tmp = tempfile::tempdir().unwrap();
            let ws = tmp.path().join("ws");
            write(ws.join("Cargo.toml"), refusal.workspace);
            let game = ws.join("g");
            let manifest = format!("{GAME_MANIFEST}{}", refusal.manifest);
            write(game.join("Cargo.toml"), &manifest);
            write(game.join(".github/CODEOWNERS"), "* @g\n");
            if refusal.library {
                write(game.join("src/lib.rs"), "pub fn game() {}\n");
            }
            if refusal.editor_notes {
                write(game.join("editor/notes.txt"), "mine");
            }
            let engine = if refusal.checkout {
                let checkout = tmp.path().join("engine");
                git_checkout(&checkout);
                Engine::Checkout(checkout)
            } else {
                Engine::Published
            };

            assert!(engine.add_editor(&game).is_err(), "{}", refusal.name);

            assert_eq!(read(game.join("Cargo.toml")), manifest, "{}", refusal.name);
            assert_eq!(
                read(ws.join("Cargo.toml")),
                refusal.workspace,
                "{}",
                refusal.name
            );
            assert!(!game.join("editor/Cargo.toml").exists(), "{}", refusal.name);
            if refusal.editor_notes {
                assert_eq!(read(game.join("editor/notes.txt")), "mine");
            }
            assert_eq!(read(game.join(".github/CODEOWNERS")), "* @g\n");
            for created in [".github/workflows", "tools", "engine-rev"] {
                assert!(!game.join(created).exists(), "{}: {created}", refusal.name);
            }
        }
    }

    #[test]
    fn the_editor_depends_on_and_installs_each_listed_plugin_where_its_entry_says() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("g");
        write_game_with_plugins(
            &dir,
            &plugin_list(
                "{ package = \"by-version\", install = \"by_version::install\", version = \"2.1\" }, { package = \"by-path\", install = \"by_path::install\", path = \"../tools/by-path\" }, { package = \"by-both\", install = \"by_both::setup::install\", version = \"3\", path = \"plugins/by-both\" }, { package = \"concerto-own\", install = \"concerto_own::install\", path = \"/elsewhere/own\" }",
            ),
        );

        Engine::Published.add_editor(&dir).unwrap();

        let manifest = read(dir.join("editor/Cargo.toml"));
        assert!(manifest.contains("by-version = { version = \"2.1\" }\n"));
        assert!(manifest.contains("by-path = { path = \"../../tools/by-path\" }\n"));
        assert!(manifest.contains("by-both = { version = \"3\", path = \"../plugins/by-both\" }\n"));
        assert!(manifest.contains("concerto-own = { path = \"/elsewhere/own\" }\n"));
        assert_eq!(
            read(dir.join("editor/src/main.rs")),
            "fn main() {\n    concerto_editor::run_with(\n        g::game,\n        concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/..\"),\n        &[\n            by_version::install,\n            by_path::install,\n            by_both::setup::install,\n            concerto_own::install,\n        ],\n    );\n}\n"
        );
    }

    fn tree(dir: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files.sort();
        files
    }

    #[test]
    fn update_rewrites_the_editors_two_files_from_the_plugin_list_and_the_release_files_keeping_the_engine_pin(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let checkout = tmp.path().join("engine");
        git_checkout(&checkout);
        let ws = tmp.path().join("ws");
        let dir = ws.join("g");
        write_game(&dir);
        Engine::Published.add_editor(&dir).unwrap();
        write(dir.join("editor/src/notes.rs"), "mine");
        write_game_with_plugins(&dir, PLUGINS);
        let files = tree(&ws);
        let others = || -> Vec<String> {
            files
                .iter()
                .filter(|path| {
                    !path.ends_with("editor/Cargo.toml") && !path.ends_with("editor/src/main.rs")
                })
                .map(read)
                .collect()
        };
        let untouched = others();

        let report = Engine::update_editor(&dir, None).unwrap();

        assert_eq!(tree(&ws), files);
        assert_eq!(others(), untouched);
        assert_eq!(
            read(dir.join("editor/Cargo.toml")),
            editor_manifest(&format!(
                "concerto-motion-matching-editor = \"{VERSION}\"\n"
            ))
        );
        assert_eq!(read(dir.join("editor/src/main.rs")), MOTION_MAIN);
        assert!(!report.warnings.is_empty());

        let by_version = format!("concerto = \"{VERSION}\"");
        write(
            dir.join("Cargo.toml"),
            &format!("{GAME_MANIFEST}{by_version}\n"),
        );
        let report = Engine::update_editor(&dir, Some(Engine::Checkout(checkout.clone()))).unwrap();

        assert_eq!(read(dir.join("editor/src/main.rs")), PLAIN_MAIN);
        let taken = read(dir.join("editor/Cargo.toml"));
        assert!(taken.contains(&format!(
            "concerto-editor = {{ version = \"{VERSION}\", path = \"../../../engine/crates/editor\" }}"
        )));
        assert!(!dir.join("engine-rev").exists());
        assert!(!dir.join(".github").exists());
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains(&by_version) && note.contains("\"../../engine\"")),
            "{:?}",
            report.notes
        );

        write(
            dir.join("Cargo.toml"),
            &format!("{GAME_MANIFEST}concerto = {{ path = \"../../engine\" }}\n"),
        );
        Engine::update_editor(&dir, None).unwrap();
        let workflow = read(dir.join(WORKFLOWS[0]));
        let launcher = read(dir.join("tools/editor.ps1"));
        write(dir.join(WORKFLOWS[0]), "edited");
        write(dir.join("tools/editor.ps1"), "edited");
        write(dir.join("engine-rev"), "pinned\n");

        let report = Engine::update_editor(&dir, None).unwrap();

        assert_eq!(read(dir.join("editor/Cargo.toml")), taken);
        assert_eq!(read(dir.join(WORKFLOWS[0])), workflow);
        assert_eq!(read(dir.join("tools/editor.ps1")), launcher);
        assert_eq!(read(dir.join("engine-rev")), "pinned\n");
        assert!(report.warnings.is_empty());
    }

    #[test]
    fn update_refuses_without_an_editor_an_engine_or_a_valid_plugin_list_and_writes_nothing() {
        let rows = [
            Some("[dependencies]\nconcerto-editor = { workspace = true }\n"),
            Some("[dependencies]\nconcerto-editor = { version = \"1\", git = \"https://example.com/e\" }\n"),
            None,
        ];
        for editor in rows {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("g");
            write_game(&dir);
            if let Some(manifest) = editor {
                write(dir.join("editor/Cargo.toml"), manifest);
            }

            assert!(Engine::update_editor(&dir, None).is_err(), "{editor:?}");

            match editor {
                Some(manifest) => assert_eq!(read(dir.join("editor/Cargo.toml")), manifest),
                None => assert!(!dir.join("editor").exists()),
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("g");
        write_game(&dir);
        Engine::Published.add_editor(&dir).unwrap();
        let manifest = read(dir.join("editor/Cargo.toml"));
        write_game_with_plugins(
            &dir,
            &plugin_list("{ package = \"concerto-a\", install = \"a::fn\" }"),
        );

        assert!(Engine::update_editor(&dir, None).is_err());

        assert_eq!(read(dir.join("editor/Cargo.toml")), manifest);
        assert_eq!(read(dir.join("editor/src/main.rs")), PLAIN_MAIN);
    }

    #[test]
    fn the_parser_refuses_options_that_do_not_apply_to_the_command() {
        for args in [
            &["build", "--target", "x86_64-unknown-linux-gnu"][..],
            &["build", "--public-url", "./"],
            &["run", "--target", "wasm32-unknown-unknown"],
            &["build", "--", "--forest"],
            &["new", "x", "--update"],
            &["train", "--cook"],
            &["train", "--python"],
            &["train", "g", "--model"],
        ] {
            assert!(
                Command::parse(args.iter().copied(), None).is_err(),
                "{args:?}"
            );
        }
    }

    #[test]
    fn an_engine_flag_wins_over_the_default_engine_which_wins_over_the_published_crate() {
        let flag = || Engine::Checkout(PathBuf::from("flag"));
        let env = || Some(PathBuf::from("env"));
        let from_env = || Engine::Checkout(PathBuf::from("env"));
        let dir = || PathBuf::from("g");
        let cases = [
            (
                &["new", "g"][..],
                None,
                Command::New(dir(), Engine::Published),
            ),
            (&["new", "g"], env(), Command::New(dir(), from_env())),
            (
                &["new", "g", "--engine", "flag"],
                env(),
                Command::New(dir(), flag()),
            ),
            (&["editor", "g"], env(), Command::Editor(dir(), from_env())),
            (
                &["editor", "g", "--update"],
                env(),
                Command::UpdateEditor(dir(), None),
            ),
            (
                &["editor", "g", "--update", "--engine", "flag"],
                env(),
                Command::UpdateEditor(dir(), Some(flag())),
            ),
        ];
        for (args, default_engine, expected) in cases {
            assert_eq!(
                Command::parse(args.iter().copied(), default_engine).unwrap(),
                expected,
                "{args:?}"
            );
        }
    }

    fn args(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    fn cargo_step(game: &Path, release: bool) -> BuildStep {
        let mut cargo = args(&["build", "--manifest-path"]);
        cargo.push(game.join("Cargo.toml").display().to_string());
        cargo.extend(args(&["-p", "g", "--bin", "g"]));
        if release {
            cargo.push("--release".to_string());
        }
        cargo.push("--message-format=json-render-diagnostics".to_string());
        BuildStep::Cargo { args: cargo }
    }

    fn build_options(dir: &str) -> BuildOptions {
        BuildOptions {
            dir: PathBuf::from(dir),
            cook: false,
            release: false,
            wasm: false,
            public_url: None,
            dist: None,
        }
    }

    struct Plan {
        name: &'static str,
        options: BuildOptions,
        game_args: Option<Vec<String>>,
        train: Option<TrainOptions>,
        steps: Vec<BuildStep>,
    }

    fn train_options(dir: &str) -> TrainOptions {
        TrainOptions {
            dir: PathBuf::from(dir),
            model: None,
            force: false,
            release: false,
            python: "python3".to_string(),
        }
    }

    #[test]
    fn each_build_and_run_plans_its_cargo_cook_trunk_overlay_and_run_steps() {
        let game = Path::new("/g");
        let target = Path::new("/t");
        let dist = Path::new("/d");
        let cooked = target.join("cooked").join("g");
        let staged = || BuildStep::Overlay {
            from: cooked.clone(),
            onto: OverlayTarget::BuiltContent,
        };
        let cook = || BuildStep::Cook {
            out: cooked.clone(),
        };
        let mut web = args(&["build", "--dist"]);
        web.push(game.join("dist").display().to_string());
        let mut cooked_web = args(&["build", "--release", "--public-url", "./", "--dist"]);
        cooked_web.push(dist.display().to_string());
        let training = target.join("training").join("g");
        let export = |model: Option<&str>, force: bool| BuildStep::ExportTraining {
            out: training.clone(),
            model: model.map(str::to_string),
            force,
        };
        let train = |python: &str| BuildStep::Train {
            out: training.clone(),
            python: python.to_string(),
        };
        let import = || BuildStep::ImportTraining {
            out: training.clone(),
        };
        let plans = [
            Plan {
                name: "a native cooked release",
                options: BuildOptions {
                    cook: true,
                    release: true,
                    ..build_options("/g")
                },
                game_args: None,
                train: None,
                steps: vec![cargo_step(game, true), cook(), staged()],
            },
            Plan {
                name: "a cooked run",
                options: BuildOptions {
                    cook: true,
                    ..build_options("/g")
                },
                game_args: Some(args(&["--forest"])),
                train: None,
                steps: vec![
                    cargo_step(game, false),
                    cook(),
                    staged(),
                    BuildStep::Run {
                        args: args(&["--forest"]),
                    },
                ],
            },
            Plan {
                name: "a web build",
                options: BuildOptions {
                    wasm: true,
                    ..build_options("/g")
                },
                game_args: None,
                train: None,
                steps: vec![BuildStep::Trunk {
                    dir: game.to_path_buf(),
                    args: web,
                }],
            },
            Plan {
                name: "a cooked web release",
                options: BuildOptions {
                    cook: true,
                    release: true,
                    wasm: true,
                    public_url: Some("./".to_string()),
                    dist: Some(dist.to_path_buf()),
                    ..build_options("/g")
                },
                game_args: None,
                train: None,
                steps: vec![
                    cargo_step(game, true),
                    cook(),
                    BuildStep::Trunk {
                        dir: game.to_path_buf(),
                        args: cooked_web,
                    },
                    BuildStep::Overlay {
                        from: cooked.clone(),
                        onto: OverlayTarget::Dir(dist.to_path_buf()),
                    },
                ],
            },
            Plan {
                name: "a training",
                options: build_options("/g"),
                game_args: None,
                train: Some(train_options("/g")),
                steps: vec![
                    cargo_step(game, false),
                    export(None, false),
                    train("python3"),
                    import(),
                ],
            },
            Plan {
                name: "a forced release training of one model with another interpreter",
                options: build_options("/g"),
                game_args: None,
                train: Some(TrainOptions {
                    model: Some("content/hero/learned.gasset".to_string()),
                    force: true,
                    release: true,
                    python: "/venv/bin/python".to_string(),
                    ..train_options("/g")
                }),
                steps: vec![
                    cargo_step(game, true),
                    export(Some("content/hero/learned.gasset"), true),
                    train("/venv/bin/python"),
                    import(),
                ],
            },
        ];
        for plan in plans {
            let planned = match (&plan.train, &plan.game_args) {
                (Some(train), _) => train.plan("g", target),
                (None, Some(game_args)) => RunOptions {
                    build: plan.options.clone(),
                    args: game_args.to_vec(),
                }
                .plan("g", target),
                (None, None) => plan.options.plan("g", target),
            };
            assert_eq!(planned.steps, plan.steps, "{}", plan.name);
        }
    }

    #[test]
    fn an_overlay_replaces_the_files_that_exist_and_names_the_ones_it_skips() {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("cooked");
        let onto = tmp.path().join("dist");
        write(from.join(".concerto-cook"), "");
        write(from.join("content/a.gasset"), "cooked a");
        write(from.join("content/deep/b.gasset"), "cooked b");
        write(from.join("content/c.gasset"), "cooked c");
        write(onto.join("content/a.gasset"), "raw a");
        write(onto.join("content/deep/b.gasset"), "raw b");
        write(onto.join("index.html"), "page");
        let mut report = Report::default();

        overlay(&from, &onto, &mut report).unwrap();

        assert_eq!(read(onto.join("content/a.gasset")), "cooked a");
        assert_eq!(read(onto.join("content/deep/b.gasset")), "cooked b");
        assert_eq!(read(onto.join("index.html")), "page");
        assert!(!onto.join("content/c.gasset").exists());
        assert!(!onto.join(".concerto-cook").exists());
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("content/c.gasset")),
            "{:?}",
            report.notes
        );
    }

    struct Written {
        name: &'static str,
        produced: String,
        expected: &'static str,
    }

    #[test]
    fn windows_paths_and_crlf_templates_are_written_the_way_cargo_reads_them() {
        let rows = [
            Written {
                name: "a verbatim drive path",
                produced: manifest_path(r"\\?\C:\Users\me\engine"),
                expected: "C:/Users/me/engine",
            },
            Written {
                name: "a verbatim share path",
                produced: manifest_path(r"\\?\UNC\server\share\engine"),
                expected: "//server/share/engine",
            },
            Written {
                name: "a template checked out with CRLF",
                produced: render(
                    "fn main() {\r\n    {{crate}}::run();\r\n}\r\n",
                    &[("crate", "g")],
                ),
                expected: "fn main() {\n    g::run();\n}\n",
            },
        ];
        for row in rows {
            assert_eq!(row.produced, row.expected, "{}", row.name);
        }
    }

    const CARGO_MESSAGES: &str = r#"{"reason":"compiler-artifact","package_id":"path+file:///g#0.1.0","manifest_path":"/g/Cargo.toml","target":{"kind":["custom-build"],"crate_types":["bin"],"name":"build-script-build","src_path":"/g/build.rs","edition":"2024","doc":false,"doctest":false,"test":false},"features":[],"filenames":["/t/debug/build/g-1/build-script-build"],"executable":null,"fresh":true}
{"reason":"build-script-executed","package_id":"path+file:///g#0.1.0","linked_libs":[],"linked_paths":[],"cfgs":[],"env":[],"out_dir":"/t/debug/build/g-2/out"}
{"reason":"compiler-artifact","package_id":"path+file:///g#0.1.0","manifest_path":"/g/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"g","src_path":"/g/src/lib.rs","edition":"2024","doc":true,"doctest":true,"test":true},"features":[],"filenames":["/t/debug/libg.rlib"],"executable":null,"fresh":false}
{"reason":"compiler-artifact","package_id":"path+file:///g#0.1.0","manifest_path":"/g/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"g-tool","src_path":"/g/src/bin/g-tool.rs","edition":"2024","doc":true,"doctest":false,"test":true},"features":[],"filenames":["/t/debug/g-tool"],"executable":"/t/debug/g-tool","fresh":false}
{"reason":"compiler-artifact","package_id":"path+file:///g#0.1.0","manifest_path":"/g/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"g","src_path":"/g/src/main.rs","edition":"2024","doc":true,"doctest":false,"test":true},"features":[],"filenames":["/t/debug/g"],"executable":"/t/debug/g","fresh":false}
{"reason":"build-finished","success":true}"#;

    struct Built {
        executable: &'static str,
        content: &'static str,
    }

    #[test]
    fn run_launches_the_packages_own_bin_and_stages_content_beside_it() {
        let found: Vec<PathBuf> = CARGO_MESSAGES
            .lines()
            .filter_map(|line| executable_of(line, "g"))
            .collect();
        assert_eq!(found, vec![PathBuf::from("/t/debug/g")]);

        for built in [
            Built {
                executable: "/t/x86_64-unknown-linux-gnu/release/g",
                content: "/t/x86_64-unknown-linux-gnu/release/g-content",
            },
            Built {
                executable: "/t/debug/g.exe",
                content: "/t/debug/g-content",
            },
        ] {
            assert_eq!(
                built_content_dir(Path::new(built.executable)),
                Some(PathBuf::from(built.content)),
                "{}",
                built.executable
            );
        }
    }
}
