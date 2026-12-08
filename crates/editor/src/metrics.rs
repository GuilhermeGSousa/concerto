//! [`EditorMetrics`], the sizes of the editor's own elements.
use concerto_ecs::Resource;

/// Sizes of editor-only elements, in logical pixels.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct EditorMetrics {
    /// Height of a document tab and of the strip that holds them.
    pub tab_height: f32,
    /// Height of a pill button, such as a scene tab's Play, Pause and Step.
    pub pill_height: f32,
    /// Horizontal padding inside a picker button.
    pub picker_padding: f32,
    /// Gap between a picker button's label and its caret.
    pub picker_gap: f32,
    /// Width of every picker menu.
    pub picker_menu_width: f32,
    /// Width of every node box on a graph canvas.
    pub graph_node_width: f32,
}

impl EditorMetrics {
    /// The sizes that go with the Nocturne theme.
    pub fn nocturne() -> Self {
        Self {
            tab_height: 30.0,
            pill_height: 24.0,
            picker_padding: 8.0,
            picker_gap: 6.0,
            picker_menu_width: 240.0,
            graph_node_width: 224.0,
        }
    }
}

impl Default for EditorMetrics {
    fn default() -> Self {
        Self::nocturne()
    }
}
