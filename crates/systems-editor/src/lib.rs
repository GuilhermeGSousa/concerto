//! The system graph tab, as an extension of `concerto-editor`: the schedules of the game's
//! `App`, one at a time, with their sets, systems and ordering, read-only.
mod document;
mod graph;
mod panels;
mod tools;

use concerto_app::{App, Plugin, schedule_groups::Update};
use concerto_ecs::IntoSystemConfig;
use concerto_editor::{
    fonts::glyph,
    tool_editor::{ToolEditorAppExt, ToolTab},
};

pub use document::{SelectGraphItem, ShowSchedule, SystemGraphDocument, SystemGraphTool};
pub use graph::{GraphItem, SystemLevel};
pub use tools::{
    SystemGraphInspect, SystemGraphOpen, SystemGraphSchedules, SystemGraphSelect, SystemGraphShow,
    SystemGraphUp,
};

use document::{show_first_schedule, start_describing};
use panels::{build_system_graph_panels, sync_system_graph_panels};

/// The kind the system graph tool is registered as, which MCP `open_tool` takes.
pub const SYSTEM_GRAPH: &str = "system-graph";

/// Registers [`SystemGraphTool`] as the tool `system-graph`, runs its tab and adds its MCP tools.
pub struct SystemGraphPlugin;

impl Plugin for SystemGraphPlugin {
    fn build(&self, app: &mut App) {
        app.register_tool_editor::<SystemGraphTool>(
            ToolTab::new(SYSTEM_GRAPH, "System graph").with_icon(glyph::GRAPH),
        )
        .expect("the editor's App holds the tool registry")
        .add_system(
            Update,
            (
                start_describing,
                show_first_schedule,
                build_system_graph_panels,
                sync_system_graph_panels,
            )
                .chain(),
        );
        tools::build(app);
    }
}

/// Adds the system graph tab to the editor's `App`.
pub fn install(app: &mut App) {
    app.register_plugin(SystemGraphPlugin);
}
