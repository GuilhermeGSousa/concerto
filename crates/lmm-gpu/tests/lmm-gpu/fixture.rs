use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    App,
};
use concerto_ecs::Entity;
use concerto_foundation::assets::{asset_server::AssetServer, handle::AssetHandle};
use concerto_lmm::{LearnedMotionModel, ModelNetworks, Normalisation, StartState};
use concerto_lmm_gpu::{GpuSkeleton, GpuSkeletonPlugin, GpuSkeletonStatus};
use concerto_mesh::{JointPose, Mesh, Skeleton, Vertex};
use concerto_motion_matching::{
    BonePositions, FeatureChannelData, TrajectoryPositions, TrajectorySettings,
};
use concerto_neural::Network;
use concerto_render::assets::material::{AlphaMode, StandardMaterial};
use glam::{Mat4, Quat, Vec3};
use uuid::Uuid;

pub struct OnnxFiles {
    decompressor: &'static [u8],
    stepper: &'static [u8],
    projector: &'static [u8],
}

impl OnnxFiles {
    pub fn trained() -> Self {
        Self {
            decompressor: include_bytes!("../../../lmm/tests/fixtures/trained_decompressor.onnx"),
            stepper: include_bytes!("../../../lmm/tests/fixtures/trained_stepper.onnx"),
            projector: include_bytes!("../../../lmm/tests/fixtures/trained_projector.onnx"),
        }
    }

    pub fn with_a_tanh_stepper() -> Self {
        Self {
            stepper: include_bytes!("../../../lmm/tests/fixtures/tanh_stepper.onnx"),
            ..Self::trained()
        }
    }

    pub fn with_a_decompressor_of_the_wrong_width() -> Self {
        Self {
            decompressor: include_bytes!(
                "../../../lmm/tests/fixtures/decompressor_wrong_width.onnx"
            ),
            ..Self::trained()
        }
    }

    pub fn with_a_stepper_that_gives_no_number() -> Self {
        Self {
            stepper: include_bytes!("../../../lmm/tests/fixtures/stepper_nan.onnx"),
            ..Self::bare()
        }
    }

    pub fn with_a_projector_that_gives_no_number() -> Self {
        Self {
            projector: include_bytes!("../../../lmm/tests/fixtures/projector_nan.onnx"),
            ..Self::bare()
        }
    }

    fn bare() -> Self {
        Self {
            decompressor: include_bytes!("../../../lmm/tests/fixtures/decompressor.onnx"),
            stepper: include_bytes!("../../../lmm/tests/fixtures/stepper.onnx"),
            projector: include_bytes!("../../../lmm/tests/fixtures/projector.onnx"),
        }
    }
}

pub struct Assets {
    server: AssetServer,
}

impl Assets {
    pub fn of(app: &App) -> Self {
        Self {
            server: app.get_resource::<AssetServer>().unwrap().clone(),
        }
    }

    pub fn skeleton(&self, bones: u16) -> AssetHandle<Skeleton> {
        let rest: Vec<JointPose> = (0..bones)
            .map(|bone| JointPose {
                translation: if bone == 0 { Vec3::ZERO } else { Vec3::Y },
                rotation: Quat::from_rotation_z(0.25),
                scale: if bone == 1 {
                    Vec3::new(1.0, 1.25, 0.8)
                } else {
                    Vec3::ONE
                },
            })
            .collect();
        let mut bind = Mat4::IDENTITY;
        let skeleton = Skeleton::new(
            rest.iter()
                .map(|pose| {
                    bind *= pose.to_mat4();
                    bind.inverse()
                })
                .collect(),
            (0..bones).map(|bone| bone.checked_sub(1)).collect(),
            (0..bones)
                .map(|bone| match bone {
                    0 => "Root".into(),
                    1 => "Child".into(),
                    _ => format!("Bone{bone}").into(),
                })
                .collect(),
            rest,
            (0..bones)
                .map(|bone| Uuid::from_u128(u128::from(bone) + 1))
                .collect(),
        );
        self.server.add(skeleton.unwrap())
    }

    pub fn model(
        &self,
        files: OnnxFiles,
        skeleton: &AssetHandle<Skeleton>,
    ) -> AssetHandle<LearnedMotionModel> {
        let network = |onnx: &[u8]| self.server.add(Network::from_onnx(onnx.to_vec()).unwrap());
        self.server.add(LearnedMotionModel {
            networks: ModelNetworks {
                decompressor: network(files.decompressor),
                stepper: network(files.stepper),
                projector: network(files.projector),
            },
            skeleton: skeleton.clone(),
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
            normalisation: Normalisation {
                offset: vec![1.0, -1.0, 0.0, 0.0, 0.0],
                divisors: vec![2.0, 4.0, 1.0, 1.0, 1.0],
            },
            start: StartState {
                features: vec![0.3, -0.2, 0.1, 0.25, -0.15],
                latent: vec![0.2, 0.0],
            },
        })
    }

    pub fn mesh(&self, bone_indices: [u32; 4], bone_weights: [f32; 4]) -> AssetHandle<Mesh> {
        let corner = |x: f32, y: f32| Vertex {
            pos_coords: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            bone_indices,
            bone_weights,
            ..Vertex::default()
        };
        self.server.add(Mesh {
            vertices: vec![corner(0.0, 0.0), corner(1.0, 0.0), corner(0.0, 1.0)],
            indices: vec![0, 1, 2],
        })
    }

    pub fn material(&self, alpha_mode: AlphaMode) -> AssetHandle<StandardMaterial> {
        self.server
            .add(StandardMaterial::default().with_alpha_mode(alpha_mode))
    }
}

pub struct Stage {
    app: App,
}

impl Stage {
    pub fn new() -> Self {
        let mut app = App::new();
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(AssetManagerPlugin)
            .register_plugin(TimePlugin)
            .register_plugin(TransformPlugin)
            .register_plugin(GpuSkeletonPlugin);
        app.finish_plugin_build();
        Self { app }
    }

    pub fn assets(&self) -> Assets {
        Assets::of(&self.app)
    }

    pub fn spawn(&mut self, character: GpuSkeleton) -> Entity {
        self.app.main_mut().world_mut().spawn(character)
    }

    pub fn update(&mut self) {
        self.app.update();
    }

    pub fn set_status(&mut self, character: Entity, status: GpuSkeletonStatus) {
        *self
            .app
            .main_mut()
            .world_mut()
            .get_component_for_entity_mut::<GpuSkeletonStatus>(character)
            .unwrap() = status;
    }

    pub fn status(&self, character: Entity) -> GpuSkeletonStatus {
        self.app
            .main()
            .world()
            .get_component_for_entity::<GpuSkeletonStatus>(character)
            .unwrap()
            .clone()
    }
}
