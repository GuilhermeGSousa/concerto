use concerto_app::{
    edit_time::AtEditTime,
    plugins::Plugin,
    schedule_groups::{LateUpdate, Update},
    App,
};
use concerto_lmm::LearnedMotionModel;
use concerto_mesh::{Mesh, Skeleton};
use concerto_neural::Network;
use concerto_render::assets::material::StandardMaterial;

use crate::{
    input::{prepare_gpu_skeleton_inputs, ModelQueries},
    skeleton::GpuSkeleton,
    status::{validate_gpu_skeletons, GpuSkeletonStatus},
};

/// Registers [`GpuSkeleton`] and [`GpuSkeletonStatus`], with the systems that keep each
/// character's status and decide when it searches.
///
/// The status is kept in `Update`, in a game and while editing. In `LateUpdate`, in a game only,
/// each playing character's searches are timed, and a search that is due takes its trajectory
/// from the character's [`PredictedTrajectory`](concerto_motion_matching::PredictedTrajectory),
/// so a trajectory written in `Update` is read in the frame it is written.
///
/// It registers the asset types its systems read, so it needs an `AssetServer`, and it needs
/// `Time`. Building it needs no GPU.
pub struct GpuSkeletonPlugin;

impl Plugin for GpuSkeletonPlugin {
    fn build(&self, app: &mut App) {
        app.register_asset::<LearnedMotionModel>()
            .register_asset::<Network>()
            .register_asset::<Skeleton>()
            .register_asset::<Mesh>()
            .register_asset::<StandardMaterial>()
            .register_type::<GpuSkeleton>()
            .register_type::<GpuSkeletonStatus>()
            .insert_resource(ModelQueries::default())
            .add_system(Update, validate_gpu_skeletons.at_edit_time())
            .add_system(LateUpdate, prepare_gpu_skeleton_inputs);
    }
}
