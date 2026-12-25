use std::{fmt, path::PathBuf, sync::Arc};

use anyhow::{bail, Context};
use concerto_foundation::assets::{
    asset_server::AssetServer, registry::AssetRegistry, ContentAssetRoot,
};

mod export;
mod files;
mod import;
mod measure;
mod output;
mod report;
mod settings;

pub use export::export_training;
pub use import::import_training;
pub use report::{ErrorStats, TrainingReport};
pub use settings::TrainingSettings;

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
}

/// What [`export_training`] wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportedTraining {
    /// The address the trained model will be written to.
    pub model: String,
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

impl ExportedTraining {
    /// What the export prints.
    ///
    /// `exported <model>: <n> frames, <b> bones, <f> features`, then the count of clip events,
    /// indented, and a `warning: <model>: ` line when a frame's scale is animated.
    pub fn lines(&self) -> Vec<String> {
        let model = &self.model;
        let mut lines = vec![
            format!(
                "exported {model}: {} frames, {} bones, {} features",
                self.frames, self.bones, self.features
            ),
            format!(
                "  Clip events a learned node will not fire: {}",
                self.events
            ),
        ];
        if self.animated_scale {
            lines.push(format!(
                "warning: {model}: a frame's scale differs from the rest pose's, and a learned node plays the rest pose's scale"
            ));
        }
        lines
    }
}

impl fmt::Display for ExportedTraining {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.lines().join("\n"))
    }
}

/// What [`import_training`] wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedTraining {
    /// The address the model was written to.
    pub model: String,
    /// How far the trained networks are from the database.
    pub report: TrainingReport,
}

impl ImportedTraining {
    /// What the import prints: `trained <model>`, then the [`TrainingReport::lines`], each
    /// indented by two spaces.
    pub fn lines(&self) -> Vec<String> {
        std::iter::once(format!("trained {}", self.model))
            .chain(
                self.report
                    .lines()
                    .into_iter()
                    .map(|line| format!("  {line}")),
            )
            .collect()
    }
}

impl fmt::Display for ImportedTraining {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.lines().join("\n"))
    }
}
