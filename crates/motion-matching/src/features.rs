use concerto_mesh::{JointName, Skeleton};
use concerto_reflect::Reflect;
use glam::{Quat, Vec3};

use crate::{
    channel::{
        ChannelSource, FeatureChannel, FeatureChannelData, FeatureShape, FrameContext,
        ReflectFeatureChannel,
    },
    definition::{JointAxis, TrajectorySettings},
};

const BONE_RING: f32 = 0.05;
const VELOCITY_SCALE: f32 = 0.1;
const SAMPLE_RING: f32 = 0.12;
const DIRECTION_LENGTH: f32 = 0.3;

fn local_point(frame: &FrameContext, point: Vec3) -> Vec3 {
    frame.simulation.rotation.inverse() * (point - frame.simulation.translation)
}

fn local_vector(frame: &FrameContext, vector: Vec3) -> Vec3 {
    let rotation: Quat = frame.simulation.rotation;
    rotation.inverse() * vector
}

fn check_bones(bones: &[JointName], skeleton: &Skeleton) -> Result<(), String> {
    match bones
        .iter()
        .find(|bone| skeleton.bone_index(bone.0).is_none())
    {
        Some(bone) => Err(format!("the skeleton has no bone named {}", bone.0)),
        None => Ok(()),
    }
}

fn check_samples(samples: &[usize], trajectory: &TrajectorySettings) -> Result<(), String> {
    match samples
        .iter()
        .find(|sample| **sample >= trajectory.sample_count)
    {
        Some(sample) => Err(format!(
            "trajectory sample {sample} is past the {} samples the trajectory has",
            trajectory.sample_count
        )),
        None => Ok(()),
    }
}

/// The model-space positions of bones, in the simulation bone's frame; 3 values per bone.
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(FeatureChannel)]
pub struct BonePositions {
    /// The bones, by name; a bone the skeleton lacks fails the bake.
    pub bones: Vec<JointName>,
    /// How strongly the group counts against the others; positive and finite.
    pub weight: f32,
}

impl Default for BonePositions {
    fn default() -> Self {
        Self {
            bones: Vec::new(),
            weight: 0.75,
        }
    }
}

impl FeatureChannel for BonePositions {
    fn dims(&self) -> usize {
        3 * self.bones.len()
    }

    fn extract(&self, frame: &FrameContext, out: &mut [f32]) {
        for (bone, out) in self.bones.iter().zip(out.chunks_mut(3)) {
            let value = frame
                .skeleton
                .bone_index(bone.0)
                .and_then(|index| frame.model_pose.get(index))
                .map_or(Vec3::ZERO, |pose| local_point(frame, pose.translation));
            out.copy_from_slice(&value.to_array());
        }
    }

    fn weight(&self) -> f32 {
        self.weight
    }

    fn validate(
        &self,
        skeleton: &Skeleton,
        _trajectory: &TrajectorySettings,
    ) -> Result<(), String> {
        check_bones(&self.bones, skeleton)
    }

    fn preview(&self, _frame: &FrameContext, features: &[f32], out: &mut Vec<FeatureShape>) {
        out.extend(
            features
                .as_chunks::<3>()
                .0
                .iter()
                .map(|value| FeatureShape::Ring {
                    center: Vec3::from_slice(value),
                    radius: BONE_RING,
                }),
        );
    }
}

/// The model-space velocities of bones, in the simulation bone's frame; 3 values per bone.
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(FeatureChannel)]
pub struct BoneVelocities {
    /// The bones, by name; a bone the skeleton lacks fails the bake.
    pub bones: Vec<JointName>,
    /// How strongly the group counts against the others; positive and finite.
    pub weight: f32,
}

impl Default for BoneVelocities {
    fn default() -> Self {
        Self {
            bones: Vec::new(),
            weight: 1.0,
        }
    }
}

impl FeatureChannel for BoneVelocities {
    fn dims(&self) -> usize {
        3 * self.bones.len()
    }

