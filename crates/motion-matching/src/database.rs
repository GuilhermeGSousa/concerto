use concerto_asset_format::Tagged;
use std::fmt;
use std::ops::Range;

use anyhow::Context;
use concerto_animation::clip::AnimationClip;
use concerto_animation::mirror::{MirrorError, PoseMirror};
use concerto_foundation::assets::{
    asset_server::AssetLoadContext,
    derived::{DerivedData, DerivedDataCache, DerivedInputs},
    handle::AssetHandle,
    Asset, AssetId, CreatableAsset, LoadableAsset,
};
use concerto_foundation::math::spring_damper::angular_velocity;
use concerto_foundation::transform::Transform;
use concerto_mesh::{JointPose, Skeleton};
use concerto_reflect::TypeRegistry;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::bake::{model_pose, reexpress_roots, sample_pose};
use crate::channel::{BodyMotion, FeatureChannel, FeatureChannelData};
use crate::definition::{
    MirrorAxis, MotionEntry, SimulationBoneSettings, SpanSource, TrajectorySettings,
};
use crate::features::reference_channels;
use crate::simulation::TrajectorySample;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Span {
    offset: usize,
    dims: usize,
}

impl Span {
    pub(crate) fn new(offset: usize, dims: usize) -> Self {
        Self { offset, dims }
    }

    pub(crate) fn dims(&self) -> usize {
        self.dims
    }

    pub(crate) fn range(&self) -> Range<usize> {
        self.offset..self.offset + self.dims
    }
}

/// What a bake computes from a motion database's inputs.
///
/// It holds the per-frame features and simulation bone, where each span's
/// frames sit and which entry and range it came from, and the normalization.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BakedDatabase {
    bone_count: usize,
    frame_count: usize,
    range_starts: Vec<usize>,
    range_stops: Vec<usize>,
    clip_starts: Vec<f32>,
    sources: Vec<SpanSource>,
    simulation: Vec<(Vec3, Quat)>,
    features: Vec<f32>,
    feature_dims: usize,
    spans: Vec<Span>,
    offset: Vec<f32>,
    deviations: Vec<f32>,
}

impl BakedDatabase {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        bone_count: usize,
        frame_count: usize,
        range_starts: Vec<usize>,
        range_stops: Vec<usize>,
        clip_starts: Vec<f32>,
        sources: Vec<SpanSource>,
        simulation: Vec<(Vec3, Quat)>,
        features: Vec<f32>,
        feature_dims: usize,
        spans: Vec<Span>,
        offset: Vec<f32>,
        deviations: Vec<f32>,
    ) -> Self {
        Self {
            bone_count,
            frame_count,
            range_starts,
            range_stops,
            clip_starts,
            sources,
            simulation,
            features,
            feature_dims,
            spans,
            offset,
            deviations,
        }
    }

    fn fits(&self, database: &MotionDatabase) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.spans.len() == database.channels.len(),
            "the blob has {} channels, the database {}",
            self.spans.len(),
            database.channels.len()
        );
        anyhow::ensure!(
            self.range_starts.len() == database.planned_spans(),
            "the blob has {} spans, the database {}",
            self.range_starts.len(),
            database.planned_spans()
        );
        Ok(())
    }

    fn span_frames(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.range_starts
            .iter()
            .zip(&self.range_stops)
            .map(|(start, stop)| *start..*stop)
    }

    fn span_of(&self, frame: usize) -> Option<usize> {
        self.span_frames().position(|range| range.contains(&frame))
    }

    fn range_of(&self, frame: usize) -> Option<Range<usize>> {
        self.span_frames().nth(self.span_of(frame)?)
    }

    fn simulation(&self, frame: usize) -> Option<Transform> {
        let (translation, rotation) = self.simulation.get(frame)?;
        Some(Transform::from_translation_rotation(
            *translation,
            *rotation,
        ))
    }
}

/// The baked span a database frame sits in and the clip time the frame plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipTime {
    /// The index of the baked span.
    pub span: usize,
    /// The time the frame plays, in seconds from the clip's start.
    pub seconds: f32,
}

