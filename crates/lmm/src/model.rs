use anyhow::{ensure, Context};
use concerto_asset_format::Tagged;
use concerto_foundation::assets::{
    asset_server::{AssetLoadContext, AssetServer},
    asset_store::AssetStore,
    handle::AssetHandle,
    Asset, LoadableAsset,
};
use concerto_mesh::Skeleton;
use concerto_motion_matching::{BakeError, FeatureChannel, FeatureChannelData, TrajectorySettings};
use concerto_neural::Network;
use concerto_reflect::TypeRegistry;

pub(crate) const POSE_VALUES_PER_BONE: usize = 15;
pub(crate) const ROOT_VALUES: usize = 6;

/// The three networks a [`LearnedMotionModel`] plays.
///
/// With `F` the [feature width](LearnedMotionModel::feature_dims), `Z` the
/// [latent width](LearnedMotionModel::latent_dims) and `B` the bones of the model's skeleton:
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
    /// The normalised value of `raw`, the raw value of the feature dimension `index`.
    ///
    /// It is 0 for a dimension whose divisor is not finite, and for one the normalisation does
    /// not hold.
    pub fn normalised(&self, index: usize, raw: f32) -> f32 {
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

/// Motion learned from a motion database, which a
/// [`LearnedMotionMatchingNode`](crate::LearnedMotionMatchingNode) plays without the database.
///
/// The import of a training writes it, with the networks it names, so a model that exists is a
/// trained one. It holds the networks and what they are valid with.
///
/// Loading a model also loads its networks and its skeleton. A load fails when a feature channel
/// cannot be made live, or when the model's own lengths disagree. The networks' widths are checked
/// by the node, once they are loaded.
#[derive(Clone, Debug, PartialEq, Tagged)]
pub struct LearnedMotionModel {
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

impl LearnedMotionModel {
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

    /// The number of bones the Decompressor writes, once the model's three networks are loaded.
    ///
    /// It is `None` while one of the three is not in `networks`. The count is `B` where the
    /// Decompressor gives `15 B + 6` values; a skeleton the model plays on has as many bones.
    ///
    /// # Errors
    ///
    /// Returns an error naming the network when one does not take or give the widths that
    /// [`ModelNetworks`] lists for the model's features and latent, or when the Decompressor's
    /// output is not `15 B + 6` values for a whole number of bones.
    pub fn bone_count(&self, networks: &AssetStore<Network>) -> Option<anyhow::Result<usize>> {
        Some(self.networks(networks)?.check(self))
    }

    /// The live channels, in the order their values are stored.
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
    pub(crate) fn check(&self, model: &LearnedMotionModel) -> anyhow::Result<usize> {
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

impl Asset for LearnedMotionModel {
    fn name() -> &'static str {
        "LearnedMotionModel"
    }
}

impl LoadableAsset for LearnedMotionModel {
    fn on_load(&mut self, context: &AssetLoadContext) -> anyhow::Result<()> {
        self.load_channels(&context.type_registry().read())?;
        self.check_lengths()?;
        let server = context.asset_server();
        self.networks.load(server);
        self.skeleton = server.load(self.skeleton.id());
        Ok(())
    }
}
