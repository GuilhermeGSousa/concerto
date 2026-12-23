use std::path::Path;

use anyhow::{ensure, Context};
use concerto_foundation::{
    assets::{
        content::{decode_content_asset, ContentAssetHeader},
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

use crate::{
    definition::{ModelTraining, NetworkFiles, TrainingSettings},
    model::LearnedMotionModel,
};

/// The version of what a training produces from the same database, clips and settings.
///
/// It is part of the [training key](ModelTraining::training_key), so raising it makes every
/// trained model stale. Raise it when the export or the training script changes what a training
/// produces.
pub const TRAINING_VERSION: u32 = 1;

/// Whether what a [`LearnedMotionModel`] plays is what a training would produce now.
///
/// When several states hold, the first of `Untrained`, `SourceMissing`, `Stale`,
/// `NetworksChanged` and `Fresh` is given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Freshness {
    /// The model is not trained.
    Untrained,
    /// The model was trained from the database, the clips and the settings as they are, and its
    /// networks are the ones that training wrote.
    Fresh,
    /// The database, its skeleton, one of its clips or the training settings changed since the
    /// training, or the training was of another [`TRAINING_VERSION`].
    Stale,
    /// The training cannot be compared, because what it was trained from cannot be read.
    ///
    /// Such a model still plays; it cannot be trained again.
    SourceMissing {
        /// Which asset is missing or unreadable, by its address when the registry holds it and by
        /// its id otherwise, and why.
        reason: String,
    },
    /// A network is missing, or its file is not the one the model's training wrote.
    ///
    /// An import that was interrupted leaves this, and so does training again a model whose
    /// networks this one, a copy of it, still plays.
    NetworksChanged {
        /// Which network, and what is wrong with it.
        reason: String,
    },
}

impl Freshness {
    /// Whether what the model `entry` names plays is what a training would produce from the files
    /// under `root` now.
    ///
    /// An untrained model is [`Untrained`](Self::Untrained) whatever its source; ask
    /// [`ModelTraining::training_key`] whether such a model can be trained. For a trained model,
    /// every failure of [`ModelTraining::training_key`] is a
    /// [`SourceMissing`](Self::SourceMissing) with the error as its reason. A network that
    /// `registry` does not hold is looked for beside the model, so a registry read before a
    /// training was imported gives the same answer as one read after it.
    ///
    /// It reads and hashes the files of the database, its skeleton, its clips and the model's
    /// networks, so call it off the frame.
    ///
    /// # Errors
    ///
    /// Returns an error when the model's file cannot be read or does not decode.
    pub fn of(root: &Path, registry: &AssetRegistry, entry: &AssetEntry) -> anyhow::Result<Self> {
        Ok(ModelFile::read(root, entry)?.freshness(root, registry))
    }

    /// The state as one line of status text.
    pub fn line(&self) -> String {
        match self {
            Self::Untrained => "Not trained".to_owned(),
            Self::Fresh => "Fresh".to_owned(),
            Self::Stale => {
                "Stale: the database, its clips or its weights changed since training.".to_owned()
            }
            Self::SourceMissing { reason } => format!("Source missing: {reason}"),
            Self::NetworksChanged { reason } => format!("Networks changed: {reason}"),
        }
    }

    /// Whether a training would change the model: it is untrained or stale, or its networks
    /// changed.
    pub fn needs_training(&self) -> bool {
        matches!(
            self,
            Self::Untrained | Self::Stale | Self::NetworksChanged { .. }
        )
    }
}

pub(crate) struct TrainingSource {
    pub(crate) address: String,
    pub(crate) database: MotionDatabase,
    pub(crate) inputs: DerivedInputs,
}

impl TrainingSource {
    pub(crate) fn read(
        training: &ModelTraining,
        root: &Path,
        registry: &AssetRegistry,
    ) -> anyhow::Result<Self> {
        let root = &ContentAssetRoot::Directory(root.to_path_buf());
        let id = training.database.id();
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

impl ModelTraining {
    /// The training key of this definition as the files under `root` are now.
    ///
    /// It is an FNV-1a hash, stable across builds, of [`TRAINING_VERSION`], the database's
    /// [`DERIVED_VERSION`](DerivedData::DERIVED_VERSION), the [`settings`](Self::settings) and
    /// the database's [`trained_hash`](MotionDatabase::trained_hash) over the files of its
    /// skeleton and its clips. Two equal keys mean a training would produce the same networks.
    ///
    /// The database is decoded from its file without being loaded, so its channels are hashed as
    /// the file stores them, and the skeleton and the clips are read as the database's own derive
    /// reads them. An export records this value, and [`Freshness`] compares against it.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition names no database, or when the database, its skeleton
    /// or one of its clips is not in `registry` or cannot be read. Its message names the asset, by
    /// its address when `registry` holds it and by its id otherwise.
    pub fn training_key(&self, root: &Path, registry: &AssetRegistry) -> anyhow::Result<u64> {
        TrainingSource::read(self, root, registry)?.key(&self.settings)
    }
}

/// The files a trained [`LearnedMotionModel`] plays from, as they are on disk.
///
/// A training imported outside the editor writes them without telling it. Comparing two reads
/// tells whether one was: they are equal when the model's payload and its networks are the same.
/// An edit of the model's [`ModelTraining`] changes neither.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayedFiles {
    /// The networks found, the decompressor first, then the stepper and the projector.
    ///
    /// It is empty for an untrained model, and lacks a network whose file is missing. A network
    /// that the registry does not hold is found beside the model, so its entry can be one to add
    /// to the registry.
    pub networks: Vec<AssetEntry>,
    hash: u64,
}

impl PlayedFiles {
    /// Reads and hashes the files that the model `entry` names plays from, under `root`.
    ///
    /// # Errors
    ///
    /// Returns an error when the model's file cannot be read or does not decode.
    pub fn read(root: &Path, registry: &AssetRegistry, entry: &AssetEntry) -> anyhow::Result<Self> {
        let record = entry.read_record_without_uncooked(root)?;
        let (_, payload) = ContentAssetHeader::read(&record)?;
        let (_, model) = decode_content_asset::<LearnedMotionModel>(&record)?;
        let mut hash = Fnv1a::new();
        hash.raw(payload);
        let mut networks = Vec::new();
        if let Some(trained) = model.trained() {
            let files = NetworkFiles::of(entry);
            for (file, id) in files.iter().zip(trained.networks.ids()) {
                if let Ok(found) = file.find(root, registry, id) {
                    hash.raw(&found.hash.to_le_bytes());
                    networks.push(found.entry);
                }
            }
        }
        Ok(Self {
            networks,
            hash: hash.finish(),
        })
    }
}

pub(crate) struct ModelFile<'a> {
    entry: &'a AssetEntry,
    pub(crate) model: LearnedMotionModel,
    pub(crate) training: ModelTraining,
}

impl<'a> ModelFile<'a> {
    pub(crate) fn read(root: &Path, entry: &'a AssetEntry) -> anyhow::Result<Self> {
        let record = entry.read_record_without_uncooked(root)?;
        let (_, model) = decode_content_asset::<LearnedMotionModel>(&record)
            .with_context(|| format!("malformed content asset '{}'", entry.location()))?;
        Ok(Self {
            entry,
            model,
            training: ModelTraining::read(root, entry)?,
        })
    }

    pub(crate) fn freshness(&self, root: &Path, registry: &AssetRegistry) -> Freshness {
        if self.model.trained().is_none() {
            return Freshness::Untrained;
        }
        match self.training.training_key(root, registry) {
            Ok(key) => self.freshness_for(key, root, registry),
            Err(error) => Freshness::SourceMissing {
                reason: format!("{error:#}"),
            },
        }
    }

    pub(crate) fn freshness_for(
        &self,
        key: u64,
        root: &Path,
        registry: &AssetRegistry,
    ) -> Freshness {
        let Some(trained) = self.model.trained() else {
            return Freshness::Untrained;
        };
        let Some(result) = self.training.result().filter(|result| result.key == key) else {
            return Freshness::Stale;
        };
        let files = NetworkFiles::of(self.entry);
        match result
            .networks
            .check(root, registry, &files, &trained.networks)
        {
            Ok(()) => Freshness::Fresh,
            Err(error) => Freshness::NetworksChanged {
                reason: format!("{error:#}"),
            },
        }
    }
}
