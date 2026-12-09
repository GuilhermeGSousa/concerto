//! The graph canvas: a reusable widget that draws nodes and the links between them on a UI node,
//! and sends each gesture on it as a signal to that node for its owner to answer.
pub mod layout;
pub mod navigation;

use crate::elements::prelude::*;
use crate::{
    focus::FocusedWidget,
    interaction::{
        HoveredNode, Interactable, UIClick, UIDoubleClick, UIDrag, UIPointerDown, UIPointerUp,
    },
    material::{UIGrid, UIMaterial, UIShape},
    node::{
        AlignContent, AlignItems, FlexDirection, Position, UIBox, UIInset, UILayout, UINode, UIRect,
    },
    sets::UiSet,
    text::UIText,
    theme::UITheme,
    transform::UIValue,
};
use concerto_app::{
    App, Plugin,
    schedule_groups::{LateUpdate, Startup, Update},
};
use concerto_color::{Color, LinearRgba};
use concerto_ecs::{
    Component, Entity, IntoSystemConfig, Query, Ref, Res, ResMut, Resource, SystemSet,
    command::CommandQueue,
    events::event_reader::EventReader,
    query::{change_detection::DetectChanges, filter::Added},
    signal::{
        EntitySignal, On, Signal,
        listener::{IntoListener, Listener},
    },
};
use concerto_window::events::{ScrollDelta, WindowEvent};
use concerto_window::input::{
    Input, KeyCode, MouseButton, PhysicalKey,
    actions::{ActionFired, ActionMap, Shortcut},
};
use concerto_window::plugin::Window;
use concerto_window::{define_action, define_context};
use glam::Vec2;

use layout::{CanvasLayout, HEADER_HEIGHT, LinkRoute, NodeBox, PIN_ROW_HEIGHT, SUBTITLE_HEIGHT};

const TEXT_INSET: f32 = 8.0;
const BADGE_WIDTH: f32 = 48.0;
const PIN_SIZE: f32 = 8.0;
const LINK_WIDTH: f32 = 2.0;
const BORDER_WIDTH: f32 = 1.0;
const MARKED_BORDER_WIDTH: f32 = 2.0;
const LABEL_OFFSET: f32 = 4.0;
const FRAME_MARGIN: f32 = 24.0;
const WHEEL_LINE: f32 = 28.0;
const LABEL_WIDTH: f32 = 200.0;
const DIMMED_ALPHA: f32 = 0.3;
const OPENS_OFFSET: f32 = 4.0;
const ZOOM_STEPS: [f32; 6] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];
const UNZOOMED_STEP: usize = 3;
const READOUT_ZOOM: f32 = 0.5;
const GRID_SPACING: f32 = 16.0;
const GRID_MINOR_ALPHA: f32 = 0.18;
const GRID_MAJOR_ALPHA: f32 = 0.35;

define_action!(
    /// Delete what the canvas under the pointer, or with focus, has selected.
    DeleteCanvasSelection
);
define_action!(
    /// Activate the node the canvas under the pointer, or with focus, has selected.
    ActivateCanvasSelection
);
define_context!(
    /// Active while the pointer is over a graph canvas or one has keyboard focus.
    CanvasContext
);

/// The id of a node on a canvas, chosen by the canvas's owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanvasNodeId(pub u32);

/// How a canvas draws and lays out what it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasMode {
    /// Pins on the sides and links pin to pin, laid out as trees growing leftward.
    #[default]
    Flow,
    /// No pins and links as arrows box to box, laid out in layers left to right.
    Diagram,
}

/// Where a canvas takes the positions of its nodes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasPlacement {
    /// Every node sits where the mode's layout puts it, and [`CanvasNode::position`] is ignored.
    #[default]
    Auto,
    /// A node with a [`CanvasNode::position`] sits there, and one without sits where the mode's
    /// layout puts it.
    Manual,
}

/// A mark that sets a node or a link apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasEmphasis {
    /// Drawn in the theme's `active` colour, which differs from the selection's accent.
    Active,
    /// Drawn in the theme's warning colour.
    Warning,
}

/// What a canvas can have selected: a node, or a link by its index in `links`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasTarget {
    /// The node with this id.
    Node(CanvasNodeId),
    /// The link at this index in `links`.
    Link(usize),
}

/// What lies under the pointer on a canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasPart {
    /// The body of a node.
    Node(CanvasNodeId),
    /// An input pin of a node.
    Input {
        /// The node the pin is on.
        node: CanvasNodeId,
        /// The pin's index among the node's inputs, from 0.
        slot: usize,
    },
    /// The output pin of a node.
    Output(CanvasNodeId),
    /// The link at this index in `links`.
    Link(usize),
    /// Empty space.
    Empty,
}

/// A box on a canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasNode {
    /// The id links, the selection and the signals name the node by.
    pub id: CanvasNodeId,
    /// The text of the first row.
    pub title: String,
    /// A muted second row under the title.
    pub subtitle: Option<String>,
    /// The labels of the input pins, one row each, top to bottom; ignored in
    /// [`CanvasMode::Diagram`].
    pub inputs: Vec<String>,
    /// Whether the node has an output pin, at the right of its title row; ignored in
    /// [`CanvasMode::Diagram`].
    pub output: bool,
    /// A short readout at the right of the title row.
    pub badge: Option<String>,
    /// A mark that outlines the node in its colour.
    pub emphasis: Option<CanvasEmphasis>,
    /// Whether the node is drawn with a second outline behind it, as one that opens onto
    /// something when activated.
    pub opens: bool,
    /// Where the node's top left corner sits in content space, in logical pixels, on a canvas
    /// whose placement is [`CanvasPlacement::Manual`]; ignored otherwise.
    pub position: Option<Vec2>,
}

impl CanvasNode {
    /// A node with a title and nothing else.
    pub fn new(id: CanvasNodeId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            subtitle: None,
            inputs: Vec::new(),
            output: false,
            badge: None,
            emphasis: None,
            opens: false,
            position: None,
        }
    }

    /// A muted second line under the title.
    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Adds one input pin, labelled, under the pins the node has.
    pub fn with_input(mut self, label: impl Into<String>) -> Self {
        self.inputs.push(label.into());
        self
    }

    /// Gives the node an output pin.
    pub fn with_output(mut self) -> Self {
        self.output = true;
        self
    }

    /// A short readout at the right of the title row.
    pub fn with_badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    /// Outlines the node in the emphasis's colour.
    pub fn with_emphasis(mut self, emphasis: CanvasEmphasis) -> Self {
        self.emphasis = Some(emphasis);
        self
    }

    /// Draws a second outline behind the node, to show that activating it opens something.
    ///
    /// The canvas sends [`CanvasActivated`] for the node as for any other; what opens is the
    /// owner's to decide.
    pub fn with_opens(mut self) -> Self {
        self.opens = true;
        self
    }

    /// Puts the node's top left corner at `position`, in content space, on a canvas whose
    /// placement is [`CanvasPlacement::Manual`].
    ///
    /// [`layout::layered`] answers positions that arrange a graph in columns.
    pub fn with_position(mut self, position: Vec2) -> Self {
        self.position = Some(position);
        self
    }
}

/// A link from one node's output to another node.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasLink {
    /// The node the link runs out of.
    pub from: CanvasNodeId,
    /// The node the link runs into.
    pub to: CanvasNodeId,
    /// The input pin of `to` the link ends on, in [`CanvasMode::Flow`].
    pub slot: Option<usize>,
    /// A label beside the link's vertical run.
    pub label: Option<String>,
    /// A mark that draws the link in its colour.
    pub emphasis: Option<CanvasEmphasis>,
}

impl CanvasLink {
    /// A link out of `from` and into `to`.
    pub fn new(from: CanvasNodeId, to: CanvasNodeId) -> Self {
        Self {
            from,
            to,
            slot: None,
            label: None,
            emphasis: None,
        }
    }

    /// The input pin of `to` the link ends on, in `Flow`.
    pub fn with_slot(mut self, slot: usize) -> Self {
        self.slot = Some(slot);
        self
    }

    /// A label beside the link's vertical run.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Draws the link in the emphasis's colour.
    pub fn with_emphasis(mut self, emphasis: CanvasEmphasis) -> Self {
        self.emphasis = Some(emphasis);
        self
    }
}

/// Nodes and the links between them, drawn on the UI node that holds it.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct GraphCanvas {
    /// The boxes on the canvas.
    pub nodes: Vec<CanvasNode>,
    /// The links between them; one whose ends name no node is not drawn.
    pub links: Vec<CanvasLink>,
    /// How the canvas draws and lays them out.
    pub mode: CanvasMode,
    /// What is drawn selected, in the accent colour; the owner sets it, usually on
    /// [`CanvasSelected`].
    pub selection: Option<CanvasTarget>,
    /// Whether the canvas only shows its graph: it sends [`CanvasSelected`], [`CanvasActivated`]
    /// and [`CanvasMenuRequested`], and never [`CanvasConnected`], [`CanvasLinkDropped`] or
    /// [`CanvasDeleted`].
    pub read_only: bool,
    /// Where the nodes' positions come from: the mode's layout, or each node's own
    /// [`CanvasNode::position`].
    pub placement: CanvasPlacement,
    /// Whether Ctrl with the wheel steps the zoom of the canvas, and [`FrameCanvasGraph`] picks
    /// the zoom that shows its whole graph.
    pub zooms: bool,
}

impl GraphCanvas {
    /// An empty canvas in `mode`.
    pub fn new(mode: CanvasMode) -> Self {
        Self {
            mode,
            ..Default::default()
        }
    }

    /// Adds one node.
    pub fn with_node(mut self, node: CanvasNode) -> Self {
        self.nodes.push(node);
        self
    }

