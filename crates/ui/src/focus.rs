use concerto_app::{plugins::Plugin, schedule_groups::LateUpdate};
use concerto_color::Color;
use concerto_ecs::{
    IntoSystemConfig,
    command::CommandQueue,
    component::Component,
    entity::{Entity, hierarchy::ChildOf},
    events::{Event, event_reader::EventReader, event_writer::EventWriter},
    query::{
        Query,
        filter::{With, Without},
    },
    resource::{Res, ResMut, Resource},
};
use concerto_window::define_action;
use concerto_window::input::{
    Input, InputState, MouseButton,
    actions::{ActionFired, ActionMap},
};
use derive_more::{Deref, DerefMut};
use glam::Vec2;

use crate::{
    interaction::{HoveredNode, Interactable, UIDisabled},
    material::UIMaterial,
    node::{Position, UIBox, UIInset, UILayout, UINode},
    sets::UiSet,
    text_input::UITextInput,
    theme::UITheme,
    transform::UIValue,
};

define_action!(
    /// Move keyboard focus to the next focusable widget.
    UIFocusNext
);
define_action!(
    /// Move keyboard focus to the previous focusable widget.
    UIFocusPrevious
);

/// Opts a widget into the keyboard focus ring.
#[derive(Component)]
pub struct UIFocusable;

/// The UI entity that currently holds keyboard focus, if any.
#[derive(Resource, Deref, DerefMut, Default)]
pub struct FocusedWidget(Option<concerto_ecs::entity::Entity>);

/// Whether the focused widget shows the focus ring.
///
/// Keyboard navigation turns it on: Tab, Shift+Tab and the arrow keys in a list or tree. A left
/// press turns it off, so clicking a widget focuses it without a ring. Code that sets
/// [`FocusedWidget`] directly leaves it as it is.
#[derive(Resource, Deref, DerefMut, Default)]
pub struct FocusVisible(pub bool);

/// Written when a widget, the one it holds, gains keyboard focus.
#[derive(Event)]
pub struct UIFocusGained(pub Entity);

/// Written when a widget, the one it holds, loses keyboard focus.
#[derive(Event)]
pub struct UIFocusLost(pub Entity);

/// Sets [`FocusedWidget`] based on left-button clicks.
pub(crate) fn update_focus(
    mut focused: ResMut<FocusedWidget>,
    mut visible: ResMut<FocusVisible>,
    hovered: Res<HoveredNode>,
    input: Res<Input>,
    focusable: Query<
        (Entity, &UILayout, &UINode, &Interactable, &UIFocusable),
        Without<UIDisabled>,
    >,
    mut actions: EventReader<ActionFired>,
    mut gained: EventWriter<UIFocusGained>,
    mut lost: EventWriter<UIFocusLost>,
) {
    let previous = **focused;
    if input.get_mouse_button_state(MouseButton::Left) == InputState::Pressed {
        **focused = **hovered;
        if **visible {
            **visible = false;
        }
    }
    let step = actions.read().find_map(|fired| {
        if fired.is(UIFocusNext) {
            Some(1_isize)
        } else if fired.is(UIFocusPrevious) {
            Some(-1)
        } else {
            None
        }
    });
    if let Some(step) = step {
        if !**visible {
            **visible = true;
        }
        let mut order = focusable
            .iter()
            .filter(|(_, layout, node, _, _)| node.visible && layout.is_shown())
            .map(|(entity, layout, _, _, _)| (layout.paint_order, entity))
            .collect::<Vec<_>>();
        order.sort_by_key(|(paint_order, _)| *paint_order);
        if !order.is_empty() {
            let current = order
                .iter()
                .position(|(_, entity)| Some(*entity) == **focused);
            let len = order.len() as isize;
            let next = match current {
                Some(index) => (index as isize + step).rem_euclid(len),
                None if step > 0 => 0,
                None => len - 1,
            };
            **focused = Some(order[next as usize].1);
        }
    }
    if previous != **focused {
        if let Some(entity) = previous {
            lost.write(UIFocusLost(entity));
        }
        if let Some(entity) = **focused {
            gained.write(UIFocusGained(entity));
        }
    }
}

