use std::sync::Arc;

use concerto_animation_editor::ClipFacts;
use concerto_color::Color;
use concerto_ecs::{
    Added, Component, Entity, Query, Res, With,
    command::{CommandQueue, EntityCommandQueue},
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
};
use concerto_editor::{
    asset_editor::{EditorDocument, EditorHosts, Unsaved},
    asset_picker::asset_name,
    fonts::{self, MEDIUM, button_icon, glyph},
    hosted::HostedApp,
    inspector::{InspectedValues, ShownValue, WriteValue},
    metrics::EditorMetrics,
    name_menu::{NameMenu, close_menu, open_name_menu},
    timeline::{FrameSpan, Timeline, TimelineSelected, frame_at, time_of_frame},
};
use concerto_foundation::assets::registry::AssetRegistry;
use concerto_motion_matching::{MotionEntry, ReflectFeatureChannel, TimeRange};
use concerto_reflect::{TypeRegistry, to_json};
use concerto_ui::elements::{Label, Listening, Pressable, Text, prelude::*};
use concerto_ui::{
    anchor::UIAnchoredPanel,
    interaction::{Interactable, UIClick, UIDisabled, UIInteractionStyle},
    items::UIItemActivated,
    node::{FlexDirection, UILayout, UINode, UIRect},
    scroll::{SCROLLBAR_WIDTH, UIScrollArea},
    text::UIText,
    theme::{ButtonVariant, UITheme},
    transform::UIValue,
};
use concerto_window::input::MouseButton;

use crate::{
    derive::{BakedStats, SpanStats},
    document::{ChannelId, DefinitionDocument, HeldChannel, Shown, publish_values},
    facts::EntryFacts,
    playback::scrub_entry,
};

const ENTRIES: &str = "entries";
const TITLE_HEIGHT: f32 = 16.0;
const ROW_PADDING: f32 = 4.0;
const STAT_HEIGHT: f32 = 16.0;
const STATS_MAX_HEIGHT: f32 = 160.0;

#[derive(Component)]
pub(crate) struct DefinitionPanels {
    view: Entity,
    content: Entity,
    skeleton_error: Entity,
    entries: Entity,
    entry_rows: Vec<EntryWidgets>,
    settings: Entity,
    channels: Entity,
    add_channel: Entity,
    channel_rows: Vec<ChannelWidgets>,
    pub(crate) timeline: Entity,
    pub(crate) stats_view: Entity,
    pub(crate) stats: Entity,
    shown_stats: Option<BakedStats>,
    pub(crate) status: Entity,
}

struct EntryWidgets {
    row: Entity,
    name: Entity,
    range: Entity,
    driven: Entity,
}

struct ChannelWidgets {
    id: Option<ChannelId>,
    name: String,
    row: Entity,
}

struct InspectorPanel {
    stats_view: Entity,
    stats: Entity,
    status: Entity,
}

struct LeftPanel {
    view: Entity,
    content: Entity,
    skeleton_error: Entity,
    entries: Entity,
    settings: Entity,
    channels: Entity,
    add_channel: Entity,
}

impl DefinitionDocument {
    fn selected_facts(&self) -> Option<&ClipFacts> {
        let entry = self.database.entries.get(self.selected_entry?)?;
        self.facts_of(entry.clip.id())?.read.as_ref().ok()
    }

    fn shown(&self, values: &InspectedValues, shown: &ShownValue) -> Shown {
        match shown_index(values, shown) {
            Some(Shown::DATABASE_INDEX) => Shown::Database,
            Some(index) => index
                .checked_sub(Shown::FIRST_CHANNEL_INDEX)
                .and_then(|channel| self.channels.get(channel))
                .map_or(Shown::Settings, |channel| Shown::Channel(channel.id)),
            None => Shown::Settings,
        }
    }

    fn clamped_selection(&self) -> Option<usize> {
        let last = self.database.entries.len().checked_sub(1)?;
        Some(self.selected_entry.unwrap_or(0).min(last))
    }

