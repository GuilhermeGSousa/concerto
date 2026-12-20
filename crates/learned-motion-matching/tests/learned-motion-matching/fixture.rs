use std::sync::{Mutex, Once};
use std::thread::ThreadId;

use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin},
    App,
};
use concerto_foundation::assets::{
    asset_server::AssetServer, asset_store::AssetStore, handle::AssetHandle, AssetId,
};
use concerto_learned_motion_matching::{
    ErrorStats, LearnedMotionModel, OnnxNetworks, StartState, TrainedModel, TrainedSource,
    TrainingReport,
};
use concerto_mesh::{JointPose, Skeleton};
use concerto_motion_matching::{
    BonePositions, FeatureChannelData, TrajectoryPositions, TrajectorySettings,
};
use glam::{Mat4, Vec3};
use uuid::Uuid;

pub const FEATURES: usize = 5;
pub const LATENT: usize = 2;
pub const POSE: usize = 36;

pub fn skeleton() -> Skeleton {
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
        vec![Uuid::from_u128(1), Uuid::from_u128(2)],
    )
    .unwrap()
}

pub fn networks() -> OnnxNetworks {
    OnnxNetworks {
        decompressor: include_bytes!("../fixtures/decompressor.onnx").to_vec(),
        stepper: include_bytes!("../fixtures/stepper.onnx").to_vec(),
        projector: include_bytes!("../fixtures/projector.onnx").to_vec(),
    }
}

pub fn wrong_width_networks() -> OnnxNetworks {
    OnnxNetworks {
        decompressor: include_bytes!("../fixtures/decompressor_wrong_width.onnx").to_vec(),
        ..networks()
    }
}

pub fn trained(skeleton: AssetHandle<Skeleton>, networks: OnnxNetworks) -> TrainedModel {
    let source = TrainedSource {
        model: AssetId::nil(),
        key: 0,
        skeleton,
        channels: vec![
            FeatureChannelData::live(TrajectoryPositions {
                samples: vec![0],
                weight: 1.0,
            }),
            FeatureChannelData::live(BonePositions {
                bones: vec!["Child".into()],
                weight: 1.0,
            }),
        ],
        trajectory: TrajectorySettings::default(),
        rate: 60.0,
        offset: vec![1.0, -1.0, 0.0, 0.0, 0.0],
        divisors: vec![2.0, 4.0, 1.0, 1.0, 1.0],
    };
    let start = StartState {
        features: vec![0.0, 0.0, 0.0, 1.0, 0.0],
        latent: vec![0.25, 1.0],
    };
    let report = TrainingReport {
        frames: 2,
        pose_error: ErrorStats {
            mean: 0.004,
            p99: 0.019,
            max: 0.062,
        },
        worst_bone: "Child".into(),
        step_drift: ErrorStats {
            mean: 0.03,
            p99: 0.2,
            max: 0.41,
        },
        projection_error: ErrorStats {
            mean: 0.01,
            p99: 0.1,
            max: 0.22,
        },
    };
    TrainedModel::new(source, start, networks, report)
}

pub struct Stage {
    app: App,
    server: AssetServer,
    pub skeleton: AssetHandle<Skeleton>,
}

impl Stage {
    pub fn new() -> Self {
        let mut app = App::new();
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(TimePlugin)
            .register_plugin(AssetManagerPlugin);
        app.register_asset::<Skeleton>()
            .register_asset::<LearnedMotionModel>();
        app.finish_plugin_build();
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
        self.app.update();
        handle
    }

    pub fn model(&self, handle: &AssetHandle<LearnedMotionModel>) -> Option<&LearnedMotionModel> {
        self.app
            .get_resource::<AssetStore<LearnedMotionModel>>()
            .unwrap()
            .get(handle)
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
        let me = std::thread::current().id();
        RECORDS.lock().unwrap()[self.from..]
            .iter()
            .filter(|record| record.thread == me && record.level == log::Level::Error)
            .map(|record| record.message.clone())
            .collect()
    }
}
