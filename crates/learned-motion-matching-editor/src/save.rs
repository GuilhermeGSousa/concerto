use std::path::Path;

use anyhow::Context;
use concerto_app::InspectedAsset;
use concerto_foundation::assets::{
    Asset, AssetId,
    content::{decode_content_asset, save_content_asset_into},
    handle::AssetHandle,
    registry::AssetRegistry,
};
use concerto_learned_motion_matching::{LearnedMotionModel, TrainedModel};
use concerto_reflect::Reflect;

pub(crate) fn record() -> InspectedAsset {
    InspectedAsset {
        save: save_model,
        ..InspectedAsset::of::<LearnedMotionModel>()
    }
}

fn trained_on_disk(path: &Path) -> Option<TrainedModel> {
    let bytes = std::fs::read(path).ok()?;
    let (_, model) = decode_content_asset::<LearnedMotionModel>(&bytes).ok()?;
    model.trained().cloned()
}

fn save_model(
    value: &dyn Reflect,
    project_root: &Path,
    address: &str,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetId> {
    let edited = value
        .downcast_ref::<LearnedMotionModel>()
        .with_context(|| format!("the value to save is not a {}", LearnedMotionModel::name()))?;
    let mut model = LearnedMotionModel::new(AssetHandle::weak(edited.database.id()));
    model.training = edited.training;
    if let Some(trained) = trained_on_disk(&project_root.join(address)) {
        model = model.with_trained(trained);
    }
    save_content_asset_into(&model, project_root, address, registry)
}