    fn wanted_channel_rows(
        &self,
        hosted: bool,
        values: Option<&InspectedValues>,
    ) -> Vec<(Option<ChannelId>, String)> {
        if hosted {
            let names = values.map_or(&[][..], |values| {
                values
                    .0
                    .get(Shown::FIRST_CHANNEL_INDEX..)
                    .unwrap_or_default()
            });
            self.channels
                .iter()
                .zip(names)
                .map(|(channel, value)| (Some(channel.id), value.name()))
                .collect()
        } else {
            self.loaded
                .iter()
                .flat_map(|definition| &definition.channels)
                .map(|channel| (None, channel.type_name().to_owned()))
                .collect()
        }
    }
}

fn range_of(span: FrameSpan, rate: f32, duration: f32) -> TimeRange {
    TimeRange {
        start: time_of_frame(span.first, rate).min(duration),
        end: time_of_frame(span.last, rate).min(duration),
    }
}

fn append_range(document: Entity) -> Listener<TimelineSelected> {
    (move |on: On<TimelineSelected>,
           documents: Query<(&DefinitionDocument, &HostedApp, &InspectedValues)>,
           mut cmd: CommandQueue| {
        let Some((state, hosted, values)) = documents.get_entity(document) else {
            return;
        };
        let (Some(target), Some(types)) =
            (values.0.get(Shown::DATABASE_INDEX), hosted.type_registry())
        else {
            return;
        };
        let Some(facts) = state.selected_facts() else {
            return;
        };
        let Some(rate) = facts.rate else {
            return;
        };
        let mut entries = state.database.entries.clone();
        let Some(entry) = state
            .selected_entry
            .and_then(|index| entries.get_mut(index))
        else {
            return;
        };
        entry
            .ranges
            .push(range_of(on.signal().span, rate, facts.duration));
        cmd.trigger(WriteValue {
            target: target.clone(),
            path: ENTRIES.to_owned(),
            json: to_json(&entries, &types.read()),
        });
    })
    .into_listener()
}

fn select_entry(document: Entity, index: usize) -> Listener<UIClick> {
    (move |on: On<UIClick>,
           mut documents: Query<(&mut DefinitionDocument, Option<&InspectedValues>)>,
           mut cmd: CommandQueue| {
        if on.signal().button != MouseButton::Left {
            return;
        }
        let Some((mut state, values)) = documents.get_entity_mut(document) else {
            return;
        };
        if state.selected_entry != Some(index) {
            state.selected_entry = Some(index);
        }
        if let Some(value) = values.and_then(|values| values.0.get(Shown::DATABASE_INDEX)) {
            cmd.insert(ShownValue(value.clone()), document);
        }
    })
    .into_listener()
}

fn pick_value(document: Entity, index: usize) -> Listener<UIClick> {
    (move |on: On<UIClick>, values: Query<&InspectedValues>, mut cmd: CommandQueue| {
        if on.signal().button != MouseButton::Left {
            return;
        }
        if let Some(value) = values
            .get_entity(document)
            .and_then(|values| values.0.get(index))
        {
            cmd.insert(ShownValue(value.clone()), document);
        }
    })
    .into_listener()
}

pub(crate) fn shown_index(values: &InspectedValues, shown: &ShownValue) -> Option<usize> {
    values
        .0
        .iter()
        .position(|value| Arc::ptr_eq(value, &shown.0))
}

fn channel_types(registry: &TypeRegistry) -> Vec<String> {
    let mut names: Vec<String> = registry
        .iter()
        .filter(|registration| registration.data::<ReflectFeatureChannel>().is_some())
        .map(|registration| registration.short_name().to_owned())
        .collect();
    names.sort();
    names
}

fn remove_channel(document: Entity, id: ChannelId) -> Listener<UIClick> {
    (move |on: On<UIClick>,
           mut documents: Query<(
        &mut DefinitionDocument,
        &HostedApp,
        &InspectedValues,
        &ShownValue,
    )>,
           mut cmd: CommandQueue| {
        if on.signal().button != MouseButton::Left {
            return;
        }
        let Some((mut state, hosted, values, shown)) = documents.get_entity_mut(document) else {
            return;
        };
        let Some(types) = hosted.type_registry() else {
            return;
        };
        let Some(index) = state.channels.iter().position(|channel| channel.id == id) else {
            return;
        };
        let shown = match state.shown(values, shown) {
            Shown::Channel(shown) if shown == id => Shown::Settings,
            shown => shown,
        };
        state.channels.remove(index);
        publish_values(document, &state, &types.read(), shown, &mut cmd);
        cmd.insert(Unsaved, document);
    })
    .into_listener()
}

