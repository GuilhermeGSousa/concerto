use std::collections::HashMap;

use concerto_animation::{
    blackboard::AnimationBlackboard,
    inertialization::{Inertializer, PoseVelocity},
    pose::{AnimationFrame, Pose, RootMotion},
};
use concerto_foundation::{math::spring_damper::from_scaled_angle_axis, transform::Transform};
use concerto_mesh::Skeleton;
use concerto_motion_matching::{
    BakeError, ChannelSource, FeatureQuery, MotionMatchingTrajectory, SearchSchedule,
    TrajectorySample,
};
use glam::Vec3;
use log::{error, warn};
use uuid::Uuid;

use crate::{
    decompressed::DecompressedPose, model::LearnedMotionModel, node::LearnedMotionMatchingNode,
};

const MAX_SUBSTEPS: usize = 8;

fn squared_distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}

/// One search of a learned motion matching node: the query it projected, what the Projector gave for it and whether the node jumped there.
#[derive(Clone)]
pub struct LastProjection {
    /// The query's raw feature values, before normalisation, in channel order.
    pub query: Vec<f32>,
    /// The raw feature values of the state the Projector gave for the query, in channel order.
    pub projected: Vec<f32>,
    /// The simulation's world transform the query's trajectory was expressed in; the identity
    /// when no trajectory was published.
    pub simulation: Transform,
    /// The trajectory samples the query was built from, rescaled for the play rate; empty when
    /// no trajectory was published.
    pub trajectory: Vec<TrajectorySample>,
    /// The distance from the query to the projected features, in normalised feature space.
    pub distance: f32,
    /// Whether the node jumped to the projected state.
    pub jumped: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Step {
    pub(crate) delta_time: f32,
    pub(crate) play_rate: f32,
}

impl Step {
    fn played(&self) -> f32 {
        self.delta_time * self.play_rate
    }
}

pub(crate) struct Sources<'a> {
    pub(crate) model: &'a LearnedMotionModel,
    pub(crate) skeleton: &'a Skeleton,
    pub(crate) player_skeleton: &'a Skeleton,
}

impl Sources<'_> {
    fn decompress(&self, features: &[f32], latent: &[f32]) -> anyhow::Result<DecompressedPose> {
        let rest = &self.skeleton.rest_pose;
        let mut values = vec![0.0; DecompressedPose::len_for(rest.len())];
        self.model.decompress(features, latent, &mut values)?;
        DecompressedPose::read(&values, rest)
            .ok_or_else(|| anyhow::anyhow!("the decompressed pose is not the skeleton's length"))
    }
}

enum Stop {
    Restart(String),
    Fail(String),
}

impl Stop {
    fn restart(error: anyhow::Error) -> Self {
        Self::Restart(format!("{error:#}"))
    }
}

struct Normalisation<'a> {
    offset: &'a [f32],
    divisors: &'a [f32],
}

impl<'a> Normalisation<'a> {
    fn of(model: &'a LearnedMotionModel) -> Option<Self> {
        Some(Self {
            offset: model.offset()?,
            divisors: model.divisors()?,
        })
    }

    fn normalised(&self, index: usize, raw: f32) -> f32 {
        match (self.offset.get(index), self.divisors.get(index)) {
            (Some(offset), Some(divisor)) if divisor.is_finite() => (raw - offset) / divisor,
            _ => 0.0,
        }
    }

    fn raw(&self, normalised: &[f32]) -> Vec<f32> {
        normalised
            .iter()
            .zip(self.offset)
            .zip(self.divisors)
            .map(|((value, offset), divisor)| {
                if divisor.is_finite() {
                    value * divisor + offset
                } else {
                    *offset
                }
            })
            .collect()
    }
}

struct Candidate {
    features: Vec<f32>,
    latent: Vec<f32>,
}

impl Candidate {
    fn is_finite(&self) -> bool {
        self.features
            .iter()
            .chain(&self.latent)
            .all(|value| value.is_finite())
    }

    fn decompressed(&self, sources: &Sources) -> anyhow::Result<DecompressedPose> {
        sources.decompress(&self.features, &self.latent)
    }
}

struct Query {
    normalised: Vec<f32>,
    raw: Vec<f32>,
    simulation: Transform,
    trajectory: Vec<TrajectorySample>,
}

/// The per-player state of a learned motion matching node: the model's features and latent it plays, and the pose they decompress to.
pub struct LearnedMotionMatchingState {
    initialised: bool,
    failed: bool,
    untrained: bool,
    features: Vec<f32>,
    latent: Vec<f32>,
    schedule: SearchSchedule,
    pose: Pose,
    velocity: PoseVelocity,
    root_velocity: Vec3,
    root_angular_velocity: Vec3,
    blended: Pose,
    previous_blended: Pose,
    last_delta: f32,
    inertializer: Option<Inertializer>,
    output: AnimationFrame,
    query: Option<FeatureQuery>,
    last_projection: Option<LastProjection>,
    since_projection: f32,
    bone_indices: HashMap<Uuid, usize>,
    delta: RootMotion,
}

