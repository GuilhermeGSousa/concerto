use concerto_foundation::transform::Transform;
use concerto_mesh::{JointPose, Skeleton};
use glam::Vec3;

use crate::{
    bake::{model_pose, reexpress_roots},
    channel::{BodyMotion, ChannelSource, FeatureChannel, FrameContext},
    database::{BakeError, MotionDatabase},
    simulation::TrajectorySample,
};

/// A pose to build a query from, on the database's skeleton, in model space.
pub struct PoseSample<'a> {
    /// Each bone's local pose, in bone order.
    pub local_pose: &'a [JointPose],
    /// Model-space velocity of each bone; empty reads as zero, a body at rest.
    pub model_velocities: &'a [Vec3],
}

/// The query [`FeatureQuery::from_pose`] built and the simulation bone it placed.
#[derive(Clone)]
pub struct PoseQuery {
    /// The normalised feature vector.
    pub features: Vec<f32>,
    /// The simulation bone placed from the pose, in model space.
    pub simulation: Transform,
}

/// The live feature channels of a database, built once and used to make query vectors.
pub struct FeatureQuery {
    channels: Vec<Box<dyn FeatureChannel>>,
}

impl FeatureQuery {
    /// Copies the live channels of a loaded database.
    ///
    /// # Errors
    ///
    /// Returns [`BakeError::UnloadedChannel`] when a channel is not loaded yet.
    pub fn new(database: &MotionDatabase) -> Result<Self, BakeError> {
        Ok(Self {
            channels: database
                .live_channels()?
                .into_iter()
                .map(|channel| channel.dyn_clone())
                .collect(),
        })
    }

    /// The live channels, in the database's order.
    pub fn channels(&self) -> &[Box<dyn FeatureChannel>] {
        &self.channels
    }

    /// The normalised feature vector for a character whose pose is database frame `pose_frame` and whose predicted path is `trajectory`.
    ///
    /// The trajectory is expressed in `simulation`.
    ///
    /// # Errors
    ///
    /// Fails as [`raw`](Self::raw) does, and with [`BakeError::NotBaked`] when
    /// the database cannot normalise the vector.
    pub fn build(
        &self,
        database: &MotionDatabase,
        skeleton: &Skeleton,
        pose_frame: usize,
        simulation: &Transform,
        trajectory: &[TrajectorySample],
    ) -> Result<Vec<f32>, BakeError> {
        let mut features = self.raw(database, skeleton, pose_frame, simulation, trajectory)?;
        database
            .normalise(&mut features)
            .ok_or(BakeError::NotBaked)?;
        Ok(features)
    }

    /// The normalised vector for a character in `pose`, built as the bake builds a frame's, and the simulation bone it placed.
    ///
    /// The simulation bone is placed from the pose alone, and every channel
    /// reads it with no body motion.
    ///
    /// # Errors
    ///
    /// Returns [`BakeError::NotBaked`] before the database is derived or when
    /// it cannot normalise the vector, [`BakeError::BoneCountMismatch`] when
    /// `skeleton` or the pose does not match the bake,
    /// [`BakeError::ChannelCountMismatch`] when the database's channels changed
    /// since this query was built, [`BakeError::SmoothedSimulation`] when the
    /// database's smoothing windows are not both 1,
    /// [`BakeError::TrajectoryTooShort`] when the database has trajectory
    /// channels, which a pose has no trajectory for, and
    /// [`BakeError::MissingJoint`] when the skeleton lacks a simulation joint.
    pub fn from_pose(
        &self,
        database: &MotionDatabase,
        skeleton: &Skeleton,
        pose: &PoseSample,
    ) -> Result<PoseQuery, BakeError> {
        let bone_count = self.check(database, skeleton)?;
        if pose.local_pose.len() != bone_count {
            return Err(BakeError::BoneCountMismatch {
                expected: bone_count,
                actual: pose.local_pose.len(),
            });
        }
        let settings = &database.simulation;
        if settings.position_window != 1 || settings.facing_window != 1 {
            return Err(BakeError::SmoothedSimulation);
        }
        if self.reads_trajectory() {
            return Err(BakeError::TrajectoryTooShort {
                needed: database.trajectory.sample_count,
                actual: 0,
            });
        }

        let model = model_pose(skeleton, pose.local_pose);
        let simulation = settings
            .transforms(skeleton, std::slice::from_ref(&model))?
            .swap_remove(0);
        let mut local = pose.local_pose.to_vec();
        reexpress_roots(skeleton, &mut local, &model, simulation.clone());
        let resting = vec![Vec3::ZERO; bone_count];
        let model_velocities = if pose.model_velocities.is_empty() {
            &resting
        } else {
            pose.model_velocities
        };
        let context = FrameContext {
            skeleton,
            local_pose: &local,
            model_pose: &model,
            model_velocities,
            simulation: simulation.clone(),
            body: BodyMotion::default(),
            trajectory: &[],
        };
        let channels: Vec<&dyn FeatureChannel> = self.channels.iter().map(AsRef::as_ref).collect();
        let mut features = vec![0.0; channels.iter().map(|channel| channel.dims()).sum()];
        context.extract_features(&channels, &mut features);
        database
            .normalise(&mut features)
            .ok_or(BakeError::NotBaked)?;
        Ok(PoseQuery {
            features,
            simulation,
        })
    }

