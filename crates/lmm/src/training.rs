use std::{fmt, path::PathBuf, sync::Arc};

use anyhow::{bail, Context};
use concerto_foundation::assets::{
    asset_server::AssetServer,
    registry::{AssetEntry, AssetRegistry},
    ContentAssetRoot,
};

use crate::{definition::TrainingReport, key::ModelFile};

mod cook;
mod export;
mod files;
mod import;
mod measure;

pub use cook::cook_warnings;
pub use export::export_training;
pub use import::import_training;

struct Content {
    dir: PathBuf,
    root: ContentAssetRoot,
    registry: Arc<AssetRegistry>,
}

impl Content {
    fn of(server: &AssetServer) -> anyhow::Result<Self> {
        let root = server.content_root();
        let ContentAssetRoot::Directory(dir) = &root else {
            bail!("a training reads a project's files, and this server's content root is a URL");
        };
        Ok(Self {
            dir: dir.clone(),
            registry: server
                .registry()
                .context("the server has no content registry")?,
            root,
        })
    }

    fn model<'a>(&self, entry: &'a AssetEntry) -> anyhow::Result<ModelFile<'a>> {
        ModelFile::read(&self.dir, entry)
    }
}

/// Which models [`export_training`] exports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportOptions {
    /// The registry address of the one model to export, such as
    /// `content/hero/locomotion-learned.gasset`; every model of the registry when `None`.
    pub model: Option<String>,
    /// Whether a model that is [`Fresh`](crate::Freshness::Fresh) is exported too.
    pub force: bool,
}

/// What an export wrote for one model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportedDataset {
    /// The frames of the database, one row of each array.
    pub frames: usize,
    /// The bones of the database's skeleton.
    pub bones: usize,
    /// The length of one feature vector.
    pub features: usize,
    /// The events on the database's clips, which a learned node does not fire.
    pub events: usize,
    /// Whether a frame's scale differs from the rest pose's, which a learned node does not play.
    pub animated_scale: bool,
}

/// What [`export_training`] did with one model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportOutcome {
    /// Its directory was written.
    Exported(ExportedDataset),
    /// It was left out because it plays what a training would produce now.
    Fresh,
    /// It was left out because it cannot be trained.
    Skipped {
        /// Why: the model's file does not decode, its database, skeleton or a clip is missing or
        /// unreadable, or the database does not derive.
        reason: String,
    },
}

/// One model of an [`ExportReport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportedModel {
    /// The model's registry address.
    pub address: String,
    /// What the export did with it.
    pub outcome: ExportOutcome,
}

impl ExportedModel {
    /// What the export prints for the model.
    ///
    /// One of `exported <address>: <n> frames, <b> bones, <f> features`, `fresh <address>` and
    /// `skipped <address>: <reason>`. An exported model has two more: its count of clip events,
    /// indented, and a `warning: <address>: ` line when a frame's scale is animated.
    pub fn lines(&self) -> Vec<String> {
        let address = &self.address;
        let dataset = match &self.outcome {
            ExportOutcome::Exported(dataset) => dataset,
            ExportOutcome::Fresh => return vec![format!("fresh {address}")],
            ExportOutcome::Skipped { reason } => {
                return vec![format!("skipped {address}: {reason}")]
            }
        };
        let mut lines = vec![
            format!(
                "exported {address}: {} frames, {} bones, {} features",
                dataset.frames, dataset.bones, dataset.features
            ),
            format!(
                "  Clip events a learned node will not fire: {}",
                dataset.events
            ),
        ];
        if dataset.animated_scale {
            lines.push(format!(
                "warning: {address}: a frame's scale differs from the rest pose's, and a learned node plays the rest pose's scale"
            ));
        }
        lines
    }
}

/// What [`export_training`] did, one entry per model in address order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportReport {
    /// The models the export looked at.
    pub models: Vec<ExportedModel>,
}

impl ExportReport {
    /// The [`lines`](ExportedModel::lines) of every model, in order.
    pub fn lines(&self) -> Vec<String> {
        self.models.iter().flat_map(ExportedModel::lines).collect()
    }
}

impl fmt::Display for ExportReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.lines().join("\n"))
    }
}

/// What [`import_training`] wrote for one model.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedTraining {
    /// How far the trained networks are from the database.
    pub report: TrainingReport,
    /// The addresses of the other models that play the networks this import wrote, because each
    /// is a copy of this model that was not trained itself.
    pub played_by: Vec<String>,
}

/// What [`import_training`] did with one model directory.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportOutcome {
    /// The model's networks and its file were written.
    Trained(ImportedTraining),
    /// The model's file and its networks were left as they were, unless the reason is that one of
    /// them could not be written.
    Failed {
        /// Why, naming the file or the network at fault.
        reason: String,
    },
}

/// One model directory of an [`ImportReport`].
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedModel {
    /// The directory's name, which is the model's id as the export wrote it.
    pub directory: String,
    /// The model's registry address; `None` when the directory does not say which model it is
    /// for, or the registry holds no such model.
    pub address: Option<String>,
    /// What the import did with it.
    pub outcome: ImportOutcome,
}

impl ImportedModel {
    /// What the import prints for the model.
    ///
    /// `trained <address>` followed by the [`TrainingReport::lines`], each indented by two
    /// spaces, and one `warning: <address>: ` line for each other model that plays its networks;
    /// or `failed <address>: <reason>`, with the directory's name in place of an address that is
    /// not known.
    pub fn lines(&self) -> Vec<String> {
        let address = self.address.as_deref().unwrap_or(&self.directory);
        match &self.outcome {
            ImportOutcome::Trained(ImportedTraining { report, played_by }) => {
                std::iter::once(format!("trained {address}"))
                    .chain(report.lines().into_iter().map(|line| format!("  {line}")))
                    .chain(played_by.iter().map(|other| {
                        format!("warning: {other}: it plays the networks of {address}, which this training replaced; train it too")
                    }))
                    .collect()
            }
            ImportOutcome::Failed { reason } => vec![format!("failed {address}: {reason}")],
        }
    }
}

/// What [`import_training`] did, one entry per model directory in name order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    /// The model directories the import found.
    pub models: Vec<ImportedModel>,
}

impl ImportReport {
    /// The [`lines`](ImportedModel::lines) of every model directory, in order.
    pub fn lines(&self) -> Vec<String> {
        self.models.iter().flat_map(ImportedModel::lines).collect()
    }
}

impl fmt::Display for ImportReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.lines().join("\n"))
    }
}
