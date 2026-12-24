//! GPU skeletons: characters that play a learned motion model with no animation graph and no bone
//! entities.

mod input;
mod plugin;
mod skeleton;
mod status;

pub use plugin::GpuSkeletonPlugin;
pub use skeleton::{GpuMeshPart, GpuSkeleton};
pub use status::GpuSkeletonStatus;
