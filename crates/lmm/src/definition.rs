use std::path::Path;

use anyhow::{ensure, Context};
use concerto_asset_format::Tagged;
use concerto_foundation::{
    assets::{
        content::{read_content_without_uncooked, ContentAssetHeader},
        handle::AssetHandle,
        registry::{AssetEntry, AssetRegistry},
        Asset, AssetId, UncookedData,
    },
    hash::Fnv1a,
};
use concerto_mesh::JointName;
use concerto_motion_matching::MotionDatabase;
use concerto_neural::Network;
use concerto_reflect::{Reflect, ReflectDefault};

use crate::model::{LearnedMotionModel, ModelNetworks};

/// How a [`LearnedMotionModel`] is trained.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Tagged)]
#[reflect(Default)]
pub struct TrainingSettings {
    /// The length of the latent vector the networks carry beside the features.
    pub latent_dims: usize,
    /// The optimiser steps of each of the three trainings.
    pub iterations: usize,
    /// The seed of the training's random numbers.
    pub seed: u64,
}

impl Default for TrainingSettings {
    fn default() -> Self {
        Self {
            latent_dims: 32,
            iterations: 500_000,
            seed: 0,
        }
    }
}

/// The mean, the 99th percentile and the maximum of one error over the frames it was measured on.
#[derive(Clone, Copy, Debug, PartialEq, Tagged)]
pub struct ErrorStats {
    /// The mean.
    pub mean: f32,
    /// The 99th percentile.
    pub p99: f32,
    /// The maximum.
    pub max: f32,
}

/// How far the trained networks are from the database, measured with the engine's own runtime.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct TrainingReport {
    /// The database's frame count at training.
    pub frames: usize,
    /// The distance in metres between each bone's model-space position in the decompressed pose
    /// and in the database's, over every frame and bone.
    pub pose_error: ErrorStats,
    /// The bone with the largest pose error.
    pub worst_bone: JointName,
    /// The distance in normalised feature space between the Stepper's features after 0.2 s of
    /// steps and the database's.
    pub step_drift: ErrorStats,
    /// The distance in normalised feature space between a frame's features and the Projector's
    /// output for them as the query.
    pub projection_error: ErrorStats,
}

impl TrainingReport {
    /// The report as three lines: the pose error in centimetres, the step drift and the projection
    /// error.
    pub fn lines(&self) -> Vec<String> {
        vec![
            format!(
                "Pose error: mean {:.1} cm · p99 {:.1} cm · max {:.1} cm at {}",
                self.pose_error.mean * 100.0,
                self.pose_error.p99 * 100.0,
                self.pose_error.max * 100.0,
                &*self.worst_bone
            ),
            format!(
                "Step drift after 0.2 s: mean {:.2} · max {:.2}",
                self.step_drift.mean, self.step_drift.max
            ),
            format!(
                "Projection error: mean {:.2} · max {:.2}",
                self.projection_error.mean, self.projection_error.max
            ),
        ]
    }
}

pub(crate) struct NetworkFile {
    pub(crate) name: &'static str,
    pub(crate) address: String,
}

pub(crate) struct NetworkFiles {
    pub(crate) decompressor: NetworkFile,
    pub(crate) stepper: NetworkFile,
    pub(crate) projector: NetworkFile,
}

impl NetworkFiles {
    pub(crate) fn of(model: &AssetEntry) -> Self {
        let stem = model
            .address
            .strip_suffix(".gasset")
            .unwrap_or(&model.address);
        let file = |name: &'static str| NetworkFile {
            name,
            address: format!("{stem}.{name}.gasset"),
        };
        Self {
            decompressor: file("decompressor"),
            stepper: file("stepper"),
            projector: file("projector"),
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &NetworkFile> {
        [&self.decompressor, &self.stepper, &self.projector].into_iter()
    }
}

pub(crate) struct FoundNetwork {
    pub(crate) entry: AssetEntry,
    pub(crate) hash: u64,
}

impl FoundNetwork {
    fn of(
        record: &[u8],
        id: AssetId,
        entry: impl FnOnce(ContentAssetHeader) -> AssetEntry,
    ) -> Option<Self> {
        let (header, payload) = ContentAssetHeader::read(record).ok()?;
        if header.asset_id != id || header.kind != Network::name() {
            return None;
        }
        let mut hash = Fnv1a::new();
        hash.raw(payload);
        Some(Self {
            entry: entry(header),
            hash: hash.finish(),
        })
    }
}

impl NetworkFile {
    pub(crate) fn check_writable(&self, root: &Path) -> anyhow::Result<()> {
        let path = root.join(&self.address);
        if !path.exists() {
            return Ok(());
        }
        let header = ContentAssetHeader::read_file(&path)
            .with_context(|| format!("the {} cannot replace {}", self.name, self.address))?;
        ensure!(
            header.kind == Network::name() && header.embedded.is_empty(),
            "the {} would be written to {}, which holds a {}",
            self.name,
            self.address,
            header.kind
        );
        Ok(())
    }

