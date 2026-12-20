//! Learned motion matching: networks trained from a motion database that play its motion without it.

/// The wrapper around one `tract` plan that runs a network on one input vector.
pub mod network;

pub use network::Network;