impl LearnedMotionMatchingState {
    pub(crate) fn new(search_period: f32) -> Self {
        Self {
            initialised: false,
            failed: false,
            untrained: false,
            features: Vec::new(),
            latent: Vec::new(),
            schedule: SearchSchedule::new(search_period),
            pose: Pose::identity(0),
            velocity: PoseVelocity::zero(0),
            root_velocity: Vec3::ZERO,
            root_angular_velocity: Vec3::ZERO,
            blended: Pose::identity(0),
            previous_blended: Pose::identity(0),
            last_delta: 0.0,
            inertializer: None,
            output: AnimationFrame::identity(0),
            query: None,
            last_projection: None,
            since_projection: 0.0,
            bone_indices: HashMap::new(),
            delta: RootMotion::IDENTITY,
        }
    }

    /// Whether the node has started from its model's start and plays.
    pub fn is_initialised(&self) -> bool {
        self.initialised
    }

    /// Whether the node stopped on a model it cannot play; it stays stopped.
    pub fn has_failed(&self) -> bool {
        self.failed
    }

    /// The normalised feature vector the node plays, as the model's Stepper and Projector left
    /// it; empty until the node starts.
    pub fn features(&self) -> &[f32] {
        &self.features
    }

    /// The local pose decompressed from the node's features and latent, on the model's skeleton,
    /// before blending.
    pub fn pose(&self) -> &Pose {
        &self.pose
    }

    /// The last search's query and projection; `None` before the first search, and after a
    /// search skipped for a trajectory with too few samples.
    pub fn last_projection(&self) -> Option<&LastProjection> {
        self.last_projection.as_ref()
    }

    pub(crate) fn describe(&self) -> Option<String> {
        if self.untrained {
            return Some("its model is not trained".into());
        }
        if self.failed {
            return None;
        }
        if !self.initialised {
            return Some("waiting for its model".into());
        }
        let last = self.last_projection.as_ref()?;
        let jumped = if last.jumped { " · jumped" } else { "" };
        Some(format!(
            "projected {:.2} s ago · distance {:.3}{jumped}",
            self.since_projection, last.distance
        ))
    }

    pub(crate) fn wait(&mut self) {
        self.delta = RootMotion::IDENTITY;
        self.untrained = false;
    }

    pub(crate) fn wait_untrained(&mut self) {
        self.delta = RootMotion::IDENTITY;
        if !self.untrained {
            warn!("LearnedMotionMatchingNode plays nothing: its model is not trained");
            self.untrained = true;
        }
    }

    pub(crate) fn delta(&self, bone_count: usize) -> RootMotion {
        if !self.initialised || self.output.len() != bone_count {
            return RootMotion::IDENTITY;
        }
        self.delta
    }

    pub(crate) fn write_output(&self, output: &mut AnimationFrame) -> bool {
        if !self.initialised || self.output.len() != output.len() {
            return false;
        }
        output.copy_from(&self.output);
        true
    }

    pub(crate) fn step(
        &mut self,
        node: &LearnedMotionMatchingNode,
        step: Step,
        blackboard: &AnimationBlackboard,
        sources: &Sources,
    ) {
        self.delta = RootMotion::IDENTITY;
        self.untrained = false;
        if self.failed {
            return;
        }
        let trajectory =
            blackboard.get::<MotionMatchingTrajectory>(MotionMatchingTrajectory::key());
        let played = if self.initialised {
            self.play(node, step, trajectory, sources)
                .or_else(|stop| self.recover(stop, step, sources))
        } else {
            self.start(step, sources)
        };
        match played {
            Ok(()) => self.show(node, step.delta_time, sources),
            Err(reason) => {
                error!("learned motion matching stopped: {reason}");
                self.failed = true;
                self.initialised = false;
            }
        }
    }

    fn recover(&mut self, stop: Stop, step: Step, sources: &Sources) -> Result<(), String> {
        match stop {
            Stop::Fail(reason) => Err(reason),
            Stop::Restart(reason) => {
                warn!("LearnedMotionMatchingNode restarts from its model's start: {reason}");
                self.start(step, sources)
            }
        }
    }

