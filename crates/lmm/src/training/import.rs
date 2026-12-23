use std::{fs, path::Path};

use anyhow::{ensure, Context};
use concerto_foundation::assets::{
    asset_server::AssetServer,
    content::{save_content_asset_into, save_content_asset_with_uncooked},
    derived::DerivedInputs,
    handle::AssetHandle,
    registry::{AssetEntry, AssetRegistry},
};
use concerto_mesh::Skeleton;
use concerto_neural::Network;
use concerto_reflect::TypeRegistry;

use super::{
    files::{Manifest, ModelDirectory, TrainedNetworks, TrainedSource},
    measure::Measurement,
    Content, ImportOutcome, ImportReport, ImportedModel, ImportedTraining,
};
use crate::{
    definition::{
        ModelTraining, NetworkFile, NetworkFiles, NetworkHashes, TrainingReport, TrainingResult,
    },
    model::{LearnedMotionModel, ModelNetworks, Networks, Normalisation, StartState, TrainedModel},
};

/// Writes the networks trained in each model directory of `directory` beside its model, and the
/// model that plays them.
///
/// `directory` is one [`export_training`](super::export_training) wrote, whose model directories
/// a training has since added `decompressor.onnx`, `stepper.onnx`, `projector.onnx` and
/// `latent.bin` to. `server` gives the project, as for the export, and `types` makes the
/// channels live so that their widths are checked.
///
/// For each model directory, in name order, the import builds the three networks, checks their
/// widths and measures them against the directory's dataset into a
/// [`TrainingReport`](crate::TrainingReport). For a model at `content/hero.gasset` it then writes
/// `content/hero.decompressor.gasset`, `content/hero.stepper.gasset` and
/// `content/hero.projector.gasset`, and last the model's file: what it plays, and the
/// [`ModelTraining`](crate::ModelTraining) the file holds at that moment with the new result. A
/// file that is already there keeps its id.
///
/// A model directory fails, leaving the model's file and its networks untouched, when one of its
/// files is missing or does not decode, when its model or its skeleton is not in the registry,
/// when a network has the wrong width, when a network gives a value that is not finite for a frame
/// of the dataset, or when something that is not a network is where one would be written. The other
/// directories are still imported, and the failed entry says why. A write that fails can leave new
/// networks beside the old model, which then reads as
/// [`NetworksChanged`](crate::Freshness::NetworksChanged).
///
/// # Errors
///
/// Returns an error when the content root is not a directory or `directory` cannot be read. A
/// model directory that fails is no error; its entry says why.
///
/// # Panics
///
/// Panics if a thread panicked while holding one of `server`'s locks.
pub fn import_training(
    server: &AssetServer,
    types: &TypeRegistry,
    directory: &Path,
) -> anyhow::Result<ImportReport> {
    let content = Content::of(server)?;
    let unreadable = || format!("failed to read '{}'", directory.display());
    let mut names = Vec::new();
    for entry in fs::read_dir(directory).with_context(unreadable)? {
        let entry = entry.with_context(unreadable)?;
        if entry.path().is_dir() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    let importer = Importer {
        content: &content,
        types,
    };
    let mut models: Vec<ImportedModel> = names
        .into_iter()
        .map(|name| importer.import(directory, name))
        .collect();
    for imported in &mut models {
        importer.name_copies(imported)?;
    }
    Ok(ImportReport { models })
}

struct Importer<'a> {
    content: &'a Content,
    types: &'a TypeRegistry,
}

