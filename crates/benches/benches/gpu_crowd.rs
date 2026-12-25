#![allow(missing_docs, reason = "benchmark harness, not public API")]

use std::{f32::consts::TAU, time::Duration};

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use glam::{Mat4, Quat, Vec3};
use prost::Message;
use tract_onnx::pb::{
    attribute_proto::AttributeType,
    tensor_proto::DataType,
    tensor_shape_proto::{dimension::Value as DimensionValue, Dimension},
    type_proto::{Tensor as TensorType, Value as TypeValue},
    AttributeProto, GraphProto, ModelProto, NodeProto, OperatorSetIdProto, TensorProto,
    TensorShapeProto, TypeProto, ValueInfoProto,
};
use uuid::Uuid;

use concerto::{
    headless,
    lmm_gpu::{GpuSkeleton, GpuSkeletonStatus},
    DefaultPlugins,
};
use concerto_app::App;
use concerto_ecs::Entity;
use concerto_foundation::{
    assets::{asset_server::AssetServer, asset_store::AssetStore, handle::AssetHandle, AssetId},
    time::Time,
    transform::Transform,
};
use concerto_lmm::{LearnedMotionModel, ModelNetworks, Normalisation, StartState};
use concerto_mesh::{JointPose, Mesh, Skeleton, Vertex};
use concerto_motion_matching::{
    reference_channels, MotionMatchingTrajectory, PredictedTrajectory, TrajectorySample,
    TrajectorySettings,
};
use concerto_neural::Network;
use concerto_render::{
    assets::{material::StandardMaterial, texture::Texture},
    batching::RenderDrawStats,
    components::{
        camera::{Camera, RenderTarget},
        light::Light,
        render_entity::RenderEntity,
    },
    gpu::Gpu,
    render_asset::render_assets_settled,
    skin_palette::PaletteSkinnedInstances,
    wgpu,
};

const SIZES: [usize; 3] = [100, 1_000, 10_000];
const BONES: usize = 65;
const FEATURES: usize = 27;
const LATENT: usize = 32;
const STATE: usize = FEATURES + LATENT;
const HIDDEN: usize = 512;
const DECOMPRESSOR_HIDDEN: usize = 1;
const STEPPER_HIDDEN: usize = 2;
const PROJECTOR_HIDDEN: usize = 4;
const POSE: usize = 15 * BONES + 6;
const RATE: f32 = 60.0;
const FRAME: Duration = Duration::from_nanos(16_666_667);
const WARM_UP_FRAMES: usize = 4;
const OPSET: i64 = 17;
const IR_VERSION: i64 = 8;

const BIAS: f32 = 0.25;
const RATE_DEVIATION: f32 = 0.01;
const PROJECTED_DEVIATION: f32 = 0.5;
const TRANSLATION_DEVIATION: f32 = 0.002;
const ROTATION_DEVIATION: f32 = 0.05;
const VELOCITY_DEVIATION: f32 = 0.1;

const BONE_LENGTH: f32 = 0.025;
const BONES_A_RING: usize = 4;
const RINGS: usize = (BONES - 1) / BONES_A_RING + 1;
const SIDES: usize = 8;
const TRIANGLES: usize = (RINGS - 1) * SIDES * 2;
const RADIUS: f32 = 0.15;
const SPACING: f32 = 1.5;
const TARGET_WIDTH: u32 = 1280;
const TARGET_HEIGHT: u32 = 720;

struct Noise {
    state: u64,
}

impl Noise {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        }
    }

    fn uniform(&mut self) -> f32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }

    fn values(&mut self, count: usize, scale: f32) -> Vec<f32> {
        (0..count).map(|_| self.uniform() * scale).collect()
    }
}

struct Constant {
    dims: Vec<i64>,
    values: Vec<f32>,
}

impl Constant {
    fn vector(values: Vec<f32>) -> Self {
        Self {
            dims: vec![values.len() as i64],
            values,
        }
    }
}

#[derive(Default)]
struct OnnxChain {
    nodes: Vec<NodeProto>,
    constants: Vec<TensorProto>,
}

impl OnnxChain {
    fn append(&mut self, operator: &str, constants: Vec<Constant>) {
        let source = self
            .nodes
            .last()
            .map_or_else(|| "input".to_string(), |node| node.output[0].clone());
        let mut inputs = vec![source];
        for constant in constants {
            let name = format!("constant_{}", self.constants.len());
            self.constants.push(TensorProto {
                name: name.clone(),
                dims: constant.dims,
                data_type: DataType::Float as i32,
                raw_data: constant
                    .values
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
                ..Default::default()
            });
            inputs.push(name);
        }
        let output = format!("value_{}", self.nodes.len());
        self.nodes.push(NodeProto {
            input: inputs,
            output: vec![output],
            op_type: operator.to_string(),
            ..Default::default()
        });
    }

