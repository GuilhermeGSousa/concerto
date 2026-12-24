//! The Concerto engine for character-driven, cinematic games: every engine crate re-exported under
//! a short name, the [`DefaultPlugins`] that set them up, and [`run`], which opens a window and
//! runs a game built from them.

pub use concerto_animation as animation;
pub use concerto_app as app;
pub use concerto_audio as audio;
pub use concerto_color as color;
pub use concerto_director as director;
pub use concerto_ecs as ecs;
pub use concerto_foundation as foundation;
pub use concerto_foundation::asset_id;
pub use concerto_gameplay as gameplay;
use concerto_gameplay::GameplayPlugin;
#[cfg(feature = "learned-motion-matching")]
pub use concerto_lmm as lmm;
#[cfg(feature = "learned-motion-matching")]
pub use concerto_lmm_gpu as lmm_gpu;
pub use concerto_mesh as mesh;
pub use concerto_motion_matching as motion_matching;
pub use concerto_name as name;
pub use concerto_navigation as navigation;
use concerto_navigation::NavigationPlugin;
#[cfg(feature = "learned-motion-matching")]
pub use concerto_neural as neural;
pub use concerto_noise as noise;
pub use concerto_particles as particles;
pub use concerto_physics as physics;
pub use concerto_procedural_animation as procedural_animation;
pub use concerto_ragdoll as ragdoll;
pub use concerto_reflect as reflect;
pub use concerto_render as render;
pub use concerto_scene as scene;
pub use concerto_skybox as skybox;
pub use concerto_ui as ui;
pub use concerto_window as window;
pub use concerto_world_grid as world_grid;

use concerto_animation::plugin::AnimationPlugin;
use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    App, Plugin,
};
use concerto_audio::AudioPlugin;
use concerto_director::CameraDirectorPlugin;
#[cfg(not(target_arch = "wasm32"))]
use concerto_foundation::assets::derived::CookReport;
#[cfg(feature = "learned-motion-matching")]
use concerto_lmm::LearnedMotionMatchingPlugin;
#[cfg(feature = "learned-motion-matching")]
use concerto_lmm_gpu::GpuSkeletonPlugin;
use concerto_motion_matching::MotionMatchingPlugin;
use concerto_particles::ParticlesPlugin;
use concerto_physics::plugin::PhysicsPlugin;
use concerto_procedural_animation::ProceduralAnimationPlugin;
use concerto_ragdoll::RagdollPlugin;
use concerto_render::{
    assets::material::StandardMaterial, plugin::RenderPlugin,
    shadow_pipeline::ShadowPipelinePlugin, AmbientOcclusionPlugin, AutoExposurePlugin, BloomPlugin,
    DepthOfFieldPlugin, MaterialPlugin, ShapesPlugin,
};
use concerto_scene::plugin::ScenePlugin;
use concerto_skybox::plugin::SkyboxPlugin;
use concerto_ui::plugin::UIPlugin;
use concerto_window::plugin::WindowPlugin;
use concerto_world_grid::plugin::WorldGridPlugin;

/// Sets up logging, opens a window, and runs the `App` that `build` makes, with `content`
/// from [`content_registry!`] installed.
///
/// Natively, one of three flags on the command line does its work with no window instead, and
/// exits with its status:
///
/// - `--cook <out>` runs [`cook`];
/// - `--export-training <out> --settings <file>` writes the training data that the settings file
///   of a learned motion model asks for into `<out>`;
/// - `--import-training <dir>` writes the networks trained in `<dir>`, and the model that plays
///   them, into the project.
///
/// The first of the three on the command line is the one that runs. The two training flags need
/// the `learned-motion-matching` feature, and fail in a game built without it.
///
/// # Panics
///
/// Panics if `content.registry` is malformed.
pub fn run(
    build: impl FnOnce(&mut app::App) + 'static,
    content: concerto_app::plugins::ContentSettings<'static>,
) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        match RunMode::parse(std::env::args().skip(1)) {
            RunMode::Game => {}
            RunMode::Cook { out } => std::process::exit(report_cook(cook(build, content, &out))),
            #[cfg(feature = "learned-motion-matching")]
            RunMode::ExportTraining { out, settings } => std::process::exit(report_training(
                Training::export(build, content, &settings, &out),
            )),
            #[cfg(feature = "learned-motion-matching")]
            RunMode::ImportTraining { directory } => std::process::exit(report_training(
                Training::import(build, content, &directory),
            )),
            #[cfg(not(feature = "learned-motion-matching"))]
            RunMode::ExportTraining { .. } | RunMode::ImportTraining { .. } => {
                std::process::exit(report_cook(Err(anyhow::anyhow!(
                    "this game was built without concerto's learned-motion-matching feature"
                ))))
            }
            RunMode::Missing { flag } => std::process::exit(report_cook(Err(anyhow::anyhow!(
                "{flag} needs {}",
                RunMode::needs(&flag)
            )))),
            RunMode::Flag { flag, found } => std::process::exit(report_cook(Err(anyhow::anyhow!(
                "{flag} needs {}, not the flag `{found}`",
                RunMode::needs(&flag)
            )))),
        }
    }
    init_logging();
    concerto_winit::run(move |app| {
        build(app);
        app.install_content_registry(content);
    });
}

