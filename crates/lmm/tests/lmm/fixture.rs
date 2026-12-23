use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};
use std::thread::ThreadId;
use std::time::Duration;

use concerto_animation::{
    clip::{AnimationChanelOutput, AnimationChannel, AnimationClip},
    graph::AnimationGraph,
    player::{AnimationHandleComponent, AnimationPlayer},
    plugin::AnimationPlugin,
    pose::RootMotion,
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
    assets::{
        asset_server::AssetServer,
        asset_store::AssetStore,
        content::{decode_content_asset, save_content_asset_into},
        derived::DerivedInputs,
        handle::AssetHandle,
        registry::AssetRegistry,
        Asset, AssetId, ContentAssetRoot, LoadableAsset,
    },
    time::Time,
    transform::Transform,
};
use concerto_lmm::{
    LearnedMotionMatchingNode, LearnedMotionMatchingPlugin, LearnedMotionMatchingState,
    LearnedMotionModel, ModelNetworks, Normalisation, Playing, StartState,
};
use concerto_mesh::{skeleton::SkeletonComponent, JointPose, Skeleton};
use concerto_motion_matching::{
    BonePositions, FeatureChannelData, JointAxis, MotionDatabase, MotionEntry,
    MotionMatchingTrajectory, SimulationBoneSettings, SimulationFacing, TimeRange,
    TrajectoryPositions, TrajectorySettings,
};
use concerto_name::Name;
use concerto_neural::Network;
use glam::{Mat4, Quat, Vec3};
use tempfile::TempDir;
use uuid::Uuid;

pub const LATENT: usize = 2;

pub const CHILD: usize = 1;

pub fn skeleton() -> Skeleton {
    skeleton_of([Uuid::from_u128(1), Uuid::from_u128(2)])
}

pub fn stranger_skeleton() -> Skeleton {
    skeleton_of([Uuid::from_u128(11), Uuid::from_u128(12)])
}

fn skeleton_of(bone_ids: [Uuid; 2]) -> Skeleton {
    Skeleton::new(
        vec![Mat4::IDENTITY; 2],
        vec![None, Some(0)],
        vec!["Root".into(), "Child".into()],
        vec![
            JointPose::IDENTITY,
            JointPose {
                translation: Vec3::new(0.0, 1.0, 0.0),
                ..JointPose::IDENTITY
            },
        ],
        bone_ids.to_vec(),
    )
    .unwrap()
}

pub fn channels(trajectory_weight: f32) -> Vec<FeatureChannelData> {
    vec![
        FeatureChannelData::live(TrajectoryPositions {
            samples: vec![0],
            weight: trajectory_weight,
        }),
        FeatureChannelData::live(BonePositions {
            bones: vec!["Child".into()],
            weight: 1.0,
        }),
    ]
}

pub const CLIP_SECONDS: f32 = 2.0;
pub const KEYS_PER_SECOND: f32 = 30.0;
pub const ROOT_TURN: f32 = 0.25;
pub const CHILD_TURN: f32 = 0.25;
pub const CHILD_LIFT: f32 = 0.05;

pub fn child_translation(seconds: f32) -> Vec3 {
    Vec3::new(0.0, 1.0 + CHILD_LIFT * seconds * seconds, 0.0)
}

pub fn child_rotation(seconds: f32) -> Quat {
    Quat::from_rotation_x(CHILD_TURN * seconds * seconds)
}

pub fn walk_clip() -> AnimationClip {
    let ends = vec![0.0, CLIP_SECONDS];
    let keys = (CLIP_SECONDS * KEYS_PER_SECOND) as usize;
    let times: Vec<f32> = (0..=keys).map(|key| key as f32 / KEYS_PER_SECOND).collect();
    let mut clip = AnimationClip::default();
    clip.add_channel(
        Uuid::from_u128(1),
        AnimationChannel::new(
            ends.clone(),
            AnimationChanelOutput::Translation(vec![Vec3::ZERO, Vec3::new(0.0, 0.0, -2.0)]),
        ),
    );
    clip.add_channel(
        Uuid::from_u128(1),
        AnimationChannel::new(
            ends,
            AnimationChanelOutput::Rotation(vec![
                Quat::IDENTITY,
                Quat::from_rotation_y(ROOT_TURN * CLIP_SECONDS),
            ]),
        ),
    );
    clip.add_channel(
        Uuid::from_u128(2),
        AnimationChannel::new(
            times.clone(),
            AnimationChanelOutput::Translation(
                times.iter().copied().map(child_translation).collect(),
            ),
        ),
    );
    clip.add_channel(
        Uuid::from_u128(2),
        AnimationChannel::new(
            times.clone(),
            AnimationChanelOutput::Rotation(times.iter().copied().map(child_rotation).collect()),
        ),
    );
    clip
}

