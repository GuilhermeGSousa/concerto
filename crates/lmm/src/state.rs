use concerto_animation::{
    blackboard::AnimationBlackboard,
    playback::{BoneMap, InertializedPose},
    pose::{AnimationFrame, Pose, RootMotion},
};
use concerto_foundation::{math::spring_damper::from_scaled_angle_axis, transform::Transform};
use concerto_mesh::Skeleton;
use concerto_motion_matching::{
    BakeError, ChannelSource, FeatureQuery, MotionMatchingTrajectory, SearchSchedule,
    TrajectorySample,
};
use log::{error, warn};

use crate::{
    decompressed::DecompressedPose,
    model::{Networks, TrainedModel},
    node::LearnedMotionMatchingNode,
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
    pub(crate) model: &'a TrainedModel,
    pub(crate) networks: Networks<'a>,
    pub(crate) skeleton: &'a Skeleton,
    pub(crate) player_skeleton: &'a Skeleton,
}

impl Sources<'_> {
    fn check(&self) -> anyhow::Result<()> {
        let bones = self.networks.check(self.model)?;
        anyhow::ensure!(
            self.skeleton.bone_count() == bones,
            "the decompressor writes {bones} bones and the model's skeleton has {}",
            self.skeleton.bone_count()
        );
        Ok(())
    }

    fn decompress(&self, features: &[f32], latent: &[f32]) -> anyhow::Result<DecompressedPose> {
        let rest = &self.skeleton.rest_pose;
        let mut values = vec![0.0; DecompressedPose::len_for(rest.len())];
        self.networks.decompress(features, latent, &mut values)?;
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    Loading,
    Untrained,
}

impl Wait {
    fn describe(self) -> &'static str {
        match self {
            Self::Loading => "waiting for its model",
            Self::Untrained => "its model is not trained",
        }
    }

    fn enter(self, from: Option<Self>) {
        if self == Self::Untrained && from != Some(self) {
            warn!("LearnedMotionMatchingNode plays nothing: its model is not trained");
        }
    }
}

enum Hold {
    Waiting(Wait),
    Mismatched(String),
}

impl Hold {
    fn wait(&self) -> Option<Wait> {
        match self {
            Self::Waiting(wait) => Some(*wait),
            Self::Mismatched(_) => None,
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Waiting(wait) => wait.describe().to_owned(),
            Self::Mismatched(reason) => format!("waiting for its model to reload: {reason}"),
        }
    }
}

enum Playback {
    Waiting(Wait),
    Playing(Box<Playing>),
    Failed,
}

/// The per-player state of a learned motion matching node: waiting for its model, playing it, or
/// stopped on one it cannot play.
pub struct LearnedMotionMatchingState {
    playback: Playback,
    delta: RootMotion,
}

impl LearnedMotionMatchingState {
    pub(crate) fn new() -> Self {
        Self {
            playback: Playback::Waiting(Wait::Loading),
            delta: RootMotion::IDENTITY,
        }
    }

    /// What the node plays, once it has started from its model's start.
    ///
    /// It stays while the node holds its pose because its model, a network or a skeleton is
    /// missing or being reloaded, and is `None` before the node starts and once it has failed.
    pub fn playing(&self) -> Option<&Playing> {
        match &self.playback {
            Playback::Playing(playing) => Some(playing),
            Playback::Waiting(_) | Playback::Failed => None,
        }
    }

    /// Whether the node stopped on a model it cannot play; it stays stopped.
    pub fn has_failed(&self) -> bool {
        matches!(self.playback, Playback::Failed)
    }

    pub(crate) fn describe(&self) -> Option<String> {
        match &self.playback {
            Playback::Waiting(wait) => Some(wait.describe().to_owned()),
            Playback::Playing(playing) => playing.describe(),
            Playback::Failed => None,
        }
    }

    pub(crate) fn wait(&mut self, wait: Wait) {
        self.delta = RootMotion::IDENTITY;
        match &mut self.playback {
            Playback::Waiting(current) => {
                wait.enter(Some(*current));
                *current = wait;
            }
            Playback::Playing(playing) => {
                wait.enter(playing.held.as_ref().and_then(Hold::wait));
                playing.held = Some(Hold::Waiting(wait));
            }
            Playback::Failed => {}
        }
    }

