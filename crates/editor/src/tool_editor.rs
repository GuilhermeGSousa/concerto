//! Tool documents: tabs that show a tool of the editor rather than an asset, opened from the
//! Tools dropdown in the top strip or by MCP `open_tool`.
use anyhow::{Result, bail};
use concerto_app::{App, Plugin, schedule_groups::Startup};
use concerto_ecs::{
    Component, Query, Res, ResMut, Resource, With,
    command::{CommandQueue, EntityCommandQueue},
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
};
use concerto_ui::{
    anchor::{UIAnchorAlign, UIAnchoredPanel, toggle_owned_panels},
    elements::prelude::*,
    interaction::UIClick,
    node::{UINode, UIRect},
    theme::UITheme,
    transform::UIValue,
};
use concerto_window::input::MouseButton;

use crate::{
    asset_editor::{AssetEditorCommand, AssetEditorCommands, AssetEditorRegistry},
    dock::{DockedApp, PanelDescriptor, PanelRegistry, Region},
    fonts::{ICON_COLUMN, ICON_SIZE, glyph, icon},
    metrics::EditorMetrics,
    window_chrome::WindowChromeControl,
};

/// Installs a tool's components when its document opens: the asset-less twin of
/// [`AssetEditor`](crate::asset_editor::AssetEditor).
pub trait ToolEditor: Send + Sync + 'static {
    /// Inserts this tool's components on its new document; `editor` is the document's entity.
    fn build(&self, _editor: &mut EntityCommandQueue) {}
    /// Whether the tool's document gets a host in the left panel's region, in place of the hierarchy.
    fn left_host(&self) -> bool {
        true
    }
    /// Whether the tool's document gets a host in the bottom strip, beside the Asset Browser.
    fn bottom_host(&self) -> bool {
        false
    }
}

/// How a tool is named and shown: its kind, its tab's title and its tab's icon.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolTab {
    /// The name the tool is opened by, in [`AssetEditorCommand::OpenTool`] and MCP `open_tool`,
    /// and the document's [`EditorDocument::asset_type`](crate::asset_editor::EditorDocument::asset_type).
    pub kind: &'static str,
    /// The tab's title and the tool's row in the Tools dropdown.
    pub title: String,
    /// The Phosphor glyph on the tab and the row, [`glyph::FILE`] unless set.
    pub icon: char,
}

impl ToolTab {
    /// A tool opened as `kind` and titled `title`.
    pub fn new(kind: &'static str, title: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            icon: glyph::FILE,
        }
    }

    /// Shows `icon` on the tool's tab and row.
    pub fn with_icon(mut self, icon: char) -> Self {
        self.icon = icon;
        self
    }
}

struct RegisteredTool {
    tab: ToolTab,
    editor: Box<dyn ToolEditor>,
}

/// The registered tools, in the order they were registered.
#[derive(Resource, Default)]
pub struct ToolEditorRegistry {
    tools: Vec<RegisteredTool>,
}

impl ToolEditorRegistry {
    /// Registers `E` as the tool `tab` names.
    ///
    /// # Errors
    ///
    /// Returns an error when a tool of `tab.kind` is already registered.
    pub fn register<E: ToolEditor + Default>(&mut self, tab: ToolTab) -> Result<()> {
        if self.tab(tab.kind).is_some() {
            bail!("a tool is already registered as {}", tab.kind);
        }
        self.tools.push(RegisteredTool {
            tab,
            editor: Box::new(E::default()),
        });
        Ok(())
    }

    /// The registered tools' tabs, in the order they were registered.
    pub fn tabs(&self) -> impl Iterator<Item = &ToolTab> {
        self.tools.iter().map(|tool| &tool.tab)
    }

    /// The tab of the tool registered as `kind`.
    pub fn tab(&self, kind: &str) -> Option<&ToolTab> {
        self.tabs().find(|tab| tab.kind == kind)
    }

    fn editor(&self, kind: &str) -> Option<&dyn ToolEditor> {
        self.tools
            .iter()
            .find(|tool| tool.tab.kind == kind)
            .map(|tool| tool.editor.as_ref())
    }

    /// Whether the document of the tool `kind` gets a `left` host; an unknown kind does.
    pub fn left_host(&self, kind: &str) -> bool {
        self.editor(kind).is_none_or(|editor| editor.left_host())
    }

    /// Whether the document of the tool `kind` gets a `bottom` host; an unknown kind does not.
    pub fn bottom_host(&self, kind: &str) -> bool {
        self.editor(kind).is_some_and(|editor| editor.bottom_host())
    }

    pub(crate) fn refuse_asset_kind(&self, kind: &str) -> Result<()> {
        if self.tab(kind).is_some() {
            bail!("{kind} is the kind of a tool");
        }
        Ok(())
    }

    pub(crate) fn build(&self, kind: &str, editor: &mut EntityCommandQueue) {
        if let Some(tool) = self.editor(kind) {
            tool.build(editor);
        }
    }
}

