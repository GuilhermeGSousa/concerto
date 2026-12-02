use std::collections::HashMap;

use concerto_animation::{
    blackboard::AnimationBlackboard,
    clip::AnimationClip,
    evaluation::AnimationGraphContext,
    inertialization::{Inertializer, PoseVelocity},
    message::ClipEnded,
    pose::{AnimationFrame, FiredEvent, Pose, RootMotion},
};
use concerto_foundation::{
    math::spring_damper::{angular_velocity, from_scaled_angle_axis},
    transform::Transform,
};
use concerto_mesh::{skeleton::Skeleton, JointPose};
use glam::{Quat, Vec3};
use log::{error, warn};
use uuid::Uuid;

use crate::{
    channel::BodyMotion,
    database::{BakeError, MotionDatabase},
    node::{trajectory_key, MotionMatchingNode, MotionMatchingTrajectory},
    query::{FeatureQuery, PoseSample},
    simulation::TrajectorySample,
};

/// One search's raw query and what it was built from, so a drawn query is a single moment in time.
#[derive(Clone)]
pub struct LastQuery {
    /// The query's raw feature values, before normalisation, in channel order.
    pub features: Vec<f32>,
    /// The frame the node was playing when it searched.
    pub frame: usize,
    /// The simulation bone's world transform the query was built from.
    pub simulation: Transform,
    /// The trajectory samples the query was built from, rescaled for the play rate.
    pub trajectory: Vec<TrajectorySample>,
    /// The squared distance of the best frame found, or `None` when the search found none.
    pub best_cost: Option<f32>,
}

/// Where a [`MatchMode::FromDrawnPose`](crate::node::MatchMode::FromDrawnPose) node plays: the entry it matched, its clip time now and the cost of the match.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnMatch {
    /// The index of the database entry the node plays.
    pub entry: usize,
    /// The clip time the node plays now, in seconds.
    pub clip_time: f32,
    /// The squared distance from the drawn pose to the frame the node started at, or `None`
    /// when it started at the database's first frame for want of a match.
    pub cost: Option<f32>,
}

struct Start {
    frame: usize,
    cost: Option<f32>,
}

/// The per-player state of a motion matching node.
pub struct MotionMatchingState {
    initialised: bool,
    failed: bool,
    delta_time: f32,
    play_rate: f32,
    frame: usize,
    sub_frame_time: f32,
    search_timer: f32,
    forced_search_timer: f32,
    desired_velocity: Vec3,
    desired_rotation: Quat,
    velocity_change: f32,
    rotation_change: f32,
    pose: Pose,
    velocity: PoseVelocity,
    blended: Pose,
    previous_blended: Pose,
    last_delta: f32,
    inertializer: Option<Inertializer>,
    output: AnimationFrame,
    query: Option<FeatureQuery>,
    last_query: Option<LastQuery>,
    bone_indices: HashMap<Uuid, usize>,
    root_motion: BodyMotion,
    delta: RootMotion,
    fired: Vec<FiredEvent>,
    drawn_match: Option<DrawnMatch>,
    finished: bool,
}

impl MotionMatchingState {
    pub(crate) fn new(search_period: f32) -> Self {
        Self {
            initialised: false,
            failed: false,
            delta_time: 0.0,
            play_rate: 1.0,
            frame: 0,
            sub_frame_time: 0.0,
            search_timer: search_period,
            forced_search_timer: 0.0,
            desired_velocity: Vec3::ZERO,
            desired_rotation: Quat::IDENTITY,
            velocity_change: 0.0,
            rotation_change: 0.0,
            pose: Pose::identity(0),
            velocity: PoseVelocity::zero(0),
            blended: Pose::identity(0),
            previous_blended: Pose::identity(0),
            last_delta: 0.0,
            inertializer: None,
            output: AnimationFrame::identity(0),
            query: None,
            last_query: None,
            bone_indices: HashMap::new(),
            root_motion: BodyMotion::default(),
            delta: RootMotion::IDENTITY,
            fired: Vec::new(),
            drawn_match: None,
            finished: false,
        }
    }

    /// Whether the node has played its first frame.
    pub fn is_initialised(&self) -> bool {
        self.initialised
    }

    /// Whether the node stopped on an error; it stays stopped.
    pub fn has_failed(&self) -> bool {
        self.failed
    }

    /// The database frame the node plays.
    pub fn frame(&self) -> usize {
        self.frame
    }

    /// The local pose at the node's playhead, between two database frames, before blending.
    pub fn pose(&self) -> &Pose {
        &self.pose
    }