#[cfg(not(target_arch = "wasm32"))]
const COOK_FLAG: &str = "--cook";
#[cfg(not(target_arch = "wasm32"))]
const EXPORT_FLAG: &str = "--export-training";
#[cfg(not(target_arch = "wasm32"))]
const IMPORT_FLAG: &str = "--import-training";
#[cfg(not(target_arch = "wasm32"))]
const SETTINGS_FLAG: &str = "--settings";

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq, Eq)]
enum RunMode {
    Game,
    Cook {
        out: std::path::PathBuf,
    },
    ExportTraining {
        out: std::path::PathBuf,
        settings: std::path::PathBuf,
    },
    ImportTraining {
        directory: std::path::PathBuf,
    },
    Missing {
        flag: String,
    },
    Flag {
        flag: String,
        found: String,
    },
}

#[cfg(not(target_arch = "wasm32"))]
impl RunMode {
    fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let args: Vec<String> = args.into_iter().collect();
        let modes = [COOK_FLAG, EXPORT_FLAG, IMPORT_FLAG];
        let Some(at) = args.iter().position(|arg| modes.contains(&arg.as_str())) else {
            return Self::Game;
        };
        let directory = match Self::value(&args, at) {
            Ok(directory) => std::path::PathBuf::from(directory),
            Err(invalid) => return invalid,
        };
        match args[at].as_str() {
            COOK_FLAG => Self::Cook { out: directory },
            IMPORT_FLAG => Self::ImportTraining { directory },
            _ => {
                let Some(at) = args.iter().position(|arg| arg == SETTINGS_FLAG) else {
                    return Self::Missing {
                        flag: SETTINGS_FLAG.to_owned(),
                    };
                };
                match Self::value(&args, at) {
                    Ok(settings) => Self::ExportTraining {
                        out: directory,
                        settings: std::path::PathBuf::from(settings),
                    },
                    Err(invalid) => invalid,
                }
            }
        }
    }

    fn value(args: &[String], flag: usize) -> Result<&str, Self> {
        match args.get(flag + 1) {
            None => Err(Self::Missing {
                flag: args[flag].clone(),
            }),
            Some(value) if value.starts_with('-') => Err(Self::Flag {
                flag: args[flag].clone(),
                found: value.clone(),
            }),
            Some(value) => Ok(value),
        }
    }

    fn needs(flag: &str) -> &'static str {
        match flag {
            COOK_FLAG => "the directory to write the cooked content to",
            EXPORT_FLAG => "the directory to write the training data to",
            IMPORT_FLAG => "the directory that holds the trained networks",
            _ => "the settings file of the training to export",
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn in_headless_project<R>(
    what: &str,
    build: impl FnOnce(&mut App),
    content: concerto_app::plugins::ContentSettings,
    work: impl FnOnce(
        &App,
        &concerto_foundation::assets::asset_server::AssetServer,
    ) -> anyhow::Result<R>,
) -> anyhow::Result<R> {
    use anyhow::Context;
    use concerto_foundation::assets::{
        asset_server::AssetServer, derived::DerivedDataCache, registry::AssetRegistry,
        ContentAssetRoot,
    };

    init_logging();
    let project_root = std::path::PathBuf::from(content.project_root.with_context(|| {
        format!("{what} needs the project root that `content_registry!()` embeds")
    })?);
    let registry = AssetRegistry::parse(content.registry)
        .context("the embedded content registry is malformed")?;
    let mut app = App::new();
    build(&mut app);
    let server = app
        .get_resource::<AssetServer>()
        .with_context(|| format!("{what} needs an AssetServer; register AssetManagerPlugin"))?;
    server.publish_content_source(ContentAssetRoot::Directory(project_root.clone()), registry);
    server.set_derived_cache(DerivedDataCache::in_project(&project_root));
    work(&app, server)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "learned-motion-matching"))]