pub struct OnnxFiles {
    pub decompressor: &'static [u8],
    pub stepper: &'static [u8],
    pub projector: &'static [u8],
}

pub fn networks() -> OnnxFiles {
    OnnxFiles {
        decompressor: include_bytes!("../fixtures/decompressor.onnx"),
        stepper: include_bytes!("../fixtures/stepper.onnx"),
        projector: include_bytes!("../fixtures/projector.onnx"),
    }
}

pub fn wrong_width_networks() -> OnnxFiles {
    OnnxFiles {
        decompressor: include_bytes!("../fixtures/decompressor_wrong_width.onnx"),
        ..networks()
    }
}

pub fn nan_stepper_networks() -> OnnxFiles {
    OnnxFiles {
        stepper: include_bytes!("../fixtures/stepper_nan.onnx"),
        ..networks()
    }
}

pub fn nan_projector_networks() -> OnnxFiles {
    OnnxFiles {
        projector: include_bytes!("../fixtures/projector_nan.onnx"),
        ..networks()
    }
}

pub fn narrow_networks() -> OnnxFiles {
    OnnxFiles {
        decompressor: include_bytes!("../fixtures/narrow_decompressor.onnx"),
        stepper: include_bytes!("../fixtures/narrow_stepper.onnx"),
        projector: include_bytes!("../fixtures/narrow_projector.onnx"),
    }
}

pub const SKELETON_ADDRESS: &str = "content/skeleton.gasset";
const CLIP_ADDRESS: &str = "content/walk.gasset";
pub const DATABASE_ADDRESS: &str = "content/locomotion.gasset";
pub const SHORT_DATABASE_ADDRESS: &str = "content/short.gasset";
pub const MODEL_ADDRESS: &str = "content/learned/locomotion.gasset";

pub struct Project {
    directory: TempDir,
    app: App,
    pub registry: AssetRegistry,
    pub skeleton: AssetId,
    pub clip: AssetId,
    pub database: AssetId,
}

impl Project {
    pub fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(directory.path().join("content")).unwrap();
        let mut app = App::new();
        app.register_plugin(AssetManagerPlugin)
            .register_type::<TrajectoryPositions>()
            .register_type::<BonePositions>();
        let mut project = Self {
            directory,
            app,
            registry: AssetRegistry::new(),
            skeleton: AssetId::nil(),
            clip: AssetId::nil(),
            database: AssetId::nil(),
        };
        project.skeleton = project.save(&skeleton(), SKELETON_ADDRESS);
        project.clip = project.save(&walk_clip(), CLIP_ADDRESS);
        project.save_database(1.0);
        project.save(
            &project.database(
                1.0,
                vec![TimeRange {
                    start: 0.0,
                    end: 0.5,
                }],
            ),
            SHORT_DATABASE_ADDRESS,
        );
        project
    }

    pub fn server(&self) -> AssetServer {
        let server = self.app.get_resource::<AssetServer>().unwrap().clone();
        server.publish_content_source(self.content_root(), self.registry.clone());
        server
    }

    pub fn types(&self) -> AppTypeRegistry {
        self.app.get_resource::<AppTypeRegistry>().unwrap().clone()
    }

    pub fn derived_database(&self) -> MotionDatabase {
        let root = self.content_root();
        let record = self.record(self.database);
        let mut database = decode_content_asset::<MotionDatabase>(&record).unwrap().1;
        database.load_channels(&self.types().read()).unwrap();
        let inputs = pollster::block_on(DerivedInputs::read(
            &root,
            &self.registry,
            &[self.skeleton, self.clip],
        ))
        .unwrap();
        database
            .derived_with(&inputs, None, &mut |_, _| {})
            .unwrap()
    }

    pub fn model_file(&self) -> PathBuf {
        self.root().join(MODEL_ADDRESS)
    }

    fn record(&self, id: AssetId) -> Vec<u8> {
        self.registry
            .get(id)
            .unwrap()
            .read_record(self.root())
            .unwrap()
    }

    pub fn root(&self) -> &Path {
        self.directory.path()
    }

    pub fn content_root(&self) -> ContentAssetRoot {
        ContentAssetRoot::Directory(self.root().to_path_buf())
    }

    pub fn save<A: Asset>(&mut self, value: &A, address: &str) -> AssetId {
        save_content_asset_into(value, self.directory.path(), address, &mut self.registry).unwrap()
    }

    fn database(&self, trajectory_weight: f32, ranges: Vec<TimeRange>) -> MotionDatabase {
        MotionDatabase {
            skeleton: AssetHandle::weak(self.skeleton),
            entries: vec![MotionEntry {
                clip: AssetHandle::weak(self.clip),
                ranges,
                mirrored: false,
            }],
            rate: 30.0,
            speed: 1.0,
            simulation: SimulationBoneSettings {
                position_joint: "Root".into(),
                facing_joint: "Root".into(),
                facing: SimulationFacing::Along(JointAxis::Z),
                position_window: 5,
                facing_window: 5,
            },
            channels: channels(trajectory_weight),
            ..Default::default()
        }
    }

    pub fn save_database(&mut self, trajectory_weight: f32) {
        self.database = self.save(
            &self.database(trajectory_weight, Vec::new()),
            DATABASE_ADDRESS,
        );
    }

    pub fn model(&self) -> LearnedMotionModel {
        decode_content_asset::<LearnedMotionModel>(&std::fs::read(self.model_file()).unwrap())
            .unwrap()
            .1
    }

    pub fn network_file(&self, network: &str) -> PathBuf {
        self.root()
            .join(format!("content/learned/locomotion.{network}.gasset"))
    }

    pub fn trained_files(&self) -> Vec<PathBuf> {
        ["decompressor", "stepper", "projector"]
            .map(|network| self.network_file(network))
            .into_iter()
            .chain([self.model_file()])
            .collect()
    }

    pub fn write_settings(&self, text: &str) -> PathBuf {
        let file = self.root().join("locomotion.toml");
        std::fs::write(&file, text).unwrap();
        file
    }
}

