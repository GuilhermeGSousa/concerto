use concerto_foundation::assets::{
    asset_server::AssetServer, derived::CookWarning, registry::AssetEntry,
};

use super::Content;
use crate::key::{Freshness, ModelFile};

/// The warnings a cook gives for the project's
/// [`LearnedMotionModel`](crate::LearnedMotionModel)s, in address order.
///
/// There is one for each model that is not [`Fresh`](Freshness::Fresh): a model trained from an
/// older database, one that is not trained, one whose networks changed, and one whose database,
/// skeleton or clip cannot be read. Such a model still ships as it is, so none of them fails a
/// cook. Each message says which it is, and all but the last end with the
/// `cargo concerto train` command that trains the model.
///
/// `server` gives the project: its content root, which must be a directory, and its registry.
/// Each model is decoded from its file without being loaded, and [`Freshness`] reads and hashes
/// the files of its database and its networks, so nothing is loaded through `server`.
///
/// # Errors
///
/// Returns an error when the content root is not a directory, or when a model's file cannot be
/// read or decoded.
///
/// # Panics
///
/// Panics if a thread panicked while holding one of `server`'s locks.
pub fn cook_warnings(server: &AssetServer) -> anyhow::Result<Vec<CookWarning>> {
    let content = Content::of(server)?;
    let mut warnings = Vec::new();
    for entry in content.models(None)? {
        let model = content.model(entry)?;
        if let Some(message) = content.cook_message(&model) {
            warnings.push(CookWarning {
                address: entry.location(),
                message,
            });
        }
    }
    Ok(warnings)
}

impl Content {
    fn cook_message(&self, model: &ModelFile) -> Option<String> {
        let train = format!("run cargo concerto train {}", self.dir.display());
        match model.freshness(&self.dir, &self.registry) {
            Freshness::Fresh => None,
            Freshness::Stale => {
                let database = self
                    .registry
                    .get(model.training.database.id())
                    .map_or_else(|| "database".to_owned(), AssetEntry::location);
                Some(format!("trained from an older {database}; {train}"))
            }
            Freshness::Untrained => Some(format!(
                "not trained, so a LearnedMotionMatchingNode holds its pose in place of playing it; {train}"
            )),
            Freshness::NetworksChanged { reason } => Some(format!(
                "its networks are not the ones its training wrote: {reason}; {train}"
            )),
            Freshness::SourceMissing { reason } => Some(format!(
                "what it was trained from cannot be read, so it plays as it is and cannot be checked or trained again: {reason}"
            )),
        }
    }
}
