//! The tab of a [`LearnedMotionModel`] and its `learned_model_status` tool, as an extension of `concerto-editor`.
mod block;
mod save;
mod status;

use concerto_app::{App, schedule_groups::Update};
use concerto_ecs::{IntoSystemConfig, command::EntityCommandQueue};
use concerto_editor::{
    asset_editor::{AssetEditor, AssetEditorAppExt},
    fonts::{AssetIconsAppExt, glyph},
    inspected_asset::{InspectedAssetEditor, InspectedAssetSystems},
};
use concerto_foundation::assets::{Asset, asset_server::AssetServer, handle::AssetHandle};
use concerto_lmm::{LearnedMotionModel, ModelTraining, TrainingSettings};
use concerto_mcp::{AppMcpExt, McpTool, Needs};
use concerto_motion_matching::MotionDatabase;

pub use status::{LearnedModelStatus, training_lines};

use block::{
    TrainingStatus, build_training_block, follow_training_inputs, mark_training_work,
    refresh_training_status, sync_training_block,
};

/// Opens a [`LearnedMotionModel`] in the generic form tab, with a Training block above the form.
///
/// The form edits the `database` and `settings` of the model's [`ModelTraining`]. A save writes
/// them with what else the model's file holds at that moment, so a training that rewrote the file
/// while the tab was open is never undone by the tab. It fails when the file cannot be read back.
#[derive(Default)]
pub struct LearnedMotionModelEditor;

impl AssetEditor for LearnedMotionModelEditor {
    fn build(&self, editor: &mut EntityCommandQueue) {
        InspectedAssetEditor {
            record: save::record(),
        }
        .build(editor);
        editor.insert(TrainingStatus::default());
    }

    fn form(&self) -> bool {
        true
    }
}

/// Adds the [`LearnedMotionModel`] tab and the `learned_model_status` tool to the editor's `App`.
///
/// # Panics
///
/// Panics if `app` lacks the editor's asset-editor registry, as an `App` the editor did not
/// build does, or when the `LearnedMotionModel` asset already has an editor there.
pub fn install(app: &mut App) {
    if let Some(server) = app.get_resource::<AssetServer>() {
        server.name_asset::<LearnedMotionModel>();
        if !server.is_registered::<MotionDatabase>() {
            server.name_asset::<MotionDatabase>();
        }
    }
    app.register_type::<ModelTraining>()
        .register_type::<TrainingSettings>()
        .register_type::<AssetHandle<MotionDatabase>>()
        .register_asset_icon(LearnedMotionModel::name(), glyph::LIGHTBULB);
    app.insert_resource(status::ReadModels::default());
    app.register_creatable_asset_editor::<LearnedMotionModel, LearnedMotionModelEditor>()
        .expect("the editor's App holds the asset-editor registry")
        .add_system(
            Update,
            (
                follow_training_inputs,
                refresh_training_status,
                mark_training_work,
                build_training_block,
                sync_training_block,
            )
                .chain()
                .after(InspectedAssetSystems),
        )
        .add_system(Update, status::answer_learned_model_status)
        .add_tool::<LearnedModelStatus, _>(
            McpTool::new("learned_model_status").needs(Needs::Project),
            status::learned_model_status,
        );
}
