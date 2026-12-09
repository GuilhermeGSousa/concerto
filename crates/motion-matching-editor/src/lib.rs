//! The asset editor of a [`MotionDatabase`] definition, as an extension of `concerto-editor`.
mod derive;
mod document;
mod facts;
mod panels;
mod playback;
mod preview;
mod save;
#[cfg(test)]
mod tests;

use concerto_animation::clip::AnimationClip;
use concerto_app::{
    App,
    schedule_groups::{LateUpdate, Update},
};
use concerto_ecs::IntoSystemConfig;
use concerto_editor::asset_editor::AssetEditorAppExt;
use concerto_editor::fonts::{AssetIconsAppExt, glyph};
use concerto_editor::metrics::EditorMetrics;
use concerto_foundation::assets::{Asset, asset_server::AssetServer};
use concerto_motion_matching::MotionDatabase;

pub use derive::{BakedStats, ChannelStats, SpanStats};
pub use document::{
    ChannelId, DatabaseEntries, DatabaseSettings, DefinitionDocument, HeldChannel,
    MotionDatabaseEditor, read_definition,
};
pub use facts::{EntryFacts, read_skeleton};
pub use playback::{BakedPlayback, DatabaseProgress, SeekDatabase, ShowDatabase};
pub use preview::database_preview;

use derive::{derive_definitions, follow_written_inputs, mark_background_work};
use document::{
    clear_status_on_edit, follow_definition_edits, load_definition, restore_discarded_edits,
};
use facts::{follow_skeleton, read_entry_facts};
use panels::{
    build_definition_panels, sync_channel_rows, sync_definition_panels, sync_panel_scroll,
};
use playback::{follow_playback, follow_preview_time};
use save::save_definitions;

/// Adds the motion database editor to the editor's `App`.
///
/// # Panics
///
/// Panics if `app` lacks the editor's asset-editor registry, as an `App`
/// the editor did not build does.
pub fn install(app: &mut App) {
    if app.get_resource::<EditorMetrics>().is_none() {
        app.insert_resource(EditorMetrics::default());
    }
    app.register_derived_asset::<AnimationClip>();
    if let Some(server) = app.get_resource::<AssetServer>()
        && !server.is_registered::<MotionDatabase>()
    {
        server.name_asset::<MotionDatabase>();
    }
    app.register_asset_icon(MotionDatabase::name(), glyph::DATABASE);
    app.register_creatable_asset_editor::<MotionDatabase, MotionDatabaseEditor>()
        .expect("the editor's App holds the asset-editor registry")
        .add_system(
            Update,
            (
                (
                    follow_definition_edits,
                    save_definitions,
                    load_definition,
                    follow_skeleton,
                    read_entry_facts,
                    follow_written_inputs,
                    derive_definitions,
                    follow_playback,
                    follow_preview_time,
                )
                    .chain(),
                (
                    mark_background_work,
                    build_definition_panels,
                    sync_definition_panels,
                    sync_channel_rows,
                )
                    .chain(),
            )
                .chain(),
        )
        .add_system(LateUpdate, sync_panel_scroll)
        .add_listener(clear_status_on_edit)
        .add_listener(restore_discarded_edits);
}
