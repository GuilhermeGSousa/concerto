use concerto_app::{schedule_groups::Render, Plugin};
use concerto_ecs::{IntoSystemConfig, Resource};
use wgpu::PipelineLayoutDescriptor;

use crate::{
    batching::clear_draw_stats,
    capabilities::RenderCapabilities,
    components::shadows::{
        collect_shadow_depth_views, queue_shadow_meshes, render_shadow_maps, resize_shadow_maps,
        update_shadow_view_proj, RenderShadowCasterViewProjs, ShadowViewBatches,
    },
    depth_pass::{
        depth_pass_vertex_module, DepthPassKind, DepthPassLayout, DepthPassPipeline, SidedPipelines,
    },
    device::RenderDevice,
    layouts::SkeletonLayout,
    sets::RenderSet,
};

#[derive(Resource)]
pub(crate) struct ShadowPipeline {
    pub(crate) pipelines: SidedPipelines,
    pub(crate) bind_group_layout: wgpu::BindGroupLayout,
}

/// Renders shadow maps in [`RenderSet::Shadows`].
///
/// # Panics
///
/// Panics during [`finish`](Plugin::finish) if [`RenderPlugin`](crate::plugin::RenderPlugin)
/// was not registered before it.
pub struct ShadowPipelinePlugin;

impl Plugin for ShadowPipelinePlugin {
    fn build(&self, app: &mut concerto_app::App) {
        app.render_mut()
            .add_system(Render, collect_shadow_depth_views.in_set(RenderSet::Queue))
            .add_system(
                Render,
                queue_shadow_meshes
                    .in_set(RenderSet::Queue)
                    .after(clear_draw_stats),
            )
            .add_system(
                Render,
                render_shadow_maps
                    .in_set(RenderSet::Shadows)
                    .after(update_shadow_view_proj)
                    .after(resize_shadow_maps),
            );
    }

    fn finish(&self, app: &mut concerto_app::App) {
        let device = app
            .render()
            .get_resource::<RenderDevice>()
            .expect("RenderDevice not found; register RenderPlugin before MaterialPlugin");

        let capabilities = app
            .render()
            .get_resource::<RenderCapabilities>()
            .expect("RenderCapabilities not found: make sure the RenderPlugin is registered.");

        let vs_module = depth_pass_vertex_module(device, capabilities, false);

        let light_view_bind_group_layout = app
            .render()
            .get_resource::<DepthPassLayout>()
            .expect("DepthPassLayout not found: make sure the RenderPlugin is registered.")
            .0
            .clone();

        let skeleton_layout = app
            .render()
            .get_resource::<SkeletonLayout>()
            .expect("SkeletonLayout not found: make sure the RenderPlugin is registered.");

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Shadow Pipeline Layout"),
            bind_group_layouts: &[Some(&light_view_bind_group_layout), Some(skeleton_layout)],
            immediate_size: 0,
        });

        let pipelines = SidedPipelines::new(DepthPassPipeline {
            device: device.device.clone(),
            capabilities: *capabilities,
            label: "Shadow Pipeline",
            kind: DepthPassKind::Shadow,
            layout: pipeline_layout,
            vertex: vs_module,
            fragment: None,
            cull_mode: Some(wgpu::Face::Back),
        });
        pipelines.get(false);

        app.render_mut().insert_resource(ShadowPipeline {
            pipelines,
            bind_group_layout: light_view_bind_group_layout,
        });
        app.render_mut()
            .insert_resource(RenderShadowCasterViewProjs::default())
            .insert_resource(ShadowViewBatches::default());
    }
}