    pub(crate) fn delta(&self, bone_count: usize) -> RootMotion {
        match self.playing() {
            Some(playing) if playing.output.len() == bone_count => self.delta,
            _ => RootMotion::IDENTITY,
        }
    }

    pub(crate) fn write_output(&self, output: &mut AnimationFrame) {
        if let Some(playing) = self
            .playing()
            .filter(|playing| playing.output.len() == output.len())
        {
            output.copy_from(&playing.output);
        }
    }

    pub(crate) fn step(
        &mut self,
        node: &LearnedMotionMatchingNode,
        step: Step,
        blackboard: &AnimationBlackboard,
        sources: &Sources,
    ) {
        self.delta = RootMotion::IDENTITY;
        let trajectory =
            blackboard.get::<MotionMatchingTrajectory>(MotionMatchingTrajectory::key());
        let stepped = match &mut self.playback {
            Playback::Failed => return,
            Playback::Waiting(_) => Playing::start(node, sources).map(|mut playing| {
                playing.show(node, step.delta_time);
                self.playback = Playback::Playing(Box::new(playing));
            }),
            Playback::Playing(playing) => playing
                .step(node, step, trajectory, sources)
                .map(|delta| self.delta = delta),
        };
        if let Err(reason) = stepped {
            error!("learned motion matching stopped: {reason}");
            self.playback = Playback::Failed;
        }
    }
}

/// What a learned motion matching node plays: the model's features and latent, and the pose they
/// decompress to.
pub struct Playing {
    features: Vec<f32>,
    latent: Vec<f32>,
    schedule: SearchSchedule,
    decompressed: DecompressedPose,
    shown: InertializedPose,
    output: AnimationFrame,
    query: FeatureQuery,
    last_projection: Option<LastProjection>,
    since_projection: f32,
    bones: BoneMap,
    held: Option<Hold>,
}

impl Playing {
    /// The normalised feature vector the node plays, as the model's Stepper and Projector left
    /// it.
    pub fn features(&self) -> &[f32] {
        &self.features
    }

    /// The local pose decompressed from the node's features and latent, on the model's skeleton,
    /// before blending.
    pub fn pose(&self) -> &Pose {
        &self.decompressed.pose
    }

    /// The last search's query and projection; `None` before the first search, and after a
    /// search skipped for a trajectory with too few samples.
    pub fn last_projection(&self) -> Option<&LastProjection> {
        self.last_projection.as_ref()
    }

    fn describe(&self) -> Option<String> {
        if let Some(held) = &self.held {
            return Some(held.describe());
        }
        let last = self.last_projection.as_ref()?;
        let jumped = if last.jumped { " · jumped" } else { "" };
        Some(format!(
            "projected {:.2} s ago · distance {:.3}{jumped}",
            self.since_projection, last.distance
        ))
    }

    fn start(node: &LearnedMotionMatchingNode, sources: &Sources) -> Result<Self, String> {
        sources.check().map_err(|error| format!("{error:#}"))?;
        let bones = BoneMap::new(sources.skeleton, sources.player_skeleton)
            .ok_or("no bone of the model's skeleton is in the player's skeleton")?;
        let channels = sources
            .model
            .live_channels()
            .map_err(|error| error.to_string())?;
        let candidate = Candidate {
            features: sources.model.start.features.clone(),
            latent: sources.model.start.latent.clone(),
        };
        let decompressed = candidate
            .decompressed(sources)
            .map_err(|error| format!("the model's start cannot be decompressed: {error:#}"))?;
        let mut schedule = SearchSchedule::new(node.search_period);
        schedule.restart();
        Ok(Self {
            features: candidate.features,
            latent: candidate.latent,
            schedule,
            shown: InertializedPose::start(decompressed.pose.clone()),
            decompressed,
            output: AnimationFrame::new(Pose::from_joints(
                sources.player_skeleton.rest_pose.to_vec(),
            )),
            query: FeatureQuery::from_channels(
                channels
                    .into_iter()
                    .map(|channel| channel.dyn_clone())
                    .collect(),
            ),
            last_projection: None,
            since_projection: 0.0,
            bones,
            held: None,
        })
    }