fn toggle_channel_menu(document: Entity) -> Listener<UIClick> {
    (move |on: On<UIClick>,
           previews: Query<&HostedApp>,
           mut menus: Query<(Entity, &mut UIAnchoredPanel), With<NameMenu>>,
           theme: Res<UITheme>,
           metrics: Res<EditorMetrics>,
           mut cmd: CommandQueue| {
        if on.signal().button != MouseButton::Left {
            return;
        }
        let names = previews
            .get_entity(document)
            .and_then(HostedApp::type_registry)
            .map_or_else(Vec::new, |types| channel_types(&types.read()));
        open_name_menu(
            on.entity(),
            &names,
            None,
            |name| pick_channel(document, name.to_owned()),
            &mut menus,
            &theme,
            &metrics,
            &mut cmd,
        );
    })
    .into_listener()
}

fn pick_channel(document: Entity, name: String) -> Listener<UIItemActivated> {
    (move |_: On<UIItemActivated>,
           mut menus: Query<&mut UIAnchoredPanel, With<NameMenu>>,
           mut documents: Query<(
        &mut EditorDocument,
        &mut DefinitionDocument,
        &HostedApp,
        &InspectedValues,
        &ShownValue,
    )>,
           mut cmd: CommandQueue| {
        close_menu(&mut menus);
        let Some((mut held, mut state, hosted, values, shown)) = documents.get_entity_mut(document)
        else {
            return;
        };
        let Some(types) = hosted.type_registry() else {
            return;
        };
        let types = types.read();
        match HeldChannel::empty(&name, &types) {
            Ok(channel) => {
                let shown = state.shown(values, shown);
                state.channels.push(channel);
                publish_values(document, &state, &types, shown, &mut cmd);
                cmd.insert(Unsaved, document);
            }
            Err(status) => held.status = status,
        }
    })
    .into_listener()
}

fn title(theme: &UITheme, text: &str) -> Label {
    theme
        .label(text.to_uppercase())
        .small()
        .muted()
        .weight(MEDIUM)
        .height(UIValue::Px(TITLE_HEIGHT))
        .fixed()
}

fn icon_button(
    theme: &UITheme,
    mark: char,
    click: Listener<UIClick>,
) -> (Listening<Pressable, UIClick>, Text) {
    (
        fonts::icon_button(theme).on_click(click),
        button_icon(theme, mark),
    )
}

fn section(
    content: &mut EntityCommandQueue,
    text: &str,
    add: Listener<UIClick>,
    theme: &UITheme,
) -> (Entity, Entity) {
    let mut header = content.spawn_child(theme.row().fixed());
    header.add_child(title(theme, text).grow());
    let add = header
        .spawn_child(icon_button(theme, glyph::PLUS, add))
        .entity();
    let list = content
        .spawn_child(theme.column().fixed().gap(theme.spacing_xs))
        .entity();
    (add, list)
}

impl LeftPanel {
    fn build_left(host: &mut EntityCommandQueue, document: Entity, theme: &UITheme) -> Self {
        let mut view = host.spawn_child((
            UINode::default()
                .with_flex_grow(1.0)
                .with_flex_direction(FlexDirection::Column)
                .clipped(),
            Interactable,
        ));
        let view_entity = view.entity();
        let mut content = view.spawn_child(theme.column().fixed().gap(theme.spacing_sm).padding(
            UIRect {
                right: SCROLLBAR_WIDTH + theme.spacing_xs,
                ..UIRect::all(0.0)
            },
        ));
        let content_entity = content.entity();

        let skeleton_error = content
            .spawn_child(theme.label("").color(theme.error).hidden().fixed())
            .entity();

        content.add_child(title(theme, "Entries"));
        let entries = content
            .spawn_child(theme.column().fixed().gap(theme.spacing_xs))
            .entity();

        let mut settings = content.spawn_child(
            theme
                .pressable()
                .row()
                .height(UIValue::Px(theme.control_height))
                .padding(UIRect::axes(0.0, ROW_PADDING))
                .on_click(pick_value(document, Shown::SETTINGS_INDEX)),
        );
        let settings_entity = settings.entity();
        settings.add_child(theme.label("Settings").font_size(theme.font_size_sm).grow());

        let (add_channel, channels) = section(
            &mut content,
            "Channels",
            toggle_channel_menu(document),
            theme,
        );

        view.insert(UIScrollArea {
            content: Some(content_entity),
            ..Default::default()
        });
        LeftPanel {
            view: view_entity,
            content: content_entity,
            skeleton_error,
            entries,
            settings: settings_entity,
            channels,
            add_channel,
        }
    }
}

