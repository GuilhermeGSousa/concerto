//! Neural networks as assets: a [`Network`] is loaded from a content file and run on the CPU.
//!
//! A network whose file is a chain of fully connected layers also gives them as plain arrays, a
//! [`DenseNetwork`], for code that runs the network itself.

mod dense;
mod network;
mod plugin;

pub use dense::{Activation, DenseLayer, DenseNetwork, NotDense};
pub use network::Network;
pub use plugin::NeuralPlugin;
