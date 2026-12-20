#![allow(missing_docs, reason = "benchmark harness, not public API")]

use std::time::Duration;

use criterion::{criterion_group, criterion_main, Criterion};
use glam::{Mat4, Vec3};
use prost::Message;
use tract_onnx::pb::{
    tensor_proto::DataType,
    tensor_shape_proto::{dimension::Value as DimensionValue, Dimension},
    type_proto::{Tensor as TensorType, Value as TypeValue},
    GraphProto, ModelProto, NodeProto, OperatorSetIdProto, TensorProto, TensorShapeProto,
    TypeProto, ValueInfoProto,
};
use uuid::Uuid;

use concerto_animation::{
    graph::AnimationGraph,
    player::{AnimationHandleComponent, AnimationPlayer},
    plugin::AnimationPlugin,
    root::AnimationRootBone,
};
use concerto_app::{
    plugins::AssetManagerPlugin,
    schedule_groups::{LateUpdate, Update},
    App,
};
use concerto_ecs::{
    component::scene::SceneEntityRef,
    reflect::AppTypeRegistry,
    system::{executor::single_thread::SingleThreadedExecutor, schedule::Schedules},
    world::World,
    Entity,
};
use concerto_foundation::{
    assets::{asset_server::AssetServer, asset_store::AssetStore, handle::AssetHandle, AssetId},
    time::Time,
    transform::Transform,
};
use concerto_learned_motion_matching::{
    ErrorStats, LearnedMotionMatchingNode, LearnedMotionMatchingPlugin, LearnedMotionMatchingState,
    LearnedMotionModel, OnnxNetworks, StartState, TrainedModel, TrainedSource, TrainingReport,
};
use concerto_mesh::{skeleton::SkeletonComponent, JointPose, Skeleton};
use concerto_motion_matching::{
    reference_channels, MotionMatchingTrajectory, TrajectorySample, TrajectorySettings,
};