/// A motion database.
///
/// It holds the clips, sampling, simulation bone, trajectory and feature
/// channels it is built from, and once derived, the baked frames.
///
/// The bake lays the frames out in spans, one per range of each entry in
/// order, and one for an entry with no range. A span is a continuous run of
/// frames of one clip.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct MotionDatabase {
    /// The skeleton the clips animate.
    pub skeleton: AssetHandle<Skeleton>,
    /// The clips to bake, in order.
    pub entries: Vec<MotionEntry>,
    /// The frames baked per second of database time; positive.
    pub rate: f32,
    /// How many seconds of clip each second of database time covers; positive, 1 plays clips as
    /// authored.
    pub speed: f32,
    /// Which joints place and orient the simulation bone.
    pub simulation: SimulationBoneSettings,
    /// How the trajectory the channels see is sampled.
    pub trajectory: TrajectorySettings,
    /// The feature channels, in the order their values are stored per frame.
    pub channels: Vec<FeatureChannelData>,
    /// The plane mirrored entries are mirrored across.
    pub mirror_axis: MirrorAxis,
    /// The baked frames, once derived; not saved with the definition.
    #[tagged(skip)]
    pub baked: Option<BakedDatabase>,
}

const DEVIATION_FLOOR: f32 = 1e-6;

impl Default for MotionDatabase {
    fn default() -> Self {
        Self {
            skeleton: AssetHandle::default(),
            entries: Vec::new(),
            rate: 60.0,
            speed: 1.1,
            simulation: SimulationBoneSettings::default(),
            trajectory: TrajectorySettings::default(),
            channels: reference_channels(),
            mirror_axis: MirrorAxis::X,
            baked: None,
        }
    }
}

impl MotionDatabase {
    /// This database with `baked` as its computed part, for code that bakes inline.
    pub fn with_baked(mut self, baked: BakedDatabase) -> Self {
        self.baked = Some(baked);
        self
    }

    /// Whether the computed part is present.
    pub fn is_baked(&self) -> bool {
        self.baked.is_some()
    }

    /// Builds every stored channel into a live one.
    ///
    /// # Errors
    ///
    /// Returns the error of the first channel that can't be built, as
    /// [`FeatureChannelData::load`] gives it.
    pub fn load_channels(&mut self, registry: &TypeRegistry) -> Result<(), BakeError> {
        self.channels
            .iter_mut()
            .try_for_each(|channel| channel.load(registry))
    }

    /// The live channels, in order.
    ///
    /// # Errors
    ///
    /// Returns [`BakeError::UnloadedChannel`] for the first channel not yet loaded.
    pub fn live_channels(&self) -> Result<Vec<&dyn FeatureChannel>, BakeError> {
        self.channels
            .iter()
            .map(FeatureChannelData::channel)
            .collect()
    }

    /// Checks that every loaded channel's weight is positive and finite, which a search needs.
    ///
    /// # Errors
    ///
    /// Returns [`BakeError::InvalidWeight`] with the first weight that is not.
    pub fn check_weights(&self) -> Result<(), BakeError> {
        self.channels
            .iter()
            .filter_map(|channel| channel.channel().ok())
            .map(|channel| channel.weight())
            .find(|weight| !(weight.is_finite() && *weight > 0.0))
            .map_or(Ok(()), |weight| Err(BakeError::InvalidWeight(weight)))
    }

