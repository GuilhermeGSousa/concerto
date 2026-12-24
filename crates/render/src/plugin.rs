use crate::{
    assets::{mesh::Mesh, skeleton::Skeleton, texture::Texture},
    batching::{
        clear_draw_stats, BatchedInstanceBuffers, InstanceInputUniformBuffer, RenderDrawStats,
    },
    capabilities::RenderCapabilities,
    components::{
        camera::{extract_cameras, rebind_sky_radiance, sync_camera_aspect, Camera},
        camera_environment::CameraEnvironment,
        light::{
            cull_lights, extract_lights, write_visible_lights, Light, RenderLights, ShadowCascades,
            VisibleLights,
        },
        material::MaterialComponent,
        mesh::{extract_meshes, RenderMeshInstances},
        render_entity::{extract, SyncWithRenderWorld},
        shadows::{
            assign_shadow_layers, resize_shadow_maps, update_shadow_view_proj, RenderLighting,
            RenderPointShadowMaps, RenderShadowViewProjs, RenderSpotDirectionalShadowMaps,
            SpotDirectionalClipFromWorld,
        },
        skeleton::{extract_skeletons, SkinUniforms},
        visibility::{NoFrustumCulling, NotShadowCaster, RenderLayers},
    },
    depth_pass::{clear_depth_pass_views, DepthPassLayout, DepthPassViews},
    device::RenderDevice,
    draw_target::DrawTarget,
    gpu::Gpu,
    layouts::{CameraLayout, LightingLayout, SkeletonLayout},
    material_plugin::{assign_fallback_material, clear_cameras},
    queue::RenderQueue,
    render_asset::{
        register_render_asset_budget,
        render_mesh::RenderMesh,
        render_texture::{DummyRenderTexture, FallbackTextures, RenderTexture},
        render_window::RenderWindow,
        RenderAssetPlugin,
    },
    resources::RenderContext,
    sets::{BackgroundSet, PostProcessSet, PrepassSet, RenderSet},
    skin_palette::{
        bin_palette_skinned_instances, render_palette_skinned_depth, PaletteSkinnedBins,
        PaletteSkinnedDepthPipelines, SkinPaletteLayout, SkinPalettes,
    },
    sky_light::SkyRadianceMap,
    systems::{
        render::{finish_render, present_window},
        update_window,
    },
    tonemapping::{tonemap_cameras, Exposure, Tonemapping, TonemappingPipeline},
    view_phase::{clear_view_phases, render_opaque_phase, render_transparent_phase, ViewPhases},
    view_target::{prepare_view_targets, resolve_view_targets, Msaa},
};
use concerto_app::{
    edit_time::AtEditTime,
    plugins::Plugin,
    schedule_groups::{Extract, LateRender, LateUpdate, Render, RenderMain, Update},
};
use concerto_ecs::{IntoSetConfig, IntoSystemConfig, World};

fn offscreen_config(format: wgpu::TextureFormat) -> wgpu::SurfaceConfiguration {
    wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: 0,
        height: 0,
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: wgpu::CompositeAlphaMode::Opaque,
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
        color_space: wgpu::SurfaceColorSpace::Auto,
    }
}

fn render_main(world: &mut World) {
    {
        profiling::scope!("schedule::render");
        world.run_schedule(Render);
    }

    {
        profiling::scope!("schedule::late_render");
        world.run_schedule(LateRender);
    }

    {
        profiling::scope!("world_tick");
        world.tick();
    }
}

/// Sets up the render world's schedules, extraction and presentation.
///
/// Builds on the [`Gpu`] and the [`DrawTarget`] its host inserted before the recipe ran.
///
/// The renderer is built for the [`RenderCapabilities`] of the `Gpu`'s adapter, unless the render
/// world already holds a `RenderCapabilities` when the plugin finishes: that one is kept, and
/// everything is built for it. A host or a test inserts one to turn a capability off.
///
/// # Panics
///
/// Panics during [`finish`](Plugin::finish) if the `App` has no [`Gpu`] resource.
pub struct RenderPlugin;

/// Makes meshes and skeletons require `SyncWithRenderWorld`.
pub fn register_sync_requirements(app: &mut concerto_app::App) {
    app.register_required_components::<concerto_mesh::MeshComponent, SyncWithRenderWorld>()
        .register_required_components::<concerto_mesh::SkeletonComponent, SyncWithRenderWorld>();
}

