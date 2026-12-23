use anyhow::{ensure, Context};
use concerto_asset_format::Tagged;
use concerto_foundation::assets::{
    asset_server::AssetLoadContext, handle::AssetHandle, Asset, AssetId, CreatableAsset,
    LoadableAsset,
};
use concerto_mesh::{JointName, Skeleton};
use concerto_motion_matching::{
    BakeError, FeatureChannel, FeatureChannelData, MotionDatabase, TrajectorySettings,
};
use concerto_neural::Network;
use concerto_reflect::{Reflect, ReflectDefault};

pub(crate) const POSE_VALUES_PER_BONE: usize = 15;
pub(crate) const ROOT_VALUES: usize = 6;

/// The bytes of the three ONNX files a training writes.
///
/// Each file has one input named `input` and one output named `output`, both `[batch, width]`
/// values of `f32`, with its normalisation inside the graph.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct OnnxNetworks {
    /// The network that turns the features and the latent into a pose.
    pub decompressor: Vec<u8>,
    /// The network that gives the rate of change of the features and the latent.
    pub stepper: Vec<u8>,
    /// The network that maps a query to the features and the latent of the nearest frame.
    pub projector: Vec<u8>,
}

/// How a [`LearnedMotionModel`] is trained.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Tagged)]
#[reflect(Default)]
pub struct TrainingSettings {
    /// The length of the latent vector the networks carry beside the features.
    pub latent_dims: usize,
    /// The optimiser steps of each of the three trainings.
    pub iterations: usize,
    /// The seed of the training's random numbers.
    pub seed: u64,
}

impl Default for TrainingSettings {
    fn default() -> Self {
        Self {
            latent_dims: 32,
            iterations: 500_000,
            seed: 0,
        }
    }
}

/// What a training records about the database it read, which its networks are only valid with.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct TrainedSource {
    /// The id of the model the training was exported for.
    pub model: AssetId,
    /// The training key of the database, its clips and the settings at the export.
    pub key: u64,
    /// The database's skeleton, whose bones the decompressed pose is in the order of.
    pub skeleton: AssetHandle<Skeleton>,
    /// The database's feature channels as they were, in the order their values are stored.
    pub channels: Vec<FeatureChannelData>,
    /// How the trajectory the channels see is sampled.
    pub trajectory: TrajectorySettings,
    /// The database's frames per second of database time.
    pub rate: f32,
    /// What a raw feature vector has subtracted per dimension before it is divided.
    pub offset: Vec<f32>,
    /// What each dimension is then divided by: `normalised = (raw - offset) / divisor`.
    ///
    /// A divisor is infinite for a dimension that normalises to 0.
    pub divisors: Vec<f32>,
}

/// The normalised features and the latent a node starts from: those of the database's first frame.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct StartState {
    /// The normalised feature vector.
    pub features: Vec<f32>,
    /// The latent vector.
    pub latent: Vec<f32>,
}

/// The mean, the 99th percentile and the maximum of one error over the frames it was measured on.
#[derive(Clone, Copy, Debug, PartialEq, Tagged)]
pub struct ErrorStats {
    /// The mean.
    pub mean: f32,
    /// The 99th percentile.
    pub p99: f32,
    /// The maximum.
    pub max: f32,
}

/// How far the trained networks are from the database, measured with the engine's own runtime.
#[derive(Clone, Debug, PartialEq, Tagged)]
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

/// The trained part of a [`LearnedMotionModel`]: the networks and what they are valid with.
///
/// The length of `source.offset` is the feature width `F`, and the length of `start.latent` the
/// latent width `Z`. [`validate`](Self::validate) checks every other length and each network's
/// widths against them, and a load does the same.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct TrainedModel {
    source: TrainedSource,
    start: StartState,
    networks: OnnxNetworks,
    report: TrainingReport,
}

impl TrainedModel {
    /// A trained part of `networks` trained from `source`, starting at `start`, measured as
    /// `report` says.
    pub fn new(
        source: TrainedSource,
        start: StartState,
        networks: OnnxNetworks,
        report: TrainingReport,
    ) -> Self {
        Self {
            source,
            start,
            networks,
            report,
        }
    }

    /// The training key the networks were trained from, as the export recorded it.
    pub fn key(&self) -> u64 {
        self.source.key
    }

