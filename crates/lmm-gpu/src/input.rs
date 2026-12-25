use std::{
    borrow::Cow,
    collections::{hash_map::Entry, HashMap},
};

use concerto_ecs::{
    query::change_detection::DetectChanges, Component, Query, Res, ResMut, Resource,
};
use concerto_foundation::{
    assets::{asset_store::AssetStore, AssetId},
    time::Time,
    transform::Transform,
};
use concerto_lmm::LearnedMotionModel;
use concerto_mesh::Skeleton;
use concerto_motion_matching::{
    BakeError, ChannelSource, FeatureChannel, FeatureQuery, MotionMatchingTrajectory,
    PredictedTrajectory, SearchSchedule, TrajectorySample,
};
use log::warn;

use crate::{skeleton::GpuSkeleton, status::GpuSkeletonStatus};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GpuSearch {
    #[default]
    None,
    Current,
    Trajectory,
}

#[derive(Component, Default)]
pub(crate) struct GpuSkeletonInput {
    pub(crate) dt: f32,
    pub(crate) play_rate: f32,
    pub(crate) search: GpuSearch,
    pub(crate) query: Vec<f32>,
    schedule: Option<SearchSchedule>,
    scheduled_for: Option<AssetId>,
}

impl GpuSkeletonInput {
    fn rest(&mut self) {
        self.dt = 0.0;
        self.play_rate = 0.0;
        self.search = GpuSearch::None;
        self.schedule = None;
    }

    fn search_is_due(
        &mut self,
        character: &GpuSkeleton,
        dt: f32,
        play_rate: f32,
        first: Option<&TrajectorySample>,
    ) -> bool {
        let model = Some(character.model.id());
        if self.scheduled_for != model {
            self.scheduled_for = model;
            self.schedule = None;
        }
        let Some(schedule) = &mut self.schedule else {
            let mut schedule = SearchSchedule::new(character.search_period);
            schedule.restart();
            self.schedule = Some(schedule);
            return false;
        };
        schedule.tick(dt);
        let settings = character.search_settings();
        let forced = first.is_some_and(|first| schedule.forced(&settings, first, dt));
        let timer_due = schedule.timer_due(&settings);
        (timer_due || forced) && play_rate > 0.0
    }
}

struct ModelQuery {
    channels: FeatureQuery,
    raw: Vec<f32>,
    warned: bool,
}

impl ModelQuery {
    fn new(channels: Vec<&dyn FeatureChannel>) -> Self {
        Self {
            channels: FeatureQuery::from_channels(
                channels
                    .into_iter()
                    .map(|channel| channel.dyn_clone())
                    .collect(),
            ),
            raw: Vec::new(),
            warned: false,
        }
    }

    fn write(
        &mut self,
        model: &LearnedMotionModel,
        skeleton: &Skeleton,
        trajectory: &MotionMatchingTrajectory,
        play_rate: f32,
        query: &mut Vec<f32>,
    ) -> GpuSearch {
        let simulation =
            Transform::from_translation_rotation(trajectory.translation, trajectory.rotation);
        let samples = if play_rate == 1.0 {
            Cow::Borrowed(trajectory.samples.as_slice())
        } else {
            Cow::Owned(trajectory.rescaled(play_rate))
        };
        self.raw.resize(model.feature_dims(), 0.0);
        match self.channels.write_trajectory(
            skeleton,
            &model.trajectory,
            &simulation,
            &samples,
            &mut self.raw,
        ) {
            Ok(()) => {}
            Err(BakeError::TrajectoryTooShort { .. }) => return GpuSearch::None,
            Err(error) => {
                if !std::mem::replace(&mut self.warned, true) {
                    warn!("the GPU skeletons of a model skip their searches: {error}");
                }
                return GpuSearch::None;
            }
        }
        query.clear();
        query.resize(model.feature_dims(), 0.0);
        let mut start = 0;
        for channel in self.channels.channels() {
            let range = start..start + channel.dims();
            start = range.end;
            if channel.source() != ChannelSource::Trajectory {
                continue;
            }
            for index in range {
                query[index] = model.normalisation.normalised(index, self.raw[index]);
            }
        }
        GpuSearch::Trajectory
    }
}

#[derive(Resource, Default)]
pub(crate) struct ModelQueries {
    by_model: HashMap<AssetId, ModelQuery>,
}

impl ModelQueries {
    fn search(
        &mut self,
        character: &GpuSkeleton,
        play_rate: f32,
        predicted: Option<&PredictedTrajectory>,
        sources: Sources,
        query: &mut Vec<f32>,
    ) -> GpuSearch {
        let Some(predicted) = predicted else {
            return GpuSearch::Current;
        };
        let Some(model) = sources.models.get(&character.model) else {
            return GpuSearch::None;
        };
        let Some(skeleton) = sources.skeletons.get(&model.skeleton) else {
            return GpuSearch::None;
        };
        let channels = match self.by_model.entry(character.model.id()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Ok(channels) = model.live_channels() else {
                    return GpuSearch::None;
                };
                entry.insert(ModelQuery::new(channels))
            }
        };
        channels.write(model, skeleton, &predicted.trajectory, play_rate, query)
    }
}

#[derive(Clone, Copy)]
struct Sources<'a> {
    models: &'a AssetStore<LearnedMotionModel>,
    skeletons: &'a AssetStore<Skeleton>,
}

pub(crate) fn prepare_gpu_skeleton_inputs(
    time: Res<Time>,
    models: Res<AssetStore<LearnedMotionModel>>,
    skeletons: Res<AssetStore<Skeleton>>,
    mut queries: ResMut<ModelQueries>,
    mut characters: Query<(
        &GpuSkeleton,
        &GpuSkeletonStatus,
        &mut GpuSkeletonInput,
        Option<&PredictedTrajectory>,
    )>,
) {
    if models.is_changed() {
        queries.by_model.clear();
    }
    let sources = Sources {
        models: &models,
        skeletons: &skeletons,
    };
    let dt = time.delta().as_secs_f32();
    for (character, status, mut input, predicted) in characters.iter_mut() {
        let input = &mut **input;
        if *status != GpuSkeletonStatus::Playing {
            input.rest();
            continue;
        }
        let play_rate = character.effective_play_rate();
        let first = predicted.and_then(|predicted| predicted.trajectory.samples.first());
        let due = input.search_is_due(character, dt, play_rate, first);
        input.dt = dt;
        input.play_rate = play_rate;
        input.search = if due {
            queries.search(character, play_rate, predicted, sources, &mut input.query)
        } else {
            GpuSearch::None
        };
    }
}
