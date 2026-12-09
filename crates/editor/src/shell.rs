//! The chrome around the scene: what is open, and what the editor last had to say.
use concerto_app::{
    App, Plugin,
    schedule_groups::{LateUpdate, Startup},
};
use concerto_ecs::{
    Component, Entity, Query, Res, World,
    command::CommandQueue,
    query::{change_detection::DetectChanges, filter::Added},
    system::input::SystemLocal,
    world::FromWorld,
};
use concerto_foundation::assets::registry::AssetRegistry;
use concerto_ui::{
    elements::prelude::*,
    node::{UINode, UIRect},
    text::UIText,
    theme::UITheme,
    transform::UIValue,
};
use taffy::FlexDirection;

use crate::dock::{DockedApp, PanelDescriptor, PanelRegistry, Region};
use crate::fonts::{ICON_COLUMN, ICON_SIZE, MEDIUM, brand_mark, glyph, icon};
use crate::metrics::EditorMetrics;
use crate::project::ProjectState;
use crate::scene::SceneState;
use crate::tabs::{TabScroll, TabStrip, TabStripContent};

/// The id the editor's name, top left, is registered under in the [`PanelRegistry`].
pub const BRAND_ID: &str = "concerto.brand";
const BRAND_SIZE: f32 = 20.0;
/// The id the status line is registered under in the [`PanelRegistry`].
pub const CHATTER_ID: &str = "concerto.chatter";

/// Adds the editor's name, the document tab strip and the status line, which shows the project's
/// status.
pub struct ShellPlugin;

impl Plugin for ShellPlugin {
    fn build(&self, app: &mut App) {
        if app.get_resource::<EditorMetrics>().is_none() {
            app.insert_resource(EditorMetrics::default());
        }
        app.add_panel(PanelDescriptor {
            id: BRAND_ID,
            title: "Concerto",
            region: Region::Brand,
        });
        app.add_panel(PanelDescriptor {
            id: CHATTER_ID,
            title: "Chatter",
            region: Region::Status,
        });
        app.add_system(Startup, build_chrome)
            .add_system(LateUpdate, refresh_chrome);
    }
}

#[derive(Component)]
enum Label {
    Chatter,
    ChatterGlyph,
}

pub(crate) fn build_chrome(
    mut cmd: CommandQueue,
    registry: Res<PanelRegistry>,
    theme: Res<UITheme>,
    metrics: Res<EditorMetrics>,
) {
    if let Some(brand) = registry.body(BRAND_ID) {
        cmd.entity(brand)
            .add_child_with(theme.row().grow(), |mut row| {
                row.add_child((
                    UINode::default()
                        .with_width(UIValue::Px(BRAND_SIZE))
                        .with_flex_shrink(0.0),
                    brand_mark(&theme, BRAND_SIZE).color(theme.accent),
                ));

                row.add_child(theme.label("Concerto").weight(MEDIUM));

                row.add_child_with(
                    (
                        UINode::default()
                            .with_flex_grow(1.0)
                            .with_flex_direction(FlexDirection::Row)
                            .with_align_items(taffy::AlignItems::Center)
                            .with_gap(glam::Vec2::new(2.0, 0.0))
                            .with_min_width(UIValue::Px(0.0))
                            .with_height(UIValue::Px(metrics.tab_height))
                            .with_z_index(70)
                            .with_overflow_x(taffy::Overflow::Clip)
                            .with_overflow_y(taffy::Overflow::Clip),
                        TabStrip,
                        concerto_ui::interaction::Interactable,
                        crate::window_chrome::WindowChromeControl,
                        TabScroll::default(),
                    ),
                    |mut tabs| {
                        tabs.add_child((
                            UINode::default()
                                .with_flex_direction(FlexDirection::Row)
                                .with_align_items(taffy::AlignItems::Center)
                                .with_gap(glam::Vec2::new(2.0, 0.0))
                                .with_flex_shrink(0.0)
                                .with_height(UIValue::Px(metrics.tab_height))
                                .with_position(taffy::Position::Absolute)
                                .with_inset(concerto_ui::node::UIInset {
                                    left: UIValue::Px(0.0),
                                    top: UIValue::Px(0.0),
                                    ..Default::default()
                                }),
                            TabStripContent,
                        ));
                    },
                );
            });
    }

    if let Some(chatter) = registry.body(CHATTER_ID) {
        cmd.entity(chatter).add_child_with(
            theme
                .row()
                .gap(0.0)
                .grow()
                .padding(UIRect::axes(0.0, theme.spacing_xs))
                .clipped(),
            |mut strip| {
                strip
                    .add_child((
                        UINode::default()
                            .with_width(UIValue::Px(ICON_COLUMN))
                            .with_flex_shrink(0.0),
                        icon(&theme, glyph::INFO, ICON_SIZE).muted(),
                        Label::ChatterGlyph,
                    ))
                    .add_child((theme.label("").muted().single_line().grow(), Label::Chatter));
            },
        );
    }
}

struct RegistrySeen {
    present: bool,
}

impl FromWorld for RegistrySeen {
    fn from_world(_world: &World) -> Self {
        Self { present: false }
    }
}

fn refresh_chrome(
    project: Res<ProjectState>,
    registry: Option<Res<AssetRegistry>>,
    scenes: Res<SceneState>,
    theme: Res<UITheme>,
    mut labels: Query<(&Label, &mut UIText)>,
    added: Query<Entity, Added<Label>>,
    mut seen: SystemLocal<RegistrySeen>,
) {
    let present = registry.is_some();
    let registry_moved = seen.present != present
        || registry
            .as_ref()
            .is_some_and(|registry| registry.is_changed());
    seen.present = present;
    if !(project.is_changed()
        || scenes.is_changed()
        || theme.is_changed()
        || registry_moved
        || added.iter().next().is_some())
    {
        return;
    }
    let line = project.line(registry.as_deref());
    let chatter = if project.busy() || scenes.status.is_empty() {
        line
    } else {
        format!("{line} · {}", scenes.status)
    };
    for (label, mut component) in labels.iter_mut() {
        let value = match label {
            Label::Chatter => chatter.clone(),
            Label::ChatterGlyph => {
                let lowered = chatter.to_lowercase();
                let warning = lowered.contains("fail") || lowered.contains("error");
                let color = if warning {
                    theme.warning
                } else {
                    theme.text_muted
                };
                if component.color != Some(color) {
                    component.color = Some(color);
                }
                if warning { glyph::WARNING } else { glyph::INFO }.to_string()
            }
        };
        if component.text != value {
            component.text = value;
        }
    }
}
