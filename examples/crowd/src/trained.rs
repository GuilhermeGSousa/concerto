use anyhow::Context;
use concerto::{
    foundation::assets::{asset_server::AssetServer, handle::AssetHandle},
    mesh::Skeleton,
};
use concerto_lmm::{LearnedMotionModel, ModelNetworks, Normalisation, StartState};
use concerto_motion_matching::{TrajectorySettings, reference_channels};
use concerto_neural::Network;
use serde::{Deserialize, Serialize};

pub struct TrainedFiles {
    pub decompressor: Vec<u8>,
    pub stepper: Vec<u8>,
    pub projector: Vec<u8>,
    pub numbers: String,
}

impl TrainedFiles {
    pub const DIRECTORY: &'static str = concat!(env!("CARGO_MANIFEST_DIR"), "/model");
    pub const DECOMPRESSOR: &'static str = "decompressor.onnx";
    pub const STEPPER: &'static str = "stepper.onnx";
    pub const PROJECTOR: &'static str = "projector.onnx";
    pub const NUMBERS: &'static str = "model.toml";

    #[cfg(trained)]
    pub fn embedded() -> Option<Self> {
        Some(Self {
            decompressor: include_bytes!("../model/decompressor.onnx").to_vec(),
            stepper: include_bytes!("../model/stepper.onnx").to_vec(),
            projector: include_bytes!("../model/projector.onnx").to_vec(),
            numbers: include_str!("../model/model.toml").to_owned(),
        })
    }

    #[cfg(not(trained))]
    pub fn embedded() -> Option<Self> {
        None
    }

    pub fn decoded(self) -> anyhow::Result<Trained> {
        let network = |bytes: Vec<u8>, file: &str| {
            Network::from_onnx(bytes).with_context(|| format!("{file} is not a network"))
        };
        Ok(Trained {
            decompressor: network(self.decompressor, Self::DECOMPRESSOR)?,
            stepper: network(self.stepper, Self::STEPPER)?,
            projector: network(self.projector, Self::PROJECTOR)?,
            numbers: toml::from_str(&self.numbers)
                .with_context(|| format!("{} does not hold a model's numbers", Self::NUMBERS))?,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct ModelNumbers {
    pub rate: f32,
    pub sample_dt: f32,
    pub sample_count: usize,
    pub offset: Vec<f32>,
    pub divisors: Vec<f32>,
    pub features: Vec<f32>,
    pub latent: Vec<f32>,
}

pub struct Trained {
    decompressor: Network,
    stepper: Network,
    projector: Network,
    numbers: ModelNumbers,
}

impl Trained {
    pub fn model(
        self,
        server: &AssetServer,
        skeleton: AssetHandle<Skeleton>,
    ) -> LearnedMotionModel {
        LearnedMotionModel {
            networks: ModelNetworks {
                decompressor: server.add(self.decompressor),
                stepper: server.add(self.stepper),
                projector: server.add(self.projector),
            },
            skeleton,
            channels: reference_channels(),
            trajectory: TrajectorySettings {
                sample_dt: self.numbers.sample_dt,
                sample_count: self.numbers.sample_count,
            },
            rate: self.numbers.rate,
            normalisation: Normalisation {
                offset: self.numbers.offset,
                divisors: self.numbers.divisors,
            },
            start: StartState {
                features: self.numbers.features,
                latent: self.numbers.latent,
            },
        }
    }
}
