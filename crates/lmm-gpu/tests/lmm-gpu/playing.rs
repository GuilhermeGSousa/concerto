use std::{ops::Range, time::Duration};

use concerto_animation::{
    graph::AnimationGraph,
    player::{AnimationHandleComponent, AnimationPlayer},
    plugin::AnimationPlugin,
    root::AnimationRootBone,
};
use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    App,
};
use concerto_ecs::{component::scene::SceneEntityRef, reflect::AppTypeRegistry, Entity};
use concerto_foundation::{
    assets::{asset_server::AssetServer, asset_store::AssetStore, handle::AssetHandle, AssetId},
    time::Time,
    transform::{GlobalTransform, Transform},
};
use concerto_lmm::{
    LearnedMotionMatchingNode, LearnedMotionMatchingPlugin, LearnedMotionModel, StartState,
};
use concerto_lmm_gpu::{GpuSkeleton, GpuSkeletonPlugin};
use concerto_mesh::{skeleton::SkeletonComponent, JointPose, Skeleton};
use concerto_motion_matching::MotionMatchingPlugin;
use concerto_neural::NeuralPlugin;
use concerto_render::{
    assets::material::{AlphaMode, StandardMaterial},
    capabilities::RenderCapabilities,
    components::render_entity::RenderEntity,
    draw_target::DrawTarget,
    gpu::Gpu,
    material_plugin::MaterialPlugin,
    plugin::RenderPlugin,
    render_asset::render_assets_settled,
    skin_palette::{PaletteSkinnedInstances, SkinPalettes},
};
use concerto_window::plugin::{Window, WindowPlugin};
use glam::{Mat4, Quat, Vec3};

use crate::fixture::{Assets, OnnxFiles};

const BONES: u16 = 2;
const CHILD: usize = 1;
const FRAME: Duration = Duration::from_millis(16);
const MATRIX_BYTES: u64 = size_of::<Mat4>() as u64;
const NEAR: f32 = 1e-3;

struct Player {
    entity: Entity,
    bones: Vec<Entity>,
}

struct Scene {
    app: App,
    gpu: Gpu,
}

impl Scene {
    fn new(gpu: &Gpu, capabilities: Option<RenderCapabilities>) -> Self {
        let mut app = App::new();
        app.insert_resource(gpu.clone())
            .insert_resource(DrawTarget::None)
            .insert_resource(Window::new((64, 48), 1.0));
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(AssetManagerPlugin)
            .register_plugin(TimePlugin)
            .register_plugin(WindowPlugin)
            .register_plugin(TransformPlugin)
            .register_plugin(RenderPlugin)
            .register_plugin(MaterialPlugin::<StandardMaterial>::default())
            .register_plugin(AnimationPlugin)
            .register_plugin(MotionMatchingPlugin)
            .register_plugin(NeuralPlugin)
            .register_plugin(LearnedMotionMatchingPlugin)
            .register_plugin(GpuSkeletonPlugin);
        if let Some(capabilities) = capabilities {
            app.render_mut().insert_resource(capabilities);
        }
        app.finish_plugin_build();
        app.main_mut()
            .world_mut()
            .get_resource_mut::<Time>()
            .unwrap()
            .set_frame_delta(Some(FRAME));
        Self {
            app,
            gpu: gpu.clone(),
        }
    }

    fn update(&mut self) {
        self.app.update();
    }

    fn settle(&mut self, model: &AssetHandle<LearnedMotionModel>) {
        for _ in 0..100 {
            self.update();
            if self.model(model).is_some() && render_assets_settled(&self.app) {
                return;
            }
        }
        panic!("the model and what the characters wear were never loaded and prepared");
    }

    fn model(&self, model: &AssetHandle<LearnedMotionModel>) -> Option<&LearnedMotionModel> {
        self.app
            .get_resource::<AssetStore<LearnedMotionModel>>()
            .unwrap()
            .get(model)
    }

    fn spawn(&mut self, character: GpuSkeleton, transform: Transform) -> Entity {
        self.app
            .main_mut()
            .world_mut()
            .spawn((character, transform))
    }

