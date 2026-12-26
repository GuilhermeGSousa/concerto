use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, ensure};
use concerto::{
    app::{App, plugins::AssetManagerPlugin},
    ecs::reflect::AppTypeRegistry,
    foundation::assets::{
        Asset, AssetId, ContentAssetRoot,
        asset_server::AssetServer,
        content::{decode_content_asset, save_content_asset_into},
        handle::AssetHandle,
        registry::AssetRegistry,
    },
};
use concerto_lmm::{
    LearnedMotionModel,
    training::{export_training, import_training},
};
use concerto_motion_matching::{
    BonePositions, BoneVelocities, JointAxis, MotionDatabase, MotionEntry, SimulationBoneSettings,
    SimulationFacing, TrajectoryDirections, TrajectoryPositions,
};

use crate::{
    gait::{KEYS_PER_SECOND, Routine},
    mannequin::Mannequin,
    trained::{ModelNumbers, TrainedFiles},
};

const SKELETON: &str = "content/mannequin.gasset";
const DATABASE: &str = "content/locomotion.gasset";
const MODEL: &str = "content/learned/crowd.gasset";
const SETTINGS: &str = "crowd.toml";
const TRAINING: &str = "training";
const LATENT: u32 = 32;
const POSITION_WINDOW: usize = 15;
const FACING_WINDOW: usize = 31;

pub struct Training {
    pub work: PathBuf,
    pub iterations: u32,
    pub python: String,
}

impl Training {
    pub const ITERATIONS: u32 = 13_000;
    pub const PYTHON: &'static str = "python3";

    pub fn run(&self) -> anyhow::Result<()> {
        let mut app = App::new();
        app.register_plugin(AssetManagerPlugin)
            .register_type::<BonePositions>()
            .register_type::<BoneVelocities>()
            .register_type::<TrajectoryPositions>()
            .register_type::<TrajectoryDirections>();
        let server = app
            .get_resource::<AssetServer>()
            .context("the asset plugin gives no asset server")?
            .clone();
        let types = app
            .get_resource::<AppTypeRegistry>()
            .context("the app has no type registry")?
            .clone();
        let types = types.read();

        server.publish_content_source(
            ContentAssetRoot::Directory(self.work.clone()),
            self.content()?,
        );
        let out = self.work.join(TRAINING);
        let exported = export_training(&server, &types, &self.settings()?, &out)?;
        println!("{exported}");
        self.train(&out)?;
        let imported = import_training(&server, &types, &out)?;
        println!("{imported}");
        self.collect(&out)?.write()
    }

    fn content(&self) -> anyhow::Result<AssetRegistry> {
        let mut registry = AssetRegistry::new();
        let skeleton = self.save(&Mannequin::skeleton(), SKELETON, &mut registry)?;
        let routines = Routine::all();
        let mut entries = Vec::with_capacity(routines.len());
        for routine in &routines {
            let address = format!("content/clips/{}.gasset", routine.name);
            let clip = self.save(&routine.clip(), &address, &mut registry)?;
            entries.push(MotionEntry {
                clip: AssetHandle::weak(clip),
                ranges: Vec::new(),
                mirrored: false,
            });
        }
        let database = MotionDatabase {
            skeleton: AssetHandle::weak(skeleton),
            entries,
            rate: KEYS_PER_SECOND,
            speed: 1.0,
            simulation: SimulationBoneSettings {
                position_joint: "Hips".into(),
                facing_joint: "Hips".into(),
                facing: SimulationFacing::Along(JointAxis::Z),
                position_window: POSITION_WINDOW,
                facing_window: FACING_WINDOW,
            },
            ..MotionDatabase::default()
        };
        self.save(&database, DATABASE, &mut registry)?;
        let seconds: f32 = routines.iter().map(Routine::seconds).sum();
        println!(
            "generated {} clips, {seconds:.1} s at {KEYS_PER_SECOND} keys a second",
            routines.len()
        );
        Ok(registry)
    }

    fn save<A: Asset>(
        &self,
        asset: &A,
        address: &str,
        registry: &mut AssetRegistry,
    ) -> anyhow::Result<AssetId> {
        let file = self.work.join(address);
        let directory = file.parent().context("a content address has a directory")?;
        std::fs::create_dir_all(directory)
            .with_context(|| format!("failed to create '{}'", directory.display()))?;
        save_content_asset_into(asset, &self.work, address, registry)
    }

    fn settings(&self) -> anyhow::Result<PathBuf> {
        let file = self.work.join(SETTINGS);
        let text = format!(
            "model = \"{MODEL}\"\ndatabase = \"{DATABASE}\"\nlatent_dims = {LATENT}\niterations = {}\nseed = 0\n",
            self.iterations
        );
        std::fs::write(&file, text)
            .with_context(|| format!("failed to write '{}'", file.display()))?;
        Ok(file)
    }

    fn train(&self, out: &Path) -> anyhow::Result<()> {
        let status = Command::new(&self.python)
            .arg(out.join("train.py"))
            .arg(out)
            .status()
            .with_context(|| format!("failed to run '{}'", self.python))?;
        ensure!(status.success(), "the training script ended with {status}");
        Ok(())
    }

    fn collect(&self, out: &Path) -> anyhow::Result<TrainedFiles> {
        let read = |file: PathBuf| {
            std::fs::read(&file).with_context(|| format!("failed to read '{}'", file.display()))
        };
        let model = decode_content_asset::<LearnedMotionModel>(&read(self.work.join(MODEL))?)?.1;
        Ok(TrainedFiles {
            decompressor: read(out.join(TrainedFiles::DECOMPRESSOR))?,
            stepper: read(out.join(TrainedFiles::STEPPER))?,
            projector: read(out.join(TrainedFiles::PROJECTOR))?,
            numbers: toml::to_string(&ModelNumbers::of(model))
                .context("the model's numbers do not serialize")?,
        })
    }
}

impl ModelNumbers {
    fn of(model: LearnedMotionModel) -> Self {
        Self {
            rate: model.rate,
            sample_dt: model.trajectory.sample_dt,
            sample_count: model.trajectory.sample_count,
            offset: model.normalisation.offset,
            divisors: model.normalisation.divisors,
            features: model.start.features,
            latent: model.start.latent,
        }
    }
}

impl TrainedFiles {
    fn write(&self) -> anyhow::Result<()> {
        let directory = Path::new(Self::DIRECTORY);
        std::fs::create_dir_all(directory)
            .with_context(|| format!("failed to create '{}'", directory.display()))?;
        let write = |name: &str, bytes: &[u8]| {
            let file = directory.join(name);
            std::fs::write(&file, bytes)
                .with_context(|| format!("failed to write '{}'", file.display()))?;
            println!("wrote {} ({} bytes)", file.display(), bytes.len());
            anyhow::Ok(())
        };
        write(Self::DECOMPRESSOR, &self.decompressor)?;
        write(Self::STEPPER, &self.stepper)?;
        write(Self::PROJECTOR, &self.projector)?;
        write(Self::NUMBERS, self.numbers.as_bytes())
    }
}
