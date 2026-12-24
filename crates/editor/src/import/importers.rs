//! The importers the editor runs, and how an extension crate adds one.

use concerto_app::{App, Plugin};
use concerto_asset_import::ErasedImporter;
use concerto_import::Importers;

/// Adds importers to the editor's `App`.
pub trait ImporterAppExt {
    /// Adds `importer` to the app's [`Importers`] and registers its settings types, so that the
    /// Import… dialog, the file picker and the `import_source` tool take the files it reads.
    ///
    /// An extension crate calls it from its `install` function. Unwrap the result there: the
    /// editor then stops at startup, naming both importers, instead of importing with an
    /// unexpected one.
    ///
    /// # Errors
    ///
    /// Returns an error when [`ImportPlugin`](super::ImportPlugin) is not registered, or when a
    /// registered importer has the same name or reads one of the same extensions.
    fn register_importer(
        &mut self,
        importer: &'static dyn ErasedImporter,
    ) -> anyhow::Result<&mut Self>;
}

impl ImporterAppExt for App {
    fn register_importer(
        &mut self,
        importer: &'static dyn ErasedImporter,
    ) -> anyhow::Result<&mut Self> {
        self.get_resource_mut::<Importers>()
            .ok_or_else(|| anyhow::anyhow!("ImportPlugin is not registered"))?
            .register(importer)?;
        let types = self.main_mut().world_mut().type_registry();
        importer.register_types(&mut types.write());
        Ok(self)
    }
}

/// Registers the engine's importers: images, glTF, OBJ, BVH and audio.
///
/// Register it after [`ImportPlugin`](super::ImportPlugin); `EditorPlugin` does.
pub struct DefaultImportersPlugin;

impl DefaultImportersPlugin {
    const IMPORTERS: [&dyn ErasedImporter; 5] = [
        &concerto_render::importers::image_importer::ImageImporter,
        &concerto_gltf::gltf_importer::GltfImporter,
        &concerto_obj::obj_importer::ObjImporter,
        &concerto_bvh::bvh_importer::BvhImporter,
        &concerto_audio::AudioImporter,
    ];
}

impl Plugin for DefaultImportersPlugin {
    /// # Panics
    ///
    /// Panics when `ImportPlugin` is not registered, or another importer already reads one of
    /// these files.
    fn build(&self, app: &mut App) {
        for importer in Self::IMPORTERS {
            app.register_importer(importer)
                .expect("the engine's importers are registered first, after ImportPlugin");
        }
    }
}
