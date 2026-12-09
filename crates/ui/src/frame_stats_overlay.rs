use concerto_app::{
    plugins::Plugin,
    schedule_groups::{Startup, Update},
};
use concerto_ecs::{
    command::CommandQueue,
    component::Component,
    query::{Query, filter::With},
    resource::{Res, ResMut, Resource},
};
use concerto_foundation::time::{FrameStats, Time};

use crate::{
    material::UIMaterial,
    node::{UINode, UIRect},
    text::{FontFamily, UIText},
    theme::UITheme,
    transform::UIValue,
};

#[derive(Component)]
struct FrameStatsText;

const REFRESH_INTERVAL: f32 = 0.25;

const PADDING_Y: f32 = 6.0;

#[derive(Resource)]
struct OverlayRefreshTimer(f32);

/// Small always-on-top frame-time readout in the window's top-left corner.
pub struct FrameStatsOverlayPlugin;

impl Plugin for FrameStatsOverlayPlugin {
    fn build(&self, app: &mut concerto_app::App) {
        app.insert_resource(OverlayRefreshTimer(0.0));
        app.add_system(Startup, spawn_overlay);
        app.add_system(Update, update_overlay_text);
    }
}

fn spawn_overlay(theme: Res<UITheme>, mut cmd: CommandQueue) {
    let line_height = theme.line_height(theme.font_size_sm);
    cmd.spawn((
        UINode::default()
            .with_size(
                UIValue::Px(230.0),
                UIValue::Px(2.0 * line_height + 2.0 * PADDING_Y),
            )
            .with_padding(UIRect::axes(PADDING_Y, 10.0))
            .with_margin(UIRect::all(8.0)),
        UIMaterial::flat(theme.surface_overlay),
    ))
    .add_child((
        UINode::default().with_flex_grow(1.0),
        UIText {
            text: "-- FPS".to_string(),
            font_size: theme.font_size_sm,
            line_height,
            font_family: FontFamily::Monospace,
            color: None,
            ..Default::default()
        },
        FrameStatsText,
    ));
}

fn update_overlay_text(
    time: Res<Time>,
    stats: Res<FrameStats>,
    mut timer: ResMut<OverlayRefreshTimer>,
    mut text_nodes: Query<&mut UIText, With<FrameStatsText>>,
) {
    timer.0 += time.delta().as_secs_f32();
    if timer.0 < REFRESH_INTERVAL || stats.is_empty() {
        return;
    }
    timer.0 = 0.0;

    for mut text in text_nodes.iter_mut() {
        text.text = format!(
            "{:>6.0} FPS  {:>6.2} ms\np99 {:>5.2} ms  max {:>5.2} ms",
            stats.fps(),
            stats.average_ms(),
            stats.percentile_ms(0.99),
            stats.max_ms(),
        );
    }
}