pub struct TrainingDirectory {
    path: PathBuf,
    pub manifest: serde_json::Value,
    values: Vec<f32>,
}

impl TrainingDirectory {
    pub fn read(path: PathBuf) -> Self {
        let manifest =
            serde_json::from_slice(&std::fs::read(path.join("manifest.json")).unwrap()).unwrap();
        let values = std::fs::read(path.join("dataset.bin"))
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        Self {
            path,
            manifest,
            values,
        }
    }

    pub fn row(&self, array: &str, frame: usize) -> &[f32] {
        let frames = self.manifest["frames"].as_u64().unwrap() as usize;
        let mut start = 0;
        for shape in self.manifest["arrays"].as_array().unwrap() {
            let width = shape["width"].as_u64().unwrap() as usize;
            if shape["name"] == array {
                return &self.values[start + frame * width..start + (frame + 1) * width];
            }
            start += frames * width;
        }
        panic!("the manifest lists no array named {array}");
    }

    pub fn write_trained(&self, networks: &OnnxFiles, latent: &[f32]) {
        let bytes: Vec<u8> = latent
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        std::fs::write(self.path.join("latent.bin"), bytes).unwrap();
        std::fs::write(self.path.join("decompressor.onnx"), networks.decompressor).unwrap();
        std::fs::write(self.path.join("stepper.onnx"), networks.stepper).unwrap();
        std::fs::write(self.path.join("projector.onnx"), networks.projector).unwrap();
    }
}

pub struct Character {
    entity: Entity,
    bones: Vec<Entity>,
}

pub struct Stage {
    app: App,
    server: AssetServer,
    pub skeleton: AssetHandle<Skeleton>,
}

impl Stage {
    pub fn new() -> Self {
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
        Self {
            app,
            server,
            skeleton,
        }
    }

    pub fn add(&mut self, model: LearnedMotionModel) -> AssetHandle<LearnedMotionModel> {
        let handle = self.server.add(model);
        self.update();
        handle
    }

    pub fn trained(&self, networks: OnnxFiles) -> LearnedMotionModel {
        let network = |onnx: &[u8]| self.server.add(Network::from_onnx(onnx.to_vec()).unwrap());
        LearnedMotionModel {
            networks: ModelNetworks {
                decompressor: network(networks.decompressor),
                stepper: network(networks.stepper),
                projector: network(networks.projector),
            },
            skeleton: self.skeleton.clone(),
            channels: channels(1.0),
            trajectory: TrajectorySettings::default(),
            rate: 60.0,
            normalisation: Normalisation {
                offset: vec![1.0, -1.0, 0.0, 0.0, 0.0],
                divisors: vec![2.0, 4.0, 1.0, 1.0, 1.0],
            },
            start: StartState {
                features: vec![0.0, 0.0, 0.0, 1.0, 0.0],
                latent: vec![0.25, 1.0],
            },
        }
    }

    fn update(&mut self) {
        let world = self.world();
        world.run_schedule(Update);
        world.run_schedule(LateUpdate);
    }

    pub fn add_skeleton(&mut self, skeleton: Skeleton) -> AssetHandle<Skeleton> {
        self.server.add(skeleton)
    }

    pub fn put<A: LoadableAsset>(&self, id: AssetId, asset: A) {
        self.server.insert_loaded(id, asset);
    }

    pub fn put_network(&self, network: &AssetHandle<Network>, onnx: &[u8]) {
        self.put(network.id(), Network::from_onnx(onnx.to_vec()).unwrap());
    }

