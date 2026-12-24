//! The importers an import can run, held as a value that anything may add to.
use std::path::Path;
use std::sync::Arc;

use anyhow::{bail, Context};
use concerto_asset_import::{ErasedImporter, Importer};
use concerto_ecs::Resource;
use concerto_foundation::assets::registry::AssetEntry;

use crate::config::ContentConfig;
use crate::{extension_of, import_with, ImportSettings, ImportedSource, Placement};

/// The registered importers, found by the file extensions they read.
///
/// It starts empty: this crate has no importer of its own. In the editor it is
/// a resource, filled by plugins with `register_importer`. No two importers in
/// it have the same name or read the same extension. A clone shares the
/// importers, so an import on another thread takes one.
#[derive(Resource, Clone, Default)]
pub struct Importers {
    importers: Vec<Arc<dyn ErasedImporter>>,
}

impl Importers {
    /// Adds the importer `I`.
    ///
    /// # Errors
    ///
    /// Fails, and adds nothing, when an importer with the same name is
    /// registered or another one reads one of `I`'s extensions.
    pub fn register<I: Importer + Default + 'static>(&mut self) -> anyhow::Result<()> {
        let importer: Arc<dyn ErasedImporter> = Arc::new(I::default());
        let name = importer.name();
        if self.iter().any(|other| other.name() == name) {
            bail!("an importer named '{name}' is already registered");
        }
        for extension in importer.supported_extensions() {
            if let Some(other) = self.for_extension(extension) {
                bail!(
                    "importers '{}' and '{name}' both read '.{extension}' files",
                    other.name()
                );
            }
        }
        self.importers.push(importer);
        Ok(())
    }

    /// The registered importers, in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = &dyn ErasedImporter> {
        self.importers.iter().map(Arc::as_ref)
    }

    /// The importer for files with `extension`, given without a dot and in any case.
    pub fn for_extension(&self, extension: &str) -> Option<&dyn ErasedImporter> {
        self.iter().find(|importer| {
            importer
                .supported_extensions()
                .iter()
                .any(|supported| supported.eq_ignore_ascii_case(extension))
        })
    }

    /// Every extension a registered importer reads, without dots.
    pub fn extensions(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.iter()
            .flat_map(|importer| importer.supported_extensions().iter().copied())
    }

    pub(crate) fn reading(
        &self,
        read: &Path,
        source: &Path,
    ) -> anyhow::Result<&dyn ErasedImporter> {
        let extension = extension_of(read);
        self.for_extension(&extension).with_context(|| {
            format!(
                "no importer handles '.{extension}' (source '{}')",
                source.display()
            )
        })
    }

    /// Imports a source in place and returns an entry, with provenance, for every content asset written.
    ///
    /// No registry file is written. The source's committed `.import.toml` sidecar
    /// owns output UUIDs; scanning content headers finds their current locations,
    /// including files moved since the previous import. An output that has lost its
    /// import provenance belongs to the editor, is not rewritten, and is not
    /// returned. A source that emits a scene stores its meshes, materials and
    /// skeletons inside the scene's file unless the sidecar says `file = true`.
    ///
    /// The complete plan is validated before writing. Files are staged and replaced
    /// individually; this is not a multi-file transaction or a concurrent writer API.
    ///
    /// # Errors
    ///
    /// Fails when `config` is invalid, when `source` or `project_root` does not
    /// resolve, when no registered importer reads the source's extension, when the
    /// content tree or the sidecar cannot be read, when the importer fails, and when
    /// an output cannot be written.
    pub fn import_source(
        &self,
        source: &Path,
        project_root: &Path,
        config: &ContentConfig,
    ) -> anyhow::Result<Vec<AssetEntry>> {
        config.validate()?;
        let source = source
            .canonicalize()
            .with_context(|| format!("resolving source '{}'", source.display()))?;
        std::fs::create_dir_all(project_root)?;
        let project_root = project_root.canonicalize()?;
        let imported = import_with(
            self.reading(&source, &source)?,
            &source,
            &source,
            &project_root,
            config,
            ImportSettings::default(),
        )?;
        Ok(imported.assets)
    }

    /// Imports `source` into the project as `destination`, copying it and every file it refers to.
    ///
    /// Nothing is copied unless the import succeeds. Given `settings` are written to
    /// the sidecar, and given asset settings to the source's main asset.
    ///
    /// # Errors
    ///
    /// Fails when `config` is invalid, when `source` does not resolve, when
    /// `destination` is not a file inside the project with the source's extension,
    /// when no registered importer reads that extension, when the content tree or
    /// the sidecar cannot be read, when the importer fails, and when a file cannot
    /// be copied or written.
    pub fn import_source_into(
        &self,
        source: &Path,
        destination: &str,
        project_root: &Path,
        config: &ContentConfig,
        settings: ImportSettings,
    ) -> anyhow::Result<ImportedSource> {
        config.validate()?;
        std::fs::create_dir_all(project_root)?;
        let placement = Placement::resolve(source, destination, project_root)?;
        import_with(
            self.reading(&placement.source, &placement.placed)?,
            &placement.source,
            &placement.placed,
            &placement.project_root,
            config,
            settings,
        )
    }
}