    /// One clip per entry, in entry order.
    pub fn clips(&self) -> impl Iterator<Item = &AssetHandle<AnimationClip>> + '_ {
        self.entries.iter().map(|entry| &entry.clip)
    }

    /// The number of baked frames.
    pub fn frame_count(&self) -> Option<usize> {
        Some(self.baked.as_ref()?.frame_count)
    }

    /// The skeleton's bone count at bake time.
    pub fn bone_count(&self) -> Option<usize> {
        Some(self.baked.as_ref()?.bone_count)
    }

    /// The length of one feature vector.
    pub fn feature_dims(&self) -> Option<usize> {
        Some(self.baked.as_ref()?.feature_dims)
    }

    /// The feature indices channel `channel` wrote.
    pub fn channel_range(&self, channel: usize) -> Option<Range<usize>> {
        Some(self.baked.as_ref()?.spans.get(channel)?.range())
    }

    /// The number of spans the definition asks a bake for: one per range, and one for an entry
    /// with no range.
    pub fn planned_spans(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| entry.ranges.len().max(1))
            .sum()
    }

    /// The number of baked spans.
    pub fn span_count(&self) -> Option<usize> {
        Some(self.baked.as_ref()?.range_starts.len())
    }

    /// The database frames of every span, in span order.
    pub fn spans(&self) -> Option<impl Iterator<Item = Range<usize>> + '_> {
        Some(self.baked.as_ref()?.span_frames())
    }

    /// The number of frames span `span` baked.
    pub fn frames_of_span(&self, span: usize) -> Option<usize> {
        self.spans()?.nth(span).map(|range| range.len())
    }

    /// The index of the span that contains `frame`.
    pub fn span_of(&self, frame: usize) -> Option<usize> {
        self.baked.as_ref()?.span_of(frame)
    }

    /// The entry and the range that span `span` was baked from.
    pub fn span_source(&self, span: usize) -> Option<SpanSource> {
        self.baked.as_ref()?.sources.get(span).copied()
    }

    /// The baked spans of entry `entry`, in the order of its ranges; none before the database is
    /// derived.
    pub fn spans_of_entry(&self, entry: usize) -> impl Iterator<Item = usize> + '_ {
        self.baked
            .iter()
            .flat_map(|baked| baked.sources.iter().enumerate())
            .filter(move |(_, source)| source.entry == entry)
            .map(|(span, _)| span)
    }

    /// The database frames of the span that contains `frame`.
    pub fn range_of(&self, frame: usize) -> Option<Range<usize>> {
        self.baked.as_ref()?.range_of(frame)
    }

    /// The simulation bone's velocities at `frame`, by central difference and one-sided at the ends of its range.
    pub fn body_motion(&self, frame: usize) -> Option<BodyMotion> {
        let range = self.range_of(frame)?;
        let previous = if frame > range.start {
            frame - 1
        } else {
            frame
        };
        let next = if frame + 1 < range.end {
            frame + 1
        } else {
            frame
        };
        if previous == next {
            return Some(BodyMotion::default());
        }
        let dt = (next - previous) as f32 / self.rate;
        let previous = self.simulation_bone(previous)?;
        let next = self.simulation_bone(next)?;
        Some(BodyMotion {
            velocity: (next.translation - previous.translation) / dt,
            angular_velocity: angular_velocity(next.rotation, previous.rotation, dt),
        })
    }

    /// The trajectory samples of `frame` as the bake saw them.
    ///
    /// They are in sample order, and a sample past the end of the frame's
    /// range is clamped to its last frame.
    pub fn trajectory_samples(&self, frame: usize) -> Option<Vec<TrajectorySample>> {
        let range = self.range_of(frame)?;
        (0..self.trajectory.sample_count)
            .map(|sample| {
                let target = frame
                    .saturating_add(self.trajectory.frame_offset(sample, self.rate))
                    .min(range.end - 1);
                let simulation = self.simulation_bone(target)?;
                Some(TrajectorySample {
                    position: simulation.translation,
                    velocity: self.body_motion(target)?.velocity,
                    rotation: simulation.rotation,
                })
            })
            .collect()
    }

    /// The span of `frame` and the clip time in seconds that the frame plays.
    pub fn clip_time(&self, frame: usize) -> Option<ClipTime> {
        let baked = self.baked.as_ref()?;
        let span = baked.span_of(frame)?;
        let offset = (frame - baked.range_starts[span]) as f32 * self.speed / self.rate;
        Some(ClipTime {
            span,
            seconds: baked.clip_starts[span] + offset,
        })
    }

    /// The local pose of `frame`, sampled from its clip with each parentless bone re-expressed under the simulation bone.
    ///
    /// `clips` holds one clip per entry, in entry order.
    ///
    /// # Errors
    ///
    /// Returns [`BakeError::NotBaked`] before the database is derived,
    /// [`BakeError::BoneCountMismatch`] or [`BakeError::ClipCountMismatch`]
    /// when `skeleton` or `clips` do not match the bake,
    /// [`BakeError::FrameOutOfRange`] for a frame outside the baked frames, and
    /// [`BakeError::Mirror`] when a mirrored entry's pose cannot be mirrored.
    pub fn pose(
        &self,
        frame: usize,
        skeleton: &Skeleton,
        clips: &[&AnimationClip],
    ) -> Result<Vec<JointPose>, BakeError> {
        let baked = self.baked.as_ref().ok_or(BakeError::NotBaked)?;
        if skeleton.bone_count() != baked.bone_count {
            return Err(BakeError::BoneCountMismatch {
                expected: baked.bone_count,
                actual: skeleton.bone_count(),
            });
        }
        if clips.len() != self.entries.len() {
            return Err(BakeError::ClipCountMismatch {
                expected: self.entries.len(),
                actual: clips.len(),
            });
        }
        let out_of_range = BakeError::FrameOutOfRange {
            frame,
            frame_count: baked.frame_count,
        };
        let time = self.clip_time(frame).ok_or(out_of_range.clone())?;
        let entry = baked
            .sources
            .get(time.span)
            .ok_or(out_of_range.clone())?
            .entry;
        let clip = clips.get(entry).ok_or(out_of_range.clone())?;
        let simulation = baked.simulation(frame).ok_or(out_of_range)?;
        let mut local = sample_pose(skeleton, clip, time.seconds);
        if self.entries.get(entry).is_some_and(|entry| entry.mirrored) {
            let sampled = local.clone();
            PoseMirror::new(skeleton, self.mirror_axis.normal())
                .and_then(|mirror| mirror.mirror_into(&sampled, &mut local))
                .map_err(BakeError::Mirror)?;
        }
        let model = model_pose(skeleton, &local);
        reexpress_roots(skeleton, &mut local, &model, simulation);
        Ok(local)
    }

    /// The model-space simulation bone of `frame`.
    pub fn simulation_bone(&self, frame: usize) -> Option<Transform> {
        self.baked.as_ref()?.simulation(frame)
    }

    /// The feature vector of `frame`.
    pub fn features(&self, frame: usize) -> Option<&[f32]> {
        let baked = self.baked.as_ref()?;
        let dims = baked.feature_dims;
        baked.features.get(frame * dims..(frame + 1) * dims)
    }

    /// The mean of every feature dimension over all frames.
    pub fn offset(&self) -> Option<&[f32]> {
        Some(&self.baked.as_ref()?.offset)
    }

    /// The mean standard deviation of each channel's group, one per channel in order.
    pub fn deviations(&self) -> Option<&[f32]> {
        Some(&self.baked.as_ref()?.deviations)
    }

    /// The bytes held by the feature, simulation and span arrays.
    pub fn size_in_bytes(&self) -> Option<usize> {
        let baked = self.baked.as_ref()?;
        Some(
            size_of_val(baked.features.as_slice())
                + size_of_val(baked.simulation.as_slice())
                + size_of_val(baked.range_starts.as_slice())
                + size_of_val(baked.range_stops.as_slice())
                + size_of_val(baked.clip_starts.as_slice())
                + size_of_val(baked.sources.as_slice()),
        )
    }

    fn weighted_spans(&self) -> Option<Vec<(Range<usize>, f32, f32)>> {
        let baked = self.baked.as_ref()?;
        if baked.spans.len() != self.channels.len() {
            return None;
        }
        baked
            .spans
            .iter()
            .zip(&baked.deviations)
            .zip(&self.channels)
            .map(|((span, deviation), channel)| {
                let weight = channel.channel().ok()?.weight();
                (weight.is_finite() && weight > 0.0).then(|| (span.range(), *deviation, weight))
            })
            .collect()
    }

    /// The divisor of every feature dimension.
    ///
    /// Each is its group's floored deviation over the weight its live channel
    /// has now.
    pub fn scales(&self) -> Option<Vec<f32>> {
        let mut scales = vec![1.0; self.feature_dims()?];
        for (range, deviation, weight) in self.weighted_spans()? {
            scales[range].fill(deviation.max(DEVIATION_FLOOR) / weight);
        }
        Some(scales)
    }

    /// What [`normalise`](Self::normalise) divides every feature dimension by.
    ///
    /// Each is the dimension's value in [`scales`](Self::scales), except in a
    /// group whose deviation is below `1e-6`, where it is infinite, so that
    /// the group normalises to 0. `None` when the database is not baked, a
    /// channel is not loaded or has an invalid weight.
    pub fn divisors(&self) -> Option<Vec<f32>> {
        let mut divisors = self.scales()?;
        for (range, deviation, _) in self.weighted_spans()? {
            if deviation < DEVIATION_FLOOR {
                divisors[range].fill(f32::INFINITY);
            }
        }
        Some(divisors)
    }

    /// Subtracts the offset and divides by the scale in place.
    ///
    /// A group with no deviation becomes 0. `None` when the database is not
    /// baked, a channel is not loaded or has an invalid weight, or `features`
    /// is shorter than a feature vector.
    pub fn normalise(&self, features: &mut [f32]) -> Option<()> {
        let scales = self.scales()?;
        let offset = self.offset()?;
        for (range, deviation, _) in self.weighted_spans()? {
            if deviation < DEVIATION_FLOOR {
                features.get_mut(range)?.fill(0.0);
                continue;
            }
            for dim in range {
                let value = *features.get(dim)?;
                features[dim] = (value - offset[dim]) / scales[dim];
            }
        }
        Some(())
    }

    /// The feature vector of `frame` after [`normalise`](Self::normalise).
    pub fn normalised_features(&self, frame: usize) -> Option<Vec<f32>> {
        let mut features = self.features(frame)?.to_vec();
        self.normalise(&mut features)?;
        Some(features)
    }

    /// This database with its baked part derived from `inputs`, as a load derives it, without a load.
    ///
    /// `inputs` holds the database's [`derived_inputs`](DerivedData::derived_inputs),
    /// read with [`DerivedInputs::read`], and the channels are live. A blob
    /// that `cache` holds under the database's
    /// [`derived_key`](DerivedData::derived_key) is applied when it fits.
    /// Otherwise the blob is derived, stored in `cache` and applied, after a
    /// warning when it replaces a cached one that did not fit. With no
    /// `cache` the blob is derived every time and stored nowhere.
    ///
    /// `progress(finished, total)` is called only when the blob is derived:
    /// once with 0 and [`planned_spans`](Self::planned_spans) before the
    /// derive starts, then as [`derive`](DerivedData::derive) calls it.
    ///
    /// # Errors
    ///
    /// Returns an error when `inputs` lacks the skeleton or a clip, the
    /// derive fails, or the blob just derived does not fit the database.
    pub fn derived_with(
        mut self,
        inputs: &DerivedInputs,
        cache: Option<&DerivedDataCache>,
        progress: &mut dyn FnMut(usize, usize),
    ) -> anyhow::Result<Self> {
        let name = Self::name();
        let key = self.derived_key(inputs)?;
        if let Some(blob) = cache.and_then(|cache| cache.get(name, Self::DERIVED_VERSION, key)) {
            match self.apply_derived(&blob) {
                Ok(()) => return Ok(self),
                Err(error) => log::warn!("discarding the cached {name} blob {key:016x}: {error:#}"),
            }
        }
        progress(0, self.planned_spans());
        let blob = self.derive(inputs, progress)?;
        if let Some(cache) = cache {
            cache.put(name, Self::DERIVED_VERSION, key, &blob);
        }
        self.apply_derived(&blob)?;
        Ok(self)
    }

    fn input_bytes<'a>(&self, inputs: &'a DerivedInputs, id: AssetId) -> anyhow::Result<&'a [u8]> {
        inputs
            .bytes(id)
            .with_context(|| format!("motion database input {id:?} was not read"))
    }
}

