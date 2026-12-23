use std::time::Duration;

use concerto_asset_format::Tagged;
use concerto_foundation::assets::{handle::AssetHandle, AssetId};
use concerto_lmm::{LearnedMotionMatchingNode, LearnedMotionModel, TrainingSettings};
use concerto_mesh::Skeleton;
use concerto_motion_matching::{
    FeatureChannelData, MotionDatabase, MotionMatchingTrajectory, TrajectorySample,
};
use concerto_reflect::ReflectedValue;
use glam::Vec3;

use crate::fixture::{
    nan_stepper_networks, networks, skeleton, stranger_skeleton, wrong_width_networks, ErrorLog,
    Stage, CHILD,
};

const FRAME: Duration = Duration::from_millis(50);
const FRAMES: usize = 4;
const MISSING: AssetId = AssetId::from_bytes([7; 16]);

enum Outcome {
    FailsToLoad { naming: &'static str },
    Rests { warned: bool },
    WaitsForItsStepper,
    Fails { naming: &'static [&'static str] },
    PlaysUnsearched,
    Restarts,
}

struct Refusal {
    name: &'static str,
    model: fn(&Stage) -> Option<LearnedMotionModel>,
    player: fn() -> Skeleton,
    samples: Option<usize>,
    outcome: Outcome,
}

fn fixture_model(stage: &Stage) -> Option<LearnedMotionModel> {
    Some(LearnedMotionModel::trained_from(stage.trained(networks())))
}

#[derive(Tagged)]
struct ModelBeforeNetworkAssets {
    database: AssetHandle<MotionDatabase>,
    training: TrainingSettings,
    trained: Option<Vec<u8>>,
}

fn model_before_network_assets(_: &Stage) -> Option<LearnedMotionModel> {
    let stored = bincode::serialize(&ModelBeforeNetworkAssets {
        database: AssetHandle::default(),
        training: TrainingSettings::default(),
        trained: Some(vec![1]),
    })
    .unwrap();
    Some(bincode::deserialize(&stored).unwrap())
}

fn unregistered_channel(stage: &Stage) -> Option<LearnedMotionModel> {
    let mut trained = stage.trained(networks());
    trained.channels[0] = FeatureChannelData::Stored {
        type_name: "NoSuchChannel".to_owned(),
        value: ReflectedValue::Struct(Vec::new()),
    };
    Some(LearnedMotionModel::trained_from(trained))
}

