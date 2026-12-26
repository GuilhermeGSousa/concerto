//! GPU skeletons: characters that play a learned motion model with no animation graph and no bone
//! entities.

mod crowd;
mod extract;
mod input;
mod model;
mod passes;
mod plugin;
mod skeleton;
mod status;

pub use plugin::GpuSkeletonPlugin;
pub use skeleton::{GpuMeshPart, GpuSkeleton};
pub use status::GpuSkeletonStatus;