    /// Adds one link.
    pub fn with_link(mut self, link: CanvasLink) -> Self {
        self.links.push(link);
        self
    }

    /// Sets where the nodes' positions come from.
    ///
    /// The canvas never writes a position: with [`CanvasPlacement::Manual`] its owner gives each
    /// node one with [`CanvasNode::with_position`].
    pub fn with_placement(mut self, placement: CanvasPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Makes the canvas read-only: no drag connects, no connect line is drawn, and Delete does
    /// nothing on it.
    pub fn with_read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Lets the canvas zoom, in the steps 0.25, 0.5, 0.75, 1, 1.5 and 2.
    ///
    /// Ctrl with the wheel steps the zoom about the pointer, where it pans a canvas that does
    /// not zoom, and [`FrameCanvasGraph`] picks the largest step, at most 1, that shows the whole
    /// graph. The widget owns the zoom, as it owns the rest of the view.
    pub fn with_zoom(mut self) -> Self {
        self.zooms = true;
        self
    }
}

/// Sent to a [`GraphCanvas`] when a node or a link is pressed (`Some`) or empty space is clicked (`None`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasSelected {
    /// The node or link pressed, or `None` for empty space.
    pub target: Option<CanvasTarget>,
}

/// Sent to a [`GraphCanvas`] when a node is double-clicked, or Enter is pressed with it selected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasActivated {
    /// The node activated.
    pub node: CanvasNodeId,
}

/// Sent to a [`GraphCanvas`] when a drag from an output pin ends on an input pin, or in `Diagram` a drag from one box ends on another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasConnected {
    /// The node the drag started on.
    pub from: CanvasNodeId,
    /// The node the drag ended on.
    pub to: CanvasNodeId,
    /// The input pin it ended on, or `None` in [`CanvasMode::Diagram`].
    pub slot: Option<usize>,
}

/// Sent to a [`GraphCanvas`] when a connect drag from `from` ends on empty space, with the pointer's window position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasLinkDropped {
    /// The node the drag started on.
    pub from: CanvasNodeId,
    /// The pointer's position in the window, in logical pixels.
    pub at: Vec2,
}

/// Sent to a [`GraphCanvas`] when Delete is pressed with something selected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasDeleted {
    /// What was selected.
    pub target: CanvasTarget,
}

/// Sent to a [`GraphCanvas`] on a right click, with the pointer's window position and what it is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasMenuRequested {
    /// The pointer's position in the window, in logical pixels.
    pub at: Vec2,
    /// What the pointer is on.
    pub on: CanvasPart,
}

/// Send to a [`GraphCanvas`] to scroll a node into view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameCanvasNode {
    /// The node to bring into view.
    pub node: CanvasNodeId,
}

/// Send to a [`GraphCanvas`] to show its whole graph: centred along each axis it fits, and from
/// its start along an axis it does not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameCanvasGraph;

macro_rules! canvas_signals {
    ($($signal:ty),* $(,)?) => {
        $(
            impl Signal for $signal {}
            impl EntitySignal for $signal {}
        )*
    };
}

canvas_signals!(
    CanvasSelected,
    CanvasActivated,
    CanvasConnected,
    CanvasLinkDropped,
    CanvasDeleted,
    CanvasMenuRequested,
    FrameCanvasNode,
    FrameCanvasGraph,
);

/// On a node's badge and subtitle, whose text an owner may rewrite on every frame of playback.
#[derive(Component)]
pub struct CanvasReadout;

/// Whether every canvas ignores its keys, for an owner to set while something modal is open.
///
/// While it holds `true` no canvas is the keyed one and [`CanvasContext`] is not active, so
/// Delete and Enter reach no canvas. The default is `false`.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanvasInputBlocked(pub bool);

/// The sets of the canvas's systems in `LateUpdate`, for ordering systems against them.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub enum CanvasSet {
    /// Pushing and popping [`CanvasContext`], which reads [`CanvasInputBlocked`].
    ///
    /// A context pushed after this set wins the canvas's keys.
    Context,
}

#[derive(Component)]
struct CanvasParts {
    surface: Entity,
    grid: Entity,
    content: Entity,
    items: Entity,
    preview: Entity,
}

#[derive(Clone, Copy, PartialEq)]
struct Connecting {
    from: CanvasNodeId,
    start: Vec2,
}

#[derive(Clone, Copy)]
enum Framing {
    Node(CanvasNodeId),
    Graph,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ZoomStep(usize);

impl Default for ZoomStep {
    fn default() -> Self {
        Self(UNZOOMED_STEP)
    }
}

impl ZoomStep {
    fn scale(self) -> f32 {
        ZOOM_STEPS[self.0]
    }

    fn stepped(self, by: i32) -> Self {
        let last = ZOOM_STEPS.len() as i32 - 1;
        Self((self.0 as i32).saturating_add(by).clamp(0, last) as usize)
    }

    fn fitting(content: Vec2, visible: Vec2) -> Self {
        let fits = |step: &usize| (content * ZOOM_STEPS[*step]).cmple(visible).all();
        Self((0..=UNZOOMED_STEP).rev().find(fits).unwrap_or(0))
    }
}

#[derive(Component, Default)]
struct CanvasView {
    offset: Vec2,
    zoom: ZoomStep,
    wheel: f32,
    framing: Option<Framing>,
    connecting: Option<Connecting>,
    hovered: Option<CanvasNodeId>,
}

impl CanvasView {
    fn grid(&self, theme: &UITheme) -> UIGrid {
        UIGrid::new(
            GRID_SPACING * self.zoom.scale(),
            faded(theme.border, GRID_MAJOR_ALPHA),
        )
        .with_origin(self.offset)
    }

    fn zoom_about(&mut self, travel: f32, pointer: Vec2) {
        self.wheel += travel;
        let notches = (self.wheel / WHEEL_LINE).trunc();
        self.wheel -= notches * WHEEL_LINE;
        let zoom = self.zoom.stepped(notches as i32);
        if zoom != self.zoom {
            let under = (pointer - self.offset) / self.zoom.scale();
            self.offset = pointer - under * zoom.scale();
            self.zoom = zoom;
        }
    }

    fn wanted_zoom(&self, zooms: bool, content: Vec2, visible: Option<Vec2>) -> ZoomStep {
        if !zooms {
            return ZoomStep::default();
        }
        match (self.framing, visible) {
            (Some(Framing::Graph), Some(visible)) => ZoomStep::fitting(content, visible),
            _ => self.zoom,
        }
    }
}

struct BuiltNode {
    frame: Entity,
    badge: Option<Entity>,
    subtitle: Option<Entity>,
}

struct BuiltLink {
    link: usize,
    curve: Entity,
    label: Option<Entity>,
}

#[derive(Component, Default)]
struct CanvasBuilt {
    shown: Option<GraphCanvas>,
    layout: CanvasLayout,
    zoom: ZoomStep,
    nodes: Vec<BuiltNode>,
    links: Vec<BuiltLink>,
    hovered: Option<CanvasNodeId>,
}

struct Pointed {
    part: CanvasPart,
    point: Vec2,
}

impl CanvasBuilt {
    fn draws(&self, mode: CanvasMode) -> bool {
        self.shown.as_ref().is_some_and(|shown| shown.mode == mode)
    }

    fn pointed(&self, position: Vec2, surface: &UILayout, view: &CanvasView) -> Pointed {
        let point = (position - surface.content_rect.min - view.offset) / view.zoom.scale();
        Pointed {
            part: self.layout.part_at(point),
            point,
        }
    }
}

#[derive(Resource, Default)]
struct KeyedCanvas(Option<Entity>);

fn same_structure(shown: &GraphCanvas, wanted: &GraphCanvas) -> bool {
    let positioned = wanted.placement == CanvasPlacement::Manual;
    shown.mode == wanted.mode
        && shown.placement == wanted.placement
        && shown.nodes.len() == wanted.nodes.len()
        && shown.links.len() == wanted.links.len()
        && shown
            .nodes
            .iter()
            .zip(&wanted.nodes)
            .all(|(shown, wanted)| {
                shown.id == wanted.id
                    && shown.title == wanted.title
                    && shown.inputs == wanted.inputs
                    && shown.output == wanted.output
                    && shown.opens == wanted.opens
                    && (!positioned || shown.position == wanted.position)
                    && shown.subtitle.is_some() == wanted.subtitle.is_some()
            })
        && shown
            .links
            .iter()
            .zip(&wanted.links)
            .all(|(shown, wanted)| {
                shown.from == wanted.from
                    && shown.to == wanted.to
                    && shown.slot == wanted.slot
                    && shown.label == wanted.label
            })
}

fn mark_color(emphasis: Option<CanvasEmphasis>, selected: bool, theme: &UITheme) -> Option<Color> {
    if selected {
        return Some(theme.accent);
    }
    emphasis.map(|emphasis| match emphasis {
        CanvasEmphasis::Active => theme.active,
        CanvasEmphasis::Warning => theme.warning,
    })
}

impl CanvasNode {
    fn node_border(&self, selected: bool, theme: &UITheme) -> Color {
        mark_color(self.emphasis, selected, theme).unwrap_or(theme.border)
    }