impl Asset for MotionDatabase {
    fn name() -> &'static str {
        "MotionDatabase"
    }
}

impl CreatableAsset for MotionDatabase {
    fn new_asset() -> Self {
        Self::default()
    }
}

impl LoadableAsset for MotionDatabase {
    fn on_load(&mut self, context: &AssetLoadContext) -> anyhow::Result<()> {
        let server = context.asset_server();
        self.skeleton = server.load(self.skeleton.id());
        for entry in &mut self.entries {
            entry.clip = server.load(entry.clip.id());
        }
        let registry = context.type_registry().read();
        for channel in &mut self.channels {
            if let Err(error) = channel.load(&registry) {
                log::warn!("motion database {:?}: {error}", context.asset_id());
            }
        }
        if let Err(error) = self.check_weights() {
            log::warn!(
                "motion database {:?} searches nothing: {error}",
                context.asset_id()
            );
        }
        Ok(())
    }
}

impl DerivedData for MotionDatabase {
    const DERIVED_VERSION: u32 = 3;

    fn derived_inputs(&self) -> Vec<AssetId> {
        std::iter::once(self.skeleton.id())
            .chain(self.clips().map(AssetHandle::id))
            .collect()
    }

    fn derived_key(&self, inputs: &DerivedInputs) -> anyhow::Result<u64> {
        let skeleton = self.input_bytes(inputs, self.skeleton.id())?;
        let clips = self
            .clips()
            .map(|clip| self.input_bytes(inputs, clip.id()))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(self.weightless_hash(skeleton, &clips))
    }

