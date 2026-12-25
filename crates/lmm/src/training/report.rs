use concerto_mesh::JointName;

/// The mean, the 99th percentile and the maximum of one error over the frames it was measured on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ErrorStats {
    /// The mean.
    pub mean: f32,
    /// The 99th percentile.
    pub p99: f32,
    /// The maximum.
    pub max: f32,
}

/// How far the trained networks are from the database, measured with the engine's own runtime.
#[derive(Clone, Debug, PartialEq)]
pub struct TrainingReport {
    /// The database's frame count at training.
    pub frames: usize,
    /// The distance in metres between each bone's model-space position in the decompressed pose
    /// and in the database's, over every frame and bone.
    pub pose_error: ErrorStats,
    /// The bone with the largest pose error.
    pub worst_bone: JointName,
    /// The distance in normalised feature space between the Stepper's features after 0.2 s of
    /// steps and the database's.
    pub step_drift: ErrorStats,
    /// The distance in normalised feature space between a frame's features and the Projector's
    /// output for them as the query.
    pub projection_error: ErrorStats,
}

impl TrainingReport {
    /// The report as three lines: the pose error in centimetres, the step drift and the projection
    /// error.
    pub fn lines(&self) -> Vec<String> {
        vec![
            format!(
                "Pose error: mean {:.1} cm · p99 {:.1} cm · max {:.1} cm at {}",
                self.pose_error.mean * 100.0,
                self.pose_error.p99 * 100.0,
                self.pose_error.max * 100.0,
                &*self.worst_bone
            ),
            format!(
                "Step drift after 0.2 s: mean {:.2} · max {:.2}",
                self.step_drift.mean, self.step_drift.max
            ),
            format!(
                "Projection error: mean {:.2} · max {:.2}",
                self.projection_error.mean, self.projection_error.max
            ),
        ]
    }
}
