use std::f32::consts::{FRAC_PI_2, PI};

use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    App,
};
use concerto_color::Color;
use concerto_ecs::Entity;
use concerto_foundation::{
    assets::{asset_server::AssetServer, asset_store::AssetStore, handle::AssetHandle, AssetId},
    transform::Transform,
};
use concerto_mesh::{Mesh, MeshComponent};
use concerto_render::{
    assets::{
        material::{AlphaMode, StandardMaterial},
        texture::Texture,
    },
    components::{
        camera::{Camera, RenderCamera, RenderTarget},
        light::Light,
        material::MaterialComponent,
        render_entity::RenderEntity,
        visibility::NotShadowCaster,
    },
    draw_target::DrawTarget,
    gpu::Gpu,
    material_plugin::MaterialPlugin,
    plugin::RenderPlugin,
    shadow_pipeline::ShadowPipelinePlugin,
    Tonemapping,
};
use concerto_window::plugin::{Window, WindowPlugin};
use glam::{Quat, Vec2, Vec3};

const SIZE: u32 = 256;
const SPACING: f32 = 2.0;
const GROUND: f32 = -3.0;
const SUN_TILT: f32 = 0.9;
const CUTOUT: AlphaMode = AlphaMode::Mask { cutoff: 0.5 };

struct Sheet {
    case: &'static str,
    mesh: Mesh,
    transform: Transform,
    cull_mode: Option<wgpu::Face>,
    double_sided: bool,
    mode: AlphaMode,
    drawn: bool,
}

struct Placed {
    case: &'static str,
    at: Vec3,
    drawn: bool,
}

fn sheet_mesh() -> Mesh {
    Mesh::plane(Vec2::ONE)
}

fn wound_backwards(mut mesh: Mesh) -> Mesh {
    for triangle in mesh.indices.chunks_mut(3) {
        triangle.swap(1, 2);
    }
    mesh
}

fn near_front_before_far_back() -> Mesh {
    let mut near = sheet_mesh();
    for vertex in &mut near.vertices {
        vertex.pos_coords[1] = 0.25;
        vertex.uv_coords = [0.25, 0.5];
    }
    let mut far = wound_backwards(sheet_mesh());
    for vertex in &mut far.vertices {
        vertex.pos_coords[1] = -0.25;
        vertex.uv_coords = [0.75, 0.5];
        vertex.normal = [0.0, -1.0, 0.0];
    }
    let offset = near.vertices.len() as u32;
    near.vertices.extend(far.vertices);
    near.indices
        .extend(far.indices.iter().map(|index| index + offset));
    near
}

fn sheets() -> Vec<Sheet> {
    let up = || Transform::IDENTITY;
    let down = || Transform::from_rotation(Quat::from_rotation_x(PI));
    let mut mirrored = up();
    mirrored.scale = Vec3::new(-1.0, 1.0, 1.0);
    let double = |case, mesh, transform, mode| Sheet {
        case,
        mesh,
        transform,
        cull_mode: None,
        double_sided: true,
        mode,
        drawn: true,
    };
    vec![
        Sheet {
            case: "single-sided from the front",
            mesh: sheet_mesh(),
            transform: up(),
            cull_mode: Some(wgpu::Face::Back),
            double_sided: false,
            mode: AlphaMode::Opaque,
            drawn: true,
        },
        Sheet {
            case: "single-sided from behind",
            mesh: sheet_mesh(),
            transform: down(),
            cull_mode: Some(wgpu::Face::Back),
            double_sided: false,
            mode: AlphaMode::Opaque,
            drawn: false,
        },
        Sheet {
            case: "double-sided but culling its back, from behind",
            mesh: sheet_mesh(),
            transform: down(),
            cull_mode: Some(wgpu::Face::Back),
            double_sided: true,
            mode: AlphaMode::Opaque,
            drawn: false,
        },
        Sheet {
            case: "culling its front, from the front",
            mesh: sheet_mesh(),
            transform: up(),
            cull_mode: Some(wgpu::Face::Front),
            double_sided: true,
            mode: AlphaMode::Opaque,
            drawn: false,
        },
        Sheet {
            case: "culling its front, from behind",
            mesh: sheet_mesh(),
            transform: down(),
            cull_mode: Some(wgpu::Face::Front),
            double_sided: true,
            mode: AlphaMode::Opaque,
            drawn: true,
        },
        double("from behind", sheet_mesh(), down(), AlphaMode::Opaque),
        double("cut out, from behind", sheet_mesh(), down(), CUTOUT),
        double("mirrored", sheet_mesh(), mirrored, AlphaMode::Opaque),
        double(
            "wound backwards under normals that face the camera",
            wound_backwards(sheet_mesh()),
            up(),
            AlphaMode::Opaque,
        ),
    ]
}

