use std::path::Path;

use anyhow::Context;
use concerto_app::{DecodedAsset, InspectedAsset};
use concerto_foundation::assets::{
    Asset, AssetId, CreatableAsset,
    content::{
        ContentAssetHeader, ContentFile, decode_content_asset, decode_uncooked,
        save_content_asset_into, save_content_asset_with_uncooked,
    },
    registry::AssetRegistry,
};
use concerto_lmm::{LearnedMotionModel, ModelTraining};
use concerto_reflect::Reflect;

pub(crate) fn record() -> InspectedAsset {
    InspectedAsset {
        kind: LearnedMotionModel::name(),
        create,
        decode,
        save,
    }
}

struct ModelOnDisk {
    header: ContentAssetHeader,
    model: LearnedMotionModel,
    training: ModelTraining,
}

impl ModelOnDisk {
    fn decode(bytes: &[u8]) -> anyhow::Result<Self> {
        let (header, model) = decode_content_asset::<LearnedMotionModel>(bytes)?;
        let training = ContentFile::parse(bytes)?
            .host()?
            .uncooked_section()
            .map(|section| {
                decode_uncooked::<ModelTraining>(&section.kind, section.version, &section.bytes)
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            header,
            model,
            training,
        })
    }
}

fn create(
    project_root: &Path,
    address: &str,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetId> {
    save_content_asset_into(
        &LearnedMotionModel::new_asset(),
        project_root,
        address,
        registry,
    )
}

fn decode(bytes: &[u8]) -> anyhow::Result<DecodedAsset> {
    let read = ModelOnDisk::decode(bytes)?;
    Ok(DecodedAsset {
        id: read.header.asset_id,
        value: Box::new(read.training),
    })
}

fn save(
    value: &dyn Reflect,
    project_root: &Path,
    address: &str,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetId> {
    let edited = value
        .downcast_ref::<ModelTraining>()
        .context("the value to save is not a ModelTraining")?;
    let unreadable = || format!("{address} cannot be read back, so it was not saved");
    let bytes = std::fs::read(project_root.join(address)).with_context(unreadable)?;
    let on_disk = ModelOnDisk::decode(&bytes).with_context(unreadable)?;
    save_content_asset_with_uncooked(
        &on_disk.model,
        &edited.clone().edited(on_disk.training),
        project_root,
        address,
        registry,
    )
}
