//! Moving through the levels of a graph that opens into others: the stack of levels an owner
//! holds, and the breadcrumb row that shows it and sends [`GraphGoTo`] when a level is clicked.
use concerto_app::{App, Plugin, schedule_groups::LateUpdate};
use concerto_ecs::{
    Component, Entity, IntoSystemConfig, Query, Res,
    command::CommandQueue,
    query::filter::Changed,
    signal::{
        EntitySignal, On, Signal,
        listener::{IntoListener, Listener},
    },
};
use concerto_window::input::MouseButton;

use crate::elements::prelude::*;
use crate::{interaction::UIClick, node::UIRect, sets::UiSet, theme::UITheme};

/// The levels a graph view has opened, from its root down to the level in view.
///
/// A plain value the owner holds in its own document component. It is a stack and nothing more:
/// it keeps neither selection nor view, and it never refuses a level. [`open`](Self::open) always
/// pushes, so an owner that refuses a level already open, or goes back to it instead, checks
/// [`levels`](Self::levels) first. An owner whose document can be empty holds an
/// `Option<GraphNavigation<L>>`.
///
/// # Examples
///
/// ```
/// use concerto_ui::graph_canvas::navigation::GraphNavigation;
///
/// let mut navigation = GraphNavigation::new("Update");
/// navigation.open("Physics");
/// assert_eq!(navigation.depth(), 1);
/// assert!(navigation.up());
/// assert_eq!(navigation.current(), &"Update");
/// assert!(!navigation.up());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphNavigation<L> {
    levels: Vec<L>,
}

impl<L> GraphNavigation<L> {
    /// A stack holding `root` alone, in view at depth 0.
    pub fn new(root: L) -> Self {
        Self { levels: vec![root] }
    }

    /// Puts `level` in view below the one in view now.
    pub fn open(&mut self, level: L) {
        self.levels.push(level);
    }

    /// Goes back to the level above the one in view, answering `false` at the root, which stays.
    pub fn up(&mut self) -> bool {
        if self.levels.len() < 2 {
            return false;
        }
        self.levels.pop();
        true
    }

    /// Goes back to the level at `depth`, dropping those below it.
    ///
    /// A `depth` at or below the level in view changes nothing.
    pub fn go_to(&mut self, depth: usize) {
        self.levels.truncate(depth + 1);
    }

    /// The level in view.
    pub fn current(&self) -> &L {
        &self.levels[self.depth()]
    }

    /// Every level, from the root to the one in view.
    pub fn levels(&self) -> &[L] {
        &self.levels
    }

    /// The index of the level in view in [`levels`](Self::levels), the root being at 0.
    ///
    /// A [`GraphBreadcrumb`] label's index is its depth, and `go_to(depth())` changes nothing.
    pub fn depth(&self) -> usize {
        self.levels.len() - 1
    }
}

/// A row of labels, one per level of its owner's graph view, the last being the level in view.
///
/// Put it on a UI row. Every label but the last is a button whose click sends [`GraphGoTo`]
/// with the label's index to `owner`, which answers it through its own edit path. The owner
/// writes `labels` only when they differ, and the row is rebuilt when they change.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct GraphBreadcrumb {
    /// The entity whose listener answers [`GraphGoTo`].
    pub owner: Entity,
    /// The label of each level, from the root to the level in view.
    pub labels: Vec<String>,
}

impl GraphBreadcrumb {
    /// A breadcrumb for `owner` with no labels yet.
    pub fn new(owner: Entity) -> Self {
        Self {
            owner,
            labels: Vec::new(),
        }
    }
}

/// Sent to a [`GraphBreadcrumb`]'s owner when the label at `depth` is clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphGoTo {
    /// The depth of the level to go back to, the root being at 0.
    pub depth: usize,
}

impl Signal for GraphGoTo {}
impl EntitySignal for GraphGoTo {}

fn go_to(owner: Entity, depth: usize) -> Listener<UIClick> {
    (move |on: On<UIClick>, mut cmd: CommandQueue| {
        if on.signal().button == MouseButton::Left {
            cmd.entity(owner).trigger(GraphGoTo { depth });
        }
    })
    .into_listener()
}