/// Application convenience API for tool registration.
pub trait ToolEditorAppExt {
    /// Registers `E` as the tool `tab` names in the app's [`ToolEditorRegistry`].
    ///
    /// # Errors
    ///
    /// Returns an error when [`ToolEditorRegistry`] is not installed, when a tool of `tab.kind` is
    /// already registered, or when an asset editor is registered for `tab.kind`.
    fn register_tool_editor<E: ToolEditor + Default>(&mut self, tab: ToolTab) -> Result<&mut Self>;
}

impl ToolEditorAppExt for App {
    fn register_tool_editor<E: ToolEditor + Default>(&mut self, tab: ToolTab) -> Result<&mut Self> {
        if self
            .get_resource::<AssetEditorRegistry>()
            .is_some_and(|assets| assets.editor_kind(tab.kind).is_some())
        {
            bail!("{} is the kind of an asset editor", tab.kind);
        }
        self.get_resource_mut::<ToolEditorRegistry>()
            .ok_or_else(|| anyhow::anyhow!("ToolEditorRegistry is not installed"))?
            .register::<E>(tab)?;
        Ok(self)
    }
}

/// On a document that shows a tool; its [`EditorDocument`](crate::asset_editor::EditorDocument)
/// names the tool in `asset_type` and never has an asset.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct ToolDocument;

#[derive(Component)]
struct ToolsMenu;

/// The id the Tools dropdown's button is registered under in the [`PanelRegistry`].
pub const PANEL_ID: &str = "concerto.tools";

/// Installs the [`ToolEditorRegistry`] and the Tools dropdown in the top strip, after the stats,
/// which lists the tools registered before `Startup` and is left out when there are none.
pub struct ToolEditorPlugin;

impl Plugin for ToolEditorPlugin {
    fn build(&self, app: &mut App) {
        if app.get_resource::<ToolEditorRegistry>().is_none() {
            app.insert_resource(ToolEditorRegistry::default());
        }
        if app.get_resource::<EditorMetrics>().is_none() {
            app.insert_resource(EditorMetrics::default());
        }
        app.add_panel(PanelDescriptor {
            id: PANEL_ID,
            title: "Tools",
            region: Region::Stats,
        });
        app.add_system(Startup, build_tools_menu);
    }
}

fn build_tools_menu(
    tools: Res<ToolEditorRegistry>,
    registry: Res<PanelRegistry>,
    theme: Res<UITheme>,
    metrics: Res<EditorMetrics>,
    mut cmd: CommandQueue,
) {
    if tools.tools.is_empty() {
        return;
    }
    let Some(body) = registry.body(PANEL_ID) else {
        return;
    };
    let mut row = cmd.entity(body);
    let mut button = row.spawn_child((
        theme
            .pressable()
            .row()
            .gap(theme.spacing_xs)
            .radius_md()
            .height(UIValue::Px(30.0))
            .padding(UIRect::axes(0.0, theme.spacing_sm))
            .margin(UIRect::axes(0.0, theme.spacing_sm))
            .z_index(70)
            .on_click(toggle_owned_panels),
        WindowChromeControl,
    ));
    button
        .add_child(icon(&theme, glyph::TOOLBOX, ICON_SIZE).muted())
        .add_child(theme.label("Tools").single_line().muted())
        .add_child(icon(&theme, glyph::CARET_DOWN, theme.font_size_sm).muted());
    let button = button.entity();
    let menu = cmd
        .spawn((
            theme
                .dropdown(button)
                .anchor_align(UIAnchorAlign::End)
                .width(UIValue::Px(metrics.picker_menu_width))
                .padding(theme.spacing_xs),
            ToolsMenu,
        ))
        .entity();
    for tab in tools.tabs() {
        cmd.entity(menu).add_child_with(
            theme
                .pressable()
                .row()
                .padding(UIRect::axes(6.0, 8.0))
                .on_click(open_tool(tab.kind)),
            |mut row| {
                row.add_child((
                    UINode::default()
                        .with_width(UIValue::Px(ICON_COLUMN))
                        .with_flex_shrink(0.0),
                    icon(&theme, tab.icon, ICON_SIZE).muted(),
                ))
                .add_child(theme.label(tab.title.clone()).no_wrap());
            },
        );
    }
}

fn open_tool(kind: &'static str) -> Listener<UIClick> {
    (move |on: On<UIClick>,
           mut menus: Query<&mut UIAnchoredPanel, With<ToolsMenu>>,
           mut requests: ResMut<AssetEditorCommands>| {
        if on.signal().button != MouseButton::Left {
            return;
        }
        for mut panel in menus.iter_mut() {
            if panel.open {
                panel.open = false;
            }
        }
        requests.0.push_back(AssetEditorCommand::OpenTool(kind));
    })
    .into_listener()
}