    fn node_border_width(&self, selected: bool) -> f32 {
        if selected || self.emphasis.is_some() {
            MARKED_BORDER_WIDTH
        } else {
            BORDER_WIDTH
        }
    }
}

struct LinkPaint {
    line: Color,
    label: Color,
}

fn faded(color: Color, by: f32) -> Color {
    let linear = color.to_linear();
    Color::LinearRgba(LinearRgba {
        a: linear.a * by,
        ..linear
    })
}

impl GraphCanvas {
    fn link_paint(
        &self,
        index: usize,
        hovered: Option<CanvasNodeId>,
        theme: &UITheme,
    ) -> LinkPaint {
        let link = &self.links[index];
        let selected = self.selection == Some(CanvasTarget::Link(index));
        let chosen = match self.selection {
            Some(CanvasTarget::Node(node)) => Some(node),
            _ => None,
        };
        let focus = [hovered, chosen];
        let touches = focus
            .iter()
            .flatten()
            .any(|&node| node == link.from || node == link.to);
        let dim = focus.iter().any(Option::is_some) && !touches && !selected;
        let base = if touches {
            theme.text
        } else {
            theme.text_muted
        };
        let line = mark_color(link.emphasis, selected, theme).unwrap_or(base);
        if dim {
            LinkPaint {
                line: faded(line, DIMMED_ALPHA),
                label: faded(base, DIMMED_ALPHA),
            }
        } else {
            LinkPaint { line, label: base }
        }
    }
}

fn at_box(rect: UIBox) -> UINode {
    UINode::default()
        .with_position(Position::Absolute)
        .with_inset(UIInset {
            left: UIValue::Px(rect.min.x),
            top: UIValue::Px(rect.min.y),
            ..Default::default()
        })
        .with_size(UIValue::Px(rect.size.x), UIValue::Px(rect.size.y))
}

fn square(centre: Vec2, side: f32) -> UIBox {
    UIBox {
        min: centre - Vec2::splat(side / 2.0),
        size: Vec2::splat(side),
    }
}

impl LinkRoute {
    fn zoomed(self, zoom: f32) -> Self {
        Self {
            curve: self.curve.scaled(zoom),
            ..self
        }
    }
}

impl NodeBox {
    fn zoomed(&self, zoom: f32) -> Self {
        Self {
            id: self.id,
            rect: UIBox {
                min: self.rect.min * zoom,
                size: self.rect.size * zoom,
            },
            inputs: self.inputs.iter().map(|pin| *pin * zoom).collect(),
            output: self.output.map(|pin| pin * zoom),
        }
    }
}

impl CanvasLayout {
    fn zoomed(&self, zoom: f32) -> Self {
        Self {
            nodes: self.nodes.iter().map(|node| node.zoomed(zoom)).collect(),
            links: self.links.iter().map(|route| route.zoomed(zoom)).collect(),
            size: self.size * zoom,
        }
    }
}

fn show_preview(
    nodes: &mut Query<&mut UINode>,
    materials: &mut Query<&mut UIMaterial>,
    preview: Entity,
    route: Option<LinkRoute>,
) {
    let Some(mut node) = nodes.get_entity_mut(preview) else {
        return;
    };
    let wanted = match route {
        Some(route) => {
            let bounds = route.curve.bounds();
            if let Some(mut material) = materials.get_entity_mut(preview) {
                let shape = UIShape::Curve(route.curve.offset(-bounds.min));
                if material.shape != shape {
                    material.shape = shape;
                }
            }
            at_box(bounds)
        }
        None => UINode::default()
            .with_position(Position::Absolute)
            .with_visible(false),
    };
    if **node != wanted {
        **node = wanted;
    }
}

fn press_surface(canvas: Entity) -> Listener<UIPointerDown> {
    (move |on: On<UIPointerDown>,
           mut canvases: Query<(&GraphCanvas, &CanvasBuilt, &mut CanvasView)>,
           layouts: Query<&UILayout>,
           mut cmd: CommandQueue| {
        let signal = on.signal();
        if signal.button != MouseButton::Left {
            return;
        }
        let (Some((graph, built, mut view)), Some(surface)) = (
            canvases.get_entity_mut(canvas),
            layouts.get_entity(on.entity()),
        ) else {
            return;
        };
        let pointed = built.pointed(signal.position, surface, &view);
        let from = match pointed.part {
            CanvasPart::Output(node) => Some(node),
            CanvasPart::Node(node) if graph.mode == CanvasMode::Diagram => Some(node),
            _ => None,
        };
        let connecting = from.filter(|_| !graph.read_only).map(|from| Connecting {
            from,
            start: pointed.point,
        });
        if view.connecting != connecting {
            view.connecting = connecting;
        }
        let target = match pointed.part {
            CanvasPart::Node(node) => Some(CanvasTarget::Node(node)),
            CanvasPart::Link(link) => Some(CanvasTarget::Link(link)),
            _ => None,
        };
        if target.is_some() {
            cmd.entity(canvas).trigger(CanvasSelected { target });
        }
    })
    .into_listener()
}

fn drag_surface(canvas: Entity) -> Listener<UIDrag> {
    (move |on: On<UIDrag>,
           mut canvases: Query<(&CanvasParts, &CanvasBuilt, &mut CanvasView)>,
           layouts: Query<&UILayout>,
           mut nodes: Query<&mut UINode>,
           mut materials: Query<&mut UIMaterial>| {
        let signal = on.signal();
        if signal.delta == Vec2::ZERO {
            return;
        }
        let Some((parts, built, mut view)) = canvases.get_entity_mut(canvas) else {
            return;
        };
        match signal.button {
            MouseButton::Middle => view.offset += signal.delta,
            MouseButton::Left => {
                let (Some(connecting), Some(surface)) =
                    (view.connecting, layouts.get_entity(on.entity()))
                else {
                    return;
                };
                let pointed = built.pointed(signal.position, surface, &view);
                let route =
                    LinkRoute::between(connecting.start, pointed.point).zoomed(view.zoom.scale());
                show_preview(&mut nodes, &mut materials, parts.preview, Some(route));
            }
            _ => {}
        }
    })
    .into_listener()
}

fn release_surface(canvas: Entity) -> Listener<UIPointerUp> {
    (move |on: On<UIPointerUp>,
           mut canvases: Query<(&CanvasParts, &CanvasBuilt, &mut CanvasView)>,
           layouts: Query<&UILayout>,
           mut nodes: Query<&mut UINode>,
           mut materials: Query<&mut UIMaterial>,
           mut cmd: CommandQueue| {
        let signal = on.signal();
        if signal.button != MouseButton::Left {
            return;
        }
        let Some((parts, built, mut view)) = canvases.get_entity_mut(canvas) else {
            return;
        };
        let Some(connecting) = view.connecting else {
            return;
        };
        view.connecting = None;
        show_preview(&mut nodes, &mut materials, parts.preview, None);
        let Some(surface) = layouts.get_entity(on.entity()) else {
            return;
        };
        let from = connecting.from;
        match built.pointed(signal.position, surface, &view).part {
            CanvasPart::Input { node, slot } if node != from => {
                cmd.entity(canvas).trigger(CanvasConnected {
                    from,
                    to: node,
                    slot: Some(slot),
                });
            }
            CanvasPart::Node(node) if node != from && built.draws(CanvasMode::Diagram) => {
                cmd.entity(canvas).trigger(CanvasConnected {
                    from,
                    to: node,
                    slot: None,
                });
            }
            CanvasPart::Empty => {
                cmd.entity(canvas).trigger(CanvasLinkDropped {
                    from,
                    at: signal.position,
                });
            }
            _ => {}
        }
    })
    .into_listener()
}

fn click_surface(canvas: Entity) -> Listener<UIClick> {
    (move |on: On<UIClick>,
           canvases: Query<(&CanvasBuilt, &CanvasView)>,
           layouts: Query<&UILayout>,
           mut cmd: CommandQueue| {
        let signal = on.signal();
        let (Some((built, view)), Some(surface)) =
            (canvases.get_entity(canvas), layouts.get_entity(on.entity()))
        else {
            return;
        };
        let part = built.pointed(signal.position, surface, view).part;
        match signal.button {
            MouseButton::Left if part == CanvasPart::Empty => {
                cmd.entity(canvas).trigger(CanvasSelected { target: None });
            }
            MouseButton::Right => {
                cmd.entity(canvas).trigger(CanvasMenuRequested {
                    at: signal.position,
                    on: part,
                });
            }
            _ => {}
        }
    })
    .into_listener()
}

fn double_click_surface(canvas: Entity) -> Listener<UIDoubleClick> {
    (move |on: On<UIDoubleClick>,
           canvases: Query<(&CanvasBuilt, &CanvasView)>,
           layouts: Query<&UILayout>,
           mut cmd: CommandQueue| {
        let signal = on.signal();
        if signal.button != MouseButton::Left {
            return;
        }
        let (Some((built, view)), Some(surface)) =
            (canvases.get_entity(canvas), layouts.get_entity(on.entity()))
        else {
            return;
        };
        if let CanvasPart::Node(node) = built.pointed(signal.position, surface, view).part {
            cmd.entity(canvas).trigger(CanvasActivated { node });
        }
    })
    .into_listener()
}

fn frame_node() -> Listener<FrameCanvasNode> {
    (|on: On<FrameCanvasNode>, mut views: Query<&mut CanvasView>| {
        if let Some(mut view) = views.get_entity_mut(on.entity()) {
            view.framing = Some(Framing::Node(on.signal().node));
        }
    })
    .into_listener()
}

fn frame_graph() -> Listener<FrameCanvasGraph> {
    (|on: On<FrameCanvasGraph>, mut views: Query<&mut CanvasView>| {
        if let Some(mut view) = views.get_entity_mut(on.entity()) {
            view.framing = Some(Framing::Graph);
        }
    })
    .into_listener()
}

fn setup_canvas(
    mut canvases: Query<(Entity, &mut UINode), Added<GraphCanvas>>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (canvas, mut node) in canvases.iter_mut() {
        node.min_width = UIValue::Px(0.0);
        node.min_height = UIValue::Px(0.0);

        let mut root = cmd.entity(canvas);
        let mut surface = root.spawn_child((
            UINode::default()
                .with_flex_grow(1.0)
                .with_align_self(AlignItems::Stretch)
                .clipped(),
            Interactable,
            press_surface(canvas),
            drag_surface(canvas),
            release_surface(canvas),
            click_surface(canvas),
            double_click_surface(canvas),
        ));
        let grid = surface
            .spawn_child((
                UINode::default()
                    .with_position(Position::Absolute)
                    .with_inset(UIInset {
                        left: UIValue::Px(0.0),
                        top: UIValue::Px(0.0),
                        right: UIValue::Px(0.0),
                        bottom: UIValue::Px(0.0),
                    }),
                UIMaterial::grid(
                    faded(theme.border, GRID_MINOR_ALPHA),
                    CanvasView::default().grid(&theme),
                ),
            ))
            .entity();
        let mut content = surface.spawn_child(at_box(UIBox::default()));
        let items = content.spawn_child(at_box(UIBox::default())).entity();
        let preview = content
            .spawn_child((
                UINode::default()
                    .with_position(Position::Absolute)
                    .with_visible(false),
                UIMaterial::curve(
                    theme.accent,
                    LinkRoute::between(Vec2::ZERO, Vec2::ZERO)
                        .curve
                        .with_width(LINK_WIDTH),
                ),
            ))
            .entity();
        let content = content.entity();
        let surface = surface.entity();
        root.insert((
            CanvasParts {
                surface,
                grid,
                content,
                items,
                preview,
            },
            CanvasView::default(),
            CanvasBuilt::default(),
            frame_node(),
            frame_graph(),
        ));
    }
}

impl BuiltNode {
    fn build_node(
        items: &mut concerto_ecs::command::EntityCommandQueue<'_>,
        node: &CanvasNode,
        placed: &NodeBox,
        selected: bool,
        look: CanvasLook<'_>,
    ) -> Self {
        let CanvasLook { theme, zoom, .. } = look;
        let readouts = zoom >= READOUT_ZOOM;
        let mut material = UIMaterial::with_border(
            theme.surface_raised,
            node.node_border(selected, theme),
            node.node_border_width(selected),
        );
        material.corner_radius = theme.radius_sm;
        if node.opens {
            let mut outline =
                UIMaterial::with_border(theme.surface_raised, theme.border, BORDER_WIDTH);
            outline.corner_radius = theme.radius_sm;
            let behind = UIBox {
                min: placed.rect.min + Vec2::splat(OPENS_OFFSET * zoom),
                size: placed.rect.size,
            };
            items.add_child((at_box(behind), outline));
        }
        let mut frame = items.spawn_child((
            at_box(placed.rect).with_flex_direction(FlexDirection::Column),
            material,
        ));
        let title_size = theme.font_size_md * zoom;
        let small_size = theme.font_size_sm * zoom;
        let line = theme.line_height(title_size);
        let small_line = theme.line_height(small_size);
        let inset = TEXT_INSET * zoom;
        let inner = (theme.graph_node_width - 2.0 * TEXT_INSET) * zoom;
        let badge_width = if readouts { BADGE_WIDTH * zoom } else { 0.0 };
        let mut header = frame.spawn_child(
            UINode::default()
                .with_flex_direction(FlexDirection::Row)
                .with_align_items(AlignItems::Center)
                .with_height(UIValue::Px(HEADER_HEIGHT * zoom))
                .with_flex_shrink(0.0)
                .with_padding(UIRect::axes(0.0, inset)),
        );
        header.add_child(
            theme
                .label(node.title.clone())
                .font_size(title_size)
                .single_line()
                .size(UIValue::Px(inner - badge_width), UIValue::Px(line))
                .fixed()
                .clipped(),
        );
        let badge = readouts.then(|| {
            header
                .spawn_child((
                    theme
                        .label(node.badge.clone().unwrap_or_default())
                        .font_size(small_size)
                        .muted()
                        .mono()
                        .single_line()
                        .size(UIValue::Px(badge_width), UIValue::Px(small_line))
                        .fixed()
                        .clipped(),
                    CanvasReadout,
                ))
                .entity()
        });
        let row = |text: &str, height: f32| {
            let height = height * zoom;
            theme
                .label(text)
                .font_size(small_size)
                .muted()
                .single_line()
                .size(UIValue::Px(inner), UIValue::Px(height))
                .fixed()
                .clipped()
                .margin(UIRect::axes(0.0, inset))
                .padding(UIRect {
                    top: ((height - small_line) / 2.0).max(0.0),
                    ..Default::default()
                })
        };
        let subtitle = node.subtitle.as_ref().filter(|_| readouts).map(|subtitle| {
            frame
                .spawn_child((row(subtitle, SUBTITLE_HEIGHT), CanvasReadout))
                .entity()
        });
        let labelled = if readouts { placed.inputs.len() } else { 0 };
        for input in node.inputs.iter().take(labelled) {
            frame.add_child(row(input, PIN_ROW_HEIGHT));
        }
        let frame = frame.entity();
        let pin_size = PIN_SIZE * zoom;
        for pin in placed.inputs.iter().chain(&placed.output) {
            let mut pin_material = UIMaterial::flat(theme.text_muted);
            pin_material.corner_radius = pin_size / 2.0;
            items.add_child((at_box(square(*pin, pin_size)), pin_material));
        }
        BuiltNode {
            frame,
            badge,
            subtitle,
        }
    }
}

impl BuiltLink {
    fn build_link(
        items: &mut concerto_ecs::command::EntityCommandQueue<'_>,
        link: &CanvasLink,
        route: &LinkRoute,
        paint: LinkPaint,
        look: CanvasLook<'_>,
    ) -> Self {
        let CanvasLook { theme, zoom } = look;
        let curve = route.curve.with_width(LINK_WIDTH);
        let bounds = curve.bounds();
        let curve = items
            .spawn_child((
                at_box(bounds),
                UIMaterial::curve(paint.line, curve.offset(-bounds.min)),
            ))
            .entity();
        let label = link.label.as_ref().map(|label| {
            let size = theme.font_size_sm * zoom;
            let height = theme.line_height(size);
            let width = LABEL_WIDTH * zoom;
            let middle = route.curve.point_at(0.5);
            let above = UIBox {
                min: Vec2::new(
                    middle.x - width / 2.0,
                    middle.y - height - LABEL_OFFSET * zoom,
                ),
                size: Vec2::new(width, height),
            };
            let mut row = items.spawn_child(
                at_box(above)
                    .with_flex_direction(FlexDirection::Row)
                    .with_justify_content(AlignContent::Center),
            );
            row.spawn_child(
                theme
                    .label(label.clone())
                    .font_size(size)
                    .color(paint.label)
                    .no_wrap(),
            )
            .entity()
        });
        BuiltLink {
            link: route.link,
            curve,
            label,
        }
    }
}

fn repaint(
    canvas: &GraphCanvas,
    built: &CanvasBuilt,
    hovered: Option<CanvasNodeId>,
    materials: &mut Query<&mut UIMaterial>,
    texts: &mut Query<&mut UIText>,
    theme: &UITheme,
) {
    for (node, shown) in canvas.nodes.iter().zip(&built.nodes) {
        let selected = canvas.selection == Some(CanvasTarget::Node(node.id));
        if let Some(mut material) = materials.get_entity_mut(shown.frame) {
            let color = node.node_border(selected, theme).to_linear();
            let width = node.node_border_width(selected);
            if material.border_color != color || material.border_width != width {
                material.border_color = color;
                material.border_width = width;
            }
        }
        if let Some(mut text) = shown.badge.and_then(|entity| texts.get_entity_mut(entity)) {
            let badge = node.badge.as_deref().unwrap_or_default();
            if text.text != badge {
                text.text = badge.to_owned();
            }
        }
        let subtitle = shown
            .subtitle
            .and_then(|entity| texts.get_entity_mut(entity));
        if let (Some(mut text), Some(subtitle)) = (subtitle, &node.subtitle)
            && text.text != *subtitle
        {
            text.text = subtitle.clone();
        }
    }
    for shown in &built.links {
        if shown.link >= canvas.links.len() {
            continue;
        }
        let paint = canvas.link_paint(shown.link, hovered, theme);
        if let Some(mut material) = materials.get_entity_mut(shown.curve)
            && material.color != paint.line.to_linear()
        {
            material.color = paint.line.to_linear();
        }
        if let Some(mut text) = shown.label.and_then(|entity| texts.get_entity_mut(entity))
            && text.color != Some(paint.label)
        {
            text.color = Some(paint.label);
        }
    }
}

#[derive(Clone, Copy)]
struct CanvasLook<'a> {
    theme: &'a UITheme,
    zoom: f32,
}

