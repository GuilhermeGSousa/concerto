use std::{f32::consts::PI, ops::Range};

use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    schedule_groups::Render,
    App,
};
use concerto_color::Color;
use concerto_ecs::{
    resource::{Res, ResMut, Resource},
    Entity, IntoSystemConfig,
};
use concerto_foundation::{
    assets::{asset_server::AssetServer, asset_store::AssetStore, handle::AssetHandle, AssetId},
    transform::Transform,
};
use concerto_mesh::Mesh;
use concerto_render::{
    assets::{material::StandardMaterial, texture::Texture},
    batching::RenderDrawStats,
    capabilities::RenderCapabilities,
    components::{
        camera::{Camera, RenderCamera, RenderTarget},
        light::{Light, ShadowCascades},
        render_entity::RenderEntity,
    },
    device::RenderDevice,
    draw_target::DrawTarget,
    gpu::Gpu,
    material_plugin::MaterialPlugin,
    plugin::RenderPlugin,
    render_asset::render_assets_settled,
    sets::RenderSet,
    shadow_pipeline::ShadowPipelinePlugin,
    skin_palette::{PaletteSkinnedInstances, PaletteSkinnedPart, SkinPaletteLayout, SkinPalettes},
};
use concerto_window::plugin::{Window, WindowPlugin};
use glam::{Mat4, Quat, Vec3};
use image::RgbaImage;
use wgpu::util::DeviceExt;

const BONES: u32 = 5;
const MATRIX_BYTES: u64 = size_of::<Mat4>() as u64;
const HAS_PALETTES: &str =
    "an adapter with compute shaders and storage buffers in vertex shaders has skin palettes";
const SIZE: u32 = 32;
const LIT: u8 = 128;
const UPPER_LEFT: Vec3 = Vec3::new(-2.0, 2.0, -8.0);
const UPPER_RIGHT: Vec3 = Vec3::new(2.0, 2.0, -8.0);
const LOWER_LEFT: Vec3 = Vec3::new(-2.0, -2.0, -8.0);
const LOWER_RIGHT: Vec3 = Vec3::new(2.0, -2.0, -8.0);
const CENTRE: Vec3 = Vec3::new(0.0, 0.0, -8.0);

#[derive(Resource)]
struct StagedPalette {
    staging: wgpu::Buffer,
    range: Range<u32>,
}

fn copy_staged_palette(
    staged: Option<Res<StagedPalette>>,
    palettes: Option<Res<SkinPalettes>>,
    mut device: ResMut<RenderDevice>,
) {
    let (Some(staged), Some(palettes)) = (staged, palettes) else {
        return;
    };
    device.command_encoder().copy_buffer_to_buffer(
        &staged.staging,
        0,
        palettes.buffer(),
        u64::from(staged.range.start) * MATRIX_BYTES,
        staged.staging.size(),
    );
}

struct Wardrobe {
    weighted: AssetHandle<Mesh>,
    unweighted: AssetHandle<Mesh>,
    glowing: AssetHandle<StandardMaterial>,
    lit: AssetHandle<StandardMaterial>,
}

#[derive(Debug, PartialEq)]
struct Draws {
    camera: u32,
    shadow_layers: Vec<u32>,
}

struct Shown {
    image: RgbaImage,
}

impl Shown {
    fn red(&self, point: Vec3) -> u8 {
        let clip = Camera::default().build_projection_matrix() * point.extend(1.0);
        let ndc = clip / clip.w;
        let to_pixel = |unit: f32| ((unit * SIZE as f32) as u32).min(SIZE - 1);
        self.image
            .get_pixel(to_pixel(ndc.x * 0.5 + 0.5), to_pixel(0.5 - ndc.y * 0.5))
            .0[0]
    }
}

