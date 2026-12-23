use anyhow::{ensure, Context};
use concerto_asset_format::Tagged;
use concerto_foundation::assets::{
    asset_server::{AssetLoadContext, AssetServer},
    asset_store::AssetStore,
    handle::AssetHandle,
    Asset, AssetId, CreatableAsset, LoadableAsset,
};
use concerto_mesh::Skeleton;
use concerto_motion_matching::{BakeError, FeatureChannel, FeatureChannelData, TrajectorySettings};
use concerto_neural::Network;
use concerto_reflect::TypeRegistry;

pub(crate) const POSE_VALUES_PER_BONE: usize = 15;
pub(crate) const ROOT_VALUES: usize = 6;

/// The three networks a [`TrainedModel`] plays.
///
/// With `F` the [feature width](TrainedModel::feature_dims), `Z` the
/// [latent width](TrainedModel::latent_dims) and `B` the bones of the model's skeleton:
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
#[derive(Clone, Debug, Default, PartialEq, Tagged)]
pub struct ModelNetworks {
    /// The network that turns the features and the latent into a pose.
    pub decompressor: AssetHandle<Network>,
    /// The network that gives the rate of change of the features and the latent.
    pub stepper: AssetHandle<Network>,
    /// The network that maps a query to the features and the latent of the nearest frame.
    pub projector: AssetHandle<Network>,
}

impl ModelNetworks {
    /// The ids of the networks: the decompressor, the stepper, then the projector.
    pub fn ids(&self) -> [AssetId; 3] {
        [
            self.decompressor.id(),
            self.stepper.id(),
            self.projector.id(),
        ]
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn shares_one_with(&self, other: &Self) -> bool {
        self.decompressor.id() == other.decompressor.id()
            || self.stepper.id() == other.stepper.id()
            || self.projector.id() == other.projector.id()
    }

    fn load(&mut self, server: &AssetServer) {
        for network in [
            &mut self.decompressor,
            &mut self.stepper,
            &mut self.projector,
        ] {
            *network = server.load(network.id());
        }
    }
}

/// How a raw feature vector becomes a normalised one: `normalised = (raw - offset) / divisor`.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct Normalisation {
    /// What a raw feature vector has subtracted per dimension before it is divided.
    pub offset: Vec<f32>,
    /// What each dimension is then divided by; infinite for a dimension that normalises to 0.
    pub divisors: Vec<f32>,
}

impl Normalisation {
    pub(crate) fn normalised(&self, index: usize, raw: f32) -> f32 {
        match (self.offset.get(index), self.divisors.get(index)) {
            (Some(offset), Some(divisor)) if divisor.is_finite() => (raw - offset) / divisor,
            _ => 0.0,
        }
    }

    pub(crate) fn raw(&self, normalised: &[f32]) -> Vec<f32> {
        normalised
            .iter()
            .zip(&self.offset)
            .zip(&self.divisors)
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

/// The normalised features and the latent a node starts from: those of the database's first frame.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct StartState {
    /// The normalised feature vector.
    pub features: Vec<f32>,
    /// The latent vector.
    pub latent: Vec<f32>,
}

/// What a trained [`LearnedMotionModel`] plays: its networks and what they are valid with.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct TrainedModel {
    /// The networks.
    pub networks: ModelNetworks,
    /// The skeleton whose bones the decompressed pose is in the order of.
    pub skeleton: AssetHandle<Skeleton>,
    /// The feature channels, in the order their values are stored; live once the model is loaded.
    pub channels: Vec<FeatureChannelData>,
    /// How the trajectory the channels see is sampled.
    pub trajectory: TrajectorySettings,
    /// The frames per second of database time the Stepper was trained at.
    pub rate: f32,
    /// How a raw feature vector is normalised. Its length is the feature width.
    pub normalisation: Normalisation,
    /// Where a node starts. The length of its latent is the latent width.
    pub start: StartState,
}

impl TrainedModel {
    /// The length of a feature vector.
    pub fn feature_dims(&self) -> usize {
        self.normalisation.offset.len()
    }

    /// The length of a latent vector.
    pub fn latent_dims(&self) -> usize {
        self.start.latent.len()
    }

