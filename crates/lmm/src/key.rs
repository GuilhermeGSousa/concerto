use anyhow::{ensure, Context};
use concerto_foundation::{
    assets::{
        derived::{DerivedData, DerivedInputs},
        handle::AssetHandle,
        registry::{AssetEntry, AssetRegistry},
        utils::load_content_asset,
        AssetId, ContentAssetRoot,
    },
    hash::Fnv1a,
};
use concerto_motion_matching::MotionDatabase;
use concerto_reflect::ReflectedValue;

use crate::model::{LearnedMotionModel, TrainingSettings};

/// The version of what a training produces from the same database, clips and settings.
///
/// It is part of the [training key](LearnedMotionModel::training_key), so raising it makes every
/// trained model stale. Raise it when the export or the training script changes what a training
/// produces.
pub const TRAINING_VERSION: u32 = 1;

/// Whether a [`LearnedMotionModel`]'s trained part is the one a training would produce now.
///
/// [`LearnedMotionModel::freshness`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Freshness {
    /// The model has no trained part.
    Untrained,
    /// The trained part was trained from the database, the clips and the settings as they are.
    Fresh,
    /// The database, its skeleton, one of its clips or the training settings changed since the
    /// training, or the training was of another [`TRAINING_VERSION`].
    Stale,
    /// The trained part cannot be compared, because what it was trained from cannot be read.
    ///
    /// Such a model still plays; it cannot be trained again.
    SourceMissing {
        /// Which asset is missing or unreadable, by its address when the registry holds it and by
        /// its id otherwise, and why.
        reason: String,
    },
}

impl Freshness {
    /// The state as one line of status text.
    pub fn line(&self) -> String {
        match self {
            Self::Untrained => "Not trained".to_owned(),
            Self::Fresh => "Fresh".to_owned(),
            Self::Stale => {
                "Stale: the database, its clips or its weights changed since training.".to_owned()
            }
            Self::SourceMissing { reason } => format!("Source missing: {reason}"),
        }
    }

    /// Whether a training would change the model: it is untrained or stale.
    pub fn needs_training(&self) -> bool {
        matches!(self, Self::Untrained | Self::Stale)
    }
}

pub(crate) struct TrainingSource {
    pub(crate) address: String,
    pub(crate) database: MotionDatabase,
    pub(crate) inputs: DerivedInputs,
}

impl TrainingSource {
    pub(crate) fn read(
        model: &LearnedMotionModel,
        root: &ContentAssetRoot,
        registry: &AssetRegistry,
    ) -> anyhow::Result<Self> {
        let id = model.database.id();
        ensure!(!id.is_nil(), "the model names no database");
        let entry = Self::entry(registry, "database", id)?;
        let address = entry.location();
        let database: MotionDatabase = pollster::block_on(load_content_asset(root, &entry.address))
            .with_context(|| format!("the database {address} cannot be read"))?;
        let mut source = Self {
            address: address.clone(),
            database,
            inputs: DerivedInputs::default(),
        };
        let skeleton = source.database.skeleton.id();
        ensure!(
            !skeleton.is_nil(),
            "the database {address} names no skeleton"
        );
        source.read_input(root, registry, "skeleton", skeleton)?;
        let clips: Vec<AssetId> = source.database.clips().map(AssetHandle::id).collect();
        for (entry, clip) in clips.into_iter().enumerate() {
            ensure!(
                !clip.is_nil(),
                "entry {entry} of the database {address} has no clip"
            );
            source.read_input(root, registry, "clip", clip)?;
        }
        Ok(source)
    }

    fn entry<'a>(
        registry: &'a AssetRegistry,
        what: &str,
        id: AssetId,
    ) -> anyhow::Result<&'a AssetEntry> {
        registry.get(id).with_context(|| {
            format!(
                "the {what} {} is not in the content registry",
                id.simple_hex()
            )
        })
    }

    fn read_input(
        &mut self,
        root: &ContentAssetRoot,
        registry: &AssetRegistry,
        what: &str,
        id: AssetId,
    ) -> anyhow::Result<()> {
        let location = Self::entry(registry, what, id)?.location();
        pollster::block_on(self.inputs.read_more(root, registry, &[id]))
            .with_context(|| format!("the {what} {location} cannot be read"))
    }

    fn bytes(&self, id: AssetId) -> anyhow::Result<&[u8]> {
        self.inputs
            .bytes(id)
            .with_context(|| format!("the input {} was not read", id.simple_hex()))
    }

    fn trained_hash(&self) -> anyhow::Result<u64> {
        let skeleton = self.bytes(self.database.skeleton.id())?;
        let clips = self
            .database
            .clips()
            .map(|clip| self.bytes(clip.id()))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(self.database.trained_hash(skeleton, &clips))
    }

    pub(crate) fn key(&self, settings: &TrainingSettings) -> anyhow::Result<u64> {
        let settings =
            ReflectedValue::encode(settings).context("the training settings cannot be encoded")?;
        let mut hash = Fnv1a::new();
        hash.raw(&TRAINING_VERSION.to_le_bytes());
        hash.raw(&MotionDatabase::DERIVED_VERSION.to_le_bytes());
        hash.value(&settings);
        hash.raw(&self.trained_hash()?.to_le_bytes());
        Ok(hash.finish())
    }
}

impl LearnedMotionModel {
    /// The training key of this model as the files under `root` are now.
    ///
    /// It is an FNV-1a hash, stable across builds, of [`TRAINING_VERSION`], the database's
    /// [`DERIVED_VERSION`](DerivedData::DERIVED_VERSION), this model's
    /// [`training`](Self::training) settings and the database's
    /// [`trained_hash`](MotionDatabase::trained_hash) over the files of its skeleton and its
    /// clips. Two equal keys mean a training would produce the same networks.
    ///
    /// The database is decoded from its file without being loaded, so its channels are hashed as
    /// the file stores them, and the skeleton and the clips are read as the database's own derive
    /// reads them. An export records this value in the trained part, and
    /// [`freshness`](Self::freshness) compares against it.
    ///
    /// # Errors
    ///
    /// Returns an error when the model names no database, or when the database, its skeleton or
    /// one of its clips is not in `registry` or cannot be read. Its message names the asset, by
    /// its address when `registry` holds it and by its id otherwise.
    pub fn training_key(
        &self,
        root: &ContentAssetRoot,
        registry: &AssetRegistry,
    ) -> anyhow::Result<u64> {
        TrainingSource::read(self, root, registry)?.key(&self.training)
    }

    /// Whether this model's trained part is the one a training would produce from the files under
    /// `root` now.
    ///
    /// A model with no trained part is [`Freshness::Untrained`] whatever its source; ask
    /// [`training_key`](Self::training_key) whether such a model can be trained. For a trained
    /// model, every failure of [`training_key`](Self::training_key) is a
    /// [`Freshness::SourceMissing`] with the error as its reason.
    ///
    /// It reads and hashes the files of the database, its skeleton and its clips, so call it off
    /// the frame.
    pub fn freshness(&self, root: &ContentAssetRoot, registry: &AssetRegistry) -> Freshness {
        let Some(trained) = self.trained() else {
            return Freshness::Untrained;
        };
        match self.training_key(root, registry) {
            Ok(key) if key == trained.key() => Freshness::Fresh,
            Ok(_) => Freshness::Stale,
            Err(error) => Freshness::SourceMissing {
                reason: format!("{error:#}"),
            },
        }
    }
}