    fn extract(&self, frame: &FrameContext, out: &mut [f32]) {
        for (bone, out) in self.bones.iter().zip(out.chunks_mut(3)) {
            let value = frame
                .skeleton
                .bone_index(bone.0)
                .and_then(|index| frame.model_velocities.get(index))
                .map_or(Vec3::ZERO, |velocity| local_vector(frame, *velocity));
            out.copy_from_slice(&value.to_array());
        }
    }

    fn weight(&self) -> f32 {
        self.weight
    }

    fn validate(
        &self,
        skeleton: &Skeleton,
        _trajectory: &TrajectorySettings,
    ) -> Result<(), String> {
        check_bones(&self.bones, skeleton)
    }

    fn preview(&self, frame: &FrameContext, features: &[f32], out: &mut Vec<FeatureShape>) {
        for (bone, velocity) in self.bones.iter().zip(features.as_chunks::<3>().0) {
            let pose = frame
                .skeleton
                .bone_index(bone.0)
                .and_then(|index| frame.model_pose.get(index));
            if let Some(pose) = pose {
                let start = local_point(frame, pose.translation);
                out.push(FeatureShape::Arrow {
                    start,
                    end: start + Vec3::from_slice(velocity) * VELOCITY_SCALE,
                });
            }
        }
    }
}

/// The direction of one axis of each bone, in the simulation bone's frame; 3 values per bone.
///
/// It says which way a body part faces or points, which positions alone
/// leave open: whether the chest faces up or down, or the spine is curled.
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(FeatureChannel)]
pub struct BoneDirections {
    /// The bones, by name; a bone the skeleton lacks fails the bake.
    pub bones: Vec<JointName>,
    /// The axis of each bone's own frame whose direction is taken.
    pub axis: JointAxis,
    /// How strongly the group counts against the others; positive and finite.
    pub weight: f32,
}

impl Default for BoneDirections {
    fn default() -> Self {
        Self {
            bones: Vec::new(),
            axis: JointAxis::Y,
            weight: 1.0,
        }
    }
}

impl FeatureChannel for BoneDirections {
    fn dims(&self) -> usize {
        3 * self.bones.len()
    }

    fn extract(&self, frame: &FrameContext, out: &mut [f32]) {
        for (bone, out) in self.bones.iter().zip(out.chunks_mut(3)) {
            let value = frame
                .skeleton
                .bone_index(bone.0)
                .and_then(|index| frame.model_pose.get(index))
                .map_or(Vec3::ZERO, |pose| {
                    local_vector(frame, pose.rotation * self.axis.vector())
                });
            out.copy_from_slice(&value.to_array());
        }
    }

    fn weight(&self) -> f32 {
        self.weight
    }

    fn validate(
        &self,
        skeleton: &Skeleton,
        _trajectory: &TrajectorySettings,
    ) -> Result<(), String> {
        check_bones(&self.bones, skeleton)
    }

    fn preview(&self, frame: &FrameContext, features: &[f32], out: &mut Vec<FeatureShape>) {
        for (bone, direction) in self.bones.iter().zip(features.as_chunks::<3>().0) {
            let pose = frame
                .skeleton
                .bone_index(bone.0)
                .and_then(|index| frame.model_pose.get(index));
            if let Some(pose) = pose {
                let start = local_point(frame, pose.translation);
                out.push(FeatureShape::Arrow {
                    start,
                    end: start + Vec3::from_slice(direction) * DIRECTION_LENGTH,
                });
            }
        }
    }
}

/// The ground-plane positions of trajectory samples, in the simulation bone's frame; x and z per sample.
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(FeatureChannel)]
pub struct TrajectoryPositions {
    /// The indices of the trajectory samples, each below the trajectory's sample count.
    pub samples: Vec<usize>,
    /// How strongly the group counts against the others; positive and finite.
    pub weight: f32,
}

impl Default for TrajectoryPositions {
    fn default() -> Self {
        Self {
            samples: Vec::new(),
            weight: 1.0,
        }
    }
}

impl FeatureChannel for TrajectoryPositions {
    fn dims(&self) -> usize {
        2 * self.samples.len()
    }