    pub(crate) fn networks<'a>(&self, store: &'a AssetStore<Network>) -> Option<Networks<'a>> {
        Some(Networks {
            decompressor: store.get(&self.networks.decompressor)?,
            stepper: store.get(&self.networks.stepper)?,
            projector: store.get(&self.networks.projector)?,
        })
    }

    pub(crate) fn live_channels(&self) -> Result<Vec<&dyn FeatureChannel>, BakeError> {
        self.channels
            .iter()
            .map(FeatureChannelData::channel)
            .collect()
    }

    pub(crate) fn load_channels(&mut self, registry: &TypeRegistry) -> anyhow::Result<()> {
        self.channels
            .iter_mut()
            .try_for_each(|channel| channel.load(registry))
            .context("a feature channel of the model cannot be built")
    }

    pub(crate) fn check_lengths(&self) -> anyhow::Result<()> {
        let features = self.feature_dims();
        ensure!(
            self.normalisation.divisors.len() == features,
            "the model has {} divisors where its offset has {features} features",
            self.normalisation.divisors.len()
        );
        ensure!(
            self.start.features.len() == features,
            "the model starts from {} features where its offset has {features}",
            self.start.features.len()
        );
        let written: usize = self
            .live_channels()?
            .iter()
            .map(|channel| channel.dims())
            .sum();
        ensure!(
            written == features,
            "the model's channels write {written} features where its offset has {features}"
        );
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Networks<'a> {
    pub(crate) decompressor: &'a Network,
    pub(crate) stepper: &'a Network,
    pub(crate) projector: &'a Network,
}

impl Networks<'_> {
    pub(crate) fn check(&self, model: &TrainedModel) -> anyhow::Result<usize> {
        let features = model.feature_dims();
        let state = features + model.latent_dims();
        Self::check_input("decompressor", self.decompressor, state)?;
        Self::check_both("stepper", self.stepper, state, state)?;
        Self::check_both("projector", self.projector, features, state)?;
        let pose = self.decompressor.output_width();
        pose.checked_sub(ROOT_VALUES)
            .filter(|bones| bones % POSE_VALUES_PER_BONE == 0)
            .map(|bones| bones / POSE_VALUES_PER_BONE)
            .with_context(|| {
                format!(
                    "the decompressor gives {pose} values, which is not 15 B + 6 for a whole number of bones B"
                )
            })
    }

    fn check_input(name: &str, network: &Network, input: usize) -> anyhow::Result<()> {
        ensure!(
            network.input_width() == input,
            "the {name} takes {} values, where {input} are expected",
            network.input_width()
        );
        Ok(())
    }

    fn check_both(
        name: &str,
        network: &Network,
        input: usize,
        output: usize,
    ) -> anyhow::Result<()> {
        Self::check_input(name, network, input)?;
        ensure!(
            network.output_width() == output,
            "the {name} takes {input} values and gives {}, where {output} are expected",
            network.output_width()
        );
        Ok(())
    }

    pub(crate) fn decompress(
        &self,
        features: &[f32],
        latent: &[f32],
        pose_out: &mut [f32],
    ) -> anyhow::Result<()> {
        self.decompressor
            .run(&[features, latent].concat(), pose_out)
            .context("the decompressor failed")
    }

    pub(crate) fn step(
        &self,
        features: &[f32],
        latent: &[f32],
        rate_out: &mut [f32],
    ) -> anyhow::Result<()> {
        self.stepper
            .run(&[features, latent].concat(), rate_out)
            .context("the stepper failed")
    }

    pub(crate) fn project(&self, query: &[f32], out: &mut [f32]) -> anyhow::Result<()> {
        self.projector
            .run(query, out)
            .context("the projector failed")
    }
}

#[derive(Default, Tagged)]
enum ModelState {
    #[default]
    Untrained,
    Trained(Box<TrainedModel>),
}

/// Motion learned from a motion database, which a
/// [`LearnedMotionMatchingNode`](crate::LearnedMotionMatchingNode) plays without the database.
///
/// A model is untrained, and plays nothing, until the import of a training writes its
/// [`TrainedModel`]. What it is trained from is not here: natively, the model's file keeps it in
/// its uncooked section, a `ModelTraining`, which a load skips and a cook leaves out.
///
/// Loading a model also loads its networks and its skeleton. A load fails when a feature channel
/// cannot be made live, or when the model's own lengths disagree. The networks' widths are checked
/// by the node, once they are loaded.
#[derive(Default, Tagged)]
pub struct LearnedMotionModel {
    #[tagged(default)]
    state: ModelState,
}

impl LearnedMotionModel {
    /// A model that plays `trained`.
    pub fn trained_from(trained: TrainedModel) -> Self {
        Self {
            state: ModelState::Trained(Box::new(trained)),
        }
    }

    /// What the model plays, or `None` while it is untrained.
    pub fn trained(&self) -> Option<&TrainedModel> {
        match &self.state {
            ModelState::Untrained => None,
            ModelState::Trained(trained) => Some(trained),
        }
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
        let ModelState::Trained(trained) = &mut self.state else {
            return Ok(());
        };
        trained.load_channels(&context.type_registry().read())?;
        trained.check_lengths()?;
        let server = context.asset_server();
        trained.networks.load(server);
        trained.skeleton = server.load(trained.skeleton.id());
        Ok(())
    }
}
