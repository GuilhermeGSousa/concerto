use std::f32::consts::{PI, TAU};

use concerto::{
    app::{
        App,
        schedule_groups::{Startup, Update},
    },
    color::Color,
    ecs::{
        CommandQueue, Component, Entity, IntoSystemConfig, Query, Res, ResMut, Resource, With,
        component::scene::SceneEntityRef,
    },
    foundation::{
        assets::{asset_server::AssetServer, handle::AssetHandle},
        time::{Instant, Time},
        transform::Transform,
    },
    mesh::{Mesh, MeshComponent},
    render::{
        MaterialComponent,
        assets::material::StandardMaterial,
        capabilities::RenderCapabilities,
        components::{
            camera::Camera,
            light::{Light, ShadowCascades},
        },
        gpu::Gpu,
    },
    skybox::{Sky, Sun},
    ui::{
        material::UIMaterial,
        node::{UINode, UIRect},
        text::{FontFamily, UIText},
        theme::UITheme,
        transform::UIValue,
    },
    window::{
        input::{Input, KeyCode, PhysicalKey},
        plugin::Window,
    },
};
use concerto_lmm::LearnedMotionModel;
use concerto_lmm_gpu::{GpuSkeleton, GpuSkeletonStatus};
use concerto_motion_matching::{
    DesiredMotion, KinematicSimulation, TrajectorySettings, systems::move_kinematic_characters,
};
use glam::{Quat, Vec2, Vec3};

use crate::{mannequin::Mannequin, trained::Trained};

pub const WALK: f32 = 1.4;
pub const TURN: f32 = 1.0;

const SPACING: f32 = 2.0;
const GOLDEN_ANGLE: f32 = 2.399_963_2;
const SPAWN_FRAMES: u32 = 6;
const GROUND: f32 = 4_000.0;
const SUNLIGHT: f32 = 2.0;
const ORBIT: f32 = 0.05;
const NEAR: f32 = 0.5;
const REFRESH: f32 = 1.0;
const REFRESH_FRAMES: u32 = 60;
const IDLE_SHARE: f32 = 0.25;
const WALK_SHARE: f32 = 0.5;
const EDGE: f32 = 4.0;
const AIM: f32 = 1.0;
const COLOURS: [[f32; 3]; 4] = [
    [0.78, 0.22, 0.18],
    [0.12, 0.5, 0.58],
    [0.88, 0.66, 0.16],
    [0.82, 0.82, 0.78],
];
const GROUND_COLOUR: [f32; 3] = [0.3, 0.36, 0.28];
const COLOUR_SALT: u32 = 0x5bd1_e995;

fn scramble(mut bits: u32) -> u32 {
    bits ^= bits >> 16;
    bits = bits.wrapping_mul(0x7feb_352d);
    bits ^= bits >> 15;
    bits = bits.wrapping_mul(0x846c_a68b);
    bits ^ (bits >> 16)
}

fn unit(bits: u32) -> f32 {
    (bits >> 8) as f32 / 16_777_216.0
}

fn matte([red, green, blue]: [f32; 3]) -> StandardMaterial {
    let mut material = StandardMaterial::new(None, None)
        .with_base_color_factor(Color::rgba(red, green, blue, 1.0));
    material.set_roughness_factor(1.0);
    material
}

#[derive(Resource)]
pub struct Crowd {
    model: AssetHandle<LearnedMotionModel>,
    trajectory: TrajectorySettings,
    mesh: AssetHandle<Mesh>,
    materials: [AssetHandle<StandardMaterial>; 4],
    wanted: u32,
    spawned: u32,
    share: u32,
    elapsed: f32,
}

impl Crowd {
    pub const MOST: u32 = 65_535;

    pub fn build(app: &mut App, characters: u32, trained: Trained) {
        let server = app
            .get_resource::<AssetServer>()
            .expect("the engine's plugins register the asset server")
            .clone();
        let skeleton = server.add(Mannequin::skeleton());
        let model = trained.model(&server, skeleton);
        let mut crowd = Self {
            trajectory: model.trajectory,
            model: server.add(model),
            mesh: server.add(Mannequin::mesh()),
            materials: COLOURS.map(|colour| server.add(matte(colour))),
            wanted: 0,
            spawned: 0,
            share: 0,
            elapsed: 0.0,
        };
        crowd.grow_to(characters);
        app.insert_resource(crowd)
            .insert_resource(Readout::default())
            .add_system(Startup, set_the_stage)
            .add_system(
                Update,
                (
                    double_the_crowd,
                    spawn_the_crowd,
                    film_the_crowd,
                    write_the_readout,
                ),
            )
            .add_system(Update, steer_the_crowd.before(move_kinematic_characters));
    }

    fn grow_to(&mut self, wanted: u32) {
        self.wanted = wanted.clamp(self.spawned, Self::MOST);
        self.share = (self.wanted - self.spawned).div_ceil(SPAWN_FRAMES);
    }

    fn radius(&self) -> f32 {
        SPACING * (self.wanted as f32 / PI).sqrt()
    }

