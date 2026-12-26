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
use concerto_ecs::{component::scene::SceneEntityRef, reflect::AppTypeRegistry, Entity, World};
use concerto_foundation::{
    assets::{asset_server::AssetServer, asset_store::AssetStore, handle::AssetHandle, AssetId},
    time::Time,
    transform::{GlobalTransform, Transform},
};
use concerto_lmm::{
    LearnedMotionMatchingNode, LearnedMotionMatchingPlugin, LearnedMotionModel, Playing, StartState,
};
use concerto_lmm_gpu::{GpuSkeleton, GpuSkeletonPlugin};
use concerto_mesh::{skeleton::SkeletonComponent, JointPose, Mesh, Skeleton};
use concerto_motion_matching::{
    MotionMatchingPlugin, MotionMatchingTrajectory, PredictedTrajectory, TrajectorySample,
};
use concerto_neural::NeuralPlugin;
use concerto_render::{
    assets::{
        material::{AlphaMode, StandardMaterial},
        texture::Texture,
    },
    capabilities::RenderCapabilities,
    components::{
        camera::{Camera, RenderCamera, RenderTarget},
        render_entity::RenderEntity,
    },
    draw_target::DrawTarget,
    gpu::Gpu,
    material_plugin::MaterialPlugin,
    plugin::RenderPlugin,
    render_asset::render_assets_settled,
    skin_palette::{PaletteSkinnedInstances, SkinPalettes},
};
use concerto_window::plugin::{Window, WindowPlugin};
use glam::{Mat4, Quat, Vec2, Vec3};

use crate::fixture::{Assets, OnnxFiles};

const BONES: u16 = 2;
const CHILD: usize = 1;
const FRAME: Duration = Duration::from_millis(16);
const FRAMES: usize = 60;
const SEARCH_PERIOD: f32 = 0.05;
const SAME_STATE_TOLERANCE: f32 = 0.5;
const BLEND_HALFLIFE: f32 = 0.15;
const BYSTANDERS: usize = 600;
const UNTOUCHED: usize = 3;
const CROWDED_AT: usize = 20;
const LEFT_AT: usize = 30;
const RECAST_AT: usize = 42;
const NEAR: f32 = 1e-3;
const FILM: u32 = 64;
const FILMED_FROM: Vec3 = Vec3::new(3.8, 1.2, 3.0);
const EDGE: f32 = 1.5;
const HAS_PALETTES: &str = "an adapter that skins on the GPU has skin palettes";

struct Course {
    first_stride: Vec3,
    last_stride: Vec3,
    turn: f32,
}

impl Course {
    fn at(&self, frame: usize, from: Vec3) -> MotionMatchingTrajectory {
        let run = frame as f32 / FRAMES as f32;
        let rotation = Quat::from_rotation_y(self.turn * frame as f32 * FRAME.as_secs_f32());
        let stride = self.first_stride.lerp(self.last_stride, run);
        MotionMatchingTrajectory {
            translation: from,
            rotation,
            samples: [1.0, 2.0, 3.0]
                .map(|step| TrajectorySample {
                    position: from + rotation * (stride * step),
                    velocity: rotation * (stride * 3.0),
                    rotation,
                })
                .to_vec(),
        }
    }
}

struct Cast {
    name: &'static str,
    model: AssetHandle<LearnedMotionModel>,
    placement: Transform,
    play_rate: f32,
    course: Option<Course>,
    enters: usize,
    takes_over_a_bystander: bool,
    stops_at_restart: bool,
}

impl Cast {
    fn new(name: &'static str, model: &AssetHandle<LearnedMotionModel>) -> Self {
        Self {
            name,
            model: model.clone(),
            placement: Transform::IDENTITY,
            play_rate: 1.0,
            course: None,
            enters: 0,
            takes_over_a_bystander: false,
            stops_at_restart: false,
        }
    }

    fn placed(mut self, placement: Transform) -> Self {
        self.placement = placement;
        self
    }

    fn on(mut self, course: Course) -> Self {
        self.course = Some(course);
        self
    }
}

struct Wardrobe {
    mesh: AssetHandle<Mesh>,
    opaque: AssetHandle<StandardMaterial>,
    blended: AssetHandle<StandardMaterial>,
}