impl EntryWidgets {
    fn spawn_entry_row(
        list: &mut EntityCommandQueue,
        document: Entity,
        index: usize,
        theme: &UITheme,
    ) -> Self {
        let mut select = list.spawn_child(
            theme
                .pressable()
                .column()
                .fixed()
                .padding(UIRect::axes(2.0, ROW_PADDING))
                .on_click(select_entry(document, index)),
        );
        let row = select.entity();
        let name = select
            .spawn_child(theme.label("").font_size(theme.font_size_sm).single_line())
            .entity();
        let mut facts = select.spawn_child(theme.row().fixed());
        let range = facts
            .spawn_child(
                theme
                    .label("")
                    .small()
                    .muted()
                    .single_line()
                    .grow()
                    .shrink(1.0)
                    .min_width(UIValue::Px(0.0)),
            )
            .entity();
        let driven = facts
            .spawn_child(theme.label("").small().no_wrap())
            .entity();
        EntryWidgets {
            row,
            name,
            range,
            driven,
        }
    }
}

impl ChannelWidgets {
    fn spawn_channel_row(
        list: &mut EntityCommandQueue,
        document: Entity,
        index: usize,
        id: Option<ChannelId>,
        name: String,
        theme: &UITheme,
    ) -> Self {
        let label = theme
            .label(name.as_str())
            .font_size(theme.font_size_sm)
            .single_line()
            .grow()
            .shrink(1.0)
            .min_width(UIValue::Px(0.0));
        let Some(channel) = id else {
            let row = list.spawn_child(label).entity();
            return ChannelWidgets { id, name, row };
        };
        let mut row = list.spawn_child(theme.row().fixed().gap(theme.spacing_xs));
        let mut select = row.spawn_child(
            theme
                .pressable()
                .row()
                .grow()
                .shrink(1.0)
                .min_width(UIValue::Px(0.0))
                .height(UIValue::Px(theme.control_height))
                .padding(UIRect::axes(0.0, ROW_PADDING))
                .on_click(pick_value(document, index + Shown::FIRST_CHANNEL_INDEX)),
        );
        let select_entity = select.entity();
        select.add_child(label);
        row.add_child(icon_button(
            theme,
            glyph::MINUS,
            remove_channel(document, channel),
        ));
        ChannelWidgets {
            id,
            name,
            row: select_entity,
        }
    }
}

fn build_inspector(host: &mut EntityCommandQueue, theme: &UITheme) -> InspectorPanel {
    let mut panel = host.spawn_child(theme.column().gap(theme.spacing_sm));
    let mut view = panel.spawn_child((theme.column().fixed().clipped().hidden(), Interactable));
    let stats_view = view.entity();
    let stats = view
        .spawn_child(theme.column().fixed().gap(0.0).padding(UIRect {
            right: SCROLLBAR_WIDTH + theme.spacing_xs,
            ..UIRect::all(0.0)
        }))
        .entity();
    view.insert(UIScrollArea {
        content: Some(stats),
        ..Default::default()
    });
    let status = panel.spawn_child(theme.label("").hidden().fixed()).entity();
    InspectorPanel {
        stats_view,
        stats,
        status,
    }
}

fn build_bottom(host: &mut EntityCommandQueue, document: Entity, theme: &UITheme) -> Entity {
    host.spawn_child((
        UINode::default()
            .with_flex_grow(1.0)
            .with_padding(UIRect::all(theme.spacing_sm)),
        Timeline {
            duration: 0.0,
            rate: None,
            time: 0.0,
            spans: Vec::new(),
            selectable: true,
            markers: Vec::new(),
            selected_marker: None,
            tracks: Vec::new(),
        },
        append_range(document),
        scrub_entry(document),
    ))
    .entity()
}

