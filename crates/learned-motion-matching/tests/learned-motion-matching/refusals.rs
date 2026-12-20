use std::time::Duration;

use concerto_foundation::assets::handle::AssetHandle;
use concerto_learned_motion_matching::{LearnedMotionMatchingNode, LearnedMotionModel};
use concerto_mesh::Skeleton;
use concerto_motion_matching::{MotionMatchingTrajectory, TrajectorySample};
use glam::Vec3;

use crate::fixture::{
    nan_stepper_networks, networks, skeleton, stranger_skeleton, trained, wrong_width_networks,
    ErrorLog, Stage, CHILD, FEATURES, LATENT, POSE,
};

const FRAME: Duration = Duration::from_millis(50);
const FRAMES: usize = 4;

enum Outcome {
    FailsToLoad { naming: &'static str },
    Rests { warned: bool, decompresses: bool },
    Fails,
    PlaysUnsearched,
    Restarts,
}

struct Refusal {
    name: &'static str,
    model: fn(AssetHandle<Skeleton>) -> Option<LearnedMotionModel>,
    player: fn() -> Skeleton,
    samples: Option<usize>,
    outcome: Outcome,
}

fn fixture_model(skeleton: AssetHandle<Skeleton>) -> Option<LearnedMotionModel> {
    Some(LearnedMotionModel::default().with_trained(trained(skeleton, networks())))
}

#[test]
fn a_model_that_cannot_play_is_refused_and_a_node_recovers_from_one_that_breaks() {
    let rows = [
        Refusal {
            name: "no model",
            model: |_| None,
            player: skeleton,
            samples: None,
            outcome: Outcome::Rests {
                warned: false,
                decompresses: false,
            },
        },
        Refusal {
            name: "an untrained model",
            model: |_| Some(LearnedMotionModel::default()),
            player: skeleton,
            samples: None,
            outcome: Outcome::Rests {
                warned: true,
                decompresses: true,
            },
        },
        Refusal {
            name: "a decompressor of the wrong width",
            model: |skeleton| {
                Some(
                    LearnedMotionModel::default()
                        .with_trained(trained(skeleton, wrong_width_networks())),
                )
            },
            player: skeleton,
            samples: None,
            outcome: Outcome::FailsToLoad {
                naming: "decompressor",
            },
        },
        Refusal {
            name: "a model whose bones are not the player's",
            model: fixture_model,
            player: stranger_skeleton,
            samples: None,
            outcome: Outcome::Fails,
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
            model: |skeleton| {
                Some(
                    LearnedMotionModel::default()
                        .with_trained(trained(skeleton, nan_stepper_networks())),
                )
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

        let handle = match (row.model)(stage.skeleton.clone()) {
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

        let initialised = stage.state(&character, |state| state.is_initialised());
        let failed = stage.state(&character, |state| state.has_failed());
        let searched = stage.state(&character, |state| state.last_projection().is_some());
        let child = stage.bone(&character, CHILD).translation;
        let motion = stage.root_motion(&character);
        let rest = Vec3::new(0.0, 1.0, 0.0);
        let start = Vec3::new(0.25, 1.0, 0.0);
        match row.outcome {
            Outcome::FailsToLoad { .. } => unreachable!(),
            Outcome::Rests {
                warned,
                decompresses,
            } => {
                assert!(!initialised && !failed, "{name}");
                assert_eq!(child, rest, "{name}: the node holds the rest pose");
                assert_eq!(motion.translation, Vec3::ZERO, "{name}");
                let warnings = log.warnings();
                assert_eq!(
                    warnings.len(),
                    usize::from(warned),
                    "{name}: one warning for an untrained model and none for a missing one: {warnings:?}"
                );
                if decompresses {
                    let model = stage.model(&handle);
                    let model = model.unwrap_or_else(|| panic!("{name}: did not load"));
                    let mut pose = [0.0; POSE];
                    let decompressed =
                        model.decompress(&[0.0; FEATURES], &[0.0; LATENT], &mut pose);
                    assert!(decompressed.is_err(), "{name}");
                }
            }
            Outcome::Fails => {
                assert!(failed && !initialised, "{name}");
                assert_eq!(child, rest, "{name}: the node holds the rest pose");
                assert_eq!(motion.translation, Vec3::ZERO, "{name}");
                assert_eq!(log.errors().len(), 1, "{name}: {:?}", log.errors());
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
