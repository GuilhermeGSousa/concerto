//! Lets the editor import worlds exported from Lorewright, as an extension of `concerto-editor`.

use concerto_app::App;
use concerto_editor::import::ImporterAppExt;
use concerto_lorewright::LoreImporter;

/// Adds the importer of `.lore` files to the editor's `App`.
///
/// A game lists it under `[package.metadata.concerto.editor]` in its `Cargo.toml`.
///
/// # Panics
///
/// Panics when `app` is not the editor's, or when another importer reads `.lore` files.
pub fn install(app: &mut App) {
    app.register_importer::<LoreImporter>()
        .expect("the editor has no other importer for .lore files");
}