fn app(gpu: &Gpu) -> App {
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
    app.main_mut().world_mut().register_component::<Transform>();
    app
}

fn matte(color: Color) -> StandardMaterial {
    let mut material = StandardMaterial::default().with_base_color_factor(color);
    material.set_roughness_factor(1.0);
    material
}

fn place(app: &mut App, sheets: Vec<Sheet>) -> Vec<Placed> {
    let server = app.get_resource::<AssetServer>().unwrap().clone();
    let first = -0.5 * SPACING * sheets.len() as f32;
    sheets
        .into_iter()
        .enumerate()
        .map(|(index, sheet)| {
            let at = Vec3::X * (first + SPACING * index as f32);
            let mut transform = sheet.transform;
            transform.translation = at;
            app.main_mut().world_mut().spawn((
                MeshComponent {
                    handle: server.add(sheet.mesh),
                },
                MaterialComponent::<StandardMaterial> {
                    handle: server.add(
                        matte(Color::rgba(1.0, 0.0, 0.0, 1.0))
                            .with_alpha_mode(sheet.mode)
                            .with_cull_mode(sheet.cull_mode)
                            .with_double_sided(sheet.double_sided),
                    ),
                },
                transform,
            ));
            Placed {
                case: sheet.case,
                at,
                drawn: sheet.drawn,
            }
        })
        .collect()
}

fn place_glass(app: &mut App, at: Vec3) {
    let server = app.get_resource::<AssetServer>().unwrap().clone();
    let mut glass = StandardMaterial::default()
        .with_base_color_factor(Color::rgba(0.0, 0.0, 0.0, 0.5))
        .with_emissive_texture(server.add(Texture::new(
            2,
            1,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            vec![255, 0, 0, 255, 0, 255, 0, 255],
        )))
        .with_alpha_mode(AlphaMode::Blend)
        .with_cull_mode(None)
        .with_double_sided(true);
    glass.set_emissive_factor(Vec3::ONE);
    app.main_mut().world_mut().spawn((
        MeshComponent {
            handle: server.add(near_front_before_far_back()),
        },
        MaterialComponent::<StandardMaterial> {
            handle: server.add(glass),
        },
        Transform::from_translation(at),
    ));
}

fn camera(app: &mut App) -> Entity {
    let target = AssetId::from_path("textures/double_sided");
    app.main_mut()
        .world_mut()
        .get_resource_mut::<AssetStore<Texture>>()
        .unwrap()
        .insert(target, Texture::render_target(SIZE, SIZE));
    app.main_mut().world_mut().spawn((
        Camera {
            render_target: RenderTarget::Texture(AssetHandle::weak(target)),
            ..Camera::default()
        },
        Tonemapping::None,
        Transform::from_translation_rotation(
            Vec3::new(0.0, 22.0, 0.0),
            Quat::from_rotation_x(-FRAC_PI_2),
        ),
    ))
}

fn sun(rotation: f32) -> Transform {
    Transform::from_rotation(Quat::from_rotation_x(rotation))
}

struct View {
    image: image::RgbaImage,
    clip_from_world: glam::Mat4,
}

