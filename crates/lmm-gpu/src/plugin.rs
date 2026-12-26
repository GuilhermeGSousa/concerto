use concerto_app::{
    edit_time::AtEditTime,
    plugins::Plugin,
    schedule_groups::{Extract, LateUpdate, Render, Update},
    App,
};
use concerto_ecs::IntoSystemConfig;
use concerto_lmm::LearnedMotionModel;
use concerto_mesh::{Mesh, Skeleton};
use concerto_neural::Network;
use concerto_render::{
    assets::material::StandardMaterial,
    capabilities::RenderCapabilities,
    device::RenderDevice,
    gpu::Gpu,
    render_asset::{PrepareRenderAssets, RenderAssetPlugin},
    sets::RenderSet,
};

use crate::{
    crowd::GpuCrowds,
    extract::extract_gpu_skeletons,
    input::{prepare_gpu_skeleton_inputs, ModelQueries},
    model::GpuModel,
    passes::{animate_gpu_skeletons, GpuSkeletonPipelines},
    skeleton::GpuSkeleton,
    status::{validate_gpu_skeletons, GpuSkeletonStatus},
};

/// Registers [`GpuSkeleton`] and [`GpuSkeletonStatus`], with the systems that keep each
/// character's status, decide when it searches, and animate and draw it on the GPU.
///
/// The status is kept in `Update`, in a game and while editing. In `LateUpdate`, in a game only,
/// each playing character's searches are timed, and a search that is due takes its trajectory
/// from the character's [`PredictedTrajectory`](concerto_motion_matching::PredictedTrajectory),
/// so a trajectory written in `Update` is read in the frame it is written.
///
/// In the render world, each playing character is given a place among the characters of its
/// model and a bone palette in
/// [`SkinPalettes`](concerto_render::skin_palette::SkinPalettes), and compute passes recorded in
/// [`RenderSet::Animate`] write that palette each frame, so the character is drawn where its
/// entity stands, in the pose its model gives. A character that waits or is refused, and every
/// character on an adapter without
/// [`gpu_skinning`](RenderCapabilities::gpu_skinning), is drawn at its entity in the bind pose
/// of its meshes; the adapter is named in one warning. Removing a character's [`GpuSkeleton`]
/// stops it being drawn.
///
/// It registers the asset types its systems read, so it needs an `AssetServer`, and it needs
/// `Time`. To draw anything it needs `RenderPlugin` and `MaterialPlugin<StandardMaterial>`
/// registered before it; without them it keeps the statuses and draws nothing. Building it needs
/// no GPU.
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
            .track_removals::<GpuSkeleton>()
            .add_system(Update, validate_gpu_skeletons.at_edit_time())
            .add_system(LateUpdate, prepare_gpu_skeleton_inputs)
            .register_plugin(RenderAssetPlugin::<GpuModel>::new())
            .add_render_system(Extract, extract_gpu_skeletons.after(PrepareRenderAssets))
            .add_render_system(Render, animate_gpu_skeletons.in_set(RenderSet::Animate));
        app.render_mut().insert_resource(GpuCrowds::default());
    }

    fn finish(&self, app: &mut App) {
        let render = app.render();
        let (Some(device), Some(capabilities)) = (
            render.get_resource::<RenderDevice>(),
            render.get_resource::<RenderCapabilities>(),
        ) else {
            return;
        };
        if capabilities.gpu_skinning {
            let pipelines = GpuSkeletonPipelines::new(device);
            app.render_mut().insert_resource(pipelines);
        } else if let Some(gpu) = app.get_resource::<Gpu>() {
            let crowds = GpuCrowds::unsupported_on(gpu.adapter.get_info().name);
            app.render_mut().insert_resource(crowds);
        }
    }
}