    pub(crate) fn find(
        &self,
        root: &Path,
        registry: &AssetRegistry,
        id: AssetId,
    ) -> anyhow::Result<FoundNetwork> {
        let registered = registry.get(id).and_then(|entry| {
            let record = entry.read_record_without_uncooked(root).ok()?;
            FoundNetwork::of(&record, id, |_| entry.clone())
        });
        if let Some(found) = registered {
            return Ok(found);
        }
        read_content_without_uncooked(&root.join(&self.address))
            .ok()
            .and_then(|record| {
                FoundNetwork::of(&record, id, |header| AssetEntry {
                    id,
                    address: self.address.clone(),
                    kind: header.kind,
                    provenance: header.provenance,
                    embedded_in: None,
                })
            })
            .with_context(|| {
                let address = registry
                    .get(id)
                    .map_or_else(|| self.address.clone(), AssetEntry::location);
                format!("the {} is not at {address}", self.name)
            })
    }

    fn check_hash(
        &self,
        root: &Path,
        registry: &AssetRegistry,
        id: AssetId,
        expected: u64,
    ) -> anyhow::Result<()> {
        ensure!(
            self.find(root, registry, id)?.hash == expected,
            "the {} is not the one the training wrote",
            self.name
        );
        Ok(())
    }
}

/// A hash of each network's file as a training's import wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Tagged)]
pub struct NetworkHashes {
    decompressor: u64,
    stepper: u64,
    projector: u64,
}

impl NetworkHashes {
    pub(crate) fn read(
        root: &Path,
        registry: &AssetRegistry,
        files: &NetworkFiles,
        networks: &ModelNetworks,
    ) -> anyhow::Result<Self> {
        let hash = |file: &NetworkFile, network: &AssetHandle<Network>| {
            anyhow::Ok(file.find(root, registry, network.id())?.hash)
        };
        Ok(Self {
            decompressor: hash(&files.decompressor, &networks.decompressor)?,
            stepper: hash(&files.stepper, &networks.stepper)?,
            projector: hash(&files.projector, &networks.projector)?,
        })
    }

    pub(crate) fn check(
        &self,
        root: &Path,
        registry: &AssetRegistry,
        files: &NetworkFiles,
        networks: &ModelNetworks,
    ) -> anyhow::Result<()> {
        let check = |file: &NetworkFile, network: &AssetHandle<Network>, expected: u64| {
            file.check_hash(root, registry, network.id(), expected)
        };
        check(
            &files.decompressor,
            &networks.decompressor,
            self.decompressor,
        )?;
        check(&files.stepper, &networks.stepper, self.stepper)?;
        check(&files.projector, &networks.projector, self.projector)
    }
}

/// What the import of a training records about it beside the model.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct TrainingResult {
    pub(crate) key: u64,
    pub(crate) networks: NetworkHashes,
    pub(crate) report: TrainingReport,
}

impl TrainingResult {
    /// The [training key](ModelTraining::training_key) the networks were trained from, as the
    /// export recorded it.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// How far the networks are from the database.
    pub fn report(&self) -> &TrainingReport {
        &self.report
    }
}

/// What a [`LearnedMotionModel`] is trained from, and what its last training gave.
///
/// It is the uncooked section of the model's file: the editor and the training read it, a load
/// skips it and a cook leaves it out. `database` and `settings` are the definition an author
/// edits, and the [`result`](Self::result) is written by the import of a training.
#[derive(Reflect, Clone, Default, Tagged)]
#[reflect(Default)]
pub struct ModelTraining {
    /// The database the model is trained from.
    pub database: AssetHandle<MotionDatabase>,
    /// How the model is trained.
    pub settings: TrainingSettings,
    #[reflect(skip)]
    #[tagged(default)]
    result: Option<TrainingResult>,
}

impl UncookedData for ModelTraining {
    type Asset = LearnedMotionModel;
}

impl ModelTraining {
    /// The definition of a model trained from `database` with the default settings, not trained
    /// yet.
    pub fn new(database: AssetHandle<MotionDatabase>) -> Self {
        Self {
            database,
            ..Self::default()
        }
    }

    /// The training section of the model `entry` names, read from its file under `root`.
    ///
    /// It is the default one when the file has none, as a new model's has.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or is malformed, or when its section does not
    /// decode.
    pub fn read(root: &Path, entry: &AssetEntry) -> anyhow::Result<Self> {
        Ok(entry.read_uncooked::<Self>(root)?.unwrap_or_default())
    }

    /// What the model's last training gave, or `None` before the first.
    ///
    /// It says nothing about an untrained model, whose file may still hold one.
    pub fn result(&self) -> Option<&TrainingResult> {
        self.result.as_ref()
    }

    /// This definition with the result `on_disk` holds, which a save of an edited definition
    /// writes so that it never undoes a training imported meanwhile.
    pub fn edited(self, on_disk: Self) -> Self {
        Self {
            result: on_disk.result,
            ..self
        }
    }

    pub(crate) fn with_result(self, result: TrainingResult) -> Self {
        Self {
            result: Some(result),
            ..self
        }
    }
}