impl Plugin for RenderPlugin {
    fn build(&self, app: &mut concerto_app::App) {
        app.render_mut()
            .set_update_schedule(RenderMain)
            .add_system(RenderMain, render_main);

        let has_window = app
            .get_resource::<concerto_window::plugin::Window>()
            .is_some();

        register_render_asset_budget(app);
        app.register_plugin(RenderAssetPlugin::<RenderMesh>::new())
            .register_plugin(RenderAssetPlugin::<RenderTexture>::new());
        app.register_asset::<Mesh>()
            .register_derived_asset::<Texture>()
            .register_asset::<Skeleton>();
        app.register_type::<Light>()
            .register_type::<ShadowCascades>()
            .register_type::<Camera>()
            .register_type::<CameraEnvironment>()
            .register_type::<Tonemapping>()
            .register_type::<Exposure>()
            .register_type::<Msaa>()
            .register_type::<SyncWithRenderWorld>()
            .register_type::<NoFrustumCulling>()
            .register_type::<NotShadowCaster>()
            .register_type::<MaterialComponent>()
            .register_type::<concerto_mesh::MeshComponent>()
            .register_type::<concerto_mesh::SkeletonComponent>();
        register_sync_requirements(app);
        app.track_removals::<concerto_mesh::MeshComponent>()
            .track_removals::<concerto_mesh::SkeletonComponent>()
            .track_removals::<NoFrustumCulling>()
            .track_removals::<NotShadowCaster>()
            .track_removals::<RenderLayers>()
            .track_removals::<concerto_mesh::Aabb>();
        app.add_system(Update, concerto_mesh::update_mesh_bounds.at_edit_time());

        app.set_extract_fn(extract);
        app.add_render_system(Extract, extract_cameras)
            .add_render_system(Extract, extract_meshes)
            .add_render_system(Extract, extract_lights)
            .add_render_system(Extract, extract_skeletons);

        if has_window {
            app.add_system(LateUpdate, sync_camera_aspect.at_edit_time())
                .add_render_system(Extract, update_window::extract_window)
                .add_render_system(
                    Render,
                    update_window::update_render_window.before(prepare_view_targets),
                );
        }

        app.configure_render_sets(
            Render,
            (
                RenderSet::Lights,
                RenderSet::Queue,
                RenderSet::Shadows,
                RenderSet::Background,
                RenderSet::Draw,
                RenderSet::Transparent,
                RenderSet::Tonemap,
                RenderSet::Overlay,
            )
                .chain(),
        )
        .configure_render_sets(
            Render,
            RenderSet::Prepass
                .after(RenderSet::Shadows)
                .before(RenderSet::Background),
        )
        .configure_render_sets(Render, RenderSet::Background.after(RenderSet::Queue))
        .configure_render_sets(
            Render,
            RenderSet::Animate
                .after(RenderSet::Queue)
                .before(RenderSet::Shadows)
                .before(RenderSet::Prepass)
                .before(RenderSet::Background),
        )
        .configure_render_sets(Render, PrepassSet::Depth.before(PrepassSet::Cutout))
        .configure_render_sets(Render, PrepassSet::Cutout.before(PrepassSet::Read))
        .configure_render_sets(
            Render,
            PostProcessSet::DepthOfField.before(PostProcessSet::Bloom),
        )
        .configure_render_sets(
            Render,
            RenderSet::PostProcess
                .after(RenderSet::Transparent)
                .before(RenderSet::Tonemap),
        )
        .configure_render_sets(Render, (BackgroundSet::Clear, BackgroundSet::Draw).chain())
        .add_render_system(
            Render,
            clear_cameras
                .in_set(RenderSet::Background)
                .in_set(BackgroundSet::Clear),
        )
        .add_render_system(Render, prepare_view_targets.before(RenderSet::Lights))
        .add_render_system(
            Render,
            tonemap_cameras
                .in_set(RenderSet::Tonemap)
                .after(RenderSet::Background)
                .after(RenderSet::Draw)
                .after(RenderSet::Transparent),
        )
        .add_render_system(
            Render,
            resolve_view_targets
                .after(RenderSet::Background)
                .after(RenderSet::Draw)
                .after(RenderSet::Transparent)
                .before(RenderSet::PostProcess)
                .before(RenderSet::Tonemap),
        )
        .add_render_system(Render, rebind_sky_radiance.before(RenderSet::Background))
        .add_render_system(Render, clear_draw_stats.in_set(RenderSet::Queue))
        .add_render_system(Render, clear_view_phases.in_set(RenderSet::Queue))
        .add_render_system(Render, render_opaque_phase.in_set(RenderSet::Draw))
        .add_render_system(
            Render,
            render_transparent_phase.in_set(RenderSet::Transparent),
        )
        .add_render_system(
            Render,
            bin_palette_skinned_instances
                .in_set(RenderSet::Queue)
                .after(clear_draw_stats),
        )
        .add_render_system(
            Render,
            render_palette_skinned_depth
                .in_set(RenderSet::Prepass)
                .in_set(PrepassSet::Cutout)
                .after(bin_palette_skinned_instances),
        )
        .add_render_system(Render, assign_fallback_material.before(clear_draw_stats))
        .add_render_system(
            Render,
            (
                cull_lights,
                assign_shadow_layers,
                write_visible_lights,
                update_shadow_view_proj,
                resize_shadow_maps,
            )
                .chain()
                .in_set(RenderSet::Lights),
        )
        .add_render_system(Render, clear_depth_pass_views.before(RenderSet::Queue))
        .add_render_system(LateRender, finish_render)
        .add_render_system(
            LateRender,
            present_window
                .in_set(RenderSet::Present)
                .after(finish_render),
        );
    }