    fn gemm(&mut self, weights: Constant, bias: Constant) {
        self.append("Gemm", vec![weights, bias]);
        if let Some(node) = self.nodes.last_mut() {
            node.attribute.push(AttributeProto {
                name: "transB".to_string(),
                r#type: AttributeType::Int as i32,
                i: 1,
                ..Default::default()
            });
        }
    }

    fn value_info(name: &str, width: usize) -> ValueInfoProto {
        let dimension = |value| Dimension {
            value: Some(value),
            ..Default::default()
        };
        ValueInfoProto {
            name: name.to_string(),
            r#type: Some(TypeProto {
                value: Some(TypeValue::TensorType(TensorType {
                    elem_type: DataType::Float as i32,
                    shape: Some(TensorShapeProto {
                        dim: vec![
                            dimension(DimensionValue::DimParam("batch".to_string())),
                            dimension(DimensionValue::DimValue(width as i64)),
                        ],
                    }),
                })),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn encode(mut self, input: usize, output: usize) -> Vec<u8> {
        if let Some(last) = self.nodes.last_mut() {
            last.output[0] = "output".to_string();
        }
        ModelProto {
            ir_version: IR_VERSION,
            opset_import: vec![OperatorSetIdProto {
                domain: String::new(),
                version: OPSET,
            }],
            graph: Some(GraphProto {
                node: self.nodes,
                name: "network".to_string(),
                initializer: self.constants,
                input: vec![Self::value_info("input", input)],
                output: vec![Self::value_info("output", output)],
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec()
    }
}

struct Scaling {
    mean: Vec<f32>,
    deviation: Vec<f32>,
}

impl Scaling {
    fn of_inputs(noise: &mut Noise, width: usize) -> Self {
        Self {
            mean: noise.values(width, 0.1),
            deviation: (0..width).map(|_| 1.25 + 0.75 * noise.uniform()).collect(),
        }
    }

    fn around_zero(width: usize, deviation: f32) -> Self {
        Self {
            mean: vec![0.0; width],
            deviation: vec![deviation; width],
        }
    }

    fn of_pose() -> Self {
        let mut mean = vec![0.0; POSE];
        let mut deviation = vec![VELOCITY_DEVIATION; POSE];
        for bone in 0..BONES {
            let translation = 3 * bone;
            mean[translation + 1] = BONE_LENGTH;
            deviation[translation..translation + 3].fill(TRANSLATION_DEVIATION);
            let columns = 3 * BONES + 6 * bone;
            mean[columns] = 1.0;
            mean[columns + 4] = 1.0;
            deviation[columns..columns + 6].fill(ROTATION_DEVIATION);
        }
        Self { mean, deviation }
    }
}

struct Layers {
    input: usize,
    hidden: usize,
    output: usize,
    input_scaling: Option<Scaling>,
    output_scaling: Scaling,
}

impl Layers {
    fn onnx(&self, noise: &mut Noise) -> Vec<u8> {
        let mut chain = OnnxChain::default();
        if let Some(scaling) = &self.input_scaling {
            chain.append("Sub", vec![Constant::vector(scaling.mean.clone())]);
            chain.append("Div", vec![Constant::vector(scaling.deviation.clone())]);
        }
        let mut widths = vec![self.input];
        widths.extend(std::iter::repeat_n(HIDDEN, self.hidden));
        widths.push(self.output);
        for (layer, pair) in widths.windows(2).enumerate() {
            let inputs = pair[0];
            let outputs = pair[1];
            let bound = (6.0 / inputs as f32).sqrt();
            let weights = Constant {
                dims: vec![outputs as i64, inputs as i64],
                values: noise.values(outputs * inputs, bound),
            };
            chain.gemm(weights, Constant::vector(noise.values(outputs, BIAS)));
            if layer + 2 < widths.len() {
                chain.append("Relu", Vec::new());
            }
        }
        let scaling = &self.output_scaling;
        chain.append("Mul", vec![Constant::vector(scaling.deviation.clone())]);
        chain.append("Add", vec![Constant::vector(scaling.mean.clone())]);
        chain.encode(self.input, self.output)
    }
}

fn networks(server: &AssetServer) -> ModelNetworks {
    let mut noise = Noise::new(7);
    let stepper_inputs = Scaling::of_inputs(&mut noise, STATE);
    let projector_inputs = Scaling::of_inputs(&mut noise, FEATURES);
    let mut network = |layers: Layers| {
        server.add(Network::from_onnx(layers.onnx(&mut noise)).expect("the network builds"))
    };
    ModelNetworks {
        decompressor: network(Layers {
            input: STATE,
            hidden: DECOMPRESSOR_HIDDEN,
            output: POSE,
            input_scaling: None,
            output_scaling: Scaling::of_pose(),
        }),
        stepper: network(Layers {
            input: STATE,
            hidden: STEPPER_HIDDEN,
            output: STATE,
            input_scaling: Some(stepper_inputs),
            output_scaling: Scaling::around_zero(STATE, RATE_DEVIATION),
        }),
        projector: network(Layers {
            input: FEATURES,
            hidden: PROJECTOR_HIDDEN,
            output: STATE,
            input_scaling: Some(projector_inputs),
            output_scaling: Scaling::around_zero(STATE, PROJECTED_DEVIATION),
        }),
    }
}

fn bone_name(bone: usize) -> String {
    match bone {
        0 => "Hips".to_string(),
        10 => "LeftFoot".to_string(),
        20 => "RightFoot".to_string(),
        _ => format!("Bone{bone}"),
    }
}

fn bone_height(bone: usize) -> f32 {
    BONE_LENGTH * (bone + 1) as f32
}

fn skeleton() -> Skeleton {
    Skeleton::new(
        (0..BONES)
            .map(|bone| Mat4::from_translation(Vec3::new(0.0, -bone_height(bone), 0.0)))
            .collect(),
        (0..BONES)
            .map(|bone| bone.checked_sub(1).map(|parent| parent as u16))
            .collect(),
        (0..BONES).map(|bone| bone_name(bone).into()).collect(),
        vec![
            JointPose {
                translation: Vec3::new(0.0, BONE_LENGTH, 0.0),
                ..JointPose::IDENTITY
            };
            BONES
        ],
        (0..BONES)
            .map(|bone| Uuid::from_u128(bone as u128 + 1))
            .collect(),
    )
    .unwrap()
}

fn reference_model(server: &AssetServer, skeleton: AssetHandle<Skeleton>) -> LearnedMotionModel {
    LearnedMotionModel {
        networks: networks(server),
        skeleton,
        channels: reference_channels(),
        trajectory: TrajectorySettings::default(),
        rate: RATE,
        normalisation: Normalisation {
            offset: vec![0.0; FEATURES],
            divisors: vec![1.0; FEATURES],
        },
        start: StartState {
            features: vec![0.0; FEATURES],
            latent: vec![0.0; LATENT],
        },
    }
}

fn tube() -> Mesh {
    let mut vertices = Vec::with_capacity(RINGS * SIDES);
    for ring in 0..RINGS {
        let bone = ring * BONES_A_RING;
        let neighbour = if bone + 2 < BONES { bone + 2 } else { bone - 2 };
        for side in 0..SIDES {
            let angle = TAU * side as f32 / SIDES as f32;
            let outwards = Vec3::new(angle.cos(), 0.0, angle.sin());
            vertices.push(Vertex {
                pos_coords: (outwards * RADIUS + Vec3::Y * bone_height(bone)).to_array(),
                normal: outwards.to_array(),
                bone_indices: [bone as u32, neighbour as u32, 0, 0],
                bone_weights: [0.75, 0.25, 0.0, 0.0],
                ..Vertex::default()
            });
        }
    }
    let mut indices = Vec::with_capacity(TRIANGLES * 3);
    for ring in 0..RINGS - 1 {
        for side in 0..SIDES {
            let next = ((side + 1) % SIDES) as u32;
            let side = side as u32;
            let below = (ring * SIDES) as u32;
            let above = ((ring + 1) * SIDES) as u32;
            indices.extend([
                below + side,
                above + side,
                below + next,
                below + next,
                above + side,
                above + next,
            ]);
        }
    }
    Mesh { vertices, indices }
}

fn walking(from: Vec3) -> MotionMatchingTrajectory {
    let velocity = Vec3::new(0.0, 0.0, -1.5);
    MotionMatchingTrajectory {
        translation: from,
        samples: (1..=3)
            .map(|sample| TrajectorySample {
                position: from + velocity * sample as f32 / 3.0,
                velocity,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

#[derive(Clone, Copy)]
enum Searches {
    None,
    EveryFrame,
}

impl Searches {
    fn name(self) -> &'static str {
        match self {
            Self::None => "no_search",
            Self::EveryFrame => "every_character_searches",
        }
    }

    fn period(self) -> f32 {
        match self {
            Self::None => f32::MAX,
            Self::EveryFrame => 0.0,
        }
    }
}

struct Crowd {
    app: App,
    device: wgpu::Device,
}

impl Crowd {
    fn new(count: usize, searches: Searches) -> Self {
        let app = headless(|app| {
            app.register_plugin(DefaultPlugins);
        })
        .expect("the adapter that was there gives a device");
        let device = app
            .get_resource::<Gpu>()
            .expect("a headless app holds its Gpu")
            .device
            .clone();
        let mut crowd = Self { app, device };
        crowd
            .app
            .main_mut()
            .world_mut()
            .get_resource_mut::<Time>()
            .unwrap()
            .set_frame_delta(Some(FRAME));

        let server = crowd.app.get_resource::<AssetServer>().unwrap().clone();
        let model = server.add(reference_model(&server, server.add(skeleton())));
        let mesh = server.add(tube());
        let material = server.add(StandardMaterial::default());
        let side = (count as f32).sqrt().ceil() as usize;
        crowd.light_and_film(side as f32 * SPACING);
        crowd.settle(&model);

        let world = crowd.app.main_mut().world_mut();
        let characters: Vec<Entity> = (0..count)
            .map(|index| {
                let place = Vec3::new((index % side) as f32, 0.0, (index / side) as f32) * SPACING;
                let character = world.spawn((
                    GpuSkeleton::new(model.clone())
                        .with_part(mesh.clone(), material.clone())
                        .with_search_period(searches.period()),
                    Transform::from_translation(place),
                ));
                if matches!(searches, Searches::EveryFrame) {
                    let trajectory = walking(place);
                    world.insert(PredictedTrajectory { trajectory }, character);
                }
                character
            })
            .collect();
        for _ in 0..WARM_UP_FRAMES {
            crowd.frame();
        }
        crowd.assert_animated(&characters);
        crowd
    }

    fn light_and_film(&mut self, extent: f32) {
        let world = self.app.main_mut().world_mut();
        world.spawn((
            Light::directional_light()
                .with_intensity(3.0)
                .with_shadows(),
            Transform::from_rotation(Quat::from_rotation_x(-1.0) * Quat::from_rotation_y(0.5)),
        ));
        let target = AssetId::new();
        world
            .get_resource_mut::<AssetStore<Texture>>()
            .unwrap()
            .insert(target, Texture::render_target(TARGET_WIDTH, TARGET_HEIGHT));
        let centre = Vec3::new(extent, 0.0, extent) * 0.5;
        let height = extent * 0.6 + 2.0;
        let distance = extent * 0.9 + 3.0;
        let view = Transform::from_translation_rotation(
            centre + Vec3::new(0.0, height, distance),
            Quat::from_rotation_x(-height.atan2(distance)),
        );
        world.spawn((
            Camera {
                aspect: TARGET_WIDTH as f32 / TARGET_HEIGHT as f32,
                zfar: extent * 3.0 + 50.0,
                render_target: RenderTarget::Texture(AssetHandle::weak(target)),
                ..Camera::default()
            },
            view,
        ));
    }

    fn settle(&mut self, model: &AssetHandle<LearnedMotionModel>) {
        for _ in 0..200 {
            self.frame();
            let loaded = self
                .app
                .get_resource::<AssetStore<LearnedMotionModel>>()
                .is_some_and(|models| models.get(model).is_some());
            if loaded && render_assets_settled(&self.app) {
                return;
            }
        }
        panic!("the model and what the characters wear were never loaded and prepared");
    }

    fn assert_animated(&self, characters: &[Entity]) {
        let main = self.app.main().world();
        let render = self.app.render().world();
        for character in characters {
            let status = main.get_component_for_entity::<GpuSkeletonStatus>(*character);
            assert_eq!(
                status,
                Some(&GpuSkeletonStatus::Playing),
                "a benchmark of characters that do not play measures nothing"
            );
            let has_palette = main
                .get_component_for_entity::<RenderEntity>(*character)
                .and_then(|mirror| {
                    render.get_component_for_entity::<PaletteSkinnedInstances>(**mirror)
                })
                .is_some_and(|drawn| drawn.palette.is_some());
            assert!(
                has_palette,
                "a character with no palette is not animated on the GPU"
            );
        }
        let drawn = render
            .get_resource::<RenderDrawStats>()
            .is_some_and(|stats| stats.cameras.values().any(|view| view.draws > 0));
        assert!(drawn, "the camera draws the crowd");
    }

    fn frame(&mut self) {
        self.app.update();
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device polls");
    }
}

fn frames_of_a_crowd(c: &mut Criterion) {
    if Gpu::request_for_test().is_none() {
        return;
    }
    let mut group = c.benchmark_group(format!("gpu_crowd_{TRIANGLES}_triangles"));
    group
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(5));
    for count in SIZES {
        for searches in [Searches::None, Searches::EveryFrame] {
            let mut crowd = None;
            group.bench_function(BenchmarkId::new(searches.name(), count), |bencher| {
                let crowd = crowd.get_or_insert_with(|| Crowd::new(count, searches));
                bencher.iter(|| crowd.frame());
            });
        }
    }
    group.finish();
}

criterion_group!(benches, frames_of_a_crowd);
criterion_main!(benches);
