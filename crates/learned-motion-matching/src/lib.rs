//! Learned motion matching: networks trained from a motion database that play its motion without it.

/// The model asset: its definition, its trained part and the networks built from it at load.
pub mod model;
/// The wrapper around one `tract` plan that runs a network on one input vector.
pub mod network;

pub use model::{
    ErrorStats, LearnedMotionModel, OnnxNetworks, StartState, TrainedModel, TrainedSource,
    TrainingReport, TrainingSettings,
};
pub use network::Network;
