use concerto_ecs::{
    Component, Entity, Query, Res, With, Without,
    command::{CommandQueue, EntityCommandQueue},
    signal::{
        EntitySignal, On, Signal,
        listener::{IntoListener, Listener},
    },
    system::{NonSendMarker, description::ScheduleTarget},
};
use concerto_editor::{
    hosted::{
        Described, DescriptionFailed, HostRequest, HostRole, PendingDescription, describe,
        input::ViewportShown,
    },
    scene::SceneRecipe,
    tool_editor::ToolEditor,
};
use concerto_ui::graph_canvas::{
    CanvasActivated,
    navigation::{GraphGoTo, GraphNavigation},
};
use concerto_window::plugin::Window;

use crate::graph::{GraphItem, LevelView, SystemLevel};

/// The system graph tool: its document shows the game's schedules, which it describes once per
/// opening from an editing `App` built from the game's recipe.
#[derive(Default)]
pub struct SystemGraphTool;

impl ToolEditor for SystemGraphTool {
    fn build(&self, editor: &mut EntityCommandQueue) {
        let document = editor.entity();
        editor.insert((
            SystemGraphDocument::default(),
            show_schedule(document),
            select_item(document),
            activate_node(document),
            go_to_level(document),
        ));
    }
}

/// The state of the system graph tab: the levels opened and the selection.
///
/// The graph itself is the [`Described`] beside it. Until that lands nothing is in view.
#[derive(Component, Debug, Default)]
pub struct SystemGraphDocument {
    navigation: Option<GraphNavigation<SystemLevel>>,
    selection: Option<GraphItem>,
}

impl SystemGraphDocument {
    /// The level in view, once the game's schedules are described.
    pub fn level(&self) -> Option<SystemLevel> {
        self.navigation
            .as_ref()
            .map(|navigation| *navigation.current())
    }

    /// How many levels below the schedule the view is: 0 for a schedule, 1 for an opened set.
    pub fn depth(&self) -> usize {
        self.navigation
            .as_ref()
            .map_or(0, |navigation| navigation.depth())
    }

    /// What is selected, if anything.
    pub fn selection(&self) -> Option<GraphItem> {
        self.selection
    }

    fn show(&mut self, level: SystemLevel) {
        self.navigation = Some(GraphNavigation::new(level));
        self.selection = None;
    }
}

/// Sent to a [`SystemGraphDocument`] to show the schedule at `schedule` of the world at `world`,
/// as indices into the [`Described`] beside it; it clears the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowSchedule {
    /// The world, as an index into [`AppDescription::worlds`](concerto_app::AppDescription::worlds).
    pub world: usize,
    /// The schedule, as an index into that world's schedules.
    pub schedule: usize,
}

impl Signal for ShowSchedule {}
impl EntitySignal for ShowSchedule {}

/// Sent to a [`SystemGraphDocument`] to select an item, or nothing.
///
/// An item the level in view does not show is shown first: a set or a system in no set at its
/// schedule, a system in a set with the first of its sets opened. A link the level does not show
/// is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectGraphItem(pub Option<GraphItem>);

impl Signal for SelectGraphItem {}
impl EntitySignal for SelectGraphItem {}

fn show_schedule(document: Entity) -> Listener<ShowSchedule> {
    (move |on: On<ShowSchedule>, mut documents: Query<(&mut SystemGraphDocument, &Described)>| {
        let Some((mut state, described)) = documents.get_entity_mut(document) else {
            return;
        };
        let ShowSchedule { world, schedule } = *on.signal();
        let level = SystemLevel::schedule(world, schedule);
        if level.find(&described.0).is_some() {
            state.show(level);
        }
    })
    .into_listener()
}