struct Player {
    entity: Entity,
    bones: Vec<Entity>,
}

struct Pair {
    cast: Cast,
    player: Player,
    character: Option<Entity>,
    stopped: bool,
    jumped: bool,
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

    fn world(&mut self) -> &mut World {
        self.app.main_mut().world_mut()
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

    fn play(&mut self, cast: &Cast, skeleton: &AssetHandle<Skeleton>) -> Player {
        let server = self.app.get_resource::<AssetServer>().unwrap().clone();
        let node = LearnedMotionMatchingNode::new(cast.model.clone())
            .with_search_period(SEARCH_PERIOD)
            .with_same_state_tolerance(SAME_STATE_TOLERANCE)
            .with_blend_halflife(BLEND_HALFLIFE)
            .with_play_rate(cast.play_rate);
        let mut graph = AnimationGraph::from_node(node);
        {
            let registry = self.app.get_resource::<AppTypeRegistry>().unwrap().read();
            graph.make_live(&registry, Some(&server)).unwrap();
        }
        let world = self.world();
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
        self.world()
            .get_component_for_entity_mut::<AnimationPlayer>(player.entity)
            .unwrap()
            .set_paused(false);
    }

    fn enter(&mut self, cast: &Cast, wardrobe: &Wardrobe) -> Entity {
        let character = GpuSkeleton::new(cast.model.clone())
            .with_part(wardrobe.mesh.clone(), wardrobe.opaque.clone())
            .with_search_period(SEARCH_PERIOD)
            .with_same_state_tolerance(SAME_STATE_TOLERANCE)
            .with_blend_halflife(BLEND_HALFLIFE)
            .with_play_rate(cast.play_rate);
        let world = self.world();
        let entity = world.spawn((character, cast.placement.clone()));
        if cast.course.is_some() {
            world.insert(PredictedTrajectory::default(), entity);
        }
        entity
    }

    fn recast(&mut self, character: Entity, cast: &Cast) -> Entity {
        self.world()
            .get_component_for_entity_mut::<GpuSkeleton>(character)
            .unwrap()
            .model = cast.model.clone();
        character
    }

    fn film(&mut self, from: Vec3) -> Entity {
        let target = AssetId::new();
        let world = self.world();
        world
            .get_resource_mut::<AssetStore<Texture>>()
            .unwrap()
            .insert(target, Texture::render_target(FILM, FILM));
        world.spawn((
            Camera {
                render_target: RenderTarget::Texture(AssetHandle::weak(target)),
                ..Camera::default()
            },
            Transform::from_translation(from),
        ))
    }

    fn filming(&self, camera: Entity) -> &RenderCamera {
        let mirror = **self
            .app
            .main()
            .world()
            .get_component_for_entity::<RenderEntity>(camera)
            .unwrap();
        self.app
            .render()
            .world()
            .get_component_for_entity::<RenderCamera>(mirror)
            .expect("the camera films")
    }

    fn covered(&self, camera: Entity) -> Vec<Vec2> {
        let target = self.filming(camera).render_target.as_ref();
        let picture = self
            .gpu
            .read_texture(target.expect("the camera films into a texture").texture());
        let clear = *picture.get_pixel(0, 0);
        picture
            .enumerate_pixels()
            .filter(|(_, _, pixel)| **pixel != clear)
            .map(|(x, y, _)| Vec2::new(x as f32 + 0.5, y as f32 + 0.5))
            .collect()
    }

    fn on_film(&self, camera: Entity, place: Vec3) -> Vec2 {
        let clip = self.filming(camera).camera_uniform.view_proj() * place.extend(1.0);
        Vec2::new(clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5) * FILM as f32
    }

    fn skinned(&self, mesh: &AssetHandle<Mesh>, palette: &[Mat4]) -> Vec<Vec3> {
        let meshes = self.app.get_resource::<AssetStore<Mesh>>().unwrap();
        meshes
            .get(mesh)
            .unwrap()
            .vertices
            .iter()
            .map(|vertex| {
                let pose = vertex
                    .bone_indices
                    .iter()
                    .zip(vertex.bone_weights)
                    .filter(|(_, weight)| *weight > 0.0)
                    .fold(Mat4::ZERO, |pose, (bone, weight)| {
                        pose + palette[*bone as usize] * weight
                    });
                pose.transform_point3(Vec3::from(vertex.pos_coords))
            })
            .collect()
    }

    fn assert_filmed(
        &self,
        camera: Entity,
        pair: &Pair,
        mesh: &AssetHandle<Mesh>,
        skeleton: &AssetHandle<Skeleton>,
    ) {
        let name = pair.cast.name;
        let character = pair.character.expect("a filmed character has entered");
        let palette = self.expected_palette(character, &pair.player, skeleton);
        let corners: Vec<Vec2> = self
            .skinned(mesh, &palette)
            .into_iter()
            .map(|corner| self.on_film(camera, corner))
            .collect();
        let least = corners.iter().copied().reduce(Vec2::min).unwrap() - EDGE;
        let most = corners.iter().copied().reduce(Vec2::max).unwrap() + EDGE;
        let middle = corners.iter().copied().sum::<Vec2>() / corners.len() as f32;
        let covered = self.covered(camera);
        assert!(
            covered.iter().any(|pixel| pixel.distance(middle) < 1.0),
            "{name} is drawn where its node's pose puts it, around {middle}, in the frame it \
             starts: {} pixels are covered",
            covered.len()
        );
        for pixel in &covered {
            assert!(
                pixel.cmpge(least).all() && pixel.cmple(most).all(),
                "nothing is drawn away from {name}: the pixel at {pixel} is covered, outside \
                 {least} to {most}"
            );
        }
    }

    fn steer(&mut self, pair: &Pair, frame: usize) {
        let (Some(course), Some(character)) = (&pair.cast.course, pair.character) else {
            return;
        };
        let trajectory = course.at(frame, pair.cast.placement.translation);
        let world = self.world();
        world
            .get_component_for_entity_mut::<PredictedTrajectory>(character)
            .unwrap()
            .trajectory = trajectory.clone();
        world
            .get_component_for_entity_mut::<AnimationPlayer>(pair.player.entity)
            .unwrap()
            .set_param(MotionMatchingTrajectory::key(), trajectory);
    }

    fn playing<R>(&self, player: &Player, mut read: impl FnMut(&Playing) -> R) -> Option<R> {
        let world = self.app.main().world();
        let graphs = world.get_resource::<AssetStore<AnimationGraph>>().unwrap();
        let mut result = None;
        world
            .get_component_for_entity::<AnimationPlayer>(player.entity)
            .unwrap()
            .for_each_state::<LearnedMotionMatchingNode>(graphs, |_, state, _| {
                result = state.playing().map(&mut read);
            });
        result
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

    fn palette_of(&self, character: Entity) -> Option<Range<u32>> {
        self.drawn(character)
            .and_then(|drawn| drawn.palette.clone())
    }

    fn palette_capacity(&self) -> u32 {
        self.app
            .render()
            .get_resource::<SkinPalettes>()
            .expect(HAS_PALETTES)
            .capacity()
    }

    fn palettes(&self) -> Vec<Mat4> {
        let palettes = self
            .app
            .render()
            .get_resource::<SkinPalettes>()
            .expect(HAS_PALETTES);
        let size = palettes.buffer().size();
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
        encoder.copy_buffer_to_buffer(palettes.buffer(), 0, &readback, 0, size);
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

    fn assert_alike(&self, palettes: &[Mat4], characters: &[Entity], frame: usize) {
        let shown = |character: Entity| {
            let range = self.palette_of(character).unwrap_or_else(|| {
                panic!("frame {frame}: every bystander plays, so it has a palette")
            });
            &palettes[range.start as usize..range.end as usize]
        };
        let Some(first) = characters.first().map(|first| shown(*first)) else {
            return;
        };
        for (index, character) in characters.iter().enumerate() {
            let other = shown(*character);
            assert!(
                first
                    .iter()
                    .zip(other)
                    .all(|(first, other)| first.abs_diff_eq(*other, NEAR)),
                "frame {frame}: bystander {index} entered with the first, in its place and with \
                 its model, and the GPU wrote it {other:?} where it wrote the first {first:?}"
            );
        }
    }

    fn compare(
        &self,
        palettes: &[Mat4],
        pair: &Pair,
        character: Entity,
        skeleton: &AssetHandle<Skeleton>,
        frame: usize,
    ) {
        let name = pair.cast.name;
        let range = self
            .palette_of(character)
            .unwrap_or_else(|| panic!("frame {frame}: {name} plays, so it has a palette"));
        let shown = &palettes[range.start as usize..range.end as usize];
        let expected = self.expected_palette(character, &pair.player, skeleton);
        assert_eq!(shown.len(), expected.len(), "{name} has a matrix a bone");
        for (bone, (shown, expected)) in shown.iter().zip(&expected).enumerate() {
            assert!(
                shown.abs_diff_eq(*expected, NEAR),
                "frame {frame}, {name}, bone {bone}: the GPU wrote {shown:?} where the node's pose gives {expected:?}"
            );
        }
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
    let unsteppable = assets.model(OnnxFiles::with_a_stepper_that_gives_no_number(), &skeleton);
    let unsearchable = assets.model(
        OnnxFiles::with_a_projector_that_gives_no_number(),
        &skeleton,
    );
    let wardrobe = Wardrobe {
        mesh: assets.mesh([0, 1, 0, 0], [0.25, 0.75, 0.0, 0.0]),
        opaque: assets.material(AlphaMode::Opaque),
        blended: assets.material(AlphaMode::Blend),
    };
    let camera = scene.film(FILMED_FROM);
    scene.settle(&model);
    let start = scene.model(&model).unwrap().start.clone();

    let casts = [
        Cast::new("the walker", &model)
            .placed(Transform::from_translation(Vec3::new(3.0, 0.5, -2.0)))
            .on(Course {
                first_stride: Vec3::new(0.5, 0.0, 2.0),
                last_stride: Vec3::new(3.5, 0.0, 5.0),
                turn: 1.5,
            }),
        Cast::new("the turner", &model)
            .placed(Transform::from_translation_rotation(
                Vec3::new(-1.0, 0.0, 4.0),
                Quat::from_rotation_y(1.1),
            ))
            .on(Course {
                first_stride: Vec3::new(3.0, 0.0, 5.0),
                last_stride: Vec3::new(-2.0, 0.0, 1.0),
                turn: -2.0,
            }),
        Cast {
            play_rate: 1.5,
            ..Cast::new("the runner", &model)
                .placed(Transform::from_translation_rotation_scale(
                    Vec3::new(0.5, 2.0, 1.0),
                    Quat::from_rotation_x(0.4),
                    Vec3::new(1.5, 0.75, 2.0),
                ))
                .on(Course {
                    first_stride: Vec3::new(0.75, 0.0, 4.5),
                    last_stride: Vec3::new(6.75, 0.0, 9.0),
                    turn: 0.5,
                })
        },
        Cast::new("the one whose Stepper gives no number", &unsteppable)
            .placed(Transform::from_translation(Vec3::new(0.0, 0.0, 8.0))),
        Cast {
            stops_at_restart: true,
            ..Cast::new("the one whose Projector gives no number", &unsearchable)
                .placed(Transform::from_translation(Vec3::new(6.0, 0.0, 0.0)))
        },
        Cast {
            enters: LEFT_AT + 1,
            ..Cast::new("the first newcomer", &model)
                .placed(Transform::from_translation(Vec3::new(-4.0, 0.0, -4.0)))
        },
        Cast {
            enters: LEFT_AT + 1,
            ..Cast::new("the second newcomer", &model)
                .placed(Transform::from_translation(Vec3::new(-6.0, 1.0, 2.0)))
        },
        Cast {
            enters: RECAST_AT,
            takes_over_a_bystander: true,
            stops_at_restart: true,
            ..Cast::new("the bystander given another model", &unsearchable)
        },
    ];
    let mut pairs: Vec<Pair> = casts
        .into_iter()
        .map(|cast| Pair {
            player: scene.play(&cast, &skeleton),
            cast,
            character: None,
            stopped: false,
            jumped: false,
        })
        .collect();
    scene.update();

    let refused =
        GpuSkeleton::new(model.clone()).with_part(wardrobe.mesh.clone(), wardrobe.blended.clone());
    let refused = scene.world().spawn((refused, Transform::IDENTITY));
    let bystander = Cast::new("a bystander", &model);
    let mut bystanders = Vec::new();
    let mut left = Vec::new();
    let capacity = scene.palette_capacity();

    for frame in 0..FRAMES {
        if frame == CROWDED_AT {
            bystanders = (0..BYSTANDERS)
                .map(|_| scene.enter(&bystander, &wardrobe))
                .collect();
        }
        if frame == LEFT_AT {
            left = bystanders[..2]
                .iter()
                .filter_map(|leaving| scene.palette_of(*leaving))
                .collect();
            scene.world().remove_component::<GpuSkeleton>(bystanders[0]);
            scene
                .world()
                .get_component_for_entity_mut::<GpuSkeleton>(bystanders[1])
                .unwrap()
                .parts[0]
                .material = wardrobe.blended.clone();
        }
        for pair in &mut pairs {
            if pair.cast.enters == frame {
                pair.character = Some(if pair.cast.takes_over_a_bystander {
                    scene.recast(bystanders[2], &pair.cast)
                } else {
                    scene.enter(&pair.cast, &wardrobe)
                });
                scene.release(&pair.player);
            }
            scene.steer(pair, frame);
        }

        scene.update();

        let palettes = scene.palettes();
        for pair in &mut pairs {
            let Some(character) = pair.character.filter(|_| !pair.stopped) else {
                continue;
            };
            let name = pair.cast.name;
            let features = scene.playing(&pair.player, |playing| playing.features().to_vec());
            let at_start = features.as_deref() == Some(start.features.as_slice());
            if frame == pair.cast.enters {
                assert!(
                    at_start,
                    "{name}'s node starts from its model's start in the frame its character does: {features:?}"
                );
            }
            scene.compare(&palettes, pair, character, &skeleton, frame);
            pair.stopped = pair.cast.stops_at_restart && frame > pair.cast.enters && at_start;
            pair.jumped |= scene
                .playing(&pair.player, |playing| {
                    playing.last_projection().is_some_and(|last| last.jumped)
                })
                .unwrap_or(false);
        }
        if frame >= CROWDED_AT {
            scene.assert_alike(&palettes, &bystanders[UNTOUCHED..], frame);
        }
        if frame == 0 {
            assert!(
                scene.pose(&pairs[0].player)[CHILD]
                    .rotation
                    .angle_between(Quat::IDENTITY)
                    > 0.1,
                "the start pose turns the child, so the order of a palette's matrices shows"
            );
            scene.assert_filmed(camera, &pairs[0], &wardrobe.mesh, &skeleton);
        }
        if frame == CROWDED_AT {
            assert!(
                scene.palette_capacity() > capacity,
                "the bystanders outgrow the palettes, so the frames after it follow a growth"
            );
        }
        if frame == LEFT_AT {
            assert!(
                scene.drawn(bystanders[0]).is_none(),
                "a character whose GpuSkeleton is removed is no longer drawn"
            );
            assert!(
                scene
                    .drawn(bystanders[1])
                    .is_some_and(|drawn| drawn.palette.is_none()),
                "a character that comes to be refused falls back to its bind pose"
            );
        }
        if frame == LEFT_AT + 1 {
            let mut taken: Vec<Range<u32>> = pairs
                .iter()
                .filter(|pair| pair.cast.enters == frame)
                .filter_map(|pair| scene.palette_of(pair.character?))
                .collect();
            taken.sort_by_key(|range| range.start);
            left.sort_by_key(|range| range.start);
            assert_eq!(
                taken, left,
                "the characters that enter take the palettes of the ones that left"
            );
        }
    }

    assert!(
        pairs
            .iter()
            .any(|pair| pair.cast.course.is_some() && pair.jumped),
        "no node on a trajectory jumped, so the run shows no transition"
    );
    assert!(
        pairs
            .iter()
            .all(|pair| pair.stopped == pair.cast.stops_at_restart),
        "a node whose Projector gives no number restarts at its first search"
    );
    let fallback = scene
        .drawn(refused)
        .expect("a refused character is still drawn");
    assert!(
        fallback.palette.is_none() && fallback.parts.len() == 1,
        "a refused character wears its part with no palette: {fallback:?}"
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
    for pair in pairs.iter().filter(|pair| pair.cast.course.is_some()) {
        let drawn = pair
            .character
            .and_then(|character| scene.drawn(character))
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
    let character = unskinned.world().spawn((character, Transform::IDENTITY));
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