    fn restart(
        &mut self,
        node: &LearnedMotionMatchingNode,
        step: Step,
        sources: &Sources,
    ) -> Result<(), String> {
        let mut fresh = Self::start(node, sources)?;
        std::mem::swap(&mut fresh.schedule, &mut self.schedule);
        fresh.schedule.restart();
        if self.pose().len() == fresh.pose().len() {
            self.transition_to(&fresh.decompressed, step.play_rate);
            std::mem::swap(&mut fresh.shown, &mut self.shown);
        }
        *self = fresh;
        Ok(())
    }

    fn step(
        &mut self,
        node: &LearnedMotionMatchingNode,
        step: Step,
        trajectory: Option<&MotionMatchingTrajectory>,
        sources: &Sources,
    ) -> Result<RootMotion, String> {
        if let Err(error) = sources.check() {
            self.held = Some(Hold::Mismatched(format!("{error:#}")));
            return Ok(RootMotion::IDENTITY);
        }
        self.held = None;
        let delta = match self.play(node, step, trajectory, sources) {
            Ok(delta) => delta,
            Err(Stop::Fail(reason)) => return Err(reason),
            Err(Stop::Restart(reason)) => {
                warn!("LearnedMotionMatchingNode restarts from its model's start: {reason}");
                self.restart(node, step, sources)?;
                RootMotion::IDENTITY
            }
        };
        self.show(node, step.delta_time);
        Ok(delta)
    }

    fn play(
        &mut self,
        node: &LearnedMotionMatchingNode,
        step: Step,
        trajectory: Option<&MotionMatchingTrajectory>,
        sources: &Sources,
    ) -> Result<RootMotion, Stop> {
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
            self.decompressed = sources
                .decompress(&self.features, &self.latent)
                .map_err(Stop::restart)?;
        }
        Ok(self.root_delta(step))
    }

    fn check_widths(&self, sources: &Sources) -> Result<(), Stop> {
        let model = sources.model;
        let same = model.feature_dims() == self.features.len()
            && model.latent_dims() == self.latent.len()
            && sources.skeleton.bone_count() == self.pose().len();
        if same {
            Ok(())
        } else {
            Err(Stop::Restart(
                "its model was reloaded with other widths".into(),
            ))
        }
    }

    fn advance(&mut self, step: Step, sources: &Sources) -> Result<(), Stop> {
        let played = step.played();
        if played <= 0.0 {
            return Ok(());
        }
        let frames = played * sources.model.rate;
        let substeps = (frames.ceil() as usize).clamp(1, MAX_SUBSTEPS);
        let substep = played / substeps as f32;
        let features = self.features.len();
        let mut rates = vec![0.0; features + self.latent.len()];
        for _ in 0..substeps {
            sources
                .networks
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
        let normalisation = &model.normalisation;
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
        let channels = &self.query;
        let simulation =
            Transform::from_translation_rotation(trajectory.translation, trajectory.rotation);
        let samples = trajectory.rescaled(step.play_rate);
        let mut extracted = vec![0.0; normalised.len()];
        match channels.write_trajectory(
            sources.skeleton,
            &model.trajectory,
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
            .networks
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
        let projected = sources.model.normalisation.raw(&candidate.features);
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
        self.features = candidate.features;
        self.latent = candidate.latent;
        self.decompressed = decompressed;
        if let Some(last) = self.last_projection.as_mut() {
            last.jumped = true;
        }
        Ok(())
    }

    fn transition_to(&mut self, destination: &DecompressedPose, play_rate: f32) {
        self.shown.transition(
            &destination.pose,
            &destination.velocity.scaled(play_rate),
            &self.decompressed.velocity.scaled(play_rate),
        );
    }

    fn root_delta(&self, step: Step) -> RootMotion {
        let played = step.played();
        if played <= 0.0 {
            return RootMotion::IDENTITY;
        }
        RootMotion {
            translation: self.decompressed.root_velocity * played,
            rotation: from_scaled_angle_axis(self.decompressed.root_angular_velocity * played),
        }
    }

    fn show(&mut self, node: &LearnedMotionMatchingNode, dt: f32) {
        self.shown.update(
            &self.decompressed.pose,
            &self.decompressed.velocity,
            node.blend_halflife,
            dt,
        );
        self.bones.write(self.shown.pose(), &mut self.output);
    }
}
