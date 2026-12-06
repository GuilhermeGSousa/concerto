use concerto_asset_format::Tagged;
use std::fmt;

use concerto_animation::{clip::AnimationClip, heading_across};
use concerto_foundation::assets::handle::AssetHandle;
use concerto_mesh::JointName;
use concerto_reflect::Reflect;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// A span of a clip in seconds, from `start` to `end`.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Tagged)]
pub struct TimeRange {
    /// The start, in seconds from the clip's start.
    pub start: f32,
    /// The end, in seconds from the clip's start.
    pub end: f32,
}

/// One clip of a motion database, the parts of it to bake, and whether it plays mirrored.
///
/// Each range bakes one span of frames, in order, and no range means the
/// whole clip. Ranges may overlap; each is checked on its own.
#[derive(Reflect, Clone, Debug, Default, PartialEq, Tagged)]
pub struct MotionEntry {
    /// The clip to bake.
    pub clip: AssetHandle<AnimationClip>,
    /// The spans of the clip to bake; the whole clip when empty.
    pub ranges: Vec<TimeRange>,
    /// Whether the entry is baked mirrored across the database's mirror plane.
    pub mirrored: bool,
}

/// The definition entry a baked span came from, and which of its ranges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpanSource {
    /// The index of the entry in [`MotionDatabase::entries`](crate::MotionDatabase::entries).
    pub entry: usize,
    /// The index of the range in [`MotionEntry::ranges`]; `None` for a whole clip.
    pub range: Option<usize>,
}

impl fmt::Display for SpanSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.range {
            Some(range) => write!(f, "entry {}, range {range}", self.entry),
            None => write!(f, "entry {}", self.entry),
        }
    }
}

/// A signed axis of a joint's local space.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Tagged)]
pub enum JointAxis {
    /// The joint's +X axis.
    X,
    /// The joint's -X axis.
    NegX,
    /// The joint's +Y axis.
    #[default]
    Y,
    /// The joint's -Y axis.
    NegY,
    /// The joint's +Z axis.
    Z,
    /// The joint's -Z axis.
    NegZ,
}

impl JointAxis {
    /// The unit vector along this axis.
    pub fn vector(self) -> Vec3 {
        match self {
            JointAxis::X => Vec3::X,
            JointAxis::NegX => Vec3::NEG_X,
            JointAxis::Y => Vec3::Y,
            JointAxis::NegY => Vec3::NEG_Y,
            JointAxis::Z => Vec3::Z,
            JointAxis::NegZ => Vec3::NEG_Z,
        }
    }
}

/// The horizontal model-space axis normal to the plane that mirrored entries are mirrored across.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Tagged)]
pub enum MirrorAxis {
    /// The plane `x = 0`.
    #[default]
    X,
    /// The plane `z = 0`.
    Z,
}

impl MirrorAxis {
    /// The unit normal of the mirror plane.
    pub fn normal(self) -> Vec3 {
        match self {
            MirrorAxis::X => Vec3::X,
            MirrorAxis::Z => Vec3::Z,
        }
    }
}

/// How the simulation bone takes its facing from the facing joint.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Eq, Tagged)]
pub enum SimulationFacing {
    /// This axis of the facing joint's model-space rotation, flattened onto the ground.
    Along(JointAxis),
    /// [`heading_across`] of the facing joint's model-space rotation relative to its rest.
    ///
    /// It holds the heading of a body that lies on its back, its front or its side, for a
    /// skeleton whose rest faces `+Z` with `+X` across the hips.
    AcrossHips,
}

impl Default for SimulationFacing {
    fn default() -> Self {
        Self::Along(JointAxis::Y)
    }
}

impl SimulationFacing {
    pub(crate) fn direction(self, rotation: Quat, rest: Quat) -> Vec3 {
        match self {
            Self::Along(axis) => (rotation * axis.vector()).with_y(0.0),
            Self::AcrossHips => heading_across(rotation * rest.inverse()) * Vec3::Z,
        }
    }
}

/// Which joints place and orient the simulation bone, and how much to smooth it.
#[derive(Reflect, Clone, Debug, PartialEq, Tagged)]
pub struct SimulationBoneSettings {
    /// The joint whose model-space position, projected onto the ground and smoothed, places the
    /// simulation bone.
    pub position_joint: JointName,
    /// The joint whose facing, flattened onto the ground and smoothed, turns the simulation bone.
    pub facing_joint: JointName,
    /// How the character's facing is read from `facing_joint`.
    #[tagged(default)]
    pub facing: SimulationFacing,
    /// The width, in frames, of the filter that smooths the position; 1 for no smoothing, or odd
    /// and greater than 3.
    pub position_window: usize,
    /// The width, in frames, of the filter that smooths the facing; 1 for no smoothing, or odd and
    /// greater than 3.
    pub facing_window: usize,
}

impl Default for SimulationBoneSettings {
    fn default() -> Self {
        Self {
            position_joint: "Spine2".into(),
            facing_joint: "Hips".into(),
            facing: SimulationFacing::default(),
            position_window: 31,
            facing_window: 61,
        }
    }
}

/// How the trajectory a channel sees is sampled.
///
/// It has `sample_count` points, `sample_dt` seconds apart, starting one step
/// ahead of the current frame.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Tagged)]
pub struct TrajectorySettings {
    /// The time between samples, in seconds.
    pub sample_dt: f32,
    /// The number of samples.
    pub sample_count: usize,
}

impl TrajectorySettings {
    /// How many frames ahead sample `sample` sits at `rate`, rounded to a whole frame.
    pub fn frame_offset(&self, sample: usize, rate: f32) -> usize {
        (self.sample_dt * (sample + 1) as f32 * rate).round() as usize
    }
}

impl Default for TrajectorySettings {
    fn default() -> Self {
        Self {
            sample_dt: 1.0 / 3.0,
            sample_count: 3,
        }
    }
}