    fn prepare(&mut self, sources: &Sources) -> Result<(), String> {
        let model = sources.model;
        let bone_count = model
            .bone_count()
            .ok_or("the model was not loaded, so its networks are not built")?;
        if sources.skeleton.bone_count() != bone_count {
            return Err(format!(
                "the model's networks are for {bone_count} bones and its skeleton has {}",
                sources.skeleton.bone_count()
            ));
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
            return Err("no bone of the model's skeleton is in the player's skeleton".into());
        }
        if !model.can_build_queries() {
            return Err("a feature channel of the model is not live, so it builds no query".into());
        }
        let channels = model.live_channels().unwrap_or_default();
        self.query = Some(FeatureQuery::from_channels(
            channels
                .into_iter()
                .map(|channel| channel.dyn_clone())
                .collect(),
        ));
        self.output = AnimationFrame::new(Pose::from_joints(
            sources.player_skeleton.rest_pose.to_vec(),
        ));
        self.bone_indices = bone_indices;
        Ok(())
    }

    fn start(&mut self, step: Step, sources: &Sources) -> Result<(), String> {
        self.initialised = false;
        self.prepare(sources)?;
        let start = sources.model.start().ok_or("the model is not trained")?;
        let candidate = Candidate {
            features: start.features.clone(),
            latent: start.latent.clone(),
        };
        let decompressed = candidate
            .decompressed(sources)
            .map_err(|error| format!("the model's start cannot be decompressed: {error:#}"))?;
        let bone_count = decompressed.pose.len();
        let showing = self.blended.len() == bone_count
            && self
                .inertializer
                .as_ref()
                .is_some_and(|inertializer| inertializer.bone_count() == bone_count);
        if showing {
            self.transition_to(&decompressed, step.play_rate);
        } else {
            self.inertializer = Some(Inertializer::new(bone_count));
            self.blended = decompressed.pose.clone();
            self.previous_blended = decompressed.pose.clone();
            self.last_delta = 0.0;
        }
        self.adopt(candidate, decompressed);
        self.schedule.restart();
        self.last_projection = None;
        self.initialised = true;
        Ok(())
    }

    fn play(
        &mut self,
        node: &LearnedMotionMatchingNode,
        step: Step,
        trajectory: Option<&MotionMatchingTrajectory>,
        sources: &Sources,
    ) -> Result<(), Stop> {
        self.check_widths(sources)?;
        let dt = step.delta_time;
        self.schedule.tick(dt);
        self.since_projection += dt;
        self.advance(step, sources)?;

        let settings = node.search_settings();
        let forced = trajectory
            .and_then(|trajectory| trajectory.samples.first())
            .is_some_and(|first| self.schedule.forced(&settings, first, dt));
        let timer_due = self.schedule.timer_due(&settings);
        let mut candidate = None;
        if (timer_due || forced) && step.play_rate > 0.0 {
            candidate = self.search(node, step, trajectory, sources)?;
        }

        if let Some(candidate) = candidate {
            self.jump(candidate, step, sources)?;
        } else if step.played() > 0.0 {
            let decompressed = sources
                .decompress(&self.features, &self.latent)
                .map_err(Stop::restart)?;
            self.adopt_pose(decompressed);
        }
        self.delta = self.root_delta(step);
        Ok(())
    }

    fn check_widths(&self, sources: &Sources) -> Result<(), Stop> {
        let model = sources.model;
        let same = model.feature_dims() == Some(self.features.len())
            && model.latent_dims() == Some(self.latent.len())
            && sources.skeleton.bone_count() == self.pose.len();
        if same {
            Ok(())
        } else {
            Err(Stop::Restart(
                "its model was reloaded with other widths".into(),
            ))
        }
    }

    fn advance(&mut self, step: Step, sources: &Sources) -> Result<(), Stop> {
        let model = sources.model;
        let played = step.played();
        if played <= 0.0 {
            return Ok(());
        }
        let frames = played * model.rate().unwrap_or(0.0);
        let substeps = (frames.ceil() as usize).clamp(1, MAX_SUBSTEPS);
        let substep = played / substeps as f32;
        let features = self.features.len();
        let mut rates = vec![0.0; features + self.latent.len()];
        for _ in 0..substeps {
            model
                .step(&self.features, &self.latent, &mut rates)
                .map_err(Stop::restart)?;
            let (feature_rates, latent_rates) = rates.split_at(features);
            for (value, rate) in self.features.iter_mut().zip(feature_rates) {
                *value += rate * substep;
            }
            for (value, rate) in self.latent.iter_mut().zip(latent_rates) {
                *value += rate * substep;
            }
        }
        let finite = self
            .features
            .iter()
            .chain(&self.latent)
            .all(|value| value.is_finite());
        if finite {
            Ok(())
        } else {
            Err(Stop::Restart(
                "the stepper gave a value that is not finite".into(),
            ))
        }
    }