    fn check(&self, database: &MotionDatabase, skeleton: &Skeleton) -> Result<usize, BakeError> {
        let bone_count = database.bone_count().ok_or(BakeError::NotBaked)?;
        if skeleton.bone_count() != bone_count {
            return Err(BakeError::BoneCountMismatch {
                expected: bone_count,
                actual: skeleton.bone_count(),
            });
        }
        if self.channels.len() != database.channels.len() {
            return Err(BakeError::ChannelCountMismatch {
                expected: self.channels.len(),
                actual: database.channels.len(),
            });
        }
        Ok(bone_count)
    }

    fn reads_trajectory(&self) -> bool {
        self.channels
            .iter()
            .any(|channel| channel.source() == ChannelSource::Trajectory)
    }

    /// The vector [`build`](Self::build) normalises, in the units [`FrameContext::preview_features`](crate::channel::FrameContext::preview_features) reads.
    ///
    /// Pose channels hold their values as baked for `pose_frame`, and
    /// trajectory channels are extracted from `trajectory` expressed in
    /// `simulation`.
    ///
    /// # Errors
    ///
    /// Returns [`BakeError::NotBaked`] before the database is derived,
    /// [`BakeError::BoneCountMismatch`] when `skeleton` does not match the bake,
    /// [`BakeError::ChannelCountMismatch`] when the database's channels changed
    /// since this query was built, [`BakeError::FrameOutOfRange`] for a
    /// `pose_frame` outside the baked frames, and
    /// [`BakeError::TrajectoryTooShort`] when a trajectory channel needs more
    /// samples than `trajectory` holds.
    pub fn raw(
        &self,
        database: &MotionDatabase,
        skeleton: &Skeleton,
        pose_frame: usize,
        simulation: &Transform,
        trajectory: &[TrajectorySample],
    ) -> Result<Vec<f32>, BakeError> {
        self.check(database, skeleton)?;
        let frame_count = database.frame_count().ok_or(BakeError::NotBaked)?;
        if pose_frame >= frame_count {
            return Err(BakeError::FrameOutOfRange {
                frame: pose_frame,
                frame_count,
            });
        }
        let needed = database.trajectory.sample_count;
        if self.reads_trajectory() && trajectory.len() < needed {
            return Err(BakeError::TrajectoryTooShort {
                needed,
                actual: trajectory.len(),
            });
        }

        let context = FrameContext {
            skeleton,
            local_pose: &[],
            model_pose: &[],
            model_velocities: &[],
            simulation: simulation.clone(),
            body: BodyMotion::default(),
            trajectory,
        };
        let mut features = database
            .features(pose_frame)
            .ok_or(BakeError::NotBaked)?
            .to_vec();
        for (index, channel) in self.channels.iter().enumerate() {
            if channel.source() == ChannelSource::Trajectory {
                let range = database.channel_range(index).ok_or(BakeError::NotBaked)?;
                channel.extract(&context, &mut features[range]);
            }
        }
        Ok(features)
    }
}