    fn place(index: u32) -> Vec3 {
        let radius = SPACING * ((index as f32 + 0.5) / PI).sqrt();
        let angle = index as f32 * GOLDEN_ANGLE;
        Vec3::new(radius * angle.sin(), 0.0, radius * angle.cos())
    }

    fn spawn(&self, index: u32, cmd: &mut CommandQueue) {
        let facing = Quat::from_rotation_y(TAU * unit(scramble(index)));
        let colour = scramble(index ^ COLOUR_SALT) as usize % self.materials.len();
        let mut simulation = KinematicSimulation::new()
            .with_sample_dt(self.trajectory.sample_dt)
            .with_sample_count(self.trajectory.sample_count);
        simulation.restart(Vec3::ZERO, facing);
        cmd.spawn((
            GpuSkeleton::new(self.model.clone())
                .with_part(self.mesh.clone(), self.materials[colour].clone()),
            simulation,
            DesiredMotion {
                velocity: Vec3::ZERO,
                rotation: facing,
            },
            Transform::from_translation_rotation(Self::place(index), facing),
        ));
    }
}

#[derive(Component)]
struct CrowdCamera;

#[derive(Component)]
struct ReadoutText;

#[derive(Resource, Default)]
struct Readout {
    last: Option<Instant>,
    seconds: f32,
    frames: u32,
    characters: usize,
    playing: usize,
    frame_seconds: f32,
}

impl Readout {
    const LINES: f32 = 4.0;

    fn text(&self, animated: bool) -> String {
        let pose = if animated {
            ""
        } else {
            "\nno GPU skinning here: bind pose"
        };
        format!(
            "{} characters, {} playing\n{:.1} ms a frame, {:.0} a second\nup arrow doubles the crowd{pose}",
            self.characters,
            self.playing,
            self.frame_seconds * 1000.0,
            1.0 / self.frame_seconds.max(1e-6),
        )
    }
}

struct Framing {
    distance: f32,
    height: f32,
    far: f32,
    cascades: ShadowCascades,
}

impl Framing {
    fn of(radius: f32) -> Self {
        let distance = 1.75 * radius + 6.0;
        Self {
            distance,
            height: 0.55 * radius + 3.0,
            far: 6.0 * (distance + radius) + 100.0,
            cascades: ShadowCascades::new()
                .with_count(2)
                .with_first_far(distance)
                .with_max_distance(distance + 1.5 * radius + 10.0),
        }
    }

    fn view(&self, angle: f32) -> Transform {
        let eye = Vec3::new(
            self.distance * angle.sin(),
            self.height,
            self.distance * angle.cos(),
        );
        let down = (self.height - AIM).atan2(self.distance);
        Transform::from_translation_rotation(
            eye,
            Quat::from_rotation_y(angle) * Quat::from_rotation_x(-down),
        )
    }
}

struct Whim {
    speed: f32,
    heading: Vec2,
}

impl Whim {
    fn of(character: u32, elapsed: f32) -> Self {
        let own = scramble(character);
        let lasts = 3.0 + 4.0 * unit(own);
        let turn = ((elapsed + lasts * unit(scramble(own))) / lasts) as u32;
        let roll = scramble(own ^ turn.wrapping_mul(0x9e37_79b9));
        let pace = unit(roll);
        let speed = if pace < IDLE_SHARE {
            0.0
        } else if pace < IDLE_SHARE + WALK_SHARE {
            1.0 + 0.8 * unit(scramble(roll))
        } else {
            3.0 + 0.9 * unit(scramble(roll))
        };
        let angle = scramble(roll ^ 0x68bc_21eb);
        let heading = Vec2::new(unit(angle), unit(scramble(angle))) * 2.0 - Vec2::ONE;
        Self {
            speed,
            heading: heading.try_normalize().unwrap_or(Vec2::Y),
        }
    }
}

struct Turn {
    sin: f32,
    cos: f32,
}

impl Turn {
    fn of(angle: f32) -> Self {
        Self {
            sin: angle.sin(),
            cos: angle.cos(),
        }
    }

    fn toward(&self, from: Vec2, to: Vec2) -> Vec2 {
        if from.dot(to) >= self.cos {
            return to;
        }
        let sin = self.sin.copysign(from.perp_dot(to));
        Vec2::new(
            from.x * self.cos - from.y * sin,
            from.x * sin + from.y * self.cos,
        )
    }
}