pub(crate) fn build_definition_panels(
    documents: Query<(Entity, &EditorHosts), (With<DefinitionDocument>, Added<EditorHosts>)>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (document, hosts) in documents.iter() {
        let (Some(left), Some(inspector), Some(bottom)) =
            (hosts.left, hosts.inspector, hosts.bottom)
        else {
            continue;
        };
        let left = LeftPanel::build_left(&mut cmd.entity(left), document, &theme);
        let inspector = build_inspector(&mut cmd.entity(inspector), &theme);
        let timeline = build_bottom(&mut cmd.entity(bottom), document, &theme);
        cmd.insert(
            DefinitionPanels {
                view: left.view,
                content: left.content,
                skeleton_error: left.skeleton_error,
                entries: left.entries,
                entry_rows: Vec::new(),
                settings: left.settings,
                channels: left.channels,
                add_channel: left.add_channel,
                channel_rows: Vec::new(),
                timeline,
                stats_view: inspector.stats_view,
                stats: inspector.stats,
                shown_stats: None,
                status: inspector.status,
            },
            document,
        );
    }
}

fn ranges_line(ranges: usize) -> String {
    match ranges {
        0 => "Whole clip".to_owned(),
        1 => "1 range".to_owned(),
        ranges => format!("{ranges} ranges"),
    }
}

fn clip_line(assets: &AssetRegistry, entry: &MotionEntry) -> String {
    let clip = entry.clip.id();
    if clip.is_nil() {
        "No clip".to_owned()
    } else {
        asset_name(assets, clip)
    }
}

fn driven_line(facts: Option<&EntryFacts>, skeleton: bool, theme: &UITheme) -> (String, Color) {
    let Some(facts) = facts else {
        return ("Reading…".into(), theme.text_muted);
    };
    let Ok(read) = &facts.read else {
        return ("Can't read".into(), theme.warning);
    };
    if !skeleton {
        return ("No skeleton".into(), theme.text_muted);
    }
    let color = if read.driven == read.clip_bones {
        theme.text
    } else {
        theme.warning
    };
    (format!("{} of {}", read.driven, read.skeleton_bones), color)
}

struct StatLine {
    name: String,
    value: String,
    warning: bool,
}

impl StatLine {
    fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            warning: false,
        }
    }
}

fn memory_line(bytes: usize) -> String {
    const KIB: f32 = 1024.0;
    let bytes = bytes as f32;
    if bytes < KIB * KIB {
        format!("{:.1} KiB", bytes / KIB)
    } else {
        format!("{:.1} MiB", bytes / (KIB * KIB))
    }
}

impl SpanStats {
    fn label(&self, assets: &AssetRegistry) -> String {
        let clip = asset_name(assets, self.clip);
        match self.range {
            Some(range) => format!("{clip} · {:.2}–{:.2} s", range.start, range.end),
            None => clip,
        }
    }
}

impl BakedStats {
    fn stat_lines(&self, assets: &AssetRegistry) -> Vec<StatLine> {
        let mut lines = vec![
            StatLine::new("Frames", self.frames.to_string()),
            StatLine::new("Memory", memory_line(self.bytes)),
        ];
        for span in &self.spans {
            lines.push(StatLine {
                warning: span.short,
                ..StatLine::new(span.label(assets), span.frames.to_string())
            });
            if span.short {
                lines.push(StatLine {
                    warning: true,
                    ..StatLine::new(
                        format!("Shorter than the {:.2} s trajectory", self.horizon),
                        "",
                    )
                });
            }
        }
        for channel in &self.channels {
            lines.push(StatLine::new(
                channel.name.as_str(),
                format!("{:.3} ± {:.3}", channel.mean, channel.deviation),
            ));
        }
        lines
    }
}

fn spawn_stat_line(list: &mut EntityCommandQueue, line: &StatLine, theme: &UITheme) {
    let color = if line.warning {
        theme.warning
    } else {
        theme.text
    };
    let mut row = list.spawn_child(
        theme
            .row()
            .fixed()
            .height(UIValue::Px(STAT_HEIGHT))
            .gap(theme.spacing_xs),
    );
    row.add_child(
        theme
            .label(line.name.as_str())
            .small()
            .color(color)
            .single_line()
            .grow()
            .shrink(1.0)
            .min_width(UIValue::Px(0.0)),
    );
    row.add_child(
        theme
            .label(line.value.as_str())
            .small()
            .color(color)
            .no_wrap(),
    );
}