fn sync_canvas(
    mut canvases: Query<(
        Ref<GraphCanvas>,
        &CanvasParts,
        &mut CanvasBuilt,
        &mut CanvasView,
    )>,
    layouts: Query<&UILayout>,
    mut nodes: Query<&mut UINode>,
    mut materials: Query<&mut UIMaterial>,
    mut texts: Query<&mut UIText>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (canvas, parts, mut built, mut view) in canvases.iter_mut() {
        let stale = match &built.shown {
            Some(shown) => canvas.is_changed() && !same_structure(shown, &canvas),
            None => true,
        };
        if stale {
            built.layout = layout::layout(
                &canvas.nodes,
                &canvas.links,
                canvas.mode,
                canvas.placement,
                theme.graph_node_width,
            );
        }
        let visible = layouts
            .get_entity(parts.surface)
            .map(|surface| surface.content_rect.size);
        let zoom = view.wanted_zoom(canvas.zooms, built.layout.size, visible);
        if view.zoom != zoom {
            view.zoom = zoom;
        }
        if stale || built.zoom != zoom {
            let look = CanvasLook {
                theme: &theme,
                zoom: zoom.scale(),
            };
            built.zoom = zoom;
            built.hovered = view.hovered;
            draw(&canvas, parts, &mut built, &mut nodes, look, &mut cmd);
        } else if (canvas.is_changed() && built.shown.as_ref() != Some(&*canvas))
            || built.hovered != view.hovered
        {
            built.hovered = view.hovered;
            repaint(
                &canvas,
                &built,
                view.hovered,
                &mut materials,
                &mut texts,
                &theme,
            );
            built.shown = Some(GraphCanvas::clone(&canvas));
        }
    }
}