fn select_item(document: Entity) -> Listener<SelectGraphItem> {
    (move |on: On<SelectGraphItem>,
           mut documents: Query<(&mut SystemGraphDocument, &Described)>| {
        let Some((mut state, described)) = documents.get_entity_mut(document) else {
            return;
        };
        let Some(level) = state.level() else {
            return;
        };
        let Some(shown) = level.find(&described.0) else {
            return;
        };
        let Some(item) = on.signal().0 else {
            state.selection = None;
            return;
        };
        if shown.level(level.set).shows(item) {
            state.selection = Some(item);
            return;
        }
        let shown_at = match item {
            GraphItem::Node(ScheduleTarget::Set(_)) => level.root(),
            GraphItem::Node(ScheduleTarget::System(index)) => {
                match shown.description().systems.get(index) {
                    Some(system) => match system.sets.first() {
                        Some(set) => level.root().opened(*set),
                        None => level.root(),
                    },
                    None => return,
                }
            }
            GraphItem::Link { .. } => return,
        };
        let state = &mut *state;
        if let Some(navigation) = state.navigation.as_mut() {
            navigation.go_to(0);
            if shown_at.set.is_some() {
                navigation.open(shown_at);
            }
        }
        state.selection = Some(item);
    })
    .into_listener()
}

fn activate_node(document: Entity) -> Listener<CanvasActivated> {
    (move |on: On<CanvasActivated>,
           mut documents: Query<(&mut SystemGraphDocument, &Described)>| {
        let Some((mut state, described)) = documents.get_entity_mut(document) else {
            return;
        };
        let Some(level) = state.level() else {
            return;
        };
        let Some(shown) = level.find(&described.0) else {
            return;
        };
        let view: LevelView = shown.level(level.set);
        let Some(node) = view.node_at(on.signal().node) else {
            return;
        };
        let target = node.target;
        let context = node.context;
        let state = &mut *state;
        let Some(navigation) = state.navigation.as_mut() else {
            return;
        };
        match target {
            _ if context => {
                navigation.go_to(0);
                state.selection = Some(GraphItem::Node(target));
            }
            ScheduleTarget::Set(set) if level.set.is_none() => {
                navigation.open(level.opened(set));
                state.selection = None;
            }
            _ => {}
        }
    })
    .into_listener()
}

fn go_to_level(document: Entity) -> Listener<GraphGoTo> {
    (move |on: On<GraphGoTo>, mut documents: Query<&mut SystemGraphDocument>| {
        let Some(mut state) = documents.get_entity_mut(document) else {
            return;
        };
        let depth = on.signal().depth;
        if depth >= state.depth() {
            return;
        }
        let state = &mut *state;
        if let Some(navigation) = state.navigation.as_mut() {
            navigation.go_to(depth);
        }
        state.selection = None;
    })
    .into_listener()
}

pub(crate) fn start_describing(
    _: NonSendMarker,
    documents: Query<
        Entity,
        (
            With<SystemGraphDocument>,
            Without<PendingDescription>,
            Without<Described>,
            Without<DescriptionFailed>,
        ),
    >,
    recipe: Option<Res<SceneRecipe>>,
    shown: Option<Res<ViewportShown>>,
    window: Option<Res<Window>>,
    mut cmd: CommandQueue,
) {
    for document in documents.iter() {
        let Some(recipe) = recipe.as_deref() else {
            cmd.insert(
                DescriptionFailed("The editor has no game recipe to describe.".to_owned()),
                document,
            );
            continue;
        };
        let request = HostRequest {
            gpu: recipe.gpu.as_ref(),
            recipe: recipe.recipe,
            size: shown
                .as_deref()
                .and_then(|shown| shown.0)
                .map_or((0, 0), |view| view.size),
            scale_factor: window.as_deref().map_or(1.0, Window::scale_factor),
            role: HostRole::Edit,
            clipboard: None,
        };
        cmd.insert(describe(request), document);
    }
}

pub(crate) fn show_first_schedule(mut documents: Query<(&mut SystemGraphDocument, &Described)>) {
    for (mut state, described) in documents.iter_mut() {
        if state.navigation.is_some() {
            continue;
        }
        if let Some(level) = SystemLevel::first(&described.0) {
            state.show(level);
        }
    }
}