    /// Checks that the trained part can be loaded: that its lengths agree and that each network
    /// builds with the widths the others imply.
    ///
    /// It builds the three networks and drops them, so it costs what a load costs.
    ///
    /// # Errors
    ///
    /// Returns an error naming what is wrong and both numbers when `divisors` or the start
    /// features are not as long as `offset`, when every channel is live and together they do not
    /// write that many features, when a network does not build for its input width, when the
    /// Stepper or the Projector does not give the features and the latent, or when the
    /// Decompressor's output is not `15 B + 6` for a whole number of bones `B`.
    pub fn validate(&self) -> anyhow::Result<()> {
        self.live().map(drop)
    }

    pub(crate) fn live(&self) -> anyhow::Result<LiveNetworks> {
        self.check_lengths()?;
        LiveNetworks::build(self)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn load_channels(
        &mut self,
        registry: &concerto_reflect::TypeRegistry,
    ) -> Result<(), BakeError> {
        self.source
            .channels
            .iter_mut()
            .try_for_each(|channel| channel.load(registry))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn with_report(mut self, report: TrainingReport) -> Self {
        self.report = report;
        self
    }

    fn feature_dims(&self) -> usize {
        self.source.offset.len()
    }

    fn latent_dims(&self) -> usize {
        self.start.latent.len()
    }

    fn live_channels(&self) -> Result<Vec<&dyn FeatureChannel>, BakeError> {
        self.source
            .channels
            .iter()
            .map(FeatureChannelData::channel)
            .collect()
    }

    fn check_lengths(&self) -> anyhow::Result<()> {
        let features = self.feature_dims();
        ensure!(
            self.source.divisors.len() == features,
            "the model has {} divisors where its offset has {features} features",
            self.source.divisors.len()
        );
        ensure!(
            self.start.features.len() == features,
            "the model starts from {} features where its offset has {features}",
            self.start.features.len()
        );
        let Ok(channels) = self.live_channels() else {
            return Ok(());
        };
        let written: usize = channels.iter().map(|channel| channel.dims()).sum();
        ensure!(
            written == features,
            "the model's channels write {written} features where its offset has {features}"
        );
        Ok(())
    }
}

pub(crate) struct LiveNetworks {
    pub(crate) decompressor: Network,
    pub(crate) stepper: Network,
    pub(crate) projector: Network,
}

impl LiveNetworks {
    fn build(trained: &TrainedModel) -> anyhow::Result<Self> {
        let features = trained.feature_dims();
        let state = features + trained.latent_dims();
        let networks = &trained.networks;
        let decompressor = Self::network("decompressor", &networks.decompressor, state)?;
        let pose = decompressor.output_width();
        ensure!(
            pose.checked_sub(ROOT_VALUES)
                .is_some_and(|bones| bones % POSE_VALUES_PER_BONE == 0),
            "the decompressor gives {pose} values, which is not 15 B + 6 for a whole number of bones B"
        );
        Ok(Self {
            decompressor,
            stepper: Self::sized("stepper", &networks.stepper, state, state)?,
            projector: Self::sized("projector", &networks.projector, features, state)?,
        })
    }

    fn network(name: &str, bytes: &[u8], input: usize) -> anyhow::Result<Network> {
        let network = Network::from_onnx(bytes.to_vec())
            .with_context(|| format!("the {name} cannot be built"))?;
        ensure!(
            network.input_width() == input,
            "the {name} takes {} values, where {input} are expected",
            network.input_width()
        );
        Ok(network)
    }

    fn sized(name: &str, bytes: &[u8], input: usize, output: usize) -> anyhow::Result<Network> {
        let network = Self::network(name, bytes, input)?;
        ensure!(
            network.output_width() == output,
            "the {name} takes {input} values and gives {}, where {output} are expected",
            network.output_width()
        );
        Ok(network)
    }

    pub(crate) fn bone_count(&self) -> usize {
        (self.decompressor.output_width() - ROOT_VALUES) / POSE_VALUES_PER_BONE
    }
}

/// Three networks trained from a [`MotionDatabase`], which play its motion without it.
///
/// `database` and `training` are the definition an author edits. The trained part is written
/// by the import of a training and saved with the definition; a model without one is untrained
/// and plays nothing. A load builds the networks from the trained part once, and
/// [`decompress`](Self::decompress), [`step`](Self::step) and [`project`](Self::project) run
/// them.
///
/// With `F` the [feature width](Self::feature_dims), `Z` the [latent width](Self::latent_dims)
/// and `B` the [bone count](Self::bone_count):
///
/// | Network | Input | Output |
/// |---|---|---|
/// | Decompressor | the features, then the latent (`F + Z`) | the pose (`15 B + 6`) |
/// | Stepper | the features, then the latent (`F + Z`) | the rate of each per database second (`F + Z`) |
/// | Projector | a query (`F`) | the features, then the latent, of the nearest frame (`F + Z`) |
///
/// The pose holds, in the order of the skeleton's bones: the local translations (`3 B`), the
/// local rotations as the first then the second column of each one's matrix (`6 B`), the local
/// linear velocities (`3 B`), the local angular velocities (`3 B`), then the root velocity (3) and
/// the root angular velocity (3) in the simulation bone's frame.
#[derive(Reflect, Tagged, Default)]
#[reflect(Default)]
pub struct LearnedMotionModel {
    /// The database the model is trained from. It is never loaded by the model.
    pub database: AssetHandle<MotionDatabase>,
    /// How the model is trained.
    pub training: TrainingSettings,
    #[reflect(skip)]
    #[tagged(default)]
    trained: Option<TrainedModel>,
    #[reflect(skip)]
    #[tagged(skip)]
    live: Option<LiveNetworks>,
}

impl LearnedMotionModel {
    /// An untrained model of `database`, with the default training settings.
    pub fn new(database: AssetHandle<MotionDatabase>) -> Self {
        Self {
            database,
            ..Self::default()
        }
    }

    /// This model with `trained` as its trained part, in place of any it had.
    ///
    /// The networks are built from it when the model is loaded or given to
    /// [`AssetServer::add`](concerto_foundation::assets::asset_server::AssetServer::add).
    pub fn with_trained(mut self, trained: TrainedModel) -> Self {
        self.trained = Some(trained);
        self.live = None;
        self
    }

    /// Whether the model has a trained part.
    pub fn is_trained(&self) -> bool {
        self.trained.is_some()
    }

    /// The trained part, once the model is trained.
    pub fn trained(&self) -> Option<&TrainedModel> {
        self.trained.as_ref()
    }

    /// The report of the training, once the model is trained.
    pub fn report(&self) -> Option<&TrainingReport> {
        Some(&self.trained.as_ref()?.report)
    }

    /// The length of a feature vector, once the model is trained.
    pub fn feature_dims(&self) -> Option<usize> {
        Some(self.trained.as_ref()?.feature_dims())
    }

    /// The length of a latent vector, once the model is trained.
    pub fn latent_dims(&self) -> Option<usize> {
        Some(self.trained.as_ref()?.latent_dims())
    }

    /// The number of bones the Decompressor writes, once the model is trained and loaded.
    ///
    /// A load does not see the skeleton, so comparing this with the skeleton's bone count is the
    /// caller's check.
    pub fn bone_count(&self) -> Option<usize> {
        Some(self.live.as_ref()?.bone_count())
    }

    /// The length of the pose [`decompress`](Self::decompress) fills, once the model is trained
    /// and loaded.
    pub fn pose_dims(&self) -> Option<usize> {
        Some(self.live.as_ref()?.decompressor.output_width())
    }

    /// The skeleton the pose is for, once the model is trained; a strong handle once loaded.
    pub fn skeleton(&self) -> Option<&AssetHandle<Skeleton>> {
        Some(&self.trained.as_ref()?.source.skeleton)
    }

    /// The live feature channels, in the order their values are stored.
    ///
    /// `None` while the model is untrained, and when a channel is not live.
    pub fn live_channels(&self) -> Option<Vec<&dyn FeatureChannel>> {
        self.trained.as_ref()?.live_channels().ok()
    }

    /// Whether a query can be built from a trajectory.
    ///
    /// It can once the model is trained and loaded and every channel is live; the load has then
    /// checked that the channels write [`feature_dims`](Self::feature_dims) values. A model
    /// loaded with a channel whose type is not registered cannot.
    pub fn can_build_queries(&self) -> bool {
        self.live.is_some() && self.live_channels().is_some()
    }

    /// How the trajectory the channels see is sampled, once the model is trained.
    pub fn trajectory(&self) -> Option<&TrajectorySettings> {
        Some(&self.trained.as_ref()?.source.trajectory)
    }

    /// The frames per second of database time the Stepper was trained at, once the model is
    /// trained.
    pub fn rate(&self) -> Option<f32> {
        Some(self.trained.as_ref()?.source.rate)
    }

    /// What a raw feature vector has subtracted per dimension, once the model is trained.
    pub fn offset(&self) -> Option<&[f32]> {
        Some(&self.trained.as_ref()?.source.offset)
    }

    /// What each feature dimension is divided by after the [`offset`](Self::offset), once the
    /// model is trained.
    pub fn divisors(&self) -> Option<&[f32]> {
        Some(&self.trained.as_ref()?.source.divisors)
    }

    /// The features and the latent a node starts from, once the model is trained.
    pub fn start(&self) -> Option<&StartState> {
        Some(&self.trained.as_ref()?.start)
    }

    /// Writes the pose of `features` and `latent` into `pose_out`.
    ///
    /// # Errors
    ///
    /// Returns an error when the model is untrained or was not loaded, when `features` and
    /// `latent` together are not [`feature_dims`](Self::feature_dims) plus
    /// [`latent_dims`](Self::latent_dims) values, when `pose_out` is not
    /// [`pose_dims`](Self::pose_dims) values long, or when the Decompressor fails to run.
    pub fn decompress(
        &self,
        features: &[f32],
        latent: &[f32],
        pose_out: &mut [f32],
    ) -> anyhow::Result<()> {
        self.live()?
            .decompressor
            .run(&[features, latent].concat(), pose_out)
            .context("the decompressor failed")
    }

    /// Writes the rate of change of `features`, then of `latent`, per database second into
    /// `rate_out`.
    ///
    /// # Errors
    ///
    /// Returns an error when the model is untrained or was not loaded, when `features` and
    /// `latent` together, or `rate_out`, are not [`feature_dims`](Self::feature_dims) plus
    /// [`latent_dims`](Self::latent_dims) values, or when the Stepper fails to run.
    pub fn step(
        &self,
        features: &[f32],
        latent: &[f32],
        rate_out: &mut [f32],
    ) -> anyhow::Result<()> {
        self.live()?
            .stepper
            .run(&[features, latent].concat(), rate_out)
            .context("the stepper failed")
    }

    /// Writes the features, then the latent, of the frame nearest `query` into `out`.
    ///
    /// # Errors
    ///
    /// Returns an error when the model is untrained or was not loaded, when `query` is not
    /// [`feature_dims`](Self::feature_dims) values long, when `out` is not
    /// [`feature_dims`](Self::feature_dims) plus [`latent_dims`](Self::latent_dims) values long,
    /// or when the Projector fails to run.
    pub fn project(&self, query: &[f32], out: &mut [f32]) -> anyhow::Result<()> {
        self.live()?
            .projector
            .run(query, out)
            .context("the projector failed")
    }

    fn live(&self) -> anyhow::Result<&LiveNetworks> {
        ensure!(self.is_trained(), "the learned motion model is not trained");
        self.live
            .as_ref()
            .context("the learned motion model was not loaded, so its networks are not built")
    }
}

impl Asset for LearnedMotionModel {
    fn name() -> &'static str {
        "LearnedMotionModel"
    }
}

impl CreatableAsset for LearnedMotionModel {
    fn new_asset() -> Self {
        Self::default()
    }
}

impl LoadableAsset for LearnedMotionModel {
    fn on_load(&mut self, context: &AssetLoadContext) -> anyhow::Result<()> {
        let Some(trained) = &mut self.trained else {
            return Ok(());
        };
        let source = &mut trained.source;
        source.skeleton = context.asset_server().load(source.skeleton.id());
        let registry = context.type_registry().read();
        for channel in &mut source.channels {
            if let Err(error) = channel.load(&registry) {
                log::warn!(
                    "learned motion model {:?} builds no queries: {error}",
                    context.asset_id()
                );
            }
        }
        self.live = Some(trained.live()?);
        Ok(())
    }
}