struct Training {
    lines: Vec<String>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "learned-motion-matching"))]
impl Training {
    fn export(
        build: impl FnOnce(&mut App),
        content: concerto_app::plugins::ContentSettings,
        settings: &std::path::Path,
        out: &std::path::Path,
    ) -> anyhow::Result<Self> {
        in_headless_project("a training export", build, content, |app, server| {
            let types = Self::types(app);
            let types = types.read();
            let exported = concerto_lmm::training::export_training(server, &types, settings, out)?;
            Ok(Self {
                lines: exported.lines(),
            })
        })
    }

    fn import(
        build: impl FnOnce(&mut App),
        content: concerto_app::plugins::ContentSettings,
        directory: &std::path::Path,
    ) -> anyhow::Result<Self> {
        in_headless_project("a training import", build, content, |app, server| {
            let types = Self::types(app);
            let types = types.read();
            let imported = concerto_lmm::training::import_training(server, &types, directory)?;
            Ok(Self {
                lines: imported.lines(),
            })
        })
    }

    fn types(app: &App) -> concerto_ecs::reflect::AppTypeRegistry {
        app.get_resource::<concerto_ecs::reflect::AppTypeRegistry>()
            .cloned()
            .unwrap_or_default()
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "learned-motion-matching"))]
fn report_training(result: anyhow::Result<Training>) -> i32 {
    match result {
        Ok(training) => {
            for line in &training.lines {
                println!("{line}");
            }
            0
        }
        Err(error) => {
            eprintln!("error: {error:#}");
            1
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
const COOK_MARKER: &str = ".concerto-cook";

/// Builds the `App` that `build` makes, with no GPU and no window, and cooks `content` into `out`.
///
/// Every file whose asset derives is written with its derived blob, and every other file that
/// has an uncooked section is written too, all without those sections. `out` must be missing,
/// empty, or a previous cook output, which it replaces.
///
/// # Errors
///
/// Returns an error when `content` has no project root or a malformed registry, when `build`
/// registers no [`AssetServer`](concerto_foundation::assets::asset_server::AssetServer), when
/// `out` holds anything but a previous cook output, or when reading, deriving or writing a
/// file fails.
#[cfg(not(target_arch = "wasm32"))]
pub fn cook(
    build: impl FnOnce(&mut App),
    content: concerto_app::plugins::ContentSettings,
    out: &std::path::Path,
) -> anyhow::Result<CookReport> {
    use anyhow::Context;

    in_headless_project("the cook", build, content, |_, server| {
        if out.exists() {
            let empty = std::fs::read_dir(out)
                .with_context(|| format!("failed to read '{}'", out.display()))?
                .next()
                .is_none();
            anyhow::ensure!(
                empty || out.join(COOK_MARKER).is_file(),
                "'{}' is not empty and is not a previous cook output, which holds a `{COOK_MARKER}` file",
                out.display()
            );
            std::fs::remove_dir_all(out)
                .with_context(|| format!("failed to remove '{}'", out.display()))?;
        }
        std::fs::create_dir_all(out)
            .with_context(|| format!("failed to create '{}'", out.display()))?;
        std::fs::write(out.join(COOK_MARKER), "")
            .with_context(|| format!("failed to write '{}'", out.join(COOK_MARKER).display()))?;
        server.cook(out)
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn report_cook(result: anyhow::Result<CookReport>) -> i32 {
    match result {
        Ok(report) => {
            for address in &report.cooked {
                println!("cooked {address}");
            }
            println!("cooked {} files", report.cooked.len());
            0
        }
        Err(error) => {
            eprintln!("error: {error:#}");
            1
        }
    }
}

/// The asset registry and project root the package's `build.rs` recorded through `concerto_asset_build::track_assets`.
#[macro_export]
macro_rules! content_registry {
    () => {
        $crate::app::plugins::ContentSettings {
            registry: include_str!(concat!(env!("OUT_DIR"), "/concerto_registry.toml")),
            project_root: option_env!("CONCERTO_PROJECT_ROOT"),
        }
    };
}

#[doc(hidden)]
pub fn init_logging() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = env_logger::try_init();
    }
    #[cfg(target_arch = "wasm32")]
    {
        console_error_panic_hook::set_once();
        let _ = console_log::init_with_level(log::Level::Debug);
    }
}

/// Registers all standard engine plugins in the conventional order.
#[derive(Default)]
pub struct DefaultPlugins;

impl Plugin for DefaultPlugins {
    fn build(&self, app: &mut App) {
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(AssetManagerPlugin)
            .register_plugin(TimePlugin)
            .register_plugin(WindowPlugin)
            .register_plugin(AudioPlugin);

        app.register_plugin(TransformPlugin)
            .register_plugin(CameraDirectorPlugin)
            .register_plugin(RenderPlugin)
            .register_plugin(ShapesPlugin)
            .register_plugin(SkyboxPlugin)
            .register_plugin(ShadowPipelinePlugin)
            .register_plugin(MaterialPlugin::<StandardMaterial>::default())
            .register_plugin(DepthOfFieldPlugin)
            .register_plugin(BloomPlugin)
            .register_plugin(AmbientOcclusionPlugin)
            .register_plugin(AutoExposurePlugin)
            .register_plugin(ParticlesPlugin);

        app.register_plugin(PhysicsPlugin)
            .register_plugin(MotionMatchingPlugin);
        #[cfg(feature = "learned-motion-matching")]
        app.register_plugin(concerto_neural::NeuralPlugin)
            .register_plugin(LearnedMotionMatchingPlugin)
            .register_plugin(GpuSkeletonPlugin);
        app.register_plugin(ProceduralAnimationPlugin)
            .register_plugin(AnimationPlugin)
            .register_plugin(RagdollPlugin)
            .register_plugin(ScenePlugin)
            .register_plugin(WorldGridPlugin)
            .register_plugin(NavigationPlugin)
            .register_plugin(GameplayPlugin)
            .register_plugin(UIPlugin);
    }
}

/// Builds an `App` with a GPU, no window and the mock audio backend, ready to step.
///
/// Returns `None` when there is no GPU adapter.
#[cfg(not(target_arch = "wasm32"))]
pub fn headless(build: impl FnOnce(&mut App)) -> Option<App> {
    use concerto_app::plugins::PluginsState;
    use concerto_audio::AudioBackend;
    use concerto_render::{draw_target::DrawTarget, gpu::Gpu};
    use concerto_window::plugin::Window;

    let gpu = pollster::block_on(Gpu::request(&Gpu::instance(None), None))?;
    let mut app = App::new();
    app.insert_resource(gpu)
        .insert_resource(DrawTarget::None)
        .insert_resource(Window::new((1280, 720), 1.0))
        .insert_resource(AudioBackend::Mock);
    build(&mut app);
    while app.plugin_state() != PluginsState::Ready {}
    app.finish_plugin_build();
    Some(app)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod cook_tests {
    use concerto_app::{plugins::ContentSettings, App};
    use concerto_foundation::assets::{
        content::{save_content_asset_into, ContentAssetParts},
        derived::{DerivedData, DerivedInputs},
        registry::AssetRegistry,
        Asset, AssetId, LoadableAsset,
    };
    use concerto_render::gpu::Gpu;
    use serde::{Deserialize, Serialize};

    use crate::DefaultPlugins;

    #[derive(Serialize, Deserialize)]
    struct Doubled {
        value: u64,
        #[serde(skip)]
        doubled: Option<u64>,
    }

    impl Asset for Doubled {
        fn name() -> &'static str {
            "Doubled"
        }
    }

    impl LoadableAsset for Doubled {}

    impl DerivedData for Doubled {
        const DERIVED_VERSION: u32 = 1;

        fn derived_inputs(&self) -> Vec<AssetId> {
            Vec::new()
        }

        fn derived_key(&self, _inputs: &DerivedInputs) -> anyhow::Result<u64> {
            Ok(self.value)
        }

        fn derive(
            &self,
            _inputs: &DerivedInputs,
            _progress: &mut dyn FnMut(usize, usize),
        ) -> anyhow::Result<Vec<u8>> {
            Ok((self.value * 2).to_le_bytes().to_vec())
        }

        fn apply_derived(&mut self, blob: &[u8]) -> anyhow::Result<()> {
            let bytes: [u8; 8] = blob.try_into()?;
            self.doubled = Some(u64::from_le_bytes(bytes));
            Ok(())
        }
    }

    fn recipe(app: &mut App) {
        app.register_plugin(DefaultPlugins)
            .register_derived_asset::<Doubled>();
        assert!(app.get_resource::<Gpu>().is_none());
    }

    struct DoubledProject {
        dir: tempfile::TempDir,
        registry: String,
    }

    impl DoubledProject {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut registry = AssetRegistry::new();
            save_content_asset_into(
                &Doubled {
                    value: 21,
                    doubled: None,
                },
                dir.path(),
                "content/doubled.gasset",
                &mut registry,
            )
            .unwrap();
            Self {
                dir,
                registry: registry.to_toml(),
            }
        }

        fn path(&self) -> &std::path::Path {
            self.dir.path()
        }

        fn cook(&self, out: &std::path::Path) -> anyhow::Result<super::CookReport> {
            super::cook(
                recipe,
                ContentSettings {
                    registry: &self.registry,
                    project_root: self.path().to_str(),
                },
                out,
            )
        }
    }

    #[test]
    fn a_cook_with_no_gpu_writes_each_derived_asset_and_its_blob_over_its_own_output_only() {
        let project = DoubledProject::new();
        let out = project.path().join("cooked");

        let report = project.cook(&out).unwrap();

        assert_eq!(report.cooked, vec!["content/doubled.gasset"]);
        let bytes = std::fs::read(out.join("content/doubled.gasset")).unwrap();
        let parts = ContentAssetParts::read(&bytes).unwrap();
        assert_eq!(parts.header.derived.map(|section| section.key), Some(21));
        assert_eq!(parts.derived_blob, Some(&42u64.to_le_bytes()[..]));

        std::fs::write(out.join("stale.gasset"), b"stale").unwrap();
        project.cook(&out).unwrap();
        assert!(!out.join("stale.gasset").exists());
        assert!(out.join("content/doubled.gasset").is_file());

        let mine = project.path().join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("notes.txt"), b"mine").unwrap();
        assert!(project.cook(&mine).is_err());
        assert_eq!(std::fs::read(mine.join("notes.txt")).unwrap(), b"mine");
        assert!(!mine.join("content").exists());
    }

    #[cfg(feature = "learned-motion-matching")]
    #[test]
    fn a_graph_holding_the_learned_node_loads_live() {
        use concerto_animation::graph::{AnimationGraph, AnimationNodeData};
        use concerto_ecs::reflect::AppTypeRegistry;
        use concerto_foundation::assets::{content::decode_content_asset, handle::AssetHandle};
        use concerto_lmm::LearnedMotionMatchingNode;

        let dir = tempfile::tempdir().unwrap();
        let address = "content/hero.gasset";
        let model = AssetHandle::weak(AssetId::new());
        save_content_asset_into(
            &AnimationGraph::from_node(LearnedMotionMatchingNode::new(model)),
            dir.path(),
            address,
            &mut AssetRegistry::new(),
        )
        .unwrap();
        let stored = std::fs::read(dir.path().join(address)).unwrap();
        let mut graph = decode_content_asset::<AnimationGraph>(&stored).unwrap().1;
        let mut app = App::new();
        recipe(&mut app);
        graph
            .make_live(&app.get_resource::<AppTypeRegistry>().unwrap().read(), None)
            .unwrap();
        assert!(
            graph
                .nodes()
                .all(|node| matches!(node, AnimationNodeData::Live { .. })),
            "{:?}",
            graph.load_warnings()
        );
    }
}
