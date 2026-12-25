//! Neural networks as assets: a [`Network`] is loaded from a content file and run on the CPU.

mod network;
mod plugin;

pub use network::Network;
pub use plugin::NeuralPlugin;