fn draw(
    canvas: &GraphCanvas,
    parts: &CanvasParts,
    built: &mut CanvasBuilt,
    nodes: &mut Query<&mut UINode>,
    look: CanvasLook<'_>,
    cmd: &mut CommandQueue,
) {
    let placed = built.layout.zoomed(look.zoom);
    for entity in [parts.content, parts.items] {
        if let Some(mut node) = nodes.get_entity_mut(entity) {
            let width = UIValue::Px(placed.size.x);
            let height = UIValue::Px(placed.size.y);
            if node.width != width || node.height != height {
                node.width = width;
                node.height = height;
            }
        }
    }
    let mut items = cmd.entity(parts.items).despawn_children();
    built.links = placed
        .links
        .iter()
        .map(|route| {
            let paint = canvas.link_paint(route.link, built.hovered, look.theme);
            BuiltLink::build_link(&mut items, &canvas.links[route.link], route, paint, look)
        })
        .collect();
    built.nodes = canvas
        .nodes
        .iter()
        .zip(&placed.nodes)
        .map(|(node, node_box)| {
            let selected = canvas.selection == Some(CanvasTarget::Node(node.id));
            BuiltNode::build_node(&mut items, node, node_box, selected, look)
        })
        .collect();
    built.shown = Some(canvas.clone());
}

fn framed(offset: f32, min: f32, size: f32, view: f32) -> f32 {
    let near = FRAME_MARGIN.min(((view - size) / 2.0).max(0.0));
    if min + offset < near {
        near - min
    } else if min + size + offset > view - near {
        view - near - min - size
    } else {
        offset
    }
}

fn sync_canvas_view(
    mut canvases: Query<(&CanvasParts, &CanvasBuilt, &mut CanvasView)>,
    layouts: Query<&UILayout>,
    mut nodes: Query<&mut UINode>,
    mut materials: Query<&mut UIMaterial>,
    theme: Res<UITheme>,
) {
    for (parts, built, mut view) in canvases.iter_mut() {
        if let (Some(framing), Some(surface)) = (view.framing, layouts.get_entity(parts.surface))
            && built.shown.is_some()
        {
            let visible = surface.content_rect.size;
            let zoom = view.zoom.scale();
            let offset = match framing {
                Framing::Node(id) => built.layout.node(id).map_or(view.offset, |node| {
                    let min = node.rect.min * zoom;
                    let size = node.rect.size * zoom;
                    Vec2::new(
                        framed(view.offset.x, min.x, size.x, visible.x),
                        framed(view.offset.y, min.y, size.y, visible.y),
                    )
                }),
                Framing::Graph => ((visible - built.layout.size * zoom) / 2.0).max(Vec2::ZERO),
            };
            view.framing = None;
            if view.offset != offset {
                view.offset = offset;
            }
        }
        if let Some(mut content) = nodes.get_entity_mut(parts.content) {
            let inset = UIInset {
                left: UIValue::Px(view.offset.x),
                top: UIValue::Px(view.offset.y),
                ..Default::default()
            };
            if content.inset != inset {
                content.inset = inset;
            }
        }
        if let Some(mut material) = materials.get_entity_mut(parts.grid) {
            let shape = UIShape::Grid(view.grid(&theme));
            if material.shape != shape {
                material.shape = shape;
            }
        }
    }
}

fn scroll_canvas_on_wheel(
    mut events: EventReader<WindowEvent>,
    hovered: Res<HoveredNode>,
    input: Option<Res<Input>>,
    window: Option<Res<Window>>,
    mut canvases: Query<(&GraphCanvas, &CanvasParts, &mut CanvasView)>,
    layouts: Query<&UILayout>,
) {
    let mut delta = Vec2::ZERO;
    for event in events.read() {
        if let WindowEvent::MouseWheel { delta: wheel } = event {
            delta += match wheel {
                ScrollDelta::Lines(lines) => *lines * WHEEL_LINE,
                ScrollDelta::Pixels(pixels) => *pixels,
            };
        }
    }
    let Some(hovered) = **hovered else { return };
    if delta == Vec2::ZERO {
        return;
    }
    let Some((graph, _, mut view)) = canvases
        .iter_mut()
        .find(|(_, parts, _)| parts.surface == hovered)
    else {
        return;
    };
    let held = |key| {
        input
            .as_ref()
            .is_some_and(|input| input.is_held(PhysicalKey::Code(key)))
    };
    let pointer = window
        .zip(input.as_ref())
        .map(|(window, input)| window.logical_pointer_position(input))
        .zip(layouts.get_entity(hovered))
        .map(|(pointer, surface)| pointer - surface.content_rect.min);
    if let Some(pointer) = pointer
        && graph.zooms
        && (held(KeyCode::ControlLeft) || held(KeyCode::ControlRight))
    {
        view.zoom_about(delta.y, pointer);
    } else if held(KeyCode::ShiftLeft) || held(KeyCode::ShiftRight) {
        view.offset += Vec2::new(delta.y, delta.x);
    } else {
        view.offset += delta;
    }
}

fn track_canvas_hover(
    hovered: Res<HoveredNode>,
    input: Option<Res<Input>>,
    window: Option<Res<Window>>,
    mut canvases: Query<(&CanvasParts, &CanvasBuilt, &mut CanvasView)>,
    layouts: Query<&UILayout>,
) {
    let pointer = window
        .zip(input)
        .map(|(window, input)| window.logical_pointer_position(&input));
    for (parts, built, mut view) in canvases.iter_mut() {
        let surface = layouts
            .get_entity(parts.surface)
            .filter(|_| **hovered == Some(parts.surface));
        let node = pointer.zip(surface).and_then(|(pointer, surface)| {
            match built.pointed(pointer, surface, &view).part {
                CanvasPart::Node(node)
                | CanvasPart::Output(node)
                | CanvasPart::Input { node, .. } => Some(node),
                CanvasPart::Link(_) | CanvasPart::Empty => None,
            }
        });
        if view.hovered != node {
            view.hovered = node;
        }
    }
}

fn sync_canvas_context(
    hovered: Res<HoveredNode>,
    focus: Res<FocusedWidget>,
    canvases: Query<(Entity, &CanvasParts)>,
    blocked: Res<CanvasInputBlocked>,
    mut keyed: ResMut<KeyedCanvas>,
    mut actions: ResMut<ActionMap>,
) {
    let canvas_of = |surface: Option<Entity>| {
        canvases
            .iter()
            .find(|(_, parts)| Some(parts.surface) == surface)
            .map(|(canvas, _)| canvas)
    };
    let canvas = canvas_of(**hovered)
        .or_else(|| canvas_of(**focus))
        .filter(|_| !blocked.0);
    if keyed.0 != canvas {
        keyed.0 = canvas;
    }
    if canvas.is_some() {
        actions.push_context(CanvasContext);
    } else if actions.is_active(CanvasContext) {
        actions.pop_context(CanvasContext);
    }
}

fn canvas_shortcuts(
    mut fired: EventReader<ActionFired>,
    keyed: Res<KeyedCanvas>,
    canvases: Query<&GraphCanvas>,
    mut cmd: CommandQueue,
) {
    for action in fired.read() {
        let Some(canvas) = keyed.0 else {
            continue;
        };
        let Some(graph) = canvases.get_entity(canvas) else {
            continue;
        };
        let Some(target) = graph.selection else {
            continue;
        };
        if action.is(DeleteCanvasSelection) {
            if !graph.read_only {
                cmd.entity(canvas).trigger(CanvasDeleted { target });
            }
        } else if action.is(ActivateCanvasSelection)
            && let CanvasTarget::Node(node) = target
        {
            cmd.entity(canvas).trigger(CanvasActivated { node });
        }
    }
}

fn bind_canvas_keys(mut actions: ResMut<ActionMap>) {
    actions.bind(
        DeleteCanvasSelection,
        Shortcut::key(KeyCode::Delete),
        CanvasContext,
    );
    actions.bind(
        ActivateCanvasSelection,
        Shortcut::key(KeyCode::Enter),
        CanvasContext,
    );
}

/// Builds and keeps every [`GraphCanvas`] drawn.
///
/// It inserts the default [`CanvasInputBlocked`]; an owner that wants another inserts it after
/// registering it.
pub struct GraphCanvasPlugin;