    fn derive(
        &self,
        inputs: &DerivedInputs,
        progress: &mut dyn FnMut(usize, usize),
    ) -> anyhow::Result<Vec<u8>> {
        let skeleton: Skeleton = inputs.decode(self.skeleton.id())?;
        let clips = self
            .clips()
            .map(|clip| inputs.decode::<AnimationClip>(clip.id()))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let clips: Vec<&AnimationClip> = clips.iter().collect();
        let baked = self.bake_with_progress(&skeleton, &clips, progress)?;
        bincode::serialize(&baked).context("failed to encode a baked motion database")
    }

    fn apply_derived(&mut self, blob: &[u8]) -> anyhow::Result<()> {
        let baked: BakedDatabase =
            bincode::deserialize(blob).context("failed to decode a baked motion database")?;
        baked.fits(self)?;
        self.baked = Some(baked);
        Ok(())
    }
}

/// Why a motion database could not be baked, or a baked frame's pose could not be sampled.
#[derive(Clone, Debug, PartialEq)]
pub enum BakeError {
    /// The skeleton has no joint of this name.
    MissingJoint(String),
    /// An entry's clip animates none of the skeleton's bones.
    ClipHasNoBones {
        /// The entry's index.
        entry: usize,
    },
    /// The number of clips given is not the number of entries.
    ClipCountMismatch {
        /// The number of entries.
        expected: usize,
        /// The number of clips given.
        actual: usize,
    },
    /// A skeleton or pose has a different number of bones than the database.
    BoneCountMismatch {
        /// The database's bone count.
        expected: usize,
        /// The bone count given.
        actual: usize,
    },
    /// A frame index is past the baked frames.
    FrameOutOfRange {
        /// The frame asked for.
        frame: usize,
        /// The number of baked frames.
        frame_count: usize,
    },
    /// A channel's type is not registered as a feature channel.
    UnregisteredChannel(String),
    /// A channel is still stored, not yet built against a type registry.
    UnloadedChannel(String),
    /// A channel could not be built, or does not fit the skeleton or trajectory.
    ChannelValue {
        /// The channel's type name.
        type_name: String,
        /// Why it failed.
        reason: String,
    },
    /// A range of an entry, or its whole clip, bakes fewer than 2 frames.
    RangeTooShort {
        /// The entry's index.
        entry: usize,
        /// The index of the range in the entry; `None` for a whole clip.
        range: Option<usize>,
        /// The frames it would bake.
        frames: usize,
    },
    /// A range of an entry is outside its clip or does not start before it ends, or a whole clip
    /// has no length.
    InvalidRange {
        /// The entry's index.
        entry: usize,
        /// The index of the range in the entry; `None` for a whole clip.
        range: Option<usize>,
    },
    /// A smoothing window other than 1 is even or not greater than 3.
    InvalidWindow {
        /// The setting's name.
        name: &'static str,
        /// The window given, in frames.
        window: usize,
    },
    /// The rate is not positive.
    InvalidRate(f32),
    /// The speed is not positive.
    InvalidSpeed(f32),
    /// The trajectory's sample interval is not positive.
    InvalidSampleDt(f32),
    /// A channel's weight is not positive and finite.
    InvalidWeight(f32),
    /// A feature query has a different number of channels than the database.
    ChannelCountMismatch {
        /// The query's channel count.
        expected: usize,
        /// The database's channel count.
        actual: usize,
    },
    /// A channel reads more trajectory samples than the trajectory has.
    TrajectoryTooShort {
        /// The samples the channel reads.
        needed: usize,
        /// The samples the trajectory has.
        actual: usize,
    },
    /// A query was asked of one pose for a database whose simulation bone is smoothed, which no single pose reproduces.
    SmoothedSimulation,
    /// A mirrored entry's pose cannot be mirrored.
    Mirror(MirrorError),
    /// The database has not been derived yet.
    NotBaked,
}

