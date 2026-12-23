//! Learned motion matching: networks trained from a motion database that play its motion without it.

mod decompressed;
/// The definition a model is trained from and the result of its training, which its file keeps
/// apart from what a game loads; native only.
#[cfg(not(target_arch = "wasm32"))]
pub mod definition;
/// The training key of a model, and whether it still plays what a training would produce; native only, since it reads the project's files.
#[cfg(not(target_arch = "wasm32"))]
pub mod key;
/// The model asset: what a trained model plays.
pub mod model;
/// The animation node that plays a trained model.
pub mod node;
/// The plugin that registers learned motion matching.
pub mod plugin;
/// The per-player state of the learned motion matching node.
pub mod state;
/// The export of a model's training data and the import of the networks trained from it; native
/// only, since both read and write the project's files.
#[cfg(not(target_arch = "wasm32"))]
pub mod training;

#[cfg(not(target_arch = "wasm32"))]
pub use definition::{
    ErrorStats, ModelTraining, NetworkHashes, TrainingReport, TrainingResult, TrainingSettings,
};
#[cfg(not(target_arch = "wasm32"))]
pub use key::{Freshness, PlayedFiles, TRAINING_VERSION};
pub use model::{LearnedMotionModel, ModelNetworks, Normalisation, StartState, TrainedModel};
pub use node::LearnedMotionMatchingNode;
pub use plugin::LearnedMotionMatchingPlugin;
pub use state::{LastProjection, LearnedMotionMatchingState, Playing};
