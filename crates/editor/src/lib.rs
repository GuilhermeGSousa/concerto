//! The engine-native editor.
//!
//! Panels submit commands; project systems own I/O.
pub mod actions;
pub mod asset_editor;
pub mod asset_picker;
pub mod content;
pub mod diagnostics;
pub mod dock;
pub mod drag_drop;
mod entity_ids;
pub mod entity_picker;
pub mod fonts;
pub mod gizmo_choices;
pub mod guard;
pub mod hierarchy;
pub mod hosted;
pub mod import;
pub mod import_fold;
pub mod inspected_asset;
pub mod inspector;
pub mod joint_picker;
pub mod links;
pub mod mcp;
pub mod name_menu;
pub mod picker_menu;
pub mod placement;
pub mod preview;
pub mod project;
mod property;
mod run;
pub mod scene;
pub mod shell;
pub mod tabs;
pub mod timeline;
pub mod tool_editor;
pub mod tools;
mod tree_items;
pub mod viewport;
pub mod viewport_shading;
pub mod window_chrome;
mod workspace;

use concerto_mesh::MeshComponent;
pub use run::{run, run_with};

use concerto_app::{App, Plugin};
use concerto_ecs::IntoSystemConfig;
use std::path::PathBuf;

use crate::asset_picker::AssetPickerPlugin;
use crate::entity_picker::EntityPickerPlugin;

/// The whole editor: its panels, documents, scene tools and project systems, for one game's
/// recipe.
///
/// [`run`] and [`run_with`] add it; a test or an embedding `App` can add it directly.
pub struct EditorPlugin {
    /// The project to open at startup, or `None` to start without one.
    pub project: Option<PathBuf>,
    /// Let the window manager draw the window frame instead of the editor.
    pub decorated: bool,
    /// What the `App` of each scene being edited is built from.
    pub recipe: fn(&mut App),
}

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(dock::PanelRegistry::default());
        app.register_plugin(fonts::FontsPlugin);
        app.register_plugin(dock::DockPlugin);
        app.register_plugin(actions::ActionsPlugin);
        app.insert_resource(project::EditorCommands::default());
        app.insert_resource(project::ProjectState::default());
        app.insert_resource(concerto_foundation::assets::registry::AssetRegistry::default());
        app.register_plugin(project::ProjectPlugin);
        app.register_plugin(hierarchy::HierarchyPlugin);
        app.register_plugin(content::ContentPlugin);
        app.register_plugin(import::ImportPlugin);
        app.register_plugin(diagnostics::DiagnosticsPlugin);
        app.register_plugin(inspector::InspectorPlugin);
        app.register_plugin(inspector::ReflectRowsPlugin);
        app.insert_resource(asset_editor::AssetEditorRegistry::default());
        app.register_plugin(tool_editor::ToolEditorPlugin);
        app.insert_resource(asset_editor::AssetEditorCommands::default());
        app.insert_resource(asset_editor::ActiveEditor::default());
        app.insert_resource(guard::UnsavedGuard::default());
        app.register_plugin(guard::GuardPlugin);
        app.add_system(
            concerto_app::schedule_groups::Update,
            asset_editor::process_editor_commands,
        );
        app.add_system(
            concerto_app::schedule_groups::LateUpdate,
            asset_editor::request_save,
        );
        app.add_system(
            concerto_app::schedule_groups::Update,
            asset_editor::report_saves_as_written,
        );
        app.register_plugin(hosted::HostedPlugin);
        app.register_plugin(preview::PreviewHostPlugin);
        app.register_plugin(scene::ScenePlugin {
            recipe: self.recipe,
            clipboard: Some(concerto_window::clipboard::WindowClipboard::use_os_clipboard),
        });
        app.register_plugin(inspected_asset::InspectedAssetPlugin);
        app.register_plugin(placement::AssetPlacementPlugin);
        app.register_plugin(links::LinksPlugin);
        app.register_plugin(timeline::TimelinePlugin);
        app.register_plugin(concerto_ui::graph_canvas::GraphCanvasPlugin);
        app.register_plugin(concerto_ui::graph_canvas::navigation::GraphBreadcrumbPlugin);
        app.insert_resource(
            concerto_ui::graph_canvas::CanvasStyle::new(
                fonts::glyph::CARET_LEFT,
                fonts::glyph::CARET_RIGHT,
            )
            .with_arrow_family(concerto_ui::text::FontFamily::Name(fonts::PHOSPHOR.into()))
            .with_arrow_size(fonts::ICON_SIZE),
        );
        app.register_plugin(drag_drop::DragDropPlugin);
        app.add_system(
            concerto_app::schedule_groups::Update,
            workspace::create_editor_hosts.after(asset_editor::process_editor_commands),
        );
        app.add_system(
            concerto_app::schedule_groups::Update,
            workspace::sync_workspace
                .after(workspace::create_editor_hosts)
                .before(dock::apply_layout),
        );
        app.add_system(
            concerto_app::schedule_groups::Update,
            workspace::reset_workspace_input,
        );
        app.add_listener(workspace::reset_input_for_viewport_target);
        app.register_plugin(viewport::ViewportPlugin);
        app.register_plugin(viewport_shading::ViewportShadingPlugin);
        app.register_plugin(gizmo_choices::ComponentGizmosPlugin);
        app.register_plugin(shell::ShellPlugin);
        app.register_plugin(tabs::TabsPlugin);
        app.register_plugin(window_chrome::WindowChromePlugin {
            decorated: self.decorated,
        });
        app.register_type::<MeshComponent>();
        app.register_plugin(AssetPickerPlugin);
        app.register_plugin(EntityPickerPlugin);

        if let Some(path) = &self.project {
            app.get_resource_mut::<project::EditorCommands>()
                .expect("EditorCommands was just inserted")
                .0
                .push_back(project::EditorCommand::OpenProject(path.clone()));
        }
    }
}