fn build_breadcrumbs(
    breadcrumbs: Query<(Entity, &GraphBreadcrumb), Changed<GraphBreadcrumb>>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (row, breadcrumb) in breadcrumbs.iter() {
        let mut row = cmd.entity(row).despawn_children();
        let shown = breadcrumb.labels.len().saturating_sub(1);
        for (depth, label) in breadcrumb.labels.iter().enumerate() {
            if depth > 0 {
                row.add_child(theme.label("›").small().muted().no_wrap().fixed());
            }
            if depth == shown {
                row.add_child(theme.label(label.as_str()).small().no_wrap().fixed());
                continue;
            }
            row.add_child_with(
                theme
                    .pressable()
                    .radius_sm()
                    .fixed()
                    .padding(UIRect::axes(0.0, theme.spacing_xs))
                    .on_click(go_to(breadcrumb.owner, depth)),
                |mut entry| {
                    entry.add_child(
                        theme
                            .label(label.as_str())
                            .small()
                            .muted()
                            .no_wrap()
                            .fixed(),
                    );
                },
            );
        }
    }
}

/// Builds every [`GraphBreadcrumb`]'s labels and sends [`GraphGoTo`] when one is clicked.
pub struct GraphBreadcrumbPlugin;

impl Plugin for GraphBreadcrumbPlugin {
    fn build(&self, app: &mut App) {
        app.add_system(LateUpdate, build_breadcrumbs.in_set(UiSet::Setup));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use concerto_ecs::{
        IntoSystem, ResMut, Resource, System, World,
        entity::hierarchy::{ChildOf, Children},
    };
    use glam::Vec2;

    #[derive(Resource)]
    struct Shown(GraphNavigation<&'static str>);

    fn crumbs(world: &World, row: Entity) -> Vec<Entity> {
        world
            .get_component_for_entity::<Children>(row)
            .into_iter()
            .flat_map(Children::iter)
            .copied()
            .filter(|child| {
                world
                    .get_component_for_entity::<Listener<UIClick>>(*child)
                    .is_some()
            })
            .collect()
    }

    fn click(world: &mut World, entity: Entity) {
        world.trigger_on(
            entity,
            UIClick {
                position: Vec2::ZERO,
                button: MouseButton::Left,
            },
        );
    }

    #[test]
    fn a_breadcrumb_click_takes_its_owner_back_to_that_level() {
        let mut navigation = GraphNavigation::new("Locomotion");
        assert!(!navigation.up());
        navigation.open("States");
        navigation.open("Walk");
        navigation.open("States");
        assert_eq!(
            navigation.levels(),
            ["Locomotion", "States", "Walk", "States"]
        );
        assert_eq!(navigation.depth(), 3);
        assert!(navigation.up());
        assert_eq!(navigation.current(), &"Walk");
        navigation.go_to(navigation.depth());
        navigation.go_to(7);
        assert_eq!(navigation.levels(), ["Locomotion", "States", "Walk"]);

        let mut world = World::new();
        world.register_component::<ChildOf>();
        world.register_component::<Children>();
        world.insert_resource(UITheme::default());
        let labels = navigation.levels().iter().map(|level| level.to_string());
        let labels = labels.collect();
        world.insert_resource(Shown(navigation));
        let owner = world.spawn(
            (|on: On<GraphGoTo>, mut shown: ResMut<Shown>| {
                shown.0.go_to(on.signal().depth);
            })
            .into_listener(),
        );
        let row = world.spawn(GraphBreadcrumb { owner, labels });
        let mut build = build_breadcrumbs.into_system();
        build.initialize(&mut world);
        build.run_and_apply((), &mut world);
        let shown = crumbs(&world, row);
        assert_eq!(shown.len(), 2, "the level in view is a label, not a button");

        click(&mut world, shown[1]);
        let navigation = &world.get_resource::<Shown>().unwrap().0;
        assert_eq!(navigation.levels(), ["Locomotion", "States"]);

        world.insert(
            GraphBreadcrumb {
                owner,
                labels: vec!["Locomotion".to_owned(), "States".to_owned()],
            },
            row,
        );
        build.run_and_apply((), &mut world);
        let shown = crumbs(&world, row);
        assert_eq!(shown.len(), 1);
        click(&mut world, shown[0]);
        let navigation = &world.get_resource::<Shown>().unwrap().0;
        assert_eq!(navigation.levels(), ["Locomotion"]);
        assert_eq!(navigation.current(), &"Locomotion");
    }
}