fn write_text(texts: &mut Query<&mut UIText>, entity: Entity, value: &str) {
    if let Some(mut text) = texts.get_entity_mut(entity)
        && text.text != value
    {
        text.text = value.to_owned();
    }
}

fn write_color(texts: &mut Query<&mut UIText>, entity: Entity, color: Color) {
    if let Some(mut text) = texts.get_entity_mut(entity)
        && text.color != Some(color)
    {
        text.color = Some(color);
    }
}

fn write_line(
    texts: &mut Query<&mut UIText>,
    nodes: &mut Query<&mut UINode>,
    entity: Entity,
    value: &str,
) {
    write_text(texts, entity, value);
    if let Some(mut node) = nodes.get_entity_mut(entity)
        && node.visible == value.is_empty()
    {
        node.visible = !value.is_empty();
    }
}

fn write_selected(
    styles: &mut Query<&mut UIInteractionStyle>,
    theme: &UITheme,
    entity: Entity,
    selected: bool,
) {
    let wanted = theme.interaction(ButtonVariant::Ghost, selected);
    if let Some(mut style) = styles.get_entity_mut(entity)
        && style.normal != wanted.normal
    {
        **style = wanted;
    }
}

fn write_disabled(
    disabled: &Query<&UIDisabled>,
    cmd: &mut CommandQueue,
    entity: Entity,
    off: bool,
) {
    match (off, disabled.get_entity(entity).is_some()) {
        (true, false) => cmd.insert(UIDisabled, entity),
        (false, true) => cmd.remove::<UIDisabled>(entity),
        _ => {}
    }
}

fn channel_rows_match(rows: &[ChannelWidgets], wanted: &[(Option<ChannelId>, String)]) -> bool {
    rows.len() == wanted.len()
        && rows
            .iter()
            .zip(wanted)
            .all(|(row, (id, name))| row.id == *id && row.name == *name)
}

fn build_channel_rows(
    list: Entity,
    document: Entity,
    wanted: Vec<(Option<ChannelId>, String)>,
    theme: &UITheme,
    cmd: &mut CommandQueue,
) -> Vec<ChannelWidgets> {
    let mut list = cmd.entity(list).despawn_children();
    wanted
        .into_iter()
        .enumerate()
        .map(|(index, (id, name))| {
            ChannelWidgets::spawn_channel_row(&mut list, document, index, id, name, theme)
        })
        .collect()
}

fn entry_spans(entry: Option<&MotionEntry>, rate: Option<f32>) -> Vec<FrameSpan> {
    let (Some(entry), Some(rate)) = (entry, rate) else {
        return Vec::new();
    };
    entry
        .ranges
        .iter()
        .map(|range| FrameSpan {
            first: frame_at(range.start, rate),
            last: frame_at(range.end, rate),
        })
        .collect()
}

