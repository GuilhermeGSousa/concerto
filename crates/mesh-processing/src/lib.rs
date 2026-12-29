//! What an importer does to a raw mesh before it becomes a content asset.
//!
//! It runs when a source is imported, never in a game: it builds on native libraries that a web
//! build does not carry.

mod cleanup;
mod lods;
mod normals;
mod tangents;
mod topology;

pub use cleanup::{CleanupReport, DEFAULT_CREASE_ANGLE, InvalidCreaseAngle, MeshCleanup, MeshSize};
pub use lods::MeshLodsBuilder;
pub use topology::Topology;
