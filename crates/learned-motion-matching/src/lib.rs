//! Learned motion matching: networks trained from a motion database that play its motion without it.

mod decompressed;
/// The model asset: its definition, its trained part and the networks built from it at load.
pub mod model;
/// The wrapper around one `tract` plan that runs a network on one input vector.
pub mod network;
/// The animation node that plays a trained model.
pub mod node;
/// The plugin that registers learned motion matching.
pub mod plugin;
/// The per-player state of the learned motion matching node.
pub mod state;

pub use model::{
    ErrorStats, LearnedMotionModel, OnnxNetworks, StartState, TrainedModel, TrainedSource,
    TrainingReport, TrainingSettings,
};
pub use network::Network;
pub use node::LearnedMotionMatchingNode;
pub use plugin::LearnedMotionMatchingPlugin;
pub use state::{LastProjection, LearnedMotionMatchingState};