fn set_the_stage(
    crowd: Res<Crowd>,
    server: Res<AssetServer>,
    theme: Res<UITheme>,
    mut window: ResMut<Window>,
    mut cmd: CommandQueue,
) {
    window.settings.title = "Concerto crowd".to_string();
    let framing = Framing::of(crowd.radius());
    let sun = cmd
        .spawn((
            Sun::default(),
            Light::directional_light()
                .with_intensity(SUNLIGHT)
                .with_shadows(),
            framing.cascades,
            Transform::from_rotation(Quat::from_rotation_y(0.6) * Quat::from_rotation_x(-0.9)),
        ))
        .entity();
    cmd.spawn((
        CrowdCamera,
        Camera {
            znear: NEAR,
            zfar: framing.far,
            ..Camera::default()
        },
        Sky::default().with_sun(SceneEntityRef::Entity(sun)),
        framing.view(0.0),
    ));
    cmd.spawn((
        MeshComponent {
            handle: server.add(Mesh::plane(Vec2::splat(GROUND))),
        },
        MaterialComponent {
            handle: server.add(matte(GROUND_COLOUR)),
        },
        Transform::default(),
    ));

    let line_height = theme.line_height(theme.font_size_sm);
    cmd.spawn((
        UINode::default()
            .with_size(
                UIValue::Px(300.0),
                UIValue::Px(Readout::LINES * line_height + 12.0),
            )
            .with_padding(UIRect::axes(6.0, 10.0))
            .with_margin(UIRect::all(8.0)),
        UIMaterial::flat(theme.surface_overlay),
    ))
    .add_child((
        UINode::default().with_flex_grow(1.0),
        UIText {
            text: "gathering the crowd".to_string(),
            font_size: theme.font_size_sm,
            line_height,
            font_family: FontFamily::Monospace,
            ..Default::default()
        },
        ReadoutText,
    ));
}

fn double_the_crowd(input: Res<Input>, mut crowd: ResMut<Crowd>) {
    if input.is_just_pressed(PhysicalKey::Code(KeyCode::ArrowUp)) {
        let doubled = crowd.wanted.saturating_mul(2);
        crowd.grow_to(doubled);
    }
}

fn spawn_the_crowd(mut crowd: ResMut<Crowd>, server: Res<AssetServer>, mut cmd: CommandQueue) {
    if crowd.spawned == crowd.wanted || server.is_loading() {
        return;
    }
    let until = (crowd.spawned + crowd.share).min(crowd.wanted);
    for index in crowd.spawned..until {
        crowd.spawn(index, &mut cmd);
    }
    crowd.spawned = until;
}

fn steer_the_crowd(
    time: Res<Time>,
    mut crowd: ResMut<Crowd>,
    mut characters: Query<(Entity, &Transform, &mut DesiredMotion), With<GpuSkeleton>>,
) {
    let dt = time.delta().as_secs_f32();
    crowd.elapsed += dt;
    let turn = Turn::of(TURN * dt);
    let edge = crowd.radius() + EDGE;
    for (entity, transform, mut desired) in characters.iter_mut() {
        let place = Vec2::new(transform.translation.x, transform.translation.z);
        let whim = if place.length_squared() > edge * edge {
            Whim {
                speed: WALK,
                heading: -place.normalize(),
            }
        } else {
            Whim::of(entity.index(), crowd.elapsed)
        };
        if whim.speed > 0.0 {
            let facing = desired.rotation;
            let from = Vec2::new(2.0 * facing.w * facing.y, 1.0 - 2.0 * facing.y * facing.y);
            let toward = turn.toward(from, whim.heading);
            let half = (0.5 * (1.0 - toward.y)).max(0.0).sqrt().copysign(toward.x);
            desired.rotation =
                Quat::from_xyzw(0.0, half, 0.0, (0.5 * (1.0 + toward.y)).max(0.0).sqrt());
        }
        desired.velocity = desired.rotation * Vec3::new(0.0, 0.0, whim.speed);
    }
}

fn film_the_crowd(
    crowd: Res<Crowd>,
    mut cameras: Query<(&mut Transform, &mut Camera), With<CrowdCamera>>,
    mut suns: Query<&mut ShadowCascades>,
) {
    let framing = Framing::of(crowd.radius());
    for (mut transform, mut camera) in cameras.iter_mut() {
        **transform = framing.view(ORBIT * crowd.elapsed);
        if camera.zfar != framing.far {
            camera.zfar = framing.far;
        }
    }
    for mut cascades in suns.iter_mut() {
        if **cascades != framing.cascades {
            **cascades = framing.cascades;
        }
    }
}

fn write_the_readout(
    statuses: Query<&GpuSkeletonStatus>,
    gpu: Option<Res<Gpu>>,
    mut readout: ResMut<Readout>,
    mut labels: Query<&mut UIText, With<ReadoutText>>,
) {
    let now = Instant::now();
    let Some(last) = readout.last.replace(now) else {
        return;
    };
    readout.seconds += (now - last).as_secs_f32();
    readout.frames += 1;
    if readout.seconds < REFRESH && readout.frames < REFRESH_FRAMES {
        return;
    }
    readout.frame_seconds = readout.seconds / readout.frames as f32;
    readout.seconds = 0.0;
    readout.frames = 0;
    readout.characters = statuses.iter().count();
    readout.playing = statuses
        .iter()
        .filter(|status| matches!(status, GpuSkeletonStatus::Playing))
        .count();
    let animated =
        gpu.is_none_or(|gpu| RenderCapabilities::from_adapter(&gpu.adapter).gpu_skinning);
    for mut label in labels.iter_mut() {
        label.text = readout.text(animated);
    }
}