impl View {
    fn of(app: &App, gpu: &Gpu, camera: Entity) -> Self {
        let world = app.main().world();
        let transform = world.get_component_for_entity::<Transform>(camera).unwrap();
        let projection = world
            .get_component_for_entity::<Camera>(camera)
            .unwrap()
            .build_projection_matrix();
        let render_entity = **world
            .get_component_for_entity::<RenderEntity>(camera)
            .unwrap();
        let render_camera = app
            .render()
            .world()
            .get_component_for_entity::<RenderCamera>(render_entity)
            .unwrap();
        Self {
            image: gpu.read_texture(render_camera.render_target.as_ref().unwrap().texture()),
            clip_from_world: projection * transform.compute_matrix().inverse(),
        }
    }

    fn at(&self, point: Vec3) -> Vec3 {
        let ndc = self.clip_from_world.project_point3(point);
        let to_pixel = |unit: f32| ((unit * SIZE as f32) as u32).min(SIZE - 1);
        let [r, g, b, _] = self
            .image
            .get_pixel(to_pixel(ndc.x * 0.5 + 0.5), to_pixel(0.5 - ndc.y * 0.5))
            .0;
        Vec3::new(r as f32, g as f32, b as f32)
    }
}

#[test]
fn a_double_sided_surface_is_drawn_lit_and_casts_shadows_from_both_sides() {
    let Some(gpu) = Gpu::request_for_test() else {
        return;
    };
    let mut app = app(&gpu);
    let sunlight = app.main_mut().world_mut().spawn((
        Light::directional_light()
            .with_intensity(2.0)
            .with_shadows(),
        sun(SUN_TILT - FRAC_PI_2),
    ));
    let server = app.get_resource::<AssetServer>().unwrap().clone();
    app.main_mut().world_mut().spawn((
        MeshComponent {
            handle: server.add(Mesh::plane(Vec2::splat(40.0))),
        },
        MaterialComponent::<StandardMaterial> {
            handle: server.add(matte(Color::rgba(0.0, 0.0, 1.0, 1.0))),
        },
        NotShadowCaster,
        Transform::from_translation(Vec3::Y * GROUND),
    ));
    let sheets = place(&mut app, sheets());
    let glass = Vec3::new(0.0, 0.0, 4.0);
    place_glass(&mut app, glass);
    let camera = camera(&mut app);
    app.finish_plugin_build();
    for _ in 0..8 {
        app.update();
    }

    let view = View::of(&app, &gpu, camera);
    let front = view.at(sheets[0].at).x;
    assert!(front > 60.0, "the sun lights the reference sheet: {front}");
    let open = view.at(Vec3::new(0.0, GROUND, -7.0)).z;
    for sheet in &sheets {
        let seen = view.at(sheet.at);
        let shadow = view
            .at(sheet.at + Vec3::new(0.0, GROUND, GROUND * SUN_TILT.tan()))
            .z;
        if sheet.drawn {
            assert!(
                (seen.x - front).abs() < front * 0.1 && seen.z < 20.0,
                "{}: lit as the front of a sheet is: {seen} against {front}",
                sheet.case
            );
            assert!(
                shadow < open * 0.6,
                "{}: its shadow is dark: {shadow} against {open}",
                sheet.case
            );
        } else {
            assert!(
                seen.x < 20.0 && seen.z > open * 0.6,
                "{}: the ground shows through: {seen}",
                sheet.case
            );
            assert!(
                shadow > open * 0.8,
                "{}: it casts no shadow: {shadow} against {open}",
                sheet.case
            );
        }
    }
    let layers = view.at(glass);
    assert!(
        layers.y > 20.0 && layers.x > layers.y * 1.2,
        "the near red layer is blended over the far green one: {layers}"
    );

    *app.main_mut()
        .world_mut()
        .get_component_for_entity_mut::<Transform>(sunlight)
        .unwrap() = sun(FRAC_PI_2);
    for _ in 0..3 {
        app.update();
    }
    let view = View::of(&app, &gpu, camera);
    for sheet in sheets.iter().filter(|sheet| sheet.drawn) {
        let seen = view.at(sheet.at).x;
        assert!(
            seen < front * 0.5,
            "{}: dark while the sun is on its other side: {seen} against {front}",
            sheet.case
        );
    }
}