/// Tells the action map that keystrokes belong to a text field right now.
pub(crate) fn sync_text_capture(
    focused: Res<FocusedWidget>,
    inputs: Query<&UITextInput>,
    mut actions: ResMut<ActionMap>,
) {
    let capturing = (**focused).is_some_and(|entity| inputs.get_entity(entity).is_some());
    if actions.capturing_text() != capturing {
        actions.set_capturing_text(capturing);
    }
}

/// Marks the node drawn as the focus ring, the one outline around the focused widget.
///
/// [`FocusRingPlugin`] spawns and places it; nothing else should write it.
#[derive(Component)]
pub struct FocusRing;

#[derive(Component)]
pub(crate) struct FocusRingHost;

/// Draws a 1px [`UITheme::focus`] ring just outside the focused widget while [`FocusVisible`]
/// is on.
///
/// The ring sits one layer above the widget and is cut to the clip the widget inherits from its
/// parent, so at a list's edge it lies on the row's own edge pixel. It hides while the widget is
/// disabled, hidden or not wholly inside that clip, as when it is partly scrolled out. It follows
/// the widget's layout one frame late. [`UIPlugin`](crate::plugin::UIPlugin) adds it.
pub struct FocusRingPlugin;

impl Plugin for FocusRingPlugin {
    fn build(&self, app: &mut concerto_app::App) {
        app.add_system(LateUpdate, place_focus_ring.in_set(UiSet::PostLayout));
    }
}

struct RingPlacement {
    rect: UIBox,
    radius: f32,
    layer: i32,
}

impl RingPlacement {
    fn around(
        node: &UINode,
        layout: &UILayout,
        material: Option<&UIMaterial>,
        clip: Option<UIBox>,
    ) -> Option<Self> {
        let own = layout.rect;
        let grown = UIBox {
            min: own.min - Vec2::ONE,
            size: own.size + Vec2::splat(2.0),
        };
        let inside = clip
            .is_none_or(|clip| clip.min.cmple(own.min).all() && own.max().cmple(clip.max()).all());
        (node.visible && own.intersection(layout.clip_rect).has_area() && inside).then(|| Self {
            rect: clip.map_or(grown, |clip| grown.intersection(clip)),
            radius: material.map_or(0.0, |material| material.corner_radius) + 1.0,
            layer: ((layout.paint_order >> 32) as i32).saturating_add(1),
        })
    }

    fn ring_node(&self) -> UINode {
        UINode::default()
            .with_position(Position::Absolute)
            .with_inset(UIInset {
                top: UIValue::Px(self.rect.min.y),
                left: UIValue::Px(self.rect.min.x),
                ..Default::default()
            })
            .with_size(UIValue::Px(self.rect.size.x), UIValue::Px(self.rect.size.y))
    }

    fn ring_material(&self, border: Color) -> UIMaterial {
        let mut material = UIMaterial::with_border(Color::TRANSPARENT, border, 1.0);
        material.corner_radius = self.radius;
        material
    }
}