struct Scene {
    app: App,
    gpu: Gpu,
    camera: Entity,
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
            .register_plugin(ShadowPipelinePlugin)
            .register_plugin(MaterialPlugin::<StandardMaterial>::default());
        app.add_render_system(Render, copy_staged_palette.in_set(RenderSet::Animate));
        let world = app.main_mut().world_mut();
        world.register_component::<Transform>();
        world.spawn((
            Light::directional_light()
                .with_intensity(3.0)
                .with_shadows(),
            ShadowCascades::new().with_count(1),
            Transform::IDENTITY,
        ));
        let target = AssetId::from_path("textures/palette_skinning");
        world
            .get_resource_mut::<AssetStore<Texture>>()
            .unwrap()
            .insert(target, Texture::render_target(SIZE, SIZE));
        let camera = world.spawn((
            Camera {
                clear_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                render_target: RenderTarget::Texture(AssetHandle::weak(target)),
                ..Camera::default()
            },
            Transform::IDENTITY,
        ));
        if let Some(capabilities) = capabilities {
            app.render_mut().insert_resource(capabilities);
        }
        app.finish_plugin_build();
        Self {
            app,
            gpu: gpu.clone(),
            camera,
        }
    }

    fn palettes(&self) -> &SkinPalettes {
        self.app
            .render()
            .get_resource::<SkinPalettes>()
            .expect(HAS_PALETTES)
    }

    fn allocate(&mut self, bones: u32) -> Option<Range<u32>> {
        self.app
            .render_mut()
            .get_resource_mut::<SkinPalettes>()
            .expect(HAS_PALETTES)
            .allocate(&self.gpu.device, &self.gpu.queue, bones)
    }

    fn free(&mut self, range: Range<u32>) {
        self.app
            .render_mut()
            .get_resource_mut::<SkinPalettes>()
            .expect(HAS_PALETTES)
            .free(range);
    }

    fn write(&self, range: &Range<u32>, matrices: &[Mat4]) {
        let floats: Vec<[f32; 16]> = matrices.iter().map(Mat4::to_cols_array).collect();
        self.gpu.queue.write_buffer(
            self.palettes().buffer(),
            u64::from(range.start) * MATRIX_BYTES,
            bytemuck::cast_slice(&floats),
        );
    }

    fn read(&self, range: &Range<u32>) -> Vec<Mat4> {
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
            self.palettes().buffer(),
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

    fn stage(&mut self, range: &Range<u32>, matrices: &[Mat4]) {
        let floats: Vec<[f32; 16]> = matrices.iter().map(Mat4::to_cols_array).collect();
        let staging = self
            .gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Staged Palette Buffer"),
                contents: bytemuck::cast_slice(&floats),
                usage: wgpu::BufferUsages::COPY_SRC,
            });
        self.app.render_mut().insert_resource(StagedPalette {
            staging,
            range: range.clone(),
        });
    }

    fn wardrobe(&mut self) -> Wardrobe {
        let server = self.app.get_resource::<AssetServer>().unwrap().clone();
        let mut weighted = Mesh::cuboid(Vec3::ONE);
        for vertex in &mut weighted.vertices {
            vertex.bone_indices[0] = BONES - 1;
            vertex.bone_weights[0] = 1.0;
        }
        let mut glowing =
            StandardMaterial::default().with_base_color_factor(Color::rgba(0.0, 0.0, 0.0, 1.0));
        glowing.set_emissive_factor(Vec3::new(4.0, 0.0, 0.0));
        glowing.set_metallic_factor(1.0);
        let wardrobe = Wardrobe {
            weighted: server.add(weighted),
            unweighted: server.add(Mesh::cuboid(Vec3::ONE)),
            glowing: server.add(glowing),
            lit: server.add(StandardMaterial::default()),
        };
        for _ in 0..100 {
            self.app.update();
            if render_assets_settled(&self.app) {
                return wardrobe;
            }
        }
        panic!("the meshes and materials were never prepared");
    }

    fn spawn(&mut self, character: PaletteSkinnedInstances) -> Entity {
        self.app.render_mut().world_mut().spawn(character)
    }

    fn render_camera(&self) -> Entity {
        **self
            .app
            .main()
            .world()
            .get_component_for_entity::<RenderEntity>(self.camera)
            .unwrap()
    }

    fn draws(&self) -> Draws {
        let stats = self.app.render().get_resource::<RenderDrawStats>().unwrap();
        Draws {
            camera: stats
                .cameras
                .get(&self.render_camera())
                .map_or(0, |view| view.draws),
            shadow_layers: stats
                .shadow_layers
                .iter()
                .map(|layer| layer.draws)
                .collect(),
        }
    }

    fn shown(&self) -> Shown {
        let render_camera = self
            .app
            .render()
            .world()
            .get_component_for_entity::<RenderCamera>(self.render_camera())
            .unwrap();
        Shown {
            image: self
                .gpu
                .read_texture(render_camera.render_target.as_ref().unwrap().texture()),
        }
    }

    fn draws_a_character_without_a_palette(&mut self, wardrobe: &Wardrobe, drawn: Draws) {
        self.spawn(PaletteSkinnedInstances {
            palette: None,
            transform: Mat4::from_rotation_translation(Quat::from_rotation_y(PI), CENTRE),
            parts: vec![part(&wardrobe.weighted, &wardrobe.lit, true)],
        });
        self.app.update();
        assert_eq!(
            self.draws(),
            drawn,
            "a character without a palette is one more draw for the camera and for the shadow layer"
        );
        let red = self.shown().red(CENTRE);
        assert!(
            red > LIT,
            "a character without a palette is drawn at its transform, and lit as its transform \
             turns it: the light shines on the face turned to it, and its pixel reads {red}"
        );
    }
}

