//! Learned motion matching: networks trained from a motion database that play its motion without it.

mod decompressed;
/// The model asset: what a training wrote and a node plays.
pub mod model;
/// The animation node that plays a model.
pub mod node;
/// The plugin that registers learned motion matching.
pub mod plugin;
/// The per-player state of the learned motion matching node.
pub mod state;
/// The export of a model's training data and the import of the networks trained from it; native
/// only, since both read and write the project's files.
#[cfg(not(target_arch = "wasm32"))]
pub mod training;

pub use model::{LearnedMotionModel, ModelNetworks, Normalisation, StartState};
pub use node::LearnedMotionMatchingNode;
pub use plugin::LearnedMotionMatchingPlugin;
pub use state::{LastProjection, LearnedMotionMatchingState, Playing};