#[test]
fn a_model_that_cannot_play_is_refused_and_a_node_recovers_from_one_that_breaks() {
    let rows = [
        Refusal {
            name: "no model",
            model: |_| None,
            player: skeleton,
            samples: None,
            outcome: Outcome::Rests { warned: false },
        },
        Refusal {
            name: "an untrained model",
            model: |_| Some(LearnedMotionModel::default()),
            player: skeleton,
            samples: None,
            outcome: Outcome::Rests { warned: true },
        },
        Refusal {
            name: "a model from before its networks were assets",
            model: model_before_network_assets,
            player: skeleton,
            samples: None,
            outcome: Outcome::Rests { warned: true },
        },
        Refusal {
            name: "a feature channel that is not registered",
            model: unregistered_channel,
            player: skeleton,
            samples: None,
            outcome: Outcome::FailsToLoad {
                naming: "NoSuchChannel",
            },
        },
        Refusal {
            name: "a model whose stepper is missing",
            model: |stage| {
                let mut trained = stage.trained(networks());
                trained.networks.stepper = AssetHandle::weak(MISSING);
                Some(LearnedMotionModel::trained_from(trained))
            },
            player: skeleton,
            samples: None,
            outcome: Outcome::WaitsForItsStepper,
        },
        Refusal {
            name: "a decompressor of the wrong width",
            model: |stage| {
                Some(LearnedMotionModel::trained_from(
                    stage.trained(wrong_width_networks()),
                ))
            },
            player: skeleton,
            samples: None,
            outcome: Outcome::Fails {
                naming: &["decompressor", "35"],
            },
        },
        Refusal {
            name: "a model whose bones are not the player's",
            model: fixture_model,
            player: stranger_skeleton,
            samples: None,
            outcome: Outcome::Fails {
                naming: &["no bone"],
            },
        },
        Refusal {
            name: "a trajectory with too few samples",
            model: fixture_model,
            player: skeleton,
            samples: Some(2),
            outcome: Outcome::PlaysUnsearched,
        },
        Refusal {
            name: "a stepper that returns a NaN",
            model: |stage| {
                Some(LearnedMotionModel::trained_from(
                    stage.trained(nan_stepper_networks()),
                ))
            },
            player: skeleton,
            samples: None,
            outcome: Outcome::Restarts,
        },
    ];
    for row in rows {
        let name = row.name;
        let mut stage = Stage::new();
        let log = ErrorLog::start();

        let handle = match (row.model)(&stage) {
            Some(model) => stage.add(model),
            None => AssetHandle::default(),
        };
        if let Outcome::FailsToLoad { naming } = row.outcome {
            assert!(stage.model(&handle).is_none(), "{name}: loaded");
            let errors = log.errors();
            assert!(
                errors.iter().any(|error| error.contains(naming)),
                "{name}: {errors:?}"
            );
            continue;
        }
        let player = stage.add_skeleton((row.player)());
        let character = stage.play(LearnedMotionMatchingNode::new(handle.clone()), player);
        if let Some(samples) = row.samples {
            stage.publish(
                &character,
                MotionMatchingTrajectory {
                    samples: vec![TrajectorySample::default(); samples],
                    ..Default::default()
                },
            );
        }
        for _ in 0..FRAMES {
            stage.advance(FRAME);
        }

        let initialised = stage.state(&character, |state| state.playing().is_some());
        let failed = stage.state(&character, |state| state.has_failed());
        let searched = stage.state(&character, |state| {
            state
                .playing()
                .is_some_and(|playing| playing.last_projection().is_some())
        });
        let child = stage.bone(&character, CHILD).translation;
        let motion = stage.root_motion(&character);
        let rest = Vec3::new(0.0, 1.0, 0.0);
        let start = Vec3::new(0.25, 1.0, 0.0);
        match row.outcome {
            Outcome::FailsToLoad { .. } => unreachable!(),
            Outcome::Rests { warned } => {
                assert!(!initialised && !failed, "{name}");
                assert_eq!(child, rest, "{name}: the node holds the rest pose");
                assert_eq!(motion.translation, Vec3::ZERO, "{name}");
                let warnings = log.warnings();
                assert_eq!(
                    warnings.len(),
                    usize::from(warned),
                    "{name}: one warning for an untrained model and none for a missing one: {warnings:?}"
                );
            }
            Outcome::WaitsForItsStepper => {
                assert!(!initialised && !failed, "{name}");
                assert_eq!(child, rest, "{name}: the node holds the rest pose");
                assert_eq!(log.warnings().len(), 0, "{name}: {:?}", log.warnings());
                stage.put_network(&AssetHandle::weak(MISSING), networks().stepper);
                stage.advance(FRAME);
                stage.advance(FRAME);
                assert!(
                    stage.state(&character, |state| state.playing().is_some()),
                    "{name}: it plays once the network is there"
                );
            }
            Outcome::Fails { naming } => {
                assert!(failed && !initialised, "{name}");
                assert_eq!(child, rest, "{name}: the node holds the rest pose");
                assert_eq!(motion.translation, Vec3::ZERO, "{name}");
                let errors = log.errors();
                assert_eq!(errors.len(), 1, "{name}: {errors:?}");
                for named in naming {
                    assert!(errors[0].contains(named), "{name}: {errors:?}");
                }
            }
            Outcome::PlaysUnsearched => {
                assert!(initialised && !failed, "{name}");
                assert!(!searched, "{name}: the search is skipped");
                assert!(child.x > start.x + 0.01, "{name}: it plays on: {child:?}");
            }
            Outcome::Restarts => {
                assert!(initialised && !failed, "{name}");
                assert!(
                    child.distance(start) < 1e-4,
                    "{name}: the node shows the model's start again: {child:?}"
                );
                assert_eq!(motion.translation, Vec3::ZERO, "{name}");
                assert_eq!(
                    log.warnings().len(),
                    FRAMES,
                    "{name}: one warning for each restart: {:?}",
                    log.warnings()
                );
            }
        }
    }
}