fn place_focus_ring(
    focused: Res<FocusedWidget>,
    visible: Res<FocusVisible>,
    theme: Res<UITheme>,
    widgets: Query<
        (&UINode, &UILayout, Option<&UIMaterial>),
        (
            Without<UIDisabled>,
            Without<FocusRing>,
            Without<FocusRingHost>,
        ),
    >,
    parents: Query<&ChildOf>,
    layouts: Query<&UILayout>,
    mut hosts: Query<&mut UINode, (With<FocusRingHost>, Without<FocusRing>)>,
    mut rings: Query<(&mut UINode, &mut UIMaterial), With<FocusRing>>,
    mut cmd: CommandQueue,
) {
    let placement = (**focused).filter(|_| **visible).and_then(|entity| {
        let (node, layout, material) = widgets.get_entity(entity)?;
        let clip = parents
            .get_entity(entity)
            .and_then(|parent| layouts.get_entity(parent.parent()))
            .map(|parent| parent.clip_rect);
        RingPlacement::around(node, layout, material, clip)
    });
    let mut hosted = false;
    for mut host in hosts.iter_mut() {
        hosted = true;
        let shown = placement.is_some();
        if host.visible != shown {
            host.visible = shown;
        }
        if let Some(placement) = &placement
            && host.z_index != placement.layer
        {
            host.z_index = placement.layer;
        }
    }
    if !hosted && let Some(placement) = &placement {
        cmd.spawn((
            UINode::default()
                .with_size(UIValue::Percent(100.0), UIValue::Percent(100.0))
                .with_z_index(placement.layer),
            FocusRingHost,
        ))
        .add_child((
            placement.ring_node(),
            placement.ring_material(theme.focus),
            FocusRing,
        ));
        return;
    }
    let Some(placement) = placement else {
        return;
    };
    let wanted = placement.ring_node();
    let border = theme.focus.to_linear();
    for (mut node, mut material) in rings.iter_mut() {
        if node.inset != wanted.inset {
            node.inset = wanted.inset;
        }
        if node.width != wanted.width {
            node.width = wanted.width;
        }
        if node.height != wanted.height {
            node.height = wanted.height;
        }
        if material.border_color != border {
            material.border_color = border;
        }
        if material.corner_radius != placement.radius {
            material.corner_radius = placement.radius;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        anchor::UIPanelStack,
        elements::prelude::*,
        interaction::{HoveredNode, UIInputState},
        items::{UIItem, keep_focus_on_shown_items, navigate_items, paint_items},
        list::{UIList, update_lists},
        node::{
            AlignItems, FlexDirection, UILayoutDiagnostics, UILayoutEngine, UIRect, UITextMeasure,
            compute_ui_nodes, install_layout_listeners,
        },
        scroll::{UIScrollArea, setup_scrollbars, sync_scroll_content},
        text::fonts::UIFonts,
        text_input::{
            UITextInputCancelled, UITextInputChanged, UITextInputSubmitted, project_text_inputs,
            setup_text_inputs, update_text_inputs,
        },
    };
    use concerto_color::LinearRgba;
    use concerto_ecs::{
        IntoSetConfig, IntoSystem, Schedule, System, World,
        entity::hierarchy::{ChildOf, Children},
        events::event_channel::EventChannel,
        system::{executor::single_thread::SingleThreadedExecutor, schedule::CompiledSchedule},
    };
    use concerto_window::{
        clipboard::{ClipboardPasted, WindowClipboard},
        plugin::Window,
    };

    struct FocusScene {
        world: World,
        schedule: CompiledSchedule,
    }

    struct Widgets {
        root: Entity,
        field: Entity,
        list: Entity,
        rows: Vec<Entity>,
    }

    #[derive(Debug, PartialEq)]
    struct DrawnRing {
        rect: UIBox,
        border: LinearRgba,
    }

    impl FocusScene {
        fn new() -> Self {
            let mut world = World::new();
            world.insert_resource(Window::new((800, 600), 1.0));
            world.insert_resource(UILayoutEngine::default());
            world.insert_resource(UILayoutDiagnostics::default());
            world.insert_resource(UIPanelStack::default());
            world.insert_resource(UITextMeasure::new(UIFonts::default().build_font_system()));
            world.insert_resource(UITheme::nocturne());
            world.insert_resource(Input::new());
            world.insert_resource(HoveredNode::default());
            world.insert_resource(UIInputState::default());
            world.insert_resource(FocusedWidget::default());
            world.insert_resource(FocusVisible::default());
            world.insert_resource(WindowClipboard::default());
            world.insert_resource(EventChannel::<ActionFired>::default());
            world.insert_resource(EventChannel::<UIFocusGained>::default());
            world.insert_resource(EventChannel::<UIFocusLost>::default());
            world.insert_resource(EventChannel::<UITextInputChanged>::default());
            world.insert_resource(EventChannel::<UITextInputSubmitted>::default());
            world.insert_resource(EventChannel::<UITextInputCancelled>::default());
            world.insert_resource(EventChannel::<ClipboardPasted>::default());
            crate::list::install_listeners(&mut world);
            crate::items::install_listeners(&mut world);
            install_layout_listeners(&mut world);
            let mut schedule = Schedule::new();
            schedule.configure_sets(
                (
                    UiSet::Input,
                    UiSet::Widgets,
                    UiSet::Setup,
                    UiSet::Project,
                    UiSet::Materials,
                    UiSet::Layout,
                    UiSet::PostLayout,
                )
                    .chain(),
            );
            schedule.add_system(update_focus.in_set(UiSet::Input));
            schedule.add_system(
                (
                    update_text_inputs,
                    keep_focus_on_shown_items,
                    navigate_items.after(keep_focus_on_shown_items),
                )
                    .in_set(UiSet::Widgets),
            );
            schedule.add_system((setup_scrollbars, setup_text_inputs).in_set(UiSet::Setup));
            schedule.add_system(
                (project_text_inputs, sync_scroll_content, update_lists).in_set(UiSet::Project),
            );
            schedule.add_system(paint_items.in_set(UiSet::Materials));
            schedule.add_system(compute_ui_nodes.in_set(UiSet::Layout));
            schedule.add_system(place_focus_ring.in_set(UiSet::PostLayout));
            let schedule = schedule.compile::<SingleThreadedExecutor>(&mut world);
            Self { world, schedule }
        }

        fn spawn_widgets(&mut self) -> Widgets {
            let root = self.world.spawn(
                UINode::default()
                    .with_size(UIValue::Px(800.0), UIValue::Px(600.0))
                    .with_flex_direction(FlexDirection::Column)
                    .with_align_items(AlignItems::Start)
                    .with_padding(UIRect::all(8.0)),
            );
            let theme = self.world.get_resource::<UITheme>().unwrap().clone();
            let field = self.world.spawn((
                theme.text_field("Name").width(UIValue::Px(160.0)),
                ChildOf::new(root),
            ));
            let mut spawn_list = (move |theme: Res<UITheme>, mut cmd: CommandQueue| {
                theme
                    .list()
                    .width(UIValue::Px(200.0))
                    .height(UIValue::Px(100.0))
                    .items((0..10).map(|row| theme.list_item(format!("Row {row}"))))
                    .spawn_in(root, &mut cmd);
            })
            .into_system();
            spawn_list.initialize(&mut self.world);
            spawn_list.run_and_apply((), &mut self.world);
            self.settle();
            let list = self
                .world
                .query::<(Entity, &UIList), ()>()
                .iter(&mut self.world)
                .next()
                .unwrap()
                .0;
            let rows = self
                .world
                .get_component_for_entity::<Children>(list)
                .unwrap()
                .iter()
                .copied()
                .filter(|row| {
                    self.world
                        .get_component_for_entity::<UIItem>(*row)
                        .is_some()
                })
                .collect();
            Widgets {
                root,
                field,
                list,
                rows,
            }
        }

        fn frame(&mut self) {
            self.schedule.run(&mut self.world);
            self.world.tick();
            self.world.get_resource_mut::<Input>().unwrap().update();
        }

        fn settle(&mut self) {
            for _ in 0..3 {
                self.frame();
            }
        }

        fn tab(&mut self) {
            self.world
                .get_resource_mut::<EventChannel<ActionFired>>()
                .unwrap()
                .push_event(ActionFired::new(UIFocusNext));
            self.settle();
        }

        fn press(&mut self, on: Entity) {
            **self.world.get_resource_mut::<HoveredNode>().unwrap() = Some(on);
            self.world
                .get_resource_mut::<Input>()
                .unwrap()
                .update_mouse_button(MouseButton::Left, true);
            self.settle();
        }

        fn focused(&self) -> Option<Entity> {
            **self.world.get_resource::<FocusedWidget>().unwrap()
        }

        fn rect(&self, entity: Entity) -> UIBox {
            self.world
                .get_component_for_entity::<UILayout>(entity)
                .unwrap()
                .rect
        }

        fn clip(&self, entity: Entity) -> UIBox {
            self.world
                .get_component_for_entity::<UILayout>(entity)
                .unwrap()
                .clip_rect
        }

        fn drawn_ring(&mut self) -> Option<DrawnRing> {
            let (layout, material) = self
                .world
                .query::<(&UILayout, &UIMaterial), With<FocusRing>>()
                .iter(&mut self.world)
                .next()?;
            let drawn = layout.is_shown() && layout.rect.intersection(layout.clip_rect).has_area();
            drawn.then_some(DrawnRing {
                rect: layout.rect,
                border: material.border_color,
            })
        }
    }

    #[test]
    fn the_focus_ring_follows_the_keyboard_around_a_field_and_a_list_and_hides_when_it_cannot_be_drawn_whole()
     {
        let mut scene = FocusScene::new();
        let Widgets {
            root,
            field,
            list,
            rows,
        } = scene.spawn_widgets();
        let focus = scene
            .world
            .get_resource::<UITheme>()
            .unwrap()
            .focus
            .to_linear();
        let grown = |rect: UIBox| UIBox {
            min: rect.min - Vec2::ONE,
            size: rect.size + Vec2::splat(2.0),
        };

        scene.tab();
        assert_eq!(scene.focused(), Some(field));
        assert!(**scene.world.get_resource::<FocusVisible>().unwrap());
        assert_eq!(
            scene.drawn_ring(),
            Some(DrawnRing {
                rect: grown(scene.rect(field)),
                border: focus,
            })
        );

        scene.tab();
        assert_eq!(scene.focused(), Some(rows[0]));
        let cut = grown(scene.rect(rows[0])).intersection(scene.clip(list));
        assert_eq!(scene.drawn_ring().map(|ring| ring.rect), Some(cut));
        assert_eq!(
            cut.min,
            scene.rect(rows[0]).min,
            "at the list's corner the ring lies on the row's own edge"
        );
        let ring_order = scene
            .world
            .query::<&UILayout, With<FocusRing>>()
            .iter(&mut scene.world)
            .next()
            .unwrap()
            .paint_order;
        assert!(
            ring_order
                > scene
                    .world
                    .get_component_for_entity::<UILayout>(rows[0])
                    .unwrap()
                    .paint_order,
            "the ring paints over the row's fill"
        );

        scene
            .world
            .get_component_for_entity_mut::<UIScrollArea>(list)
            .unwrap()
            .offset = 10.0;
        scene.settle();
        assert_eq!(scene.drawn_ring(), None, "a row partly scrolled out");
        scene
            .world
            .get_component_for_entity_mut::<UIScrollArea>(list)
            .unwrap()
            .offset = 0.0;
        scene.settle();
        assert!(scene.drawn_ring().is_some());

        scene.world.insert(UIDisabled, rows[0]);
        scene.settle();
        assert_eq!(scene.drawn_ring(), None, "a disabled row");
        scene.world.remove_component::<UIDisabled>(rows[0]);
        scene.settle();
        assert!(scene.drawn_ring().is_some());

        **scene.world.get_resource_mut::<FocusedWidget>().unwrap() = Some(field);
        scene.settle();
        assert!(scene.drawn_ring().is_some());
        scene
            .world
            .get_component_for_entity_mut::<UINode>(root)
            .unwrap()
            .visible = false;
        scene.settle();
        assert_eq!(scene.drawn_ring(), None, "a field under a hidden parent");
        scene
            .world
            .get_component_for_entity_mut::<UINode>(root)
            .unwrap()
            .visible = true;
        scene.settle();
        assert!(scene.drawn_ring().is_some());
        scene.world.despawn(field);
        scene.settle();
        assert_eq!(scene.drawn_ring(), None, "a despawned field");

        scene.tab();
        assert_eq!(scene.focused(), Some(rows[0]));
        assert!(scene.drawn_ring().is_some());
        scene.press(rows[0]);
        assert_eq!(scene.focused(), Some(rows[0]));
        assert!(!**scene.world.get_resource::<FocusVisible>().unwrap());
        assert_eq!(scene.drawn_ring(), None, "a left press");
    }
}