    fn extract(&self, frame: &FrameContext, out: &mut [f32]) {
        for (sample, out) in self.samples.iter().zip(out.chunks_mut(2)) {
            let value = frame
                .trajectory
                .get(*sample)
                .map_or(Vec3::ZERO, |sample| local_point(frame, sample.position));
            out[0] = value.x;
            out[1] = value.z;
        }
    }

    fn weight(&self) -> f32 {
        self.weight
    }

    fn source(&self) -> ChannelSource {
        ChannelSource::Trajectory
    }

    fn validate(
        &self,
        _skeleton: &Skeleton,
        trajectory: &TrajectorySettings,
    ) -> Result<(), String> {
        check_samples(&self.samples, trajectory)
    }

    fn preview(&self, _frame: &FrameContext, features: &[f32], out: &mut Vec<FeatureShape>) {
        let mut previous = Vec3::ZERO;
        for value in features.as_chunks::<2>().0 {
            let position = Vec3::new(value[0], 0.0, value[1]);
            out.push(FeatureShape::Line {
                start: previous,
                end: position,
            });
            out.push(FeatureShape::Ring {
                center: position,
                radius: SAMPLE_RING,
            });
            previous = position;
        }
    }
}

/// The ground-plane facing of trajectory samples, in the simulation bone's frame; x and z per sample.
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(FeatureChannel)]
pub struct TrajectoryDirections {
    /// The indices of the trajectory samples, each below the trajectory's sample count.
    pub samples: Vec<usize>,
    /// How strongly the group counts against the others; positive and finite.
    pub weight: f32,
}

impl Default for TrajectoryDirections {
    fn default() -> Self {
        Self {
            samples: Vec::new(),
            weight: 1.5,
        }
    }
}

impl FeatureChannel for TrajectoryDirections {
    fn dims(&self) -> usize {
        2 * self.samples.len()
    }

    fn extract(&self, frame: &FrameContext, out: &mut [f32]) {
        for (sample, out) in self.samples.iter().zip(out.chunks_mut(2)) {
            let value = frame.trajectory.get(*sample).map_or(Vec3::ZERO, |sample| {
                local_vector(frame, sample.rotation * Vec3::Z)
            });
            out[0] = value.x;
            out[1] = value.z;
        }
    }

    fn weight(&self) -> f32 {
        self.weight
    }

    fn source(&self) -> ChannelSource {
        ChannelSource::Trajectory
    }

    fn validate(
        &self,
        _skeleton: &Skeleton,
        trajectory: &TrajectorySettings,
    ) -> Result<(), String> {
        check_samples(&self.samples, trajectory)
    }

    fn preview(&self, frame: &FrameContext, features: &[f32], out: &mut Vec<FeatureShape>) {
        for (sample, value) in self.samples.iter().zip(features.as_chunks::<2>().0) {
            let direction = Vec3::new(value[0], 0.0, value[1]).normalize_or_zero();
            if let (Some(sample), true) = (frame.trajectory.get(*sample), direction != Vec3::ZERO) {
                let start = local_point(frame, sample.position);
                out.push(FeatureShape::Arrow {
                    start,
                    end: start + direction * DIRECTION_LENGTH,
                });
            }
        }
    }
}

fn names(bones: &[&str]) -> Vec<JointName> {
    bones.iter().map(|bone| (*bone).into()).collect()
}

/// The reference 27-value feature set: foot positions and velocities, hip velocity, and three trajectory positions and directions.
pub fn reference_channels() -> Vec<FeatureChannelData> {
    vec![
        FeatureChannelData::live(BonePositions {
            bones: names(&["LeftFoot", "RightFoot"]),
            weight: 0.75,
        }),
        FeatureChannelData::live(BoneVelocities {
            bones: names(&["LeftFoot", "RightFoot"]),
            weight: 1.0,
        }),
        FeatureChannelData::live(BoneVelocities {
            bones: names(&["Hips"]),
            weight: 1.0,
        }),
        FeatureChannelData::live(TrajectoryPositions {
            samples: vec![0, 1, 2],
            weight: 1.0,
        }),
        FeatureChannelData::live(TrajectoryDirections {
            samples: vec![0, 1, 2],
            weight: 1.5,
        }),
    ]
}
