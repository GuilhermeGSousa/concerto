use concerto_app::{plugins::Plugin, schedule_groups::LateUpdate};
use concerto_color::Color;
use concerto_ecs::{
    IntoSystemConfig,
    command::CommandQueue,
    component::Component,
    entity::Entity,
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
/// The ring sits one layer above the widget, and hides while the widget is disabled, hidden or
/// clipped by a scrolling ancestor, since it cannot be clipped with it. It follows the widget's
/// layout one frame late. [`UIPlugin`](crate::plugin::UIPlugin) adds it.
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
    fn around(node: &UINode, layout: &UILayout, material: Option<&UIMaterial>) -> Option<Self> {
        let rect = UIBox {
            min: layout.rect.min - Vec2::ONE,
            size: layout.rect.size + Vec2::splat(2.0),
        };
        let clip = layout.clip_rect;
        let inside = clip.min.cmple(rect.min).all() && rect.max().cmple(clip.max()).all();
        (node.visible && inside).then(|| Self {
            rect,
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
    mut hosts: Query<&mut UINode, (With<FocusRingHost>, Without<FocusRing>)>,
    mut rings: Query<(&mut UINode, &mut UIMaterial), With<FocusRing>>,
    mut cmd: CommandQueue,
) {
    let placement = (**focused)
        .filter(|_| **visible)
        .and_then(|entity| widgets.get_entity(entity))
        .and_then(|(node, layout, material)| RingPlacement::around(node, layout, material));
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
    use crate::node::{UICulled, blank_culled_layouts};
    use concerto_color::LinearRgba;
    use concerto_ecs::{IntoSystem, System, World, events::event_channel::EventChannel};

    struct FocusScene {
        world: World,
        systems: Vec<Box<dyn System<In = ()>>>,
    }

    impl FocusScene {
        fn new() -> Self {
            let mut world = World::new();
            world.insert_resource(FocusedWidget::default());
            world.insert_resource(FocusVisible::default());
            world.insert_resource(HoveredNode::default());
            world.insert_resource(Input::new());
            world.insert_resource(UITheme::default());
            world.insert_resource(EventChannel::<ActionFired>::default());
            world.insert_resource(EventChannel::<UIFocusGained>::default());
            world.insert_resource(EventChannel::<UIFocusLost>::default());
            world.add_listener(blank_culled_layouts);
            let mut systems: Vec<Box<dyn System<In = ()>>> = vec![
                Box::new(update_focus.into_system()),
                Box::new(place_focus_ring.into_system()),
            ];
            for system in &mut systems {
                system.initialize(&mut world);
            }
            Self { world, systems }
        }

        fn row(&mut self, index: i64) -> Entity {
            let rect = UIBox {
                min: Vec2::new(0.0, index as f32 * 20.0),
                size: Vec2::new(100.0, 20.0),
            };
            self.world.spawn((
                UILayout {
                    rect,
                    content_rect: rect,
                    clip_rect: UIBox {
                        min: Vec2::splat(-10.0),
                        size: Vec2::splat(200.0),
                    },
                    paint_order: index,
                },
                UINode::default(),
                Interactable,
                UIFocusable,
            ))
        }

        fn frame(&mut self) {
            for system in &mut self.systems {
                system.run_and_apply((), &mut self.world);
            }
        }

        fn tab(&mut self) {
            self.world
                .get_resource_mut::<EventChannel<ActionFired>>()
                .unwrap()
                .push_event(ActionFired::new(UIFocusNext));
            self.frame();
        }

        fn click(&mut self, on: Entity) {
            **self.world.get_resource_mut::<HoveredNode>().unwrap() = Some(on);
            self.world
                .get_resource_mut::<Input>()
                .unwrap()
                .update_mouse_button(MouseButton::Left, true);
            self.frame();
        }

        fn focused(&self) -> Option<Entity> {
            **self.world.get_resource::<FocusedWidget>().unwrap()
        }

        fn layout_of(&mut self, entity: Entity) -> &mut UILayout {
            self.world
                .get_component_for_entity_mut::<UILayout>(entity)
                .unwrap()
        }

        fn drawn_ring(&mut self) -> Option<DrawnRing> {
            let host = self
                .world
                .query::<&UINode, With<FocusRingHost>>()
                .iter(&mut self.world)
                .next()?
                .clone();
            let (node, material) = self
                .world
                .query::<(&UINode, &UIMaterial), With<FocusRing>>()
                .iter(&mut self.world)
                .next()?;
            let px = |value: UIValue| match value {
                UIValue::Px(px) => px,
                other => panic!("the ring is placed in pixels, not {other:?}"),
            };
            host.visible.then(|| DrawnRing {
                rect: UIBox {
                    min: Vec2::new(px(node.inset.left), px(node.inset.top)),
                    size: Vec2::new(px(node.width), px(node.height)),
                },
                border: material.border_color,
                border_width: material.border_width,
                radius: material.corner_radius,
                z_index: host.z_index,
            })
        }
    }

    #[derive(Debug, PartialEq)]
    struct DrawnRing {
        rect: UIBox,
        border: LinearRgba,
        border_width: f32,
        radius: f32,
        z_index: i32,
    }

    #[test]
    fn the_focus_ring_follows_tab_past_a_culled_row_and_hides_on_a_click_a_clip_or_a_hidden_field()
    {
        let mut scene = FocusScene::new();
        let first = scene.row(0);
        let culled = scene.row(1);
        let last = scene.row(2);
        scene.world.insert(UICulled, culled);
        let mut rounded = UIMaterial::flat(Color::WHITE);
        rounded.corner_radius = 3.0;
        scene.world.insert(rounded, first);
        let focus = scene
            .world
            .get_resource::<UITheme>()
            .unwrap()
            .focus
            .to_linear();

        scene.tab();
        assert_eq!(scene.focused(), Some(first));
        assert!(**scene.world.get_resource::<FocusVisible>().unwrap());
        assert_eq!(
            scene.drawn_ring(),
            Some(DrawnRing {
                rect: UIBox {
                    min: Vec2::new(-1.0, -1.0),
                    size: Vec2::new(102.0, 22.0),
                },
                border: focus,
                border_width: 1.0,
                radius: 4.0,
                z_index: 1,
            })
        );

        scene.tab();
        assert_eq!(scene.focused(), Some(last));
        let moved = scene.drawn_ring().unwrap();
        assert_eq!(
            moved.rect,
            UIBox {
                min: Vec2::new(-1.0, 39.0),
                size: Vec2::new(102.0, 22.0),
            }
        );
        assert_eq!(moved.radius, 1.0);

        let clip = scene.layout_of(last).clip_rect;
        scene.layout_of(last).clip_rect = scene.layout_of(last).rect;
        scene.frame();
        assert_eq!(scene.drawn_ring(), None);
        scene.layout_of(last).clip_rect = clip;
        scene.frame();
        assert!(scene.drawn_ring().is_some());

        scene
            .world
            .get_component_for_entity_mut::<UINode>(last)
            .unwrap()
            .visible = false;
        scene.frame();
        assert_eq!(scene.drawn_ring(), None);
        scene
            .world
            .get_component_for_entity_mut::<UINode>(last)
            .unwrap()
            .visible = true;
        scene.frame();
        assert!(scene.drawn_ring().is_some());

        scene.click(first);
        assert_eq!(scene.focused(), Some(first));
        assert!(!**scene.world.get_resource::<FocusVisible>().unwrap());
        assert_eq!(scene.drawn_ring(), None);
    }
}