    fn play(
        &mut self,
        model: &AssetHandle<LearnedMotionModel>,
        skeleton: &AssetHandle<Skeleton>,
    ) -> Player {
        let server = self.app.get_resource::<AssetServer>().unwrap().clone();
        let mut graph = AnimationGraph::from_node(LearnedMotionMatchingNode::new(model.clone()));
        {
            let registry = self.app.get_resource::<AppTypeRegistry>().unwrap().read();
            graph.make_live(&registry, Some(&server)).unwrap();
        }
        let world = self.app.main_mut().world_mut();
        let graph_handle = AssetHandle::<AnimationGraph>::weak(AssetId::new());
        world
            .get_resource_mut::<AssetStore<AnimationGraph>>()
            .unwrap()
            .insert(graph_handle.id(), graph);
        let bones: Vec<Entity> = (0..BONES)
            .map(|_| world.spawn(Transform::IDENTITY))
            .collect();
        world.insert(AnimationRootBone::default(), bones[0]);
        let mut held = AnimationPlayer::new(bones.len());
        held.set_paused(true);
        let entity = world.spawn((
            held,
            AnimationHandleComponent::new(graph_handle),
            SkeletonComponent::new(
                skeleton.clone(),
                bones.iter().copied().map(SceneEntityRef::Entity).collect(),
                None,
            ),
        ));
        Player { entity, bones }
    }

    fn release(&mut self, player: &Player) {
        self.app
            .main_mut()
            .world_mut()
            .get_component_for_entity_mut::<AnimationPlayer>(player.entity)
            .unwrap()
            .set_paused(false);
    }

    fn features(&self, player: &Player) -> Option<Vec<f32>> {
        let world = self.app.main().world();
        let graphs = world.get_resource::<AssetStore<AnimationGraph>>().unwrap();
        let mut features = None;
        world
            .get_component_for_entity::<AnimationPlayer>(player.entity)
            .unwrap()
            .for_each_state::<LearnedMotionMatchingNode>(graphs, |_, state, _| {
                features = state.playing().map(|playing| playing.features().to_vec());
            });
        features
    }

    fn pose(&self, player: &Player) -> Vec<JointPose> {
        let world = self.app.main().world();
        player
            .bones
            .iter()
            .map(|bone| {
                let local = world.get_component_for_entity::<Transform>(*bone).unwrap();
                JointPose {
                    translation: local.translation,
                    rotation: local.rotation,
                    scale: local.scale,
                }
            })
            .collect()
    }

    fn expected_palette(
        &self,
        character: Entity,
        player: &Player,
        skeleton: &AssetHandle<Skeleton>,
    ) -> Vec<Mat4> {
        let world = self.app.main().world();
        let placed = world
            .get_component_for_entity::<GlobalTransform>(character)
            .unwrap()
            .matrix();
        let skeleton = world
            .get_resource::<AssetStore<Skeleton>>()
            .unwrap()
            .get(skeleton)
            .unwrap();
        skeleton
            .forward_kinematics(&self.pose(player))
            .unwrap()
            .iter()
            .zip(&skeleton.inverse_bindposes)
            .map(|(in_model, inverse_bind)| placed * *in_model * *inverse_bind)
            .collect()
    }

    fn drawn(&self, character: Entity) -> Option<&PaletteSkinnedInstances> {
        let mirror = **self
            .app
            .main()
            .world()
            .get_component_for_entity::<RenderEntity>(character)
            .unwrap();
        self.app
            .render()
            .world()
            .get_component_for_entity::<PaletteSkinnedInstances>(mirror)
    }

    fn palette(&self, range: &Range<u32>) -> Vec<Mat4> {
        let palettes = self
            .app
            .render()
            .get_resource::<SkinPalettes>()
            .expect("an adapter that skins on the GPU has skin palettes");
        let size = range.len() as u64 * MATRIX_BYTES;
        let readback = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Skin Palette Readback Buffer"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(
            palettes.buffer(),
            u64::from(range.start) * MATRIX_BYTES,
            &readback,
            0,
            size,
        );
        self.gpu.queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device polls");
        rx.recv().unwrap().unwrap();
        let matrices = bytemuck::cast_slice::<u8, [f32; 16]>(
            &slice
                .get_mapped_range()
                .expect("the mapped range is readable"),
        )
        .iter()
        .map(Mat4::from_cols_array)
        .collect();
        readback.unmap();
        matrices
    }
}