    /// The live feature channels the node queries with, once initialised.
    pub fn query(&self) -> Option<&FeatureQuery> {
        self.query.as_ref()
    }

    /// The last search's raw query and what it was built from.
    pub fn last_query(&self) -> Option<&LastQuery> {
        self.last_query.as_ref()
    }

    /// What a [`MatchMode::FromDrawnPose`](crate::node::MatchMode::FromDrawnPose) node matched,
    /// once it has; always `None` in `Continuous`.
    pub fn drawn_match(&self) -> Option<&DrawnMatch> {
        self.drawn_match.as_ref()
    }

    /// Whether a [`MatchMode::FromDrawnPose`](crate::node::MatchMode::FromDrawnPose) node has
    /// reached its entry's last frame, which it holds, and raised `ClipEnded`.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub(crate) fn clear_root_motion(&mut self) {
        self.delta = RootMotion::IDENTITY;
    }

    pub(crate) fn delta(&self, bone_count: usize) -> RootMotion {
        if !self.initialised || self.output.len() != bone_count {
            return RootMotion::IDENTITY;
        }
        self.delta
    }

    pub(crate) fn clear_fired(&mut self) {
        self.fired.clear();
    }

    pub(crate) fn fired(&self) -> &[FiredEvent] {
        &self.fired
    }

    fn fire(&mut self, sources: &Sources, from: usize, to: usize) {
        let database = sources.database;
        if to <= from {
            return;
        }
        let Some((entry, from_time)) = database.clip_time(from) else {
            return;
        };
        let Some((to_entry, to_time)) = database.clip_time(to) else {
            return;
        };
        if entry != to_entry {
            return;
        }
        let (Some(clip), Some(stored)) = (sources.clips.get(entry), database.entries.get(entry))
        else {
            return;
        };
        let handle = &stored.clip;
        let mirrored = stored.mirrored;
        for key in clip.events_in(from_time, to_time, false) {
            self.fired.push(FiredEvent {
                clip: handle.id(),
                key: key as u32,
                time: clip.events()[key].time,
                weight: 1.0,
                mirrored,
            });
        }
    }

    /// Copies the node's pose into `output` and returns true, or returns false and leaves `output` untouched until the node is initialised.
    pub(crate) fn write_output(&self, output: &mut AnimationFrame) -> bool {
        if !self.initialised || self.output.len() != output.len() {
            return false;
        }
        output.copy_from(&self.output);
        true
    }

    fn root_delta(&self, sources: &Sources) -> RootMotion {
        let skeleton = sources.skeleton;
        let root = skeleton.parents.iter().position(Option::is_none);
        let Some((joint, rest)) = root.and_then(|root| {
            let played = skeleton
                .bone_ids
                .get(root)
                .and_then(|id| self.bone_indices.get(id))
                .and_then(|index| sources.player_skeleton.rest_pose.get(*index));
            self.pose
                .joints()
                .get(root)
                .zip(played.or(skeleton.rest_pose.get(root)))
        }) else {
            return RootMotion::IDENTITY;
        };
        let Some(simulation) = sources.database.simulation_bone(self.frame) else {
            return RootMotion::IDENTITY;
        };
        let simulation = simulation.rotation;
        let turn_back = (simulation * joint.rotation * rest.rotation.inverse()).inverse();
        let dt = self.delta_time * self.play_rate;
        RootMotion {
            translation: turn_back * (self.root_motion.velocity * dt),
            rotation: from_scaled_angle_axis(turn_back * (self.root_motion.angular_velocity * dt)),
        }
    }

    fn scatter(&mut self, sources: &Sources) {
        for (bone, id) in sources.skeleton.bone_ids.iter().enumerate() {
            let Some(index) = self.bone_indices.get(id).copied() else {
                continue;
            };
            if let (Some(joint), Some(source)) = (
                self.output.joint_mut(index),
                self.blended.joints().get(bone),
            ) {
                *joint = source.clone();
            }
        }
    }

    fn initialise(&mut self, sources: &Sources) -> Result<(), String> {
        self.prepare(sources)?;
        let frame = sources.first_frame()?;
        self.start_at(sources, frame)
    }

    fn prepare(&mut self, sources: &Sources) -> Result<(), String> {
        let database = sources.database;
        let bone_count = database
            .bone_count()
            .ok_or_else(|| BakeError::NotBaked.to_string())?;
        if sources.skeleton.bone_count() != bone_count {
            return Err(BakeError::BoneCountMismatch {
                expected: bone_count,
                actual: sources.skeleton.bone_count(),
            }
            .to_string());
        }
        let mut bone_indices = HashMap::new();
        for id in sources.skeleton.bone_ids.iter() {
            if let Some(index) = sources
                .player_skeleton
                .bone_ids
                .iter()
                .position(|player_id| player_id == id)
            {
                bone_indices.insert(*id, index);
            }
        }
        if bone_indices.is_empty() {
            return Err("no bone of the database skeleton is in the player's skeleton".into());
        }
        let query = FeatureQuery::new(database).map_err(|error| error.to_string())?;
        self.output = AnimationFrame::new(Pose::from_joints(
            sources.player_skeleton.rest_pose.to_vec(),
        ));
        self.inertializer = Some(Inertializer::new(bone_count));
        self.query = Some(query);
        self.bone_indices = bone_indices;
        Ok(())
    }

    fn start_at(&mut self, sources: &Sources, frame: usize) -> Result<(), String> {
        let (pose, velocity) = sources
            .sample(frame, 0.0)
            .map_err(|error| error.to_string())?;
        self.blended = pose.clone();
        self.previous_blended = pose.clone();
        self.pose = pose;
        self.velocity = velocity;
        self.frame = frame;
        self.sub_frame_time = 0.0;
        self.search_timer = 0.0;
        self.forced_search_timer = 0.0;
        self.last_delta = 0.0;
        self.velocity_change = 0.0;
        self.rotation_change = 0.0;
        self.root_motion = sources.database.body_motion(frame).unwrap_or_default();
        self.scatter(sources);
        self.initialised = true;
        Ok(())
    }

    fn forced_search(
        &mut self,
        node: &MotionMatchingNode,
        first: &TrajectorySample,
        dt: f32,
    ) -> bool {
        let (velocity_change, rotation_change) = if dt > 0.0 {
            (
                (first.velocity - self.desired_velocity).length() / dt,
                angular_velocity(first.rotation, self.desired_rotation, dt).length(),
            )
        } else {
            (self.velocity_change, self.rotation_change)
        };
        let fired = self.forced_search_timer <= 0.0
            && ((self.velocity_change >= node.velocity_change_threshold
                && velocity_change < node.velocity_change_threshold)
                || (self.rotation_change >= node.rotation_change_threshold
                    && rotation_change < node.rotation_change_threshold));
        if fired {
            self.forced_search_timer = node.search_period;
        }
        self.velocity_change = velocity_change;
        self.rotation_change = rotation_change;
        self.desired_velocity = first.velocity;
        self.desired_rotation = first.rotation;
        fired
    }

    fn find_better_frame(
        &mut self,
        node: &MotionMatchingNode,
        trajectory: &MotionMatchingTrajectory,
        sources: &Sources,
    ) -> Result<Option<usize>, String> {
        let database = sources.database;
        let Some(query) = self.query.as_ref() else {
            return Ok(None);
        };
        let simulation =
            Transform::from_translation_rotation(trajectory.translation, trajectory.rotation);
        let samples = trajectory.rescaled(self.play_rate);
        let raw = match query.raw(
            database,
            sources.skeleton,
            self.frame,
            &simulation,
            &samples,
        ) {
            Ok(raw) => raw,
            Err(BakeError::TrajectoryTooShort { .. }) => {
                self.last_query = None;
                return Ok(None);
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut features = raw.clone();
        if database.normalise(&mut features).is_none() {
            self.last_query = None;
            return Ok(None);
        }
        let end_of_range = database
            .range_of(self.frame)
            .is_some_and(|range| self.frame + 1 == range.end);
        let current = (!end_of_range).then_some(self.frame);
        let found = database.search(
            &features,
            current,
            node.ignore_surrounding,
            node.ignore_range_end,
        );
        self.last_query = Some(LastQuery {
            features: raw,
            frame: self.frame,
            simulation,
            trajectory: samples,
            best_cost: found.map(|(_, cost)| cost),
        });
        let Some((best, best_cost)) = found else {
            return Ok(None);
        };
        if end_of_range {
            return Ok((best != self.frame).then_some(best));
        }
        let differs = best.abs_diff(self.frame) > node.same_frame_tolerance;
        let Some(current_cost) = database.cost_of(&features, self.frame) else {
            return Ok(None);
        };
        Ok((best_cost < current_cost && differs).then_some(best))
    }

    fn run(
        &mut self,
        node: &MotionMatchingNode,
        trajectory: Option<&MotionMatchingTrajectory>,
        sources: &Sources,
    ) -> Result<(), String> {
        let started = self.initialised;
        if !started {
            self.initialise(sources)?;
        }
        let database = sources.database;
        let dt = self.delta_time;
        let play_rate = self.play_rate;
        let rate = database.rate;
        let range = database
            .range_of(self.frame)
            .ok_or_else(|| "the state's frame left the database".to_string())?;

        self.search_timer -= dt;
        self.forced_search_timer -= dt;
        self.sub_frame_time += dt * play_rate;
        let whole = (self.sub_frame_time * rate).floor().max(0.0) as usize;
        self.sub_frame_time -= whole as f32 / rate;
        let previous_frame = self.frame;
        self.frame = (self.frame + whole).min(range.end - 1);
        let advanced = self.frame;

        let forced = trajectory
            .and_then(|trajectory| trajectory.samples.first())
            .is_some_and(|first| self.forced_search(node, first, dt));
        let timer_due = self.search_timer <= 0.0;
        if timer_due {
            self.search_timer = node.search_period;
        }
        let in_range_end = self.frame + node.ignore_range_end >= range.end;

        let mut better = None;
        if (timer_due || forced || in_range_end) && play_rate > 0.0 {
            if let Some(trajectory) = trajectory {
                better = self.find_better_frame(node, trajectory, sources)?;
            }
        }

        let between = self.sub_frame_time * rate;
        if let Some(best) = better {
            let (pose, velocity) = sources
                .sample(best, between)
                .map_err(|error| error.to_string())?;
            let source_velocity = if self.last_delta > 0.0 {
                PoseVelocity::between(&self.previous_blended, &self.blended, self.last_delta)
            } else {
                self.velocity.scaled(play_rate)
            };
            if let Some(inertializer) = self.inertializer.as_mut() {
                inertializer.transition(
                    &self.blended,
                    &source_velocity,
                    &pose,
                    &velocity.scaled(play_rate),
                );
            }
            self.frame = best;
            self.pose = pose;
            self.velocity = velocity;
        } else if dt * play_rate > 0.0 {
            let (pose, velocity) = sources
                .sample(self.frame, between)
                .map_err(|error| error.to_string())?;
            self.pose = pose;
            self.velocity = velocity;
        }

        self.previous_blended.copy_from(&self.blended);
        if let Some(inertializer) = self.inertializer.as_mut() {
            inertializer.update(
                &self.pose,
                &self.velocity,
                node.blend_halflife,
                dt,
                &mut self.blended,
            );
        }
        self.last_delta = dt;
        self.root_motion = database.body_motion(self.frame).unwrap_or_default();
        let held = self.frame == previous_frame && self.frame + 1 == range.end;
        let delta = if held {
            RootMotion::IDENTITY
        } else {
            self.root_delta(sources)
        };
        self.delta = delta;
        self.scatter(sources);
        if started && better.is_none() {
            self.fire(sources, previous_frame, advanced);
        }
        Ok(())
    }

    fn match_drawn(
        &self,
        node: &MotionMatchingNode,
        context: &AnimationGraphContext<'_>,
        sources: &Sources,
    ) -> Result<Start, String> {
        let mut drawn = Vec::new();
        if !context.drawn_pose(&mut drawn) {
            return Err("the character has no drawn pose".into());
        }
        let bone_count = sources.player_skeleton.bone_count();
        if drawn.len() != bone_count {
            return Err(format!(
                "the drawn pose has {} joints for a skeleton of {bone_count} bones",
                drawn.len()
            ));
        }
        let skeleton = sources.skeleton;
        let local: Vec<JointPose> = skeleton
            .bone_ids
            .iter()
            .zip(skeleton.rest_pose.iter())
            .map(|(id, rest)| {
                self.bone_indices
                    .get(id)
                    .and_then(|index| drawn.get(*index))
                    .unwrap_or(rest)
                    .clone()
            })
            .collect();
        let Some(query) = self.query.as_ref() else {
            return Err("the node has no query".into());
        };
        let sample = PoseSample {
            local_pose: &local,
            model_velocities: &[],
        };
        let built = query
            .from_pose(sources.database, skeleton, &sample)
            .map_err(|error| error.to_string())?;
        let (frame, cost) = sources
            .database
            .search(
                &built.features,
                None,
                node.ignore_surrounding,
                node.ignore_range_end,
            )
            .ok_or_else(|| "the search found no frame".to_string())?;
        Ok(Start {
            frame,
            cost: Some(cost),
        })
    }

    fn start_from_drawn(
        &mut self,
        node: &MotionMatchingNode,
        context: &AnimationGraphContext<'_>,
        sources: &Sources,
    ) -> Result<(), String> {
        self.prepare(sources)?;
        let first = sources.first_frame()?;
        let start = self
            .match_drawn(node, context, sources)
            .unwrap_or_else(|reason| {
                warn!("MotionMatchingNode plays its database's first frame: {reason}");
                Start {
                    frame: first,
                    cost: None,
                }
            });
        self.start_at(sources, start.frame)?;
        let (entry, clip_time) = sources
            .database
            .clip_time(start.frame)
            .ok_or_else(|| "the matched frame left the database".to_string())?;
        self.drawn_match = Some(DrawnMatch {
            entry,
            clip_time,
            cost: start.cost,
        });
        Ok(())
    }

    fn play_drawn(
        &mut self,
        node: &MotionMatchingNode,
        context: &mut AnimationGraphContext<'_>,
        sources: &Sources,
    ) -> Result<(), String> {
        if self.initialised {
            self.run(node, None, sources)?;
        } else {
            self.start_from_drawn(node, context, sources)?;
        }
        let database = sources.database;
        let Some(matched) = self.drawn_match.as_mut() else {
            return Ok(());
        };
        if let Some((_, clip_time)) = database.clip_time(self.frame) {
            matched.clip_time = clip_time;
        }
        let entry = matched.entry;
        let last = database
            .range_of(self.frame)
            .is_some_and(|range| self.frame + 1 == range.end);
        if last {
            self.end(context, database, entry);
        }
        Ok(())
    }

    fn end(
        &mut self,
        context: &mut AnimationGraphContext<'_>,
        database: &MotionDatabase,
        entry: usize,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        if let Some(entry) = database.entries.get(entry) {
            context.raise_in_graph(ClipEnded {
                clip: entry.clip.clone(),
            });
        }
    }

    pub(crate) fn step(
        &mut self,
        node: &MotionMatchingNode,
        delta_time: f32,
        play_rate: f32,
        blackboard: &AnimationBlackboard,
        sources: Sources,
    ) {
        self.delta_time = delta_time;
        self.play_rate = play_rate;
        self.clear_root_motion();
        if self.failed {
            return;
        }
        let trajectory = blackboard.get::<MotionMatchingTrajectory>(trajectory_key());
        if let Err(reason) = self.run(node, trajectory, &sources) {
            error!("motion matching stopped: {reason}");
            self.failed = true;
            self.initialised = false;
        }
    }

    pub(crate) fn step_from_drawn(
        &mut self,
        node: &MotionMatchingNode,
        delta_time: f32,
        play_rate: f32,
        context: &mut AnimationGraphContext<'_>,
        sources: Sources,
    ) {
        self.delta_time = delta_time;
        self.play_rate = play_rate;
        self.clear_root_motion();
        if self.failed {
            return;
        }
        if let Err(reason) = self.play_drawn(node, context, &sources) {
            error!("motion matching stopped: {reason}");
            self.failed = true;
            self.initialised = false;
            self.end(context, sources.database, 0);
        }
    }
}

pub(crate) struct Sources<'a> {
    pub database: &'a MotionDatabase,
    pub skeleton: &'a Skeleton,
    pub player_skeleton: &'a Skeleton,
    pub clips: Vec<&'a AnimationClip>,
}