pub(crate) fn sync_definition_panels(
    mut documents: Query<(
        Entity,
        &EditorDocument,
        &mut DefinitionDocument,
        &mut DefinitionPanels,
        Option<&HostedApp>,
    )>,
    mut timelines: Query<&mut Timeline>,
    mut texts: Query<&mut UIText>,
    mut nodes: Query<&mut UINode>,
    mut styles: Query<&mut UIInteractionStyle>,
    disabled: Query<&UIDisabled>,
    assets: Res<AssetRegistry>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (entity, document, mut state, mut panels, hosted) in documents.iter_mut() {
        let read_only = hosted.is_none() || state.loaded.is_none();
        let selected = state.clamped_selection();
        if state.selected_entry != selected {
            state.selected_entry = selected;
        }

        let error = state
            .shown_skeleton
            .as_ref()
            .and_then(|shown| shown.error.as_deref())
            .unwrap_or("");
        write_line(&mut texts, &mut nodes, panels.skeleton_error, error);
        write_line(&mut texts, &mut nodes, panels.status, &document.status);

        if panels.shown_stats != state.stats {
            let lines = state
                .stats
                .as_ref()
                .map_or_else(Vec::new, |stats| stats.stat_lines(&assets));
            let mut list = cmd.entity(panels.stats).despawn_children();
            for line in &lines {
                spawn_stat_line(&mut list, line, &theme);
            }
            if let Some(mut node) = nodes.get_entity_mut(panels.stats_view) {
                node.visible = state.stats.is_some();
                node.height = UIValue::Px((lines.len() as f32 * STAT_HEIGHT).min(STATS_MAX_HEIGHT));
            }
            panels.shown_stats = state.stats.clone();
        }

        let entries = &state.database.entries;
        if panels.entry_rows.len() != entries.len() {
            let mut list = cmd.entity(panels.entries).despawn_children();
            let rows = (0..entries.len())
                .map(|index| EntryWidgets::spawn_entry_row(&mut list, entity, index, &theme))
                .collect();
            panels.entry_rows = rows;
        }
        let skeleton = !state.database.skeleton.id().is_nil();
        for (index, (row, entry)) in panels.entry_rows.iter().zip(entries).enumerate() {
            write_text(&mut texts, row.name, &clip_line(&assets, entry));
            write_text(&mut texts, row.range, &ranges_line(entry.ranges.len()));
            let (driven, color) = driven_line(state.facts_of(entry.clip.id()), skeleton, &theme);
            write_text(&mut texts, row.driven, &driven);
            write_color(&mut texts, row.driven, color);
            write_selected(&mut styles, &theme, row.row, selected == Some(index));
        }

        if let Some(mut timeline) = timelines.get_entity_mut(panels.timeline) {
            let facts = state.selected_facts();
            let rate = facts.and_then(|facts| facts.rate);
            let entry = selected.and_then(|index| entries.get(index));
            let shown = Timeline {
                duration: facts.map_or(0.0, |facts| facts.duration),
                rate,
                time: state.time,
                spans: entry_spans(entry, rate),
                selectable: true,
                markers: Vec::new(),
                selected_marker: None,
                tracks: Vec::new(),
            };
            if **timeline != shown {
                **timeline = shown;
            }
        }

        for button in [panels.add_channel, panels.settings] {
            write_disabled(&disabled, &mut cmd, button, read_only);
        }
    }
}

pub(crate) fn sync_channel_rows(
    mut documents: Query<(
        Entity,
        &DefinitionDocument,
        &mut DefinitionPanels,
        Option<&HostedApp>,
        Option<&InspectedValues>,
        Option<&ShownValue>,
    )>,
    mut styles: Query<&mut UIInteractionStyle>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (document, state, mut panels, hosted, values, shown) in documents.iter_mut() {
        let wanted = state.wanted_channel_rows(hosted.is_some(), values);
        if !channel_rows_match(&panels.channel_rows, &wanted) {
            panels.channel_rows =
                build_channel_rows(panels.channels, document, wanted, &theme, &mut cmd);
        }
        let shown = values
            .zip(shown)
            .and_then(|(values, shown)| shown_index(values, shown));
        write_selected(
            &mut styles,
            &theme,
            panels.settings,
            shown == Some(Shown::SETTINGS_INDEX),
        );
        for (index, row) in panels.channel_rows.iter().enumerate() {
            let value = index + Shown::FIRST_CHANNEL_INDEX;
            write_selected(&mut styles, &theme, row.row, shown == Some(value));
        }
    }
}

fn fit_scroll_area(
    view: Entity,
    content: Entity,
    layouts: &Query<&UILayout>,
    areas: &mut Query<&mut UIScrollArea>,
) {
    let (Some(shown), Some(content), Some(mut area)) = (
        layouts.get_entity(view),
        layouts.get_entity(content),
        areas.get_entity_mut(view),
    ) else {
        return;
    };
    let extent = content.rect.size.y;
    if area.content_extent != extent {
        area.content_extent = extent;
    }
    let offset = area
        .offset
        .clamp(0.0, (extent - shown.content_rect.size.y).max(0.0));
    if area.offset != offset {
        area.offset = offset;
    }
}

pub(crate) fn sync_panel_scroll(
    panels: Query<&DefinitionPanels>,
    layouts: Query<&UILayout>,
    mut areas: Query<&mut UIScrollArea>,
) {
    for panels in panels.iter() {
        fit_scroll_area(panels.view, panels.content, &layouts, &mut areas);
        fit_scroll_area(panels.stats_view, panels.stats, &layouts, &mut areas);
    }
}

#[cfg(test)]
pub(crate) mod tests;