    fn finish(&self, app: &mut concerto_app::App) {
        let gpu = app
            .get_resource::<Gpu>()
            .cloned()
            .expect("RenderPlugin needs a Gpu resource");
        let target = app
            .get_resource::<DrawTarget>()
            .cloned()
            .unwrap_or(DrawTarget::None);

        let size = app
            .get_resource::<concerto_window::plugin::Window>()
            .map_or((0, 0), |window| window.size());

        let config = match &target {
            DrawTarget::Surface(surface) => {
                let surface_caps = surface.get_capabilities(&gpu.adapter);
                let surface_format = surface_caps
                    .formats
                    .iter()
                    .find(|f| f.is_srgb())
                    .copied()
                    .unwrap_or(surface_caps.formats[0]);
                let (width, height) = if size.0 == 0 || size.1 == 0 {
                    (0, 0)
                } else {
                    size
                };
                let config = wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format: surface_format,
                    width,
                    height,
                    present_mode: surface_caps.present_modes[0],
                    alpha_mode: surface_caps.alpha_modes[0],
                    view_formats: vec![],
                    desired_maximum_frame_latency: 2,
                    color_space: wgpu::SurfaceColorSpace::Auto,
                };
                if width != 0 {
                    surface.configure(&gpu.device, &config);
                }
                config
            }
            DrawTarget::Texture(shared) => offscreen_config(shared.format()),
            DrawTarget::None => offscreen_config(wgpu::TextureFormat::Rgba8Unorm),
        };

        let Gpu {
            device,
            queue,
            adapter,
        } = gpu;

        let camera_layouts = CameraLayout::new(&device);

        let skeleton_layout = SkeletonLayout::new(&device);

        let capabilities = app
            .render()
            .get_resource::<RenderCapabilities>()
            .copied()
            .unwrap_or_else(|| RenderCapabilities::from_adapter(&adapter));
        let tonemapping =
            TonemappingPipeline::new(&device, &capabilities, &camera_layouts, config.format);

        let lighting_layout = LightingLayout::new(&device, &capabilities);
        let depth_pass_layout = DepthPassLayout::new(&device);

        let render_lights = RenderLights::new(&device);
        let render_spot_directional_shadow_maps =
            RenderSpotDirectionalShadowMaps::new(&device, &capabilities);
        let render_point_shadow_maps = RenderPointShadowMaps::new(&device, &capabilities);
        let render_shadow_view_projs = RenderShadowViewProjs::new(&device);
        let sky_radiance = SkyRadianceMap::black(&device, &capabilities);
        let render_lighting = RenderLighting::new(
            &device,
            &lighting_layout,
            &render_lights,
            &render_spot_directional_shadow_maps,
            &render_point_shadow_maps,
            &render_shadow_view_projs,
        );
        let skin_uniforms = SkinUniforms::new(&device, &skeleton_layout, &queue);
        let batched_instance_buffers = BatchedInstanceBuffers {
            current_input_buffer: InstanceInputUniformBuffer::new(),
        };
        let palette_skinned_bins = PaletteSkinnedBins::new(&device);
        let skin_palette_layout = capabilities
            .gpu_skinning
            .then(|| SkinPaletteLayout::new(&device));
        let palette_skinned_depth_pipelines = PaletteSkinnedDepthPipelines::new(
            &device,
            &capabilities,
            &depth_pass_layout,
            &skeleton_layout,
            skin_palette_layout.as_ref(),
        );
        if let Some(skin_palette_layout) = skin_palette_layout {
            let skin_palettes = SkinPalettes::new(&device, &skin_palette_layout);
            app.render_mut()
                .insert_resource(skin_palette_layout)
                .insert_resource(skin_palettes);
        }

        app.render_mut()
            .insert_resource(DummyRenderTexture::new(&device))
            .insert_resource(FallbackTextures::new(&device, &queue))
            .insert_resource(RenderContext {
                target,
                surface_config: config,
                view_target_format: capabilities.view_target_format(),
                multisampled_depth_sampled: capabilities.multisampled_depth_sampling(),
            })
            .insert_resource(RenderDevice {
                device,
                encoder: None,
            })
            .insert_resource(RenderQueue { queue })
            .insert_resource(capabilities)
            .insert_resource(sky_radiance)
            .insert_resource(tonemapping)
            .insert_resource(RenderWindow::new())
            .insert_resource(camera_layouts)
            .insert_resource(skeleton_layout)
            .insert_resource(lighting_layout)
            .insert_resource(render_lights)
            .insert_resource(VisibleLights::default())
            .insert_resource(render_spot_directional_shadow_maps)
            .insert_resource(render_point_shadow_maps)
            .insert_resource(render_shadow_view_projs)
            .insert_resource(SpotDirectionalClipFromWorld::default())
            .insert_resource(depth_pass_layout)
            .insert_resource(DepthPassViews::default())
            .insert_resource(render_lighting)
            .insert_resource(skin_uniforms)
            .insert_resource(batched_instance_buffers)
            .insert_resource(palette_skinned_bins)
            .insert_resource(palette_skinned_depth_pipelines)
            .insert_resource(RenderDrawStats::default())
            .insert_resource(ViewPhases::default())
            .insert_resource(RenderMeshInstances::default());
    }
}
