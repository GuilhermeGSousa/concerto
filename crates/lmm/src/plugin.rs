use concerto_animation::{param::Param, plugin::AnimationAppExt};
use concerto_app::{plugins::Plugin, App};
use concerto_foundation::assets::handle::AssetHandle;
use concerto_neural::Network;
#[cfg(not(target_arch = "wasm32"))]
use {
    crate::definition::{ModelTraining, TrainingSettings},
    concerto_motion_matching::MotionDatabase,
};

use crate::{model::LearnedMotionModel, node::LearnedMotionMatchingNode};

/// Registers the [`LearnedMotionModel`] and [`Network`] assets, the types the model and its node
/// name, and the [`LearnedMotionMatchingNode`].
///
/// It adds no system: the node runs in the animation player's update. It needs an `AssetServer`.
pub struct LearnedMotionMatchingPlugin;

impl Plugin for LearnedMotionMatchingPlugin {
    fn build(&self, app: &mut App) {
        app.register_asset::<Network>()
            .register_asset::<LearnedMotionModel>()
            .register_type::<AssetHandle<LearnedMotionModel>>()
            .register_type::<Param<f32>>()
            .register_animation_node::<LearnedMotionMatchingNode>();
        #[cfg(not(target_arch = "wasm32"))]
        app.register_type::<ModelTraining>()
            .register_type::<TrainingSettings>()
            .register_type::<AssetHandle<MotionDatabase>>();
    }
}