    pub fn model(&self, handle: &AssetHandle<LearnedMotionModel>) -> Option<&LearnedMotionModel> {
        self.app
            .get_resource::<AssetStore<LearnedMotionModel>>()
            .unwrap()
            .get(handle)
    }

    fn world(&mut self) -> &mut World {
        self.app.main_mut().world_mut()
    }

    pub fn play(
        &mut self,
        node: LearnedMotionMatchingNode,
        skeleton: AssetHandle<Skeleton>,
    ) -> Character {
        let mut graph = AnimationGraph::from_node(node);
        {
            let registry = self.app.get_resource::<AppTypeRegistry>().unwrap().read();
            graph.make_live(&registry, Some(&self.server)).unwrap();
        }
        let world = self.world();
        let graph_handle = AssetHandle::<AnimationGraph>::weak(AssetId::new());
        world
            .get_resource_mut::<AssetStore<AnimationGraph>>()
            .unwrap()
            .insert(graph_handle.id(), graph);
        let bones: Vec<Entity> = (0..2).map(|_| world.spawn(Transform::IDENTITY)).collect();
        world.insert(AnimationRootBone::default(), bones[0]);
        let entity = world.spawn((
            AnimationPlayer::new(2),
            AnimationHandleComponent::new(graph_handle),
            SkeletonComponent::new(
                skeleton,
                bones.iter().copied().map(SceneEntityRef::Entity).collect(),
                None,
            ),
        ));
        let character = Character { entity, bones };
        self.advance(Duration::ZERO);
        self.advance(Duration::ZERO);
        character
    }

    pub fn advance(&mut self, delta: Duration) {
        let time = self.world().get_resource_mut::<Time>().unwrap();
        time.set_frame_delta(Some(delta));
        time.update();
        self.update();
    }

    fn player(&mut self, character: &Character) -> &mut AnimationPlayer {
        self.world()
            .get_component_for_entity_mut::<AnimationPlayer>(character.entity)
            .unwrap()
    }

    pub fn publish(&mut self, character: &Character, trajectory: MotionMatchingTrajectory) {
        self.player(character)
            .set_param(MotionMatchingTrajectory::key(), trajectory);
    }

    pub fn set_float(&mut self, character: &Character, key: Name, value: f32) {
        self.player(character).set_float_param(key, value);
    }

    pub fn bone(&mut self, character: &Character, bone: usize) -> Transform {
        self.world()
            .get_component_for_entity::<Transform>(character.bones[bone])
            .unwrap()
            .clone()
    }

    pub fn root_motion(&mut self, character: &Character) -> RootMotion {
        self.world()
            .get_component_for_entity::<AnimationRootBone>(character.bones[0])
            .unwrap()
            .root_motion
    }

    pub fn state<R>(
        &mut self,
        character: &Character,
        mut read: impl FnMut(&LearnedMotionMatchingState) -> R,
    ) -> R {
        let world = self.world();
        let graphs = world.get_resource::<AssetStore<AnimationGraph>>().unwrap();
        let mut result = None;
        world
            .get_component_for_entity::<AnimationPlayer>(character.entity)
            .unwrap()
            .for_each_state::<LearnedMotionMatchingNode>(graphs, |_, state, _| {
                result = Some(read(state));
            });
        result.expect("the player plays a learned motion matching node")
    }
}

impl Stage {
    pub fn playing<R>(&mut self, character: &Character, read: impl Fn(&Playing) -> R) -> R {
        self.state(character, |state| {
            read(state.playing().expect("the node plays"))
        })
    }
}

struct Record {
    thread: ThreadId,
    level: log::Level,
    message: String,
}

static RECORDS: Mutex<Vec<Record>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        RECORDS.lock().unwrap().push(Record {
            thread: std::thread::current().id(),
            level: record.level(),
            message: record.args().to_string(),
        });
    }

    fn flush(&self) {}
}

pub struct ErrorLog {
    from: usize,
}

impl ErrorLog {
    pub fn start() -> Self {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            log::set_logger(&Capture).unwrap();
            log::set_max_level(log::LevelFilter::Warn);
        });
        Self {
            from: RECORDS.lock().unwrap().len(),
        }
    }

    pub fn errors(&self) -> Vec<String> {
        self.at(log::Level::Error)
    }

    pub fn warnings(&self) -> Vec<String> {
        self.at(log::Level::Warn)
    }

    fn at(&self, level: log::Level) -> Vec<String> {
        let me = std::thread::current().id();
        RECORDS.lock().unwrap()[self.from..]
            .iter()
            .filter(|record| record.thread == me && record.level == level)
            .map(|record| record.message.clone())
            .collect()
    }
}