    fn build_query(
        &self,
        step: Step,
        trajectory: Option<&MotionMatchingTrajectory>,
        sources: &Sources,
    ) -> Result<Option<Query>, Stop> {
        let model = sources.model;
        let untrained = || Stop::Fail("the model is not trained".into());
        let normalisation = Normalisation::of(model).ok_or_else(untrained)?;
        let mut normalised = self.features.clone();
        let mut raw = normalisation.raw(&normalised);
        let Some(trajectory) = trajectory else {
            return Ok(Some(Query {
                normalised,
                raw,
                simulation: Transform::IDENTITY,
                trajectory: Vec::new(),
            }));
        };
        let settings = model.trajectory().ok_or_else(untrained)?;
        let channels = self
            .query
            .as_ref()
            .ok_or_else(|| Stop::Fail("the node has no query".into()))?;
        let simulation =
            Transform::from_translation_rotation(trajectory.translation, trajectory.rotation);
        let samples = trajectory.rescaled(step.play_rate);
        let mut extracted = vec![0.0; normalised.len()];
        match channels.write_trajectory(
            sources.skeleton,
            settings,
            &simulation,
            &samples,
            &mut extracted,
        ) {
            Ok(()) => {}
            Err(BakeError::TrajectoryTooShort { .. }) => return Ok(None),
            Err(error) => return Err(Stop::Fail(error.to_string())),
        }
        let mut start = 0;
        for channel in channels.channels() {
            let range = start..start + channel.dims();
            start = range.end;
            if channel.source() != ChannelSource::Trajectory {
                continue;
            }
            for index in range {
                raw[index] = extracted[index];
                normalised[index] = normalisation.normalised(index, extracted[index]);
            }
        }
        Ok(Some(Query {
            normalised,
            raw,
            simulation,
            trajectory: samples,
        }))
    }

    fn search(
        &mut self,
        node: &LearnedMotionMatchingNode,
        step: Step,
        trajectory: Option<&MotionMatchingTrajectory>,
        sources: &Sources,
    ) -> Result<Option<Candidate>, Stop> {
        let Some(query) = self.build_query(step, trajectory, sources)? else {
            self.last_projection = None;
            return Ok(None);
        };
        let features = self.features.len();
        let mut projected = vec![0.0; features + self.latent.len()];
        sources
            .model
            .project(&query.normalised, &mut projected)
            .map_err(Stop::restart)?;
        let latent = projected.split_off(features);
        let candidate = Candidate {
            features: projected,
            latent,
        };
        let from_query = squared_distance(&candidate.features, &query.normalised);
        let nearer = trajectory.is_none()
            || from_query < squared_distance(&self.features, &query.normalised);
        let moved = squared_distance(&candidate.features, &self.features);
        let jumps = nearer && moved > node.same_state_tolerance;
        let projected = Normalisation::of(sources.model)
            .map(|normalisation| normalisation.raw(&candidate.features))
            .unwrap_or_default();
        self.last_projection = Some(LastProjection {
            query: query.raw,
            projected,
            simulation: query.simulation,
            trajectory: query.trajectory,
            distance: from_query.sqrt(),
            jumped: false,
        });
        self.since_projection = 0.0;
        Ok(jumps.then_some(candidate))
    }

    fn jump(&mut self, candidate: Candidate, step: Step, sources: &Sources) -> Result<(), Stop> {
        if !candidate.is_finite() {
            return Err(Stop::Restart(
                "the projector gave a value that is not finite".into(),
            ));
        }
        let decompressed = candidate.decompressed(sources).map_err(Stop::restart)?;
        self.transition_to(&decompressed, step.play_rate);
        self.adopt(candidate, decompressed);
        if let Some(last) = self.last_projection.as_mut() {
            last.jumped = true;
        }
        Ok(())
    }

    fn transition_to(&mut self, destination: &DecompressedPose, play_rate: f32) {
        let source_velocity = if self.last_delta > 0.0 {
            PoseVelocity::between(&self.previous_blended, &self.blended, self.last_delta)
        } else {
            self.velocity.scaled(play_rate)
        };
        if let Some(inertializer) = self.inertializer.as_mut() {
            inertializer.transition(
                &self.blended,
                &source_velocity,
                &destination.pose,
                &destination.velocity.scaled(play_rate),
            );
        }
    }

    fn adopt(&mut self, candidate: Candidate, decompressed: DecompressedPose) {
        self.features = candidate.features;
        self.latent = candidate.latent;
        self.adopt_pose(decompressed);
    }

    fn adopt_pose(&mut self, decompressed: DecompressedPose) {
        self.pose = decompressed.pose;
        self.velocity = decompressed.velocity;
        self.root_velocity = decompressed.root_velocity;
        self.root_angular_velocity = decompressed.root_angular_velocity;
    }

    fn root_delta(&self, step: Step) -> RootMotion {
        let played = step.played();
        if played <= 0.0 {
            return RootMotion::IDENTITY;
        }
        RootMotion {
            translation: self.root_velocity * played,
            rotation: from_scaled_angle_axis(self.root_angular_velocity * played),
        }
    }

    fn show(&mut self, node: &LearnedMotionMatchingNode, dt: f32, sources: &Sources) {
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
}
