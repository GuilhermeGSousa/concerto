use std::path::Path;

use anyhow::{ensure, Context};
use concerto_foundation::assets::{
    content::{save_content_asset_into, ContentAssetHeader},
    handle::AssetHandle,
    registry::AssetRegistry,
    Asset,
};
use concerto_neural::Network;

use super::{files::TrainedNetworks, settings::TrainingSettings};
use crate::model::{LearnedMotionModel, ModelNetworks};

struct OutputFile {
    name: &'static str,
    address: String,
    kind: &'static str,
}

impl OutputFile {
    fn check(&self, root: &Path) -> anyhow::Result<()> {
        let path = root.join(&self.address);
        if !path.exists() {
            return Ok(());
        }
        let header = ContentAssetHeader::read_file(&path)
            .with_context(|| format!("the {} cannot replace {}", self.name, self.address))?;
        ensure!(
            header.kind == self.kind && header.embedded.is_empty(),
            "the {} would be written to {}, which holds a {}",
            self.name,
            self.address,
            header.kind
        );
        Ok(())
    }
}

pub(super) struct OutputFiles {
    decompressor: OutputFile,
    stepper: OutputFile,
    projector: OutputFile,
    model: OutputFile,
}

impl OutputFiles {
    pub(super) fn of(settings: &TrainingSettings) -> Self {
        let network = |name: &'static str| OutputFile {
            name,
            address: settings.network_address(name),
            kind: Network::name(),
        };
        Self {
            decompressor: network("decompressor"),
            stepper: network("stepper"),
            projector: network("projector"),
            model: OutputFile {
                name: "model",
                address: settings.model.clone(),
                kind: LearnedMotionModel::name(),
            },
        }
    }

    pub(super) fn check(&self, root: &Path) -> anyhow::Result<()> {
        [
            &self.decompressor,
            &self.stepper,
            &self.projector,
            &self.model,
        ]
        .into_iter()
        .try_for_each(|file| file.check(root))
    }

    pub(super) fn write(
        &self,
        root: &Path,
        networks: &TrainedNetworks,
        mut model: LearnedMotionModel,
    ) -> anyhow::Result<()> {
        self.check(root)?;
        let mut written = AssetRegistry::new();
        let mut write = |file: &OutputFile, network: &Network| {
            save_content_asset_into(network, root, &file.address, &mut written)
                .map(AssetHandle::weak)
        };
        model.networks = ModelNetworks {
            decompressor: write(&self.decompressor, &networks.decompressor)?,
            stepper: write(&self.stepper, &networks.stepper)?,
            projector: write(&self.projector, &networks.projector)?,
        };
        save_content_asset_into(&model, root, &self.model.address, &mut written)?;
        Ok(())
    }
}
