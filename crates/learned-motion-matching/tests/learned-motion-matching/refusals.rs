use concerto_foundation::assets::handle::AssetHandle;
use concerto_learned_motion_matching::LearnedMotionModel;
use concerto_mesh::Skeleton;

use crate::fixture::{trained, wrong_width_networks, ErrorLog, Stage, FEATURES, LATENT, POSE};

enum Refused {
    Decompressing,
    Loading { naming: &'static str },
}

struct Refusal {
    name: &'static str,
    model: fn(AssetHandle<Skeleton>) -> LearnedMotionModel,
    refused: Refused,
}

#[test]
fn a_model_that_cannot_play_is_refused() {
    let rows = [
        Refusal {
            name: "an untrained model",
            model: |_| LearnedMotionModel::default(),
            refused: Refused::Decompressing,
        },
        Refusal {
            name: "a decompressor of the wrong width",
            model: |skeleton| {
                LearnedMotionModel::default()
                    .with_trained(trained(skeleton, wrong_width_networks()))
            },
            refused: Refused::Loading {
                naming: "decompressor",
            },
        },
    ];
    for row in rows {
        let mut stage = Stage::new();
        let log = ErrorLog::start();

        let handle = stage.add((row.model)(stage.skeleton.clone()));

        let model = stage.model(&handle);
        match row.refused {
            Refused::Decompressing => {
                let model = model.unwrap_or_else(|| panic!("{}: did not load", row.name));
                let mut pose = [0.0; POSE];
                let decompressed = model.decompress(&[0.0; FEATURES], &[0.0; LATENT], &mut pose);
                assert!(decompressed.is_err(), "{}", row.name);
            }
            Refused::Loading { naming } => {
                assert!(model.is_none(), "{}: loaded", row.name);
                let errors = log.errors();
                assert!(
                    errors.iter().any(|error| error.contains(naming)),
                    "{}: {errors:?}",
                    row.name
                );
            }
        }
    }
}