impl fmt::Display for BakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BakeError::MissingJoint(name) => write!(f, "the skeleton has no joint `{name}`"),
            BakeError::ClipHasNoBones { entry } => {
                write!(
                    f,
                    "the clip of entry {entry} animates none of the skeleton's bones"
                )
            }
            BakeError::ClipCountMismatch { expected, actual } => {
                write!(f, "{actual} clips given for {expected} entries")
            }
            BakeError::BoneCountMismatch { expected, actual } => {
                write!(f, "the database has {expected} bones, {actual} given")
            }
            BakeError::FrameOutOfRange { frame, frame_count } => {
                write!(f, "frame {frame} is outside the {frame_count} baked frames")
            }
            BakeError::UnregisteredChannel(name) => {
                write!(f, "feature channel type `{name}` is not registered")
            }
            BakeError::UnloadedChannel(name) => {
                write!(
                    f,
                    "feature channel `{name}` has not been loaded against a type registry"
                )
            }
            BakeError::ChannelValue { type_name, reason } => {
                write!(f, "feature channel `{type_name}` cannot be built: {reason}")
            }
            BakeError::RangeTooShort {
                entry,
                range,
                frames,
            } => {
                let source = SpanSource {
                    entry: *entry,
                    range: *range,
                };
                write!(f, "{source}: bakes {frames} frames, at least 2 are needed")
            }
            BakeError::InvalidRange { entry, range } => {
                let source = SpanSource {
                    entry: *entry,
                    range: *range,
                };
                write!(
                    f,
                    "{source}: the range is outside its clip or starts at or after its end"
                )
            }
            BakeError::InvalidWindow { name, window } => {
                write!(
                    f,
                    "{name} window {window} must be 1, or odd and greater than 3"
                )
            }
            BakeError::InvalidRate(rate) => write!(f, "rate {rate} must be positive"),
            BakeError::InvalidSpeed(speed) => write!(f, "speed {speed} must be positive"),
            BakeError::InvalidSampleDt(dt) => {
                write!(f, "trajectory sample_dt {dt} must be positive")
            }
            BakeError::InvalidWeight(weight) => {
                write!(f, "channel weight {weight} must be positive and finite")
            }
            BakeError::ChannelCountMismatch { expected, actual } => {
                write!(f, "the database has {actual} channels, {expected} expected")
            }
            BakeError::TrajectoryTooShort { needed, actual } => {
                write!(
                    f,
                    "the trajectory has {actual} samples, a channel reads {needed}"
                )
            }
            BakeError::SmoothedSimulation => write!(
                f,
                "a query from a pose needs a database whose position_window and facing_window are both 1"
            ),
            BakeError::Mirror(error) => write!(f, "the pose cannot be mirrored: {error}"),
            BakeError::NotBaked => write!(f, "the motion database has not been derived yet"),
        }
    }
}

impl std::error::Error for BakeError {}
