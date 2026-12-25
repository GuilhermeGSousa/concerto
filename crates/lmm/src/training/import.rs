use std::path::Path;

use anyhow::{ensure, Context};
use concerto_foundation::assets::{asset_server::AssetServer, derived::DerivedInputs};
use concerto_mesh::Skeleton;
use concerto_reflect::TypeRegistry;

use super::{
    files::{Manifest, TrainedSource, TrainingDirectory},
    measure::Measurement,
    output::OutputFiles,
    Content, ImportedTraining,
};
use crate::model::{LearnedMotionModel, ModelNetworks, Networks, Normalisation, StartState};

/// Writes the networks trained in `directory`, and the model that plays them, into the project.
///
/// `directory` is one that [`export_training`](super::export_training) wrote and the training
/// script then trained in. Its `settings.toml` says where the model goes. The three networks go
/// beside it: for `content/a/hero.gasset`, to `content/a/hero.decompressor.gasset`,
/// `hero.stepper.gasset` and `hero.projector.gasset`. A file already at one of the four addresses
/// is replaced and keeps its id, so what refers to it still does.
///
/// Everything is checked before anything is written: the networks' widths, the bones, that every
/// output over the dataset is finite, and that none of the four files holds another kind of asset.
/// The networks are written first and the model last.
///
/// `server` gives the project: its content root, which must be a directory, and its registry, for
/// the skeleton. `types` makes the feature channels live. Nothing is loaded through `server`.
///
/// # Errors
///
/// Returns an error when a file of `directory` is missing or does not decode, when a check fails,
/// when the skeleton cannot be read, or when a file cannot be written. Only that last one can
/// leave some of the four files written.
///
/// # Panics
///
/// Panics if a thread panicked while holding one of `server`'s locks.
pub fn import_training(
    server: &AssetServer,
    types: &TypeRegistry,
    directory: &Path,
) -> anyhow::Result<ImportedTraining> {
    let content = Content::of(server)?;
    let files = TrainingDirectory::at(directory);
    let settings = files.settings()?;
    let source = files.source()?;
    let manifest = files.manifest()?;
    let dataset = files.dataset(&manifest)?;
    let latent = files.latent(&manifest)?;
    let skeleton = source.skeleton(&content, &manifest)?;
    ensure!(
        source.offset.len() == manifest.features,
        "the source of the training has {} features where its manifest has {}",
        source.offset.len(),
        manifest.features
    );
    let networks = files.networks()?;
    let model = source.model(StartState {
        features: dataset.features(0).to_vec(),
        latent: latent.row(0).to_vec(),
    });
    model.check_trained(types, networks.as_networks(), manifest.bones)?;
    let report = Measurement {
        networks: networks.as_networks(),
        manifest: &manifest,
        dataset: &dataset,
        latent: &latent,
        skeleton: &skeleton,
    }
    .report()?;
    OutputFiles::of(&settings).write(&content.dir, &networks, model)?;
    Ok(ImportedTraining {
        model: settings.model,
        report,
    })
}

impl LearnedMotionModel {
    fn check_trained(
        &self,
        types: &TypeRegistry,
        networks: Networks,
        expected: usize,
    ) -> anyhow::Result<()> {
        let mut checked = self.clone();
        checked.load_channels(types)?;
        checked.check_lengths()?;
        let bones = networks.check(&checked)?;
        ensure!(
            bones == expected,
            "the decompressor writes {bones} bones where the dataset has {expected}"
        );
        Ok(())
    }
}

impl TrainedSource {
    fn skeleton(&self, content: &Content, manifest: &Manifest) -> anyhow::Result<Skeleton> {
        let id = self.skeleton.id();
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

    fn model(self, start: StartState) -> LearnedMotionModel {
        LearnedMotionModel {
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