fn overlap(a: &Range<u32>, b: &Range<u32>) -> bool {
    a.start < b.end && b.start < a.end
}

fn bones(placed: u32, at: Vec3) -> Vec<Mat4> {
    (0..BONES)
        .map(|bone| {
            if bone == placed {
                Mat4::from_translation(at)
            } else {
                Mat4::ZERO
            }
        })
        .collect()
}

fn part(
    mesh: &AssetHandle<Mesh>,
    material: &AssetHandle<StandardMaterial>,
    casts_shadows: bool,
) -> PaletteSkinnedPart {
    PaletteSkinnedPart {
        mesh: mesh.id(),
        material: material.id(),
        casts_shadows,
    }
}

#[test]
fn skin_palettes_survive_a_growth_and_characters_draw_instanced_from_them_or_at_their_transform() {
    let Some(gpu) = Gpu::request_for_test() else {
        return;
    };
    let mut scene = Scene::new(&gpu, None);

    let first = scene
        .allocate(BONES)
        .expect("a new palette buffer has room");
    let second = scene
        .allocate(BONES)
        .expect("a new palette buffer has room");
    assert_eq!(first.len(), BONES as usize);
    assert_eq!(second.len(), BONES as usize);
    assert!(
        !overlap(&first, &second),
        "two palettes share matrices: {first:?} and {second:?}"
    );

    scene.free(first.clone());
    assert_eq!(
        scene.allocate(BONES),
        Some(first.clone()),
        "a freed range is handed out again for its size"
    );

    let written: Vec<Mat4> = second
        .clone()
        .map(|matrix| Mat4::from_translation(Vec3::new(matrix as f32, 2.0, 3.0)))
        .collect();
    scene.write(&second, &written);
    let capacity = scene.palettes().capacity();
    let larger = scene
        .allocate(capacity)
        .expect("the buffer grows to hold a range as long as it was");
    assert!(
        scene.palettes().capacity() > capacity,
        "a range that did not fit grew the buffer past {capacity} matrices"
    );
    assert!(
        !overlap(&larger, &first) && !overlap(&larger, &second),
        "the range that grew the buffer shares matrices with an earlier one: {larger:?}"
    );
    assert_eq!(
        scene.read(&second),
        written,
        "matrices written before a growth are read from the same range after it"
    );

    let limits = gpu.device.limits();
    let most = limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
        / MATRIX_BYTES;
    let capacity = scene.palettes().capacity();
    assert_eq!(
        scene.allocate(u32::try_from(most).expect("the default limits count matrices in a u32")),
        None,
        "a range that does not fit the device's largest buffer beside the others is refused"
    );
    assert_eq!(
        scene.palettes().capacity(),
        capacity,
        "a refused allocation grows nothing"
    );

    let wardrobe = scene.wardrobe();
    let upper = scene.allocate(BONES).expect("the grown buffer has room");
    let lower = scene.allocate(BONES).expect("the grown buffer has room");
    scene.stage(&upper, &bones(BONES - 1, UPPER_LEFT));
    scene.write(&lower, &bones(BONES - 1, LOWER_LEFT));
    for palette in [&upper, &lower] {
        scene.spawn(PaletteSkinnedInstances {
            palette: Some(palette.clone()),
            transform: Mat4::IDENTITY,
            parts: vec![part(&wardrobe.weighted, &wardrobe.glowing, true)],
        });
    }
    scene.app.update();
    assert_eq!(
        scene.draws(),
        Draws {
            camera: 1,
            shadow_layers: vec![1]
        },
        "two characters sharing a mesh and a material are one draw for the camera and one for \
         the shadow layer"
    );
    let shown = scene.shown();
    assert!(
        shown.red(UPPER_LEFT) > LIT && shown.red(LOWER_LEFT) > LIT && shown.red(UPPER_RIGHT) < LIT,
        "each character is drawn where its own palette puts the bone its mesh is weighted to, \
         and nowhere else: the two read {} and {}, and the mirror of the first {}",
        shown.red(UPPER_LEFT),
        shown.red(LOWER_LEFT),
        shown.red(UPPER_RIGHT)
    );

    scene.stage(&upper, &bones(BONES - 1, UPPER_RIGHT));
    scene.app.update();
    let shown = scene.shown();
    assert!(
        shown.red(UPPER_RIGHT) > LIT && shown.red(UPPER_LEFT) < LIT,
        "matrices a pass recorded in RenderSet::Animate writes are what the same frame draws: \
         the new place reads {} and the old one {}",
        shown.red(UPPER_RIGHT),
        shown.red(UPPER_LEFT)
    );

    let unshadowed = scene.allocate(BONES).expect("the grown buffer has room");
    scene.write(&unshadowed, &bones(0, LOWER_RIGHT));
    let shadowless = scene.spawn(PaletteSkinnedInstances {
        palette: Some(unshadowed.clone()),
        transform: Mat4::IDENTITY,
        parts: vec![part(&wardrobe.unweighted, &wardrobe.glowing, false)],
    });
    scene.app.update();
    assert_eq!(
        scene.draws(),
        Draws {
            camera: 2,
            shadow_layers: vec![1]
        },
        "a part of another mesh that casts no shadow is a draw for the camera and none for the \
         shadow layer"
    );
    let red = scene.shown().red(LOWER_RIGHT);
    assert!(
        red > LIT,
        "a vertex with no bone weight follows the first bone of its palette: its pixel reads {red}"
    );

    scene.draws_a_character_without_a_palette(
        &wardrobe,
        Draws {
            camera: 3,
            shadow_layers: vec![2],
        },
    );

    scene.app.render_mut().world_mut().despawn(shadowless);
    assert_eq!(
        scene.allocate(BONES),
        Some(unshadowed),
        "the palette of a despawned character is handed out again"
    );

    let mut narrowed = Scene::new(
        &gpu,
        Some(RenderCapabilities {
            gpu_skinning: false,
            ..RenderCapabilities::from_adapter(&gpu.adapter)
        }),
    );
    let render = narrowed.app.render();
    assert!(
        !render
            .get_resource::<RenderCapabilities>()
            .unwrap()
            .gpu_skinning,
        "the plugin keeps the capabilities its host narrowed"
    );
    assert!(
        render.get_resource::<SkinPalettes>().is_none()
            && render.get_resource::<SkinPaletteLayout>().is_none(),
        "an App without GPU skinning creates no palette resource"
    );
    let wardrobe = narrowed.wardrobe();
    narrowed.draws_a_character_without_a_palette(
        &wardrobe,
        Draws {
            camera: 1,
            shadow_layers: vec![1],
        },
    );
}
