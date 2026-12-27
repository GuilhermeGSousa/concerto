use concerto::DefaultPlugins;
use concerto_app::App;
use concerto_ecs::Entity;
use concerto_foundation::{
    assets::{asset_server::AssetServer, handle::AssetHandle},
    transform::Transform,
};
use concerto_mesh::{Mesh, MeshComponent};
use concerto_particles::ParticleEmitter;
use concerto_render::{
    assets::material::{AlphaMode, StandardMaterial},
    batching::RenderDrawStats,
    components::{camera::Camera, light::Light, material::MaterialComponent},
    gpu::Gpu,
    Msaa, ScreenSpaceAmbientOcclusion,
};
use concerto_ui::{node::UINode, text::UIText};
use glam::Vec3;

fn live_pipelines(device: &wgpu::Device) -> isize {
    device.get_internal_counters().hal.render_pipelines.read()
}

struct Scene {
    app: App,
    device: wgpu::Device,
}

impl Scene {
    fn built_by(&mut self, change: impl FnOnce(&mut App)) -> isize {
        let before = live_pipelines(&self.device);
        change(&mut self.app);
        for _ in 0..4 {
            self.app.update();
        }
        live_pipelines(&self.device) - before
    }
}

#[derive(Clone, Copy, Debug)]
struct Kind {
    alpha_mode: AlphaMode,
    cull_mode: Option<wgpu::Face>,
    builds: isize,
}

impl Kind {
    fn new(alpha_mode: AlphaMode, cull_mode: Option<wgpu::Face>, builds: isize) -> Self {
        Self {
            alpha_mode,
            cull_mode,
            builds,
        }
    }

    fn load(self, app: &App) -> AssetHandle<StandardMaterial> {
        app.get_resource::<AssetServer>().unwrap().add(
            StandardMaterial::default()
                .with_alpha_mode(self.alpha_mode)
                .with_cull_mode(self.cull_mode),
        )
    }
}

fn spawn_camera(app: &mut App, msaa: Msaa) -> Entity {
    app.main_mut()
        .world_mut()
        .spawn((Camera::default(), msaa, Transform::IDENTITY))
}

#[test]
fn loading_a_material_builds_its_pipelines_and_showing_anything_later_builds_none() {
    if Gpu::request_for_test().is_none() {
        return;
    }
    let Some(app) = concerto::headless(|app| {
        app.register_plugin(DefaultPlugins);
    }) else {
        return;
    };
    let device = app.get_resource::<Gpu>().unwrap().device.clone();
    let mut scene = Scene { app, device };
    scene.built_by(|app| {
        spawn_camera(app, Msaa::Sample4);
    });

    let mask = AlphaMode::Mask { cutoff: 0.5 };
    let back = Some(wgpu::Face::Back);
    let kinds = [
        Kind::new(AlphaMode::Opaque, back, 1),
        Kind::new(AlphaMode::Opaque, None, 3),
        Kind::new(mask, back, 3),
        Kind::new(mask, None, 3),
        Kind::new(AlphaMode::Blend, back, 1),
        Kind::new(AlphaMode::Blend, None, 1),
    ];
    let mut materials = Vec::new();
    for kind in kinds {
        let built = scene.built_by(|app| materials.push(kind.load(app)));
        assert_eq!(built, kind.builds, "the first {kind:?}");
        let built = scene.built_by(|app| materials.push(kind.load(app)));
        assert_eq!(built, 0, "a second {kind:?} needs nothing new");
    }

    let built = scene.built_by(|app| {
        spawn_camera(app, Msaa::Off);
    });
    assert_eq!(
        built, 4,
        "opaque and blended, each culling its back and not, for the new sample count"
    );

    let shown = scene.built_by(|app| {
        let cube = app
            .get_resource::<AssetServer>()
            .unwrap()
            .add(Mesh::cuboid(Vec3::ONE));
        let world = app.main_mut().world_mut();
        for (index, material) in materials.iter().enumerate() {
            world.spawn((
                MeshComponent {
                    handle: cube.clone(),
                },
                MaterialComponent::<StandardMaterial> {
                    handle: material.clone(),
                },
                Transform::from_translation(Vec3::new(index as f32 - 6.0, 0.0, -12.0)),
            ));
        }
        world.spawn((
            MeshComponent {
                handle: cube.clone(),
            },
            Transform::from_translation(Vec3::new(0.0, 2.0, -12.0)),
        ));
        world.spawn((
            Light::directional_light().with_shadows(),
            Transform::IDENTITY,
        ));
        world.spawn((
            Camera::default(),
            ScreenSpaceAmbientOcclusion::default(),
            Transform::IDENTITY,
        ));
        world.spawn((
            ParticleEmitter::steam(),
            Transform::from_translation(Vec3::new(0.0, 0.0, -5.0)),
        ));
        world.spawn((
            UINode::default(),
            UIText {
                text: "shown".to_owned(),
                ..Default::default()
            },
        ));
    });
    assert_eq!(shown, 0, "everything shown was built when it loaded");

    let stats = scene
        .app
        .render()
        .get_resource::<RenderDrawStats>()
        .unwrap();
    assert_eq!(stats.cameras.len(), 3);
    assert!(stats.cameras.values().all(|camera| camera.draws > 0));
    assert!(stats.shadow_layers.iter().any(|layer| layer.draws > 0));
}
