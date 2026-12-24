//! A character simulation that drives the physics body and predicts its trajectory, and the bake of motion databases.

/// Baking a motion database: laying out its frames, the simulation bone and the trajectory.
pub mod bake;
/// Feature channels: the groups of values a database stores per frame and matches against.
pub mod channel;
/// The motion database asset, its baked frames and the errors of a bake.
pub mod database;
/// The settings a motion database is defined by: its clips, simulation bone and trajectory.
pub mod definition;
/// How the visible character is reconciled with its physics capsule each frame.
pub mod displacement;
/// The built-in feature channels: bone positions and velocities, trajectory positions and
/// directions.
pub mod features;
/// The Savitzky-Golay filter the bake smooths the simulation bone with.
pub mod filter;
/// The motion matching animation node.
pub mod node;
/// The plugin that registers motion matching.
pub mod plugin;
/// Building the feature query a search matches against.
pub mod query;
/// When a motion matching node searches: its timer and the search a settled trajectory forces.
pub mod schedule;
/// Searching a database for the frame nearest a query.
pub mod search;
/// The character simulations, the motion they are asked for and the trajectory they predict.
pub mod simulation;
/// The hash of what a bake reads, which says whether a bake is stale, and the channel weights it
/// leaves out.
pub mod staleness;
/// The per-player state of the motion matching node.
pub mod state;
/// The systems that drive the capsule, publish its trajectory, place the character and move a
/// character that has no capsule.
pub mod systems;
#[cfg(test)]
mod test_support;

pub use channel::{
    BodyMotion, ChannelSource, DynCloneChannel, FeatureChannel, FeatureChannelData, FeatureShape,
    FrameContext, ReflectFeatureChannel,
};
pub use database::{BakeError, BakedDatabase, ClipTime, MotionDatabase};
pub use definition::{
    JointAxis, MirrorAxis, MotionEntry, SimulationBoneSettings, SimulationFacing, SpanSource,
    TimeRange, TrajectorySettings,
};
pub use displacement::{
    Adjustment, CharacterDisplacement, CharacterLink, Clamp, DataFactor, DataFactorNode,
    Synchronization,
};
pub use features::{
    reference_channels, BoneDirections, BonePositions, BoneVelocities, TrajectoryDirections,
    TrajectoryPositions,
};
pub use node::{MatchMode, MotionMatchingNode, MotionMatchingTrajectory};
pub use plugin::MotionMatchingPlugin;
pub use query::{FeatureQuery, PoseQuery, PoseSample};
pub use schedule::{SearchSchedule, SearchSettings};
pub use simulation::{
    CharacterSimulation, DesiredMotion, KinematicSimulation, PredictedTrajectory, TrajectorySample,
};
pub use state::{DrawnMatch, LastQuery, MotionMatchingState};