#[test]
fn gpu_skeletons_are_drawn_in_the_pose_a_learned_motion_matching_node_gives_where_they_stand() {
    let Some(gpu) = Gpu::request_for_test() else {
        return;
    };
    let mut scene = Scene::new(&gpu, None);
    let assets = Assets::of(&scene.app);
    let skeleton = assets.skeleton(BONES);
    let model = assets.model(OnnxFiles::trained(), &skeleton);
    let mesh = assets.mesh([0, 1, 0, 0], [0.25, 0.75, 0.0, 0.0]);
    let opaque = assets.material(AlphaMode::Opaque);
    let wearing = |material: &AssetHandle<StandardMaterial>| {
        GpuSkeleton::new(model.clone()).with_part(mesh.clone(), material.clone())
    };
    scene.settle(&model);
    let start = scene.model(&model).unwrap().start.clone();

    let placements = [
        Transform::from_translation(Vec3::new(3.0, 0.5, -2.0)),
        Transform::from_translation_rotation(Vec3::new(-1.0, 0.0, 4.0), Quat::from_rotation_y(1.1)),
        Transform::from_translation_rotation_scale(
            Vec3::new(0.5, 2.0, 1.0),
            Quat::from_rotation_x(0.4),
            Vec3::new(1.5, 0.75, 2.0),
        ),
    ];
    let players = [(); 3].map(|()| scene.play(&model, &skeleton));
    scene.update();

    let characters = placements.map(|placement| scene.spawn(wearing(&opaque), placement));
    let refused = scene.spawn(
        wearing(&assets.material(AlphaMode::Blend)),
        Transform::IDENTITY,
    );
    for player in &players {
        scene.release(player);
    }
    scene.update();

    for (index, (character, player)) in characters.iter().zip(&players).enumerate() {
        assert_eq!(
            scene.features(player).as_deref(),
            Some(start.features.as_slice()),
            "node {index} starts from its model's start in the frame its character does"
        );
        assert!(
            scene.pose(player)[CHILD]
                .rotation
                .angle_between(Quat::IDENTITY)
                > 0.1,
            "the start pose turns the child, so the order of a palette's matrices shows"
        );
        let range = scene
            .drawn(*character)
            .and_then(|drawn| drawn.palette.clone())
            .unwrap_or_else(|| panic!("character {index} plays, so it has a palette"));
        assert_eq!(range.len(), usize::from(BONES));
        let shown = scene.palette(&range);
        let expected = scene.expected_palette(*character, player, &skeleton);
        for (bone, (shown, expected)) in shown.iter().zip(&expected).enumerate() {
            assert!(
                shown.abs_diff_eq(*expected, NEAR),
                "character {index}, bone {bone}: the GPU wrote {shown:?} where the node's pose gives {expected:?}"
            );
        }
    }
    let fallback = scene
        .drawn(refused)
        .expect("a refused character is still drawn");
    assert!(
        fallback.palette.is_none() && fallback.parts.len() == 1,
        "a refused character wears its part with no palette: {fallback:?}"
    );

    scene
        .app
        .main_mut()
        .world_mut()
        .remove_component::<GpuSkeleton>(characters[0]);
    scene.update();
    assert!(
        scene.drawn(characters[0]).is_none(),
        "a character whose GpuSkeleton is removed is no longer drawn"
    );

    let retrained = LearnedMotionModel {
        start: StartState {
            latent: vec![0.5, 0.0],
            ..start
        },
        ..scene.model(&model).unwrap().clone()
    };
    scene
        .app
        .get_resource::<AssetServer>()
        .unwrap()
        .insert_loaded(model.id(), retrained);
    scene.update();
    scene.update();
    for character in &characters[1..] {
        let drawn = scene
            .drawn(*character)
            .expect("the character is still drawn");
        assert!(
            drawn.palette.is_none(),
            "a character whose model was trained again under it falls back to its bind pose: {drawn:?}"
        );
    }

    let mut unskinned = Scene::new(
        &gpu,
        Some(RenderCapabilities {
            gpu_skinning: false,
            ..RenderCapabilities::from_adapter(&gpu.adapter)
        }),
    );
    let assets = Assets::of(&unskinned.app);
    let model = assets.model(OnnxFiles::trained(), &assets.skeleton(BONES));
    let character = GpuSkeleton::new(model.clone()).with_part(
        assets.mesh([0, 1, 0, 0], [0.25, 0.75, 0.0, 0.0]),
        assets.material(AlphaMode::Opaque),
    );
    unskinned.settle(&model);
    let character = unskinned.spawn(character, Transform::IDENTITY);
    unskinned.update();
    unskinned.update();
    let drawn = unskinned
        .drawn(character)
        .expect("a character is drawn on an adapter that cannot skin on the GPU");
    assert!(
        drawn.palette.is_none() && drawn.parts.len() == 1,
        "without GPU skinning a character wears its part with no palette: {drawn:?}"
    );
}
