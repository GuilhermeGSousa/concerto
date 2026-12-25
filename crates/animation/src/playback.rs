use concerto_mesh::Skeleton;

use crate::{
    inertialization::{Inertializer, PoseVelocity},
    pose::{AnimationFrame, Pose},
};

/// The last two poses shown and the time between them, which give the velocity of what was shown.
#[derive(Default)]
pub struct PoseHistory {
    previous: Option<Pose>,
    last: Option<Pose>,
    seconds: f32,
}

impl PoseHistory {
    /// A history that holds no pose.
    pub fn new() -> Self {
        Self::default()
    }

    /// A history whose last pose is `pose`, so that one more gives a velocity.
    pub fn starting_at(pose: &Pose) -> Self {
        Self {
            last: Some(pose.clone()),
            ..Self::default()
        }
    }

    /// The pose recorded last.
    pub fn last(&self) -> Option<&Pose> {
        self.last.as_ref()
    }

    /// Records `pose` as shown `dt` seconds after the last one.
    ///
    /// With a `dt` of zero or less no time has passed: `pose` takes the place of the last one, and
    /// the velocity is still measured over the time before it.
    pub fn record(&mut self, pose: &Pose, dt: f32) {
        if dt > 0.0 {
            std::mem::swap(&mut self.previous, &mut self.last);
            self.seconds = dt;
        }
        match self.last.as_mut().filter(|last| last.len() == pose.len()) {
            Some(last) => last.copy_from(pose),
            None => self.last = Some(pose.clone()),
        }
    }

    /// The velocity from the pose before the last to the last, or `None` until both are held.
    pub fn velocity(&self) -> Option<PoseVelocity> {
        let (previous, last) = (self.previous.as_ref()?, self.last.as_ref()?);
        (self.seconds > 0.0).then(|| PoseVelocity::between(previous, last, self.seconds))
    }

    /// Forgets every pose that does not have `bone_count` bones.
    pub fn retain_bone_count(&mut self, bone_count: usize) {
        self.previous.take_if(|pose| pose.len() != bone_count);
        self.last.take_if(|pose| pose.len() != bone_count);
    }
}

/// A played pose whose jumps are hidden by inertialization.
///
/// A node keeps one for as long as it plays. It calls [`transition`](Self::transition) when what
/// it plays jumps, then [`update`](Self::update) once each update, and shows
/// [`pose`](Self::pose).
pub struct InertializedPose {
    inertializer: Inertializer,
    blended: Pose,
    history: PoseHistory,
}

impl InertializedPose {
    /// Starts at `pose`, with nothing to blend from.
    pub fn start(pose: Pose) -> Self {
        Self {
            inertializer: Inertializer::new(pose.len()),
            history: PoseHistory::starting_at(&pose),
            blended: pose,
        }
    }

    /// The pose to show.
    pub fn pose(&self) -> &Pose {
        &self.blended
    }

    /// Blends from the pose shown to `destination`, which the next [`update`](Self::update) plays.
    ///
    /// The blend starts with the velocity of what was shown, or with `fallback` when too little
    /// has been shown to measure one.
    ///
    /// # Panics
    ///
    /// In debug builds, panics if a pose or a velocity does not have as many bones as
    /// [`pose`](Self::pose).
    pub fn transition(
        &mut self,
        destination: &Pose,
        destination_velocity: &PoseVelocity,
        fallback: &PoseVelocity,
    ) {
        let measured = self.history.velocity();
        self.inertializer.transition(
            &self.blended,
            measured.as_ref().unwrap_or(fallback),
            destination,
            destination_velocity,
        );
    }

    /// Advances the blend by `dt` seconds towards `pose`, which moves at `velocity`.
    ///
    /// `halflife` is the blend's, in seconds.
    ///
    /// # Panics
    ///
    /// In debug builds, panics if `pose` or `velocity` does not have as many bones as
    /// [`pose`](Self::pose).
    pub fn update(&mut self, pose: &Pose, velocity: &PoseVelocity, halflife: f32, dt: f32) {
        self.inertializer
            .update(pose, velocity, halflife, dt, &mut self.blended);
        self.history.record(&self.blended, dt);
    }
}

/// Where each bone of one skeleton is in a player's skeleton, matched by bone id.
pub struct BoneMap {
    player_bones: Box<[Option<usize>]>,
}

impl BoneMap {
    /// Matches the bones of `source` to those of `player`; `None` when they have none in common.
    pub fn new(source: &Skeleton, player: &Skeleton) -> Option<Self> {
        let player_bones: Box<[Option<usize>]> = source
            .bone_ids
            .iter()
            .map(|id| player.bone_ids.iter().position(|player_id| player_id == id))
            .collect();
        player_bones
            .iter()
            .any(Option::is_some)
            .then_some(Self { player_bones })
    }

    /// The index in the player's skeleton of the source skeleton's bone `source_bone`.
    pub fn player_bone(&self, source_bone: usize) -> Option<usize> {
        self.player_bones.get(source_bone).copied().flatten()
    }

    /// Copies each joint of `pose`, a pose of the source skeleton, to its bone in `output`.
    ///
    /// Bones of `output` that the source skeleton does not have are left as they are.
    pub fn write(&self, pose: &Pose, output: &mut AnimationFrame) {
        for (player_bone, joint) in self.player_bones.iter().zip(pose.joints()) {
            if let Some(shown) = player_bone.and_then(|bone| output.joint_mut(bone)) {
                *shown = joint.clone();
            }
        }
    }
}