impl MotionMatchingTrajectory {
    fn rescaled(&self, play_rate: f32) -> Vec<TrajectorySample> {
        if play_rate == 1.0 {
            return self.samples.clone();
        }
        self.samples
            .iter()
            .map(|sample| TrajectorySample {
                position: self.translation + (sample.position - self.translation) / play_rate,
                velocity: sample.velocity / play_rate,
                rotation: sample.rotation,
            })
            .collect()
    }
}

impl Sources<'_> {
    fn first_frame(&self) -> Result<usize, String> {
        self.database
            .ranges()
            .and_then(|mut ranges| ranges.next())
            .map(|range| range.start)
            .ok_or_else(|| "the database has no frames".to_string())
    }

    fn sample(&self, frame: usize, between: f32) -> Result<(Pose, PoseVelocity), BakeError> {
        let database = self.database;
        let range = database.range_of(frame).ok_or(BakeError::FrameOutOfRange {
            frame,
            frame_count: database.frame_count().unwrap_or(0),
        })?;
        let (first, second) = if frame + 1 < range.end {
            (frame, frame + 1)
        } else {
            (frame - 1, frame)
        };
        let mut pose = Pose::from_joints(database.pose(first, self.skeleton, &self.clips)?);
        let second_pose = Pose::from_joints(database.pose(second, self.skeleton, &self.clips)?);
        let velocity = PoseVelocity::between(&pose, &second_pose, 1.0 / database.rate);
        let weight = if first == frame {
            between.clamp(0.0, 1.0)
        } else {
            1.0
        };
        pose.blend(&second_pose, weight);
        Ok((pose, velocity))
    }
}

#[cfg(test)]
mod tests;
