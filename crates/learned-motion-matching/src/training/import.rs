use std::{fs, path::Path};

use anyhow::{ensure, Context};
use concerto_foundation::assets::{
    asset_server::AssetServer,
    content::resave_content_asset,
    derived::DerivedInputs,
    registry::{AssetEntry, AssetRegistry},
};
use concerto_mesh::{JointName, Skeleton};
use concerto_reflect::TypeRegistry;

use super::{
    files::{Manifest, ModelDirectory},
    measure::Measurement,
    Content, ImportOutcome, ImportReport, ImportedModel,
};
use crate::model::{
    ErrorStats, LearnedMotionModel, StartState, TrainedModel, TrainedSource, TrainingReport,
};

/// Writes the networks trained in each model directory of `directory` into its model's file.
///
/// `directory` is one [`export_training`](super::export_training) wrote, whose model directories
/// a training has since added `decompressor.onnx`, `stepper.onnx`, `projector.onnx` and
/// `latent.bin` to. `server` gives the project, as for the export, and `types` makes the
/// channels live so that their widths are checked.
///
/// For each model directory, in name order, the import builds the three networks, checks them
/// with [`TrainedModel::validate`], measures them against the directory's dataset into a
/// [`TrainingReport`](crate::TrainingReport), and rewrites the model's file: the definition the
/// file holds at that moment, with a trained part made of the directory's `source.bin`, the
/// networks and the report. The file keeps its id.
///
/// A model directory fails, leaving its model's file untouched, when one of its files is missing
/// or does not decode, when its model or its skeleton is not in the registry, when a network has
/// the wrong width, or when a network gives a value that is not finite for a frame of the
/// dataset. The other directories are still imported, and the failed entry says why.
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
    Ok(ImportReport {
        models: names
            .into_iter()
            .map(|name| importer.import(directory, name))
            .collect(),
    })
}

impl TrainingReport {
    fn unmeasured(frames: usize) -> Self {
        let none = ErrorStats {
            mean: 0.0,
            p99: 0.0,
            max: 0.0,
        };
        Self {
            frames,
            pose_error: none,
            worst_bone: JointName::default(),
            step_drift: none,
            projection_error: none,
        }
    }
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
            Ok(report) => ImportOutcome::Trained(report),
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
        let unmeasured = TrainingReport::unmeasured(manifest.frames);
        let trained = TrainedModel::new(source, start, files.networks()?, unmeasured);
        let mut checked = trained.clone();
        checked.load_channels(self.types)?;
        let networks = checked.live()?;
        ensure!(
            networks.bone_count() == manifest.bones,
            "the decompressor writes {} bones where the dataset has {}",
            networks.bone_count(),
            manifest.bones
        );
        let report = Measurement {
            networks: &networks,
            manifest: &manifest,
            dataset: &dataset,
            latent: &latent,
            skeleton: &skeleton,
        }
        .report()?;
        self.save(entry, trained.with_report(report.clone()))?;
        Ok(report)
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

    fn save(&self, entry: &AssetEntry, trained: TrainedModel) -> anyhow::Result<()> {
        let model = self.content.model(entry)?.with_trained(trained);
        resave_content_asset(
            &model,
            &self.content.dir,
            &entry.address,
            &mut AssetRegistry::new(),
        )?;
        Ok(())
    }
}