impl Importer<'_> {
    fn import(&self, directory: &Path, name: String) -> ImportedModel {
        let files = ModelDirectory::at(directory.join(&name));
        let source = files.source();
        let entry = source
            .as_ref()
            .ok()
            .and_then(|source| self.content.registry.get(source.model));
        let outcome = match source.and_then(|source| self.train(&files, source)) {
            Ok(report) => ImportOutcome::Trained(ImportedTraining {
                report,
                played_by: Vec::new(),
            }),
            Err(error) => ImportOutcome::Failed {
                reason: format!("{error:#}"),
            },
        };
        ImportedModel {
            directory: name,
            address: entry.map(AssetEntry::location),
            outcome,
        }
    }

    fn train(
        &self,
        files: &ModelDirectory,
        source: TrainedSource,
    ) -> anyhow::Result<TrainingReport> {
        let entry = self
            .content
            .registry
            .get(source.model)
            .filter(|entry| entry.is::<LearnedMotionModel>())
            .with_context(|| {
                format!(
                    "the content registry holds no LearnedMotionModel {}",
                    source.model.simple_hex()
                )
            })?;
        let manifest = files.manifest()?;
        let dataset = files.dataset(&manifest)?;
        let latent = files.latent(&manifest)?;
        let skeleton = self.skeleton(&source, &manifest)?;
        ensure!(
            source.offset.len() == manifest.features,
            "the source of the training has {} features where its manifest has {}",
            source.offset.len(),
            manifest.features
        );
        let start = StartState {
            features: dataset.features(0).to_vec(),
            latent: latent.row(0).to_vec(),
        };
        let key = source.key;
        let networks = files.networks()?;
        let trained = source.trained(start);
        self.check(&trained, networks.as_networks(), manifest.bones)?;
        let report = Measurement {
            networks: networks.as_networks(),
            manifest: &manifest,
            dataset: &dataset,
            latent: &latent,
            skeleton: &skeleton,
        }
        .report()?;
        self.save(entry, trained, &networks, key, &report)?;
        Ok(report)
    }

    fn check(
        &self,
        trained: &TrainedModel,
        networks: Networks,
        expected: usize,
    ) -> anyhow::Result<()> {
        let mut checked = trained.clone();
        checked.load_channels(self.types)?;
        checked.check_lengths()?;
        let bones = networks.check(&checked)?;
        ensure!(
            bones == expected,
            "the decompressor writes {bones} bones where the dataset has {expected}"
        );
        Ok(())
    }

    fn skeleton(&self, source: &TrainedSource, manifest: &Manifest) -> anyhow::Result<Skeleton> {
        let content = self.content;
        let id = source.skeleton.id();
        let inputs =
            pollster::block_on(DerivedInputs::read(&content.root, &content.registry, &[id]))
                .with_context(|| format!("the skeleton {} cannot be read", id.simple_hex()))?;
        let skeleton: Skeleton = inputs.decode(id)?;
        ensure!(
            skeleton.bone_count() == manifest.bones,
            "the skeleton has {} bones where the dataset has {}",
            skeleton.bone_count(),
            manifest.bones
        );
        Ok(skeleton)
    }

    fn save(
        &self,
        entry: &AssetEntry,
        mut trained: TrainedModel,
        networks: &TrainedNetworks,
        key: u64,
        report: &TrainingReport,
    ) -> anyhow::Result<()> {
        let root = &self.content.dir;
        let files = NetworkFiles::of(entry);
        files
            .iter()
            .try_for_each(|file| file.check_writable(root))?;
        let training = ModelTraining::read(root, entry)?;
        let mut written = AssetRegistry::new();
        let mut write = |file: &NetworkFile, network: &Network| {
            save_content_asset_into(network, root, &file.address, &mut written)
                .map(AssetHandle::weak)
        };
        trained.networks = ModelNetworks {
            decompressor: write(&files.decompressor, &networks.decompressor)?,
            stepper: write(&files.stepper, &networks.stepper)?,
            projector: write(&files.projector, &networks.projector)?,
        };
        let hashes = NetworkHashes::read(root, &written, &files, &trained.networks)?;
        save_content_asset_with_uncooked(
            &LearnedMotionModel::trained_from(trained),
            &training.with_result(TrainingResult {
                key,
                networks: hashes,
                report: report.clone(),
            }),
            root,
            &entry.address,
            &mut written,
        )?;
        Ok(())
    }

    fn played_by_others(&self, address: &str) -> anyhow::Result<Vec<String>> {
        let content = self.content;
        let entries = content.models(None)?;
        let networks = |entry: &AssetEntry| {
            let file = content.model(entry).ok()?;
            Some(file.model.trained()?.networks.clone())
        };
        let Some(written) = entries
            .iter()
            .find(|entry| entry.location() == address)
            .and_then(|entry| networks(entry))
        else {
            return Ok(Vec::new());
        };
        Ok(entries
            .into_iter()
            .filter(|entry| entry.location() != address)
            .filter(|entry| networks(entry).is_some_and(|other| other.shares_one_with(&written)))
            .map(AssetEntry::location)
            .collect())
    }

    fn name_copies(&self, imported: &mut ImportedModel) -> anyhow::Result<()> {
        if let (Some(address), ImportOutcome::Trained(training)) =
            (&imported.address, &mut imported.outcome)
        {
            training.played_by = self.played_by_others(address)?;
        }
        Ok(())
    }
}

impl TrainedSource {
    fn trained(self, start: StartState) -> TrainedModel {
        TrainedModel {
            networks: ModelNetworks::default(),
            skeleton: self.skeleton,
            channels: self.channels,
            trajectory: self.trajectory,
            rate: self.rate,
            normalisation: Normalisation {
                offset: self.offset,
                divisors: self.divisors,
            },
            start,
        }
    }
}