const BONES: usize = 65;
const FEATURES: usize = 27;
const LATENT: usize = 32;
const HIDDEN: usize = 512;
const DECOMPRESSOR_LAYERS: usize = 1;
const STEPPER_LAYERS: usize = 2;
const PROJECTOR_LAYERS: usize = 4;
const POSE: usize = 15 * BONES + 6;
const RATE: f32 = 60.0;
const FRAME: Duration = Duration::from_millis(16);
const OPSET: i64 = 17;
const IR_VERSION: i64 = 8;
const RATE_SCALE: f32 = 0.1;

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

    fn filled(width: usize, value: f32) -> Self {
        Self::vector(vec![value; width])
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

struct Layers {
    input: usize,
    hidden: usize,
    output: usize,
    output_scale: f32,
}

impl Layers {
    fn onnx(&self, noise: &mut Noise) -> Vec<u8> {
        let mut chain = OnnxChain::default();
        chain.append("Sub", vec![Constant::vector(noise.values(self.input, 0.1))]);
        chain.append("Div", vec![Constant::filled(self.input, 1.0)]);
        let mut widths = vec![self.input];
        widths.extend(std::iter::repeat_n(HIDDEN, self.hidden));
        widths.push(self.output);
        for (layer, pair) in widths.windows(2).enumerate() {
            let bound = (6.0 / pair[0] as f32).sqrt();
            let weights = Constant {
                dims: vec![pair[0] as i64, pair[1] as i64],
                values: noise.values(pair[0] * pair[1], bound),
            };
            chain.append("Gemm", vec![weights, Constant::filled(pair[1], 0.0)]);
            let last = layer + 2 == widths.len();
            chain.append(if last { "Tanh" } else { "Relu" }, Vec::new());
        }
        chain.append(
            "Mul",
            vec![Constant::filled(self.output, self.output_scale)],
        );
        chain.append("Add", vec![Constant::filled(self.output, 0.0)]);
        chain.encode(self.input, self.output)
    }
}

fn networks() -> OnnxNetworks {
    let mut noise = Noise::new(7);
    let state = FEATURES + LATENT;
    OnnxNetworks {
        decompressor: Layers {
            input: state,
            hidden: DECOMPRESSOR_LAYERS,
            output: POSE,
            output_scale: 1.0,
        }
        .onnx(&mut noise),
        stepper: Layers {
            input: state,
            hidden: STEPPER_LAYERS,
            output: state,
            output_scale: RATE_SCALE,
        }
        .onnx(&mut noise),
        projector: Layers {
            input: FEATURES,
            hidden: PROJECTOR_LAYERS,
            output: state,
            output_scale: 1.0,
        }
        .onnx(&mut noise),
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

fn skeleton() -> Skeleton {
    Skeleton::new(
        vec![Mat4::IDENTITY; BONES],
        (0..BONES)
            .map(|bone| bone.checked_sub(1).map(|parent| parent as u16))
            .collect(),
        (0..BONES).map(|bone| bone_name(bone).into()).collect(),
        vec![
            JointPose {
                translation: Vec3::new(0.0, 0.1, 0.0),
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

fn trained(skeleton: AssetHandle<Skeleton>) -> TrainedModel {
    let none = ErrorStats {
        mean: 0.0,
        p99: 0.0,
        max: 0.0,
    };
    TrainedModel::new(
        TrainedSource {
            model: AssetId::nil(),
            key: 0,
            skeleton,
            channels: reference_channels(),
            trajectory: TrajectorySettings::default(),
            rate: RATE,
            offset: vec![0.0; FEATURES],
            divisors: vec![1.0; FEATURES],
        },
        StartState {
            features: vec![0.0; FEATURES],
            latent: vec![0.0; LATENT],
        },
        networks(),
        TrainingReport {
            frames: 0,
            pose_error: none,
            worst_bone: "Hips".into(),
            step_drift: none,
            projection_error: none,
        },
    )
}

fn walking() -> MotionMatchingTrajectory {
    let velocity = Vec3::new(0.0, 0.0, -1.5);
    MotionMatchingTrajectory {
        samples: (1..=3)
            .map(|sample| TrajectorySample {
                position: velocity * sample as f32 / 3.0,
                velocity,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

struct Character {
    app: App,
    entity: Entity,
}

impl Character {
    fn new(search_period: f32) -> Self {
        let mut app = App::new();
        app.register_plugin(AssetManagerPlugin)
            .register_plugin(AnimationPlugin)
            .register_plugin(LearnedMotionMatchingPlugin);
        app.insert_resource(Time::new());
        let world = app.main_mut().world_mut();
        let schedules = world.remove_resource::<Schedules>().unwrap();
        let compiled = schedules.compile::<SingleThreadedExecutor>(world);
        world.insert_resource(compiled);
        let server = app.get_resource::<AssetServer>().unwrap().clone();
        let skeleton = server.add(skeleton());
        let model =
            server.add(LearnedMotionModel::default().with_trained(trained(skeleton.clone())));
        let node = LearnedMotionMatchingNode::new(model)
            .with_search_period(search_period)
            .with_same_state_tolerance(0.0);
        let mut graph = AnimationGraph::from_node(node);
        {
            let registry = app.get_resource::<AppTypeRegistry>().unwrap().read();
            graph.make_live(&registry, Some(&server)).unwrap();
        }
        let world = app.main_mut().world_mut();
        let graph_handle = AssetHandle::<AnimationGraph>::weak(AssetId::new());
        world
            .get_resource_mut::<AssetStore<AnimationGraph>>()
            .unwrap()
            .insert(graph_handle.id(), graph);
        let bones: Vec<Entity> = (0..BONES)
            .map(|_| world.spawn(Transform::IDENTITY))
            .collect();
        world.insert(AnimationRootBone::default(), bones[0]);
        let mut player = AnimationPlayer::new(BONES);
        player.set_param(MotionMatchingTrajectory::key(), walking());
        let entity = world.spawn((
            player,
            AnimationHandleComponent::new(graph_handle),
            SkeletonComponent::new(
                skeleton,
                bones.into_iter().map(SceneEntityRef::Entity).collect(),
                None,
            ),
        ));
        let mut character = Self { app, entity };
        for _ in 0..3 {
            character.update();
        }
        let playing = character.state(|state| state.is_initialised() && !state.has_failed());
        assert!(playing, "the node plays its model");
        character
    }

    fn state<R>(&mut self, mut read: impl FnMut(&LearnedMotionMatchingState) -> R) -> R {
        let entity = self.entity;
        let world = self.world();
        let graphs = world.get_resource::<AssetStore<AnimationGraph>>().unwrap();
        let mut result = None;
        world
            .get_component_for_entity::<AnimationPlayer>(entity)
            .unwrap()
            .for_each_state::<LearnedMotionMatchingNode>(graphs, |_, state, _| {
                result = Some(read(state));
            });
        result.expect("the player plays a learned motion matching node")
    }

    fn world(&mut self) -> &mut World {
        self.app.main_mut().world_mut()
    }

    fn update(&mut self) {
        let world = self.world();
        let time = world.get_resource_mut::<Time>().unwrap();
        time.set_frame_delta(Some(FRAME));
        time.update();
        world.run_schedule(Update);
        world.run_schedule(LateUpdate);
    }
}

fn one_character(c: &mut Criterion) {
    let mut group = c.benchmark_group("learned_motion_matching_one_character");
    let mut stepping = Character::new(f32::MAX);
    group.bench_function("step_and_decompress", |b| b.iter(|| stepping.update()));
    let mut searching = Character::new(0.0);
    group.bench_function("step_project_and_decompress", |b| {
        b.iter(|| searching.update())
    });
    group.finish();
}

criterion_group!(benches, one_character);
criterion_main!(benches);