impl Plugin for GraphCanvasPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(KeyedCanvas::default())
            .insert_resource(CanvasInputBlocked::default())
            .add_system(Startup, bind_canvas_keys)
            .add_system(Update, canvas_shortcuts)
            .add_system(LateUpdate, scroll_canvas_on_wheel.in_set(UiSet::Widgets))
            .add_system(LateUpdate, track_canvas_hover.in_set(UiSet::Widgets))
            .add_system(LateUpdate, setup_canvas.in_set(UiSet::Setup))
            .add_system(
                LateUpdate,
                (sync_canvas, sync_canvas_view)
                    .chain()
                    .in_set(UiSet::Project),
            )
            .add_system(LateUpdate, sync_canvas_context.in_set(CanvasSet::Context));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use concerto_ecs::{
        IntoSystem, System, World,
        entity::hierarchy::{ChildOf, Children},
        events::event_channel::EventChannel,
        system::BoxedSystem,
    };

    const ORIGIN: Vec2 = Vec2::new(100.0, 50.0);
    const VIEW: Vec2 = Vec2::new(600.0, 400.0);
    const CLIP_A: CanvasNodeId = CanvasNodeId(1);
    const CLIP_B: CanvasNodeId = CanvasNodeId(2);
    const BLEND: CanvasNodeId = CanvasNodeId(3);
    const IDLE: CanvasNodeId = CanvasNodeId(1);
    const WALK: CanvasNodeId = CanvasNodeId(2);

    #[derive(Resource, Default)]
    struct Heard {
        selected: Vec<Option<CanvasTarget>>,
        activated: Vec<CanvasNodeId>,
        connected: Vec<CanvasConnected>,
        dropped: Vec<CanvasLinkDropped>,
        deleted: Vec<CanvasTarget>,
        menus: Vec<CanvasMenuRequested>,
    }

    fn flow() -> GraphCanvas {
        GraphCanvas::new(CanvasMode::Flow)
            .with_node(CanvasNode::new(CLIP_A, "Walk").with_output())
            .with_node(CanvasNode::new(CLIP_B, "Run").with_output())
            .with_node(
                CanvasNode::new(BLEND, "Blend")
                    .with_input("a")
                    .with_input("b")
                    .with_output(),
            )
            .with_link(CanvasLink::new(CLIP_A, BLEND).with_slot(0))
    }

    fn diagram() -> GraphCanvas {
        GraphCanvas::new(CanvasMode::Diagram)
            .with_node(CanvasNode::new(IDLE, "Idle"))
            .with_node(CanvasNode::new(WALK, "Walk"))
            .with_link(CanvasLink::new(IDLE, WALK))
    }

    struct Fixture {
        world: World,
        setup: BoxedSystem,
        sync: BoxedSystem,
        view: BoxedSystem,
        wheel: BoxedSystem,
        hover: BoxedSystem,
        context: BoxedSystem,
        shortcuts: BoxedSystem,
        canvas: Entity,
    }

    impl Fixture {
        fn new(graph: GraphCanvas) -> Self {
            let mut world = World::new();
            world.register_component::<ChildOf>();
            world.register_component::<Children>();
            world.insert_resource(UITheme::default());
            world.insert_resource(Heard::default());
            world.insert_resource(HoveredNode::default());
            world.insert_resource(FocusedWidget::default());
            world.insert_resource(KeyedCanvas::default());
            world.insert_resource(CanvasInputBlocked::default());
            world.insert_resource(ActionMap::default());
            world.insert_resource(EventChannel::<ActionFired>::default());
            world.insert_resource(EventChannel::<WindowEvent>::default());
            world.insert_resource(Window::new((800, 600), 1.0));
            let canvas = world.spawn((
                UINode::default(),
                graph,
                (|on: On<CanvasSelected>, mut heard: ResMut<Heard>| {
                    heard.selected.push(on.signal().target);
                })
                .into_listener(),
                (|on: On<CanvasActivated>, mut heard: ResMut<Heard>| {
                    heard.activated.push(on.signal().node);
                })
                .into_listener(),
                (|on: On<CanvasConnected>, mut heard: ResMut<Heard>| {
                    heard.connected.push(*on.signal());
                })
                .into_listener(),
                (|on: On<CanvasLinkDropped>, mut heard: ResMut<Heard>| {
                    heard.dropped.push(*on.signal());
                })
                .into_listener(),
                (|on: On<CanvasDeleted>, mut heard: ResMut<Heard>| {
                    heard.deleted.push(on.signal().target);
                })
                .into_listener(),
                (|on: On<CanvasMenuRequested>, mut heard: ResMut<Heard>| {
                    heard.menus.push(*on.signal());
                })
                .into_listener(),
            ));
            let mut bind = bind_canvas_keys.into_boxed_system();
            let mut setup = setup_canvas.into_boxed_system();
            let mut sync = sync_canvas.into_boxed_system();
            let mut view = sync_canvas_view.into_boxed_system();
            let mut wheel = scroll_canvas_on_wheel.into_boxed_system();
            let mut hover = track_canvas_hover.into_boxed_system();
            let mut context = sync_canvas_context.into_boxed_system();
            let mut shortcuts = canvas_shortcuts.into_boxed_system();
            bind.initialize(&mut world);
            setup.initialize(&mut world);
            sync.initialize(&mut world);
            view.initialize(&mut world);
            wheel.initialize(&mut world);
            hover.initialize(&mut world);
            context.initialize(&mut world);
            shortcuts.initialize(&mut world);
            bind.run_and_apply((), &mut world);
            let mut fixture = Self {
                world,
                setup,
                sync,
                view,
                wheel,
                hover,
                context,
                shortcuts,
                canvas,
            };
            fixture.frame();
            fixture.resize(VIEW);
            fixture
        }

        fn resize(&mut self, size: Vec2) {
            let rect = UIBox { min: ORIGIN, size };
            let surface = self.parts().surface;
            self.world.insert(
                UILayout {
                    rect,
                    content_rect: rect,
                    clip_rect: rect,
                    paint_order: 0,
                },
                surface,
            );
        }

        fn wheel(&mut self, delta: ScrollDelta, shift: bool) {
            let mut input = Input::new();
            input.update_key_input(PhysicalKey::Code(KeyCode::ShiftLeft), shift);
            self.turn_wheel(delta, input);
        }

        fn ctrl_wheel(&mut self, lines: f32, pointer: Vec2) {
            let mut input = Input::new();
            input.update_key_input(PhysicalKey::Code(KeyCode::ControlLeft), true);
            input.update_mouse_position(pointer.x as f64, pointer.y as f64);
            self.turn_wheel(ScrollDelta::Lines(Vec2::new(0.0, lines)), input);
        }

        fn turn_wheel(&mut self, delta: ScrollDelta, input: Input) {
            let surface = self.parts().surface;
            **self.world.get_resource_mut::<HoveredNode>().unwrap() = Some(surface);
            self.world.insert_resource(input);
            self.world
                .get_resource_mut::<EventChannel<WindowEvent>>()
                .unwrap()
                .push_event(WindowEvent::MouseWheel { delta });
            self.frame();
        }

        fn frame(&mut self) {
            self.wheel.run_and_apply((), &mut self.world);
            self.hover.run_and_apply((), &mut self.world);
            self.shortcuts.run_and_apply((), &mut self.world);
            self.setup.run_and_apply((), &mut self.world);
            self.sync.run_and_apply((), &mut self.world);
            self.view.run_and_apply((), &mut self.world);
            self.context.run_and_apply((), &mut self.world);
        }

        fn parts(&self) -> &CanvasParts {
            self.world
                .get_component_for_entity::<CanvasParts>(self.canvas)
                .unwrap()
        }

        fn placed(&self) -> CanvasLayout {
            self.world
                .get_component_for_entity::<CanvasBuilt>(self.canvas)
                .unwrap()
                .layout
                .clone()
        }

        fn offset(&self) -> Vec2 {
            self.world
                .get_component_for_entity::<CanvasView>(self.canvas)
                .unwrap()
                .offset
        }

        fn grid(&self) -> UIGrid {
            match self
                .world
                .get_component_for_entity::<UIMaterial>(self.parts().grid)
                .unwrap()
                .shape
            {
                UIShape::Grid(grid) => grid,
                shape => panic!("the canvas's grid draws {shape:?}"),
            }
        }

        fn zoom(&self) -> f32 {
            self.world
                .get_component_for_entity::<CanvasView>(self.canvas)
                .unwrap()
                .zoom
                .scale()
        }

        fn built(&self) -> &CanvasBuilt {
            self.world
                .get_component_for_entity::<CanvasBuilt>(self.canvas)
                .unwrap()
        }

        fn on_screen(&self, point: Vec2) -> Vec2 {
            ORIGIN + self.offset() + point * self.zoom()
        }

        fn press(&mut self, point: Vec2) {
            let position = self.on_screen(point);
            let surface = self.parts().surface;
            self.world.trigger_on(
                surface,
                UIPointerDown {
                    position,
                    button: MouseButton::Left,
                },
            );
        }

        fn drag(&mut self, point: Vec2, delta: Vec2, button: MouseButton) {
            let position = self.on_screen(point);
            let surface = self.parts().surface;
            self.world.trigger_on(
                surface,
                UIDrag {
                    position,
                    delta,
                    button,
                },
            );
        }

        fn release(&mut self, point: Vec2) {
            let position = self.on_screen(point);
            let surface = self.parts().surface;
            self.world.trigger_on(
                surface,
                UIPointerUp {
                    position,
                    button: MouseButton::Left,
                },
            );
        }

        fn click(&mut self, point: Vec2, button: MouseButton) {
            let position = self.on_screen(point);
            let surface = self.parts().surface;
            self.world.trigger_on(surface, UIClick { position, button });
        }

        fn double_click(&mut self, point: Vec2) {
            let position = self.on_screen(point);
            let surface = self.parts().surface;
            self.world.trigger_on(
                surface,
                UIDoubleClick {
                    position,
                    button: MouseButton::Left,
                },
            );
        }

        fn heard(&self) -> &Heard {
            self.world.get_resource::<Heard>().unwrap()
        }

        fn delete_means(&self) -> bool {
            self.world
                .get_resource::<ActionMap>()
                .unwrap()
                .resolve(Shortcut::key(KeyCode::Delete))
                .is_some()
        }
    }

    fn centre(rect: UIBox) -> Vec2 {
        rect.min + rect.size / 2.0
    }

    struct Spot {
        name: &'static str,
        at: Vec2,
        on: CanvasPart,
    }

    #[test]
    fn the_pointer_finds_nodes_pins_links_and_empty_space() {
        let mut f = Fixture::new(flow());
        let placed = f.placed();
        let blend = placed.node(BLEND).unwrap().clone();
        let clip = placed.node(CLIP_A).unwrap().clone();
        let curve = placed.links[0].curve;
        let across = (curve.point_at(0.51) - curve.point_at(0.49))
            .normalize()
            .perp();
        let on_link = curve.point_at(0.5) + across * (layout::LINK_REACH - 1.0);
        let spots = [
            Spot {
                name: "a node",
                at: centre(blend.rect),
                on: CanvasPart::Node(BLEND),
            },
            Spot {
                name: "an input pin",
                at: blend.inputs[1] + Vec2::new(layout::PIN_REACH - 1.0, 0.0),
                on: CanvasPart::Input {
                    node: BLEND,
                    slot: 1,
                },
            },
            Spot {
                name: "an output pin",
                at: clip.output.unwrap() - Vec2::new(layout::PIN_REACH - 1.0, 0.0),
                on: CanvasPart::Output(CLIP_A),
            },
            Spot {
                name: "a link",
                at: on_link,
                on: CanvasPart::Link(0),
            },
            Spot {
                name: "beside a link",
                at: on_link + across * 2.0,
                on: CanvasPart::Empty,
            },
            Spot {
                name: "empty space",
                at: Vec2::new(2.0, 2.0),
                on: CanvasPart::Empty,
            },
        ];
        for spot in &spots {
            f.click(spot.at, MouseButton::Right);
            let menu = *f.heard().menus.last().unwrap();
            assert_eq!(menu.on, spot.on, "{}", spot.name);
            assert_eq!(menu.at, ORIGIN + spot.at, "{}", spot.name);
        }
        assert!(f.heard().selected.is_empty());

        f.press(centre(blend.rect));
        f.press(on_link);
        f.press(blend.inputs[1]);
        f.click(Vec2::new(2.0, 2.0), MouseButton::Left);
        f.click(centre(blend.rect), MouseButton::Left);
        assert_eq!(
            f.heard().selected,
            [
                Some(CanvasTarget::Node(BLEND)),
                Some(CanvasTarget::Link(0)),
                None
            ]
        );

        f.double_click(on_link);
        f.double_click(centre(clip.rect));
        assert_eq!(f.heard().activated, [CLIP_A]);
    }

    struct Gesture {
        press: Vec2,
        release: Vec2,
    }

    struct ConnectCase {
        canvas: GraphCanvas,
        connect: Gesture,
        misses: Vec<Gesture>,
        connected: CanvasConnected,
        dropped: Vec<CanvasLinkDropped>,
    }

    struct ReadOnlyCase {
        canvas: GraphCanvas,
        connect: Gesture,
        node: CanvasNodeId,
    }

    #[test]
    fn a_drag_connects_what_it_starts_on_to_what_it_ends_on_in_either_mode() {
        let flow_placed = Fixture::new(flow()).placed();
        let output = flow_placed.node(CLIP_B).unwrap().output.unwrap();
        let input = flow_placed.node(BLEND).unwrap().inputs[1];
        let diagram_placed = Fixture::new(diagram()).placed();
        let idle = centre(diagram_placed.node(IDLE).unwrap().rect);
        let walk = centre(diagram_placed.node(WALK).unwrap().rect);
        let empty = Vec2::new(2.0, 2.0);
        let cases = [
            ConnectCase {
                canvas: flow(),
                connect: Gesture {
                    press: output,
                    release: input,
                },
                misses: vec![
                    Gesture {
                        press: output,
                        release: empty,
                    },
                    Gesture {
                        press: output,
                        release: centre(flow_placed.node(BLEND).unwrap().rect),
                    },
                    Gesture {
                        press: centre(flow_placed.node(CLIP_B).unwrap().rect),
                        release: input,
                    },
                ],
                connected: CanvasConnected {
                    from: CLIP_B,
                    to: BLEND,
                    slot: Some(1),
                },
                dropped: vec![CanvasLinkDropped {
                    from: CLIP_B,
                    at: ORIGIN + empty,
                }],
            },
            ConnectCase {
                canvas: diagram(),
                connect: Gesture {
                    press: walk,
                    release: idle,
                },
                misses: vec![Gesture {
                    press: walk,
                    release: walk + Vec2::new(6.0, 0.0),
                }],
                connected: CanvasConnected {
                    from: WALK,
                    to: IDLE,
                    slot: None,
                },
                dropped: Vec::new(),
            },
        ];

        for (row, case) in cases.into_iter().enumerate() {
            let mut f = Fixture::new(case.canvas);
            let Gesture { press, release } = case.connect;

            f.press(press);
            f.drag(release, release - press, MouseButton::Left);
            assert!(f.heard().connected.is_empty(), "row {row}");
            f.release(release);
            for miss in case.misses {
                f.press(miss.press);
                f.release(miss.release);
            }

            assert_eq!(f.heard().connected, [case.connected], "row {row}");
            assert_eq!(f.heard().dropped, case.dropped, "row {row}");
        }
    }

    #[test]
    fn a_read_only_canvas_selects_activates_and_asks_for_menus_and_sends_no_edit() {
        let openable = |mut canvas: GraphCanvas| {
            canvas.nodes = canvas
                .nodes
                .into_iter()
                .map(CanvasNode::with_opens)
                .collect();
            canvas.with_read_only()
        };
        let flow_placed = Fixture::new(flow()).placed();
        let diagram_placed = Fixture::new(diagram()).placed();
        let cases = [
            ReadOnlyCase {
                canvas: openable(flow()),
                connect: Gesture {
                    press: flow_placed.node(CLIP_B).unwrap().output.unwrap(),
                    release: flow_placed.node(BLEND).unwrap().inputs[1],
                },
                node: CLIP_B,
            },
            ReadOnlyCase {
                canvas: openable(diagram()),
                connect: Gesture {
                    press: centre(diagram_placed.node(WALK).unwrap().rect),
                    release: centre(diagram_placed.node(IDLE).unwrap().rect),
                },
                node: WALK,
            },
        ];
        let empty = Vec2::new(2.0, 2.0);

        for (row, case) in cases.into_iter().enumerate() {
            let mut f = Fixture::new(case.canvas);
            let placed = f.placed();
            let Gesture { press, release } = case.connect;
            let node = centre(placed.node(case.node).unwrap().rect);
            let surface = f.parts().surface;

            f.press(press);
            f.drag(release, release - press, MouseButton::Left);
            let preview = f.parts().preview;
            let line = f.world.get_component_for_entity::<UINode>(preview).unwrap();
            assert!(!line.visible, "row {row}");
            f.release(release);
            f.press(press);
            f.release(empty);
            assert!(f.heard().connected.is_empty(), "row {row}");
            assert!(f.heard().dropped.is_empty(), "row {row}");

            f.press(node);
            assert_eq!(
                f.heard().selected.last(),
                Some(&Some(CanvasTarget::Node(case.node))),
                "row {row}"
            );
            f.click(empty, MouseButton::Left);
            assert_eq!(f.heard().selected.last(), Some(&None), "row {row}");
            f.click(node, MouseButton::Right);
            assert_eq!(
                f.heard().menus.last().map(|menu| menu.on),
                Some(CanvasPart::Node(case.node)),
                "row {row}"
            );
            f.double_click(node);
            assert_eq!(f.heard().activated, [case.node], "row {row}");

            f.world
                .get_component_for_entity_mut::<GraphCanvas>(f.canvas)
                .unwrap()
                .selection = Some(CanvasTarget::Node(case.node));
            **f.world.get_resource_mut::<HoveredNode>().unwrap() = Some(surface);
            f.frame();
            let keys = f
                .world
                .get_resource_mut::<EventChannel<ActionFired>>()
                .unwrap();
            keys.push_event(ActionFired::new(DeleteCanvasSelection));
            keys.push_event(ActionFired::new(ActivateCanvasSelection));
            f.frame();
            assert!(f.heard().deleted.is_empty(), "row {row}");
            assert_eq!(f.heard().activated, [case.node, case.node], "row {row}");
        }
    }

    #[test]
    fn a_manual_canvas_draws_a_node_at_its_position_and_the_rest_where_the_layout_puts_them() {
        let auto = Fixture::new(diagram()).placed();
        let at = Vec2::new(40.0, 300.0);
        let mut positioned = diagram();
        positioned.nodes[1] = positioned.nodes[1].clone().with_position(at);
        assert_eq!(Fixture::new(positioned.clone()).placed(), auto);

        let mut f = Fixture::new(positioned.with_placement(CanvasPlacement::Manual));
        let placed = f.placed();
        let walk = placed.node(WALK).unwrap().rect;
        assert_eq!(walk.min, at);
        assert_eq!(placed.node(IDLE), auto.node(IDLE));
        assert!(placed.size.cmpge(walk.max()).all());
        f.press(centre(walk));
        assert_eq!(f.heard().selected, [Some(CanvasTarget::Node(WALK))]);

        let moved = Vec2::new(520.0, 80.0);
        f.world
            .get_component_for_entity_mut::<GraphCanvas>(f.canvas)
            .unwrap()
            .nodes[1]
            .position = Some(moved);
        f.frame();
        let placed = f.placed();
        let walk = placed.node(WALK).unwrap().rect;
        assert_eq!(walk.min, moved);
        assert_eq!(placed.links[0].curve.to.x, walk.min.x);
        f.press(centre(walk));
        assert_eq!(f.heard().selected.len(), 2);

        let run = CanvasNodeId(3);
        let mut f = Fixture::new(
            diagram()
                .with_node(CanvasNode::new(run, "Run"))
                .with_link(CanvasLink::new(WALK, run)),
        );
        let alpha = |f: &Fixture, link: usize| {
            f.world
                .get_component_for_entity::<UIMaterial>(f.built().links[link].curve)
                .unwrap()
                .color
                .a
        };
        let plain = alpha(&f, 0);
        assert_eq!(alpha(&f, 1), plain);
        f.world
            .get_component_for_entity_mut::<GraphCanvas>(f.canvas)
            .unwrap()
            .selection = Some(CanvasTarget::Node(IDLE));
        f.frame();
        assert!(
            alpha(&f, 1) < alpha(&f, 0),
            "a link away from the selection is dimmed"
        );
        let pointer = f.on_screen(centre(f.placed().node(run).unwrap().rect));
        let mut input = Input::new();
        input.update_mouse_position(pointer.x as f64, pointer.y as f64);
        f.world.insert_resource(input);
        let surface = f.parts().surface;
        **f.world.get_resource_mut::<HoveredNode>().unwrap() = Some(surface);
        f.frame();
        assert_eq!(
            alpha(&f, 1),
            alpha(&f, 0),
            "the hovered node's links are not dimmed"
        );
        f.world
            .get_component_for_entity_mut::<GraphCanvas>(f.canvas)
            .unwrap()
            .selection = None;
        **f.world.get_resource_mut::<HoveredNode>().unwrap() = None;
        f.frame();
        assert_eq!([alpha(&f, 0), alpha(&f, 1)], [plain; 2]);
    }

    #[test]
    fn a_middle_drag_or_the_wheel_pans_the_content_and_framing_brings_it_back() {
        let mut f = Fixture::new(flow());
        let blend = f.placed().node(BLEND).unwrap().clone();
        let size = f.placed().size;
        let pan = Vec2::new(-900.0, 40.0);

        f.drag(Vec2::ZERO, Vec2::ZERO, MouseButton::Middle);
        f.drag(Vec2::ZERO, pan, MouseButton::Left);
        assert_eq!(f.offset(), Vec2::ZERO);
        f.drag(Vec2::ZERO, pan, MouseButton::Middle);
        f.frame();

        assert_eq!(f.offset(), pan);
        assert_eq!(f.grid().origin, pan);
        assert_eq!(f.grid().spacing, GRID_SPACING);
        f.click(centre(blend.rect), MouseButton::Right);
        let menu = *f.heard().menus.last().unwrap();
        assert_eq!(menu.on, CanvasPart::Node(BLEND));
        assert_eq!(menu.at, ORIGIN + pan + centre(blend.rect));

        f.world
            .trigger_on(f.canvas, FrameCanvasNode { node: BLEND });
        f.frame();

        let min = f.offset() + blend.rect.min;
        let max = min + blend.rect.size;
        assert!(min.x >= 0.0 && min.y >= 0.0, "{min}");
        assert!(max.x <= VIEW.x && max.y <= VIEW.y, "{max}");

        let before = f.offset();
        f.wheel(ScrollDelta::Lines(Vec2::new(0.0, -2.0)), false);
        assert_eq!(f.offset(), before + Vec2::new(0.0, -2.0 * WHEEL_LINE));
        f.wheel(ScrollDelta::Pixels(Vec2::new(0.0, 30.0)), true);
        assert_eq!(f.offset(), before + Vec2::new(30.0, -2.0 * WHEEL_LINE));

        f.world.trigger_on(f.canvas, FrameCanvasGraph);
        f.frame();
        assert!(size.x < VIEW.x && size.y < VIEW.y, "{size}");
        assert_eq!(f.offset(), (VIEW - size) / 2.0);

        let narrow = Vec2::new(size.x / 2.0, VIEW.y);
        f.resize(narrow);
        f.world.trigger_on(f.canvas, FrameCanvasGraph);
        f.frame();
        assert_eq!(f.offset(), Vec2::new(0.0, (narrow.y - size.y) / 2.0));
    }

    #[test]
    fn ctrl_wheel_steps_the_zoom_of_a_canvas_that_opts_in_and_pans_any_other() {
        let mut f = Fixture::new(flow().with_zoom());
        let unzoomed = f.placed();
        let blend = unzoomed.node(BLEND).unwrap().clone();
        let clip = unzoomed.node(CLIP_A).unwrap().clone();
        let size = unzoomed.size;
        let pointer = ORIGIN + centre(blend.rect);

        f.ctrl_wheel(-1.0, pointer);
        assert_eq!(f.zoom(), 0.75);
        f.ctrl_wheel(-1.0, pointer);
        assert_eq!(f.zoom(), 0.5);
        assert_eq!(f.grid().spacing, GRID_SPACING * 0.5);
        assert_eq!(f.grid().origin, f.offset());
        assert_eq!(f.placed(), unzoomed);
        assert!(f.on_screen(centre(blend.rect)).distance(pointer) < 0.01);
        let frame = f.built().nodes[2].frame;
        let frame = f.world.get_component_for_entity::<UINode>(frame).unwrap();
        assert_eq!(frame.width, UIValue::Px(blend.rect.size.x * 0.5));
        assert_eq!(frame.height, UIValue::Px(blend.rect.size.y * 0.5));
        assert!(f.built().nodes.iter().all(|node| node.badge.is_some()));

        let spots = [
            Spot {
                name: "a node",
                at: blend.rect.max() - Vec2::splat(2.0),
                on: CanvasPart::Node(BLEND),
            },
            Spot {
                name: "an input pin",
                at: blend.inputs[1] + Vec2::new(layout::PIN_REACH - 1.0, 0.0),
                on: CanvasPart::Input {
                    node: BLEND,
                    slot: 1,
                },
            },
            Spot {
                name: "an output pin",
                at: clip.output.unwrap(),
                on: CanvasPart::Output(CLIP_A),
            },
            Spot {
                name: "empty space",
                at: blend.rect.max() + Vec2::splat(2.0),
                on: CanvasPart::Empty,
            },
        ];
        for spot in &spots {
            f.click(spot.at, MouseButton::Right);
            let menu = *f.heard().menus.last().unwrap();
            assert_eq!(menu.on, spot.on, "{}", spot.name);
        }
        f.press(centre(clip.rect));
        assert_eq!(f.heard().selected, [Some(CanvasTarget::Node(CLIP_A))]);
        f.double_click(centre(clip.rect));
        assert_eq!(f.heard().activated, [CLIP_A]);

        f.ctrl_wheel(-1.0, pointer);
        f.ctrl_wheel(-1.0, pointer);
        assert_eq!(f.zoom(), 0.25);
        assert!(f.built().nodes.iter().all(|node| node.badge.is_none()));
        f.world
            .get_component_for_entity_mut::<GraphCanvas>(f.canvas)
            .unwrap()
            .nodes[0]
            .badge = Some("0.5".to_owned());
        f.frame();
        f.ctrl_wheel(5.0, pointer);
        f.ctrl_wheel(1.0, pointer);
        assert_eq!(f.zoom(), 2.0);

        f.world.trigger_on(f.canvas, FrameCanvasGraph);
        f.frame();
        assert_eq!(f.zoom(), 1.0);
        assert_eq!(f.offset(), (VIEW - size) / 2.0);
        let narrow = Vec2::new(size.x * 0.6, VIEW.y);
        f.resize(narrow);
        f.world.trigger_on(f.canvas, FrameCanvasGraph);
        f.frame();
        assert_eq!(f.zoom(), 0.5);
        assert_eq!(f.offset(), (narrow - size * 0.5) / 2.0);
        f.resize(size * 0.1);
        f.world.trigger_on(f.canvas, FrameCanvasGraph);
        f.frame();
        assert_eq!(f.zoom(), 0.25);
        assert_eq!(f.offset(), Vec2::ZERO);

        let mut fixed = Fixture::new(flow());
        fixed.ctrl_wheel(-1.0, pointer);
        assert_eq!(fixed.zoom(), 1.0);
        assert_eq!(fixed.offset(), Vec2::new(0.0, -WHEEL_LINE));
        fixed.resize(size * 0.1);
        fixed.world.trigger_on(fixed.canvas, FrameCanvasGraph);
        fixed.frame();
        assert_eq!(fixed.zoom(), 1.0);
        assert_eq!(fixed.offset(), Vec2::ZERO);
    }

    #[test]
    fn delete_reaches_the_selection_of_the_canvas_under_the_pointer_or_with_focus() {
        let mut f = Fixture::new(flow());
        let surface = f.parts().surface;
        let fire = |f: &mut Fixture| {
            f.world
                .get_resource_mut::<EventChannel<ActionFired>>()
                .unwrap()
                .push_event(ActionFired::new(DeleteCanvasSelection));
            f.frame();
        };
        assert!(!f.delete_means());

        **f.world.get_resource_mut::<HoveredNode>().unwrap() = Some(surface);
        f.frame();
        assert!(f.delete_means());
        fire(&mut f);
        assert!(f.heard().deleted.is_empty());

        f.world.insert_resource(CanvasInputBlocked(true));
        f.frame();
        assert!(!f.delete_means());
        f.world.insert_resource(CanvasInputBlocked(false));
        f.frame();
        assert!(f.delete_means());

        f.world
            .get_component_for_entity_mut::<GraphCanvas>(f.canvas)
            .unwrap()
            .selection = Some(CanvasTarget::Link(0));
        **f.world.get_resource_mut::<HoveredNode>().unwrap() = None;
        **f.world.get_resource_mut::<FocusedWidget>().unwrap() = Some(surface);
        f.frame();
        fire(&mut f);
        assert_eq!(f.heard().deleted, [CanvasTarget::Link(0)]);

        **f.world.get_resource_mut::<FocusedWidget>().unwrap() = None;
        f.frame();
        assert!(!f.delete_means());
    }
}
