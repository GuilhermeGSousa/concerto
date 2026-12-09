//! Where a canvas puts its nodes and how its links run, in content space: [`CanvasLayout`] and the
//! boxes and routes it holds.
use std::collections::{HashMap, VecDeque};

use crate::{material::UICurve, node::UIBox};
use glam::Vec2;

use super::{CanvasLink, CanvasMode, CanvasNode, CanvasNodeId, CanvasPart, CanvasPlacement};

/// Height of a node's title row.
pub const HEADER_HEIGHT: f32 = 24.0;
/// Height of a node's subtitle row, when it has one.
pub const SUBTITLE_HEIGHT: f32 = 18.0;
/// Height of each input pin's row in `Flow`.
pub const PIN_ROW_HEIGHT: f32 = 20.0;
/// Space under a node's last row.
pub const NODE_PADDING: f32 = 4.0;
/// Space between two columns of nodes in `Flow`, which links cross.
pub const COLUMN_GAP: f32 = 72.0;
/// Space between two columns of nodes in `Diagram`, wide enough for a link's label.
pub const DIAGRAM_COLUMN_GAP: f32 = 200.0;
/// Space between two nodes stacked in a column.
pub const ROW_GAP: f32 = 16.0;
/// Space between the content's edge and its outermost nodes.
pub const MARGIN: f32 = 24.0;
/// How far from a pin's centre a pointer still hits it.
pub const PIN_REACH: f32 = 7.0;
/// How far from a link's line a pointer still hits it.
pub const LINK_REACH: f32 = 4.0;

const MIN_REACH: f32 = 40.0;
const MAX_REACH: f32 = 160.0;
const BACKWARD_REACH: f32 = 80.0;
const BESIDE_REACH: f32 = 60.0;
const ARROW_LENGTH: f32 = 10.0;

/// A node's box and the centres of its pins, in content space.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeBox {
    /// The node the box is for.
    pub id: CanvasNodeId,
    /// The box's position and size.
    pub rect: UIBox,
    /// The centre of each input pin, in the node's order.
    pub inputs: Vec<Vec2>,
    /// The centre of the output pin, if the node has one.
    pub output: Option<Vec2>,
}

/// A link's path: a curve out of its first node and into its second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkRoute {
    /// The link's index in the canvas's `links`.
    pub link: usize,
    /// The curve, from where the link leaves its first node to where it reaches its second, with
    /// an arrowhead in `Diagram` and none in `Flow`.
    pub curve: UICurve,
}

impl LinkRoute {
    /// A route from `start` to `end` that leaves rightward and arrives from the left, as the
    /// connect drag draws.
    pub fn between(start: Vec2, end: Vec2) -> Self {
        Self {
            link: 0,
            curve: Course::Forward.curve(start, end),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Course {
    Forward,
    Backward,
    Beside,
}

impl Course {
    fn of(from: UIBox, to: UIBox) -> Self {
        if from.max().x <= to.min.x {
            Self::Forward
        } else if to.max().x <= from.min.x {
            Self::Backward
        } else {
            Self::Beside
        }
    }

    fn leaves(self) -> Side {
        match self {
            Self::Backward => Side::Left,
            Self::Forward | Self::Beside => Side::Right,
        }
    }

    fn enters(self) -> Side {
        match self {
            Self::Forward => Side::Left,
            Self::Backward | Self::Beside => Side::Right,
        }
    }

    fn curve(self, start: Vec2, end: Vec2) -> UICurve {
        let reach = ((end.x - start.x).abs() / 2.0).clamp(MIN_REACH, MAX_REACH);
        let (leave, arrive) = match self {
            Self::Forward => (reach, -reach),
            Self::Backward => (-reach.max(BACKWARD_REACH), reach.max(BACKWARD_REACH)),
            Self::Beside => (BESIDE_REACH, BESIDE_REACH),
        };
        UICurve::new(
            start,
            start + Vec2::new(leave, 0.0),
            end + Vec2::new(arrive, 0.0),
            end,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// Every node's box and every link's route, in content space, whose origin is the content's top left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CanvasLayout {
    /// One box per node, in the order of the canvas's `nodes`.
    pub nodes: Vec<NodeBox>,
    /// One route per link whose two ends exist, in the order of the canvas's `links`.
    pub links: Vec<LinkRoute>,
    /// The extent of the content, margins included.
    pub size: Vec2,
}

impl CanvasLayout {
    /// The box of the first node with this id.
    pub fn node(&self, id: CanvasNodeId) -> Option<&NodeBox> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// What lies under `point`: a pin before the node it sits on, a node before a link behind it.
    pub fn part_at(&self, point: Vec2) -> CanvasPart {
        for node in &self.nodes {
            if node
                .output
                .is_some_and(|pin| pin.distance(point) <= PIN_REACH)
            {
                return CanvasPart::Output(node.id);
            }
            let slot = node
                .inputs
                .iter()
                .position(|pin| pin.distance(point) <= PIN_REACH);
            if let Some(slot) = slot {
                return CanvasPart::Input {
                    node: node.id,
                    slot,
                };
            }
        }
        if let Some(node) = self.nodes.iter().find(|node| node.rect.contains(point)) {
            return CanvasPart::Node(node.id);
        }
        self.links
            .iter()
            .find(|route| route.curve.distance(point) <= LINK_REACH)
            .map_or(CanvasPart::Empty, |route| CanvasPart::Link(route.link))
    }
}

struct Edge {
    link: usize,
    from: usize,
    to: usize,
    slot: Option<usize>,
}

struct Placement {
    column: usize,
    top: f32,
}

impl CanvasNode {
    fn node_height(&self, mode: CanvasMode) -> f32 {
        let subtitle = if self.subtitle.is_some() {
            SUBTITLE_HEIGHT
        } else {
            0.0
        };
        let pins = match mode {
            CanvasMode::Flow => self.inputs.len() as f32 * PIN_ROW_HEIGHT,
            CanvasMode::Diagram => 0.0,
        };
        HEADER_HEIGHT + subtitle + pins + NODE_PADDING
    }
}

fn edges_of(nodes: &[CanvasNode], links: &[CanvasLink]) -> Vec<Edge> {
    let mut index = HashMap::new();
    for (position, node) in nodes.iter().enumerate() {
        index.entry(node.id).or_insert(position);
    }
    links
        .iter()
        .enumerate()
        .filter_map(|(link, canvas_link)| {
            Some(Edge {
                link,
                from: *index.get(&canvas_link.from)?,
                to: *index.get(&canvas_link.to)?,
                slot: canvas_link.slot,
            })
        })
        .collect()
}

struct Tree<'a> {
    children: &'a [Vec<usize>],
    heights: &'a [f32],
    placed: Vec<Option<Placement>>,
}

impl Tree<'_> {
    fn place(&mut self, node: usize, column: usize, top: f32) -> f32 {
        self.placed[node] = Some(Placement { column, top });
        let mut cursor = top;
        let mut stacked = false;
        for &child in &self.children[node] {
            if self.placed[child].is_some() {
                continue;
            }
            if stacked {
                cursor += ROW_GAP;
            }
            cursor += self.place(child, column + 1, cursor);
            stacked = true;
        }
        let height = self.heights[node];
        let extent = (cursor - top).max(height);
        self.placed[node] = Some(Placement {
            column,
            top: top + (extent - height) / 2.0,
        });
        extent
    }
}

fn place_flow(nodes: &[CanvasNode], edges: &[Edge], heights: &[f32]) -> Vec<Placement> {
    let mut children = vec![Vec::new(); nodes.len()];
    let mut feeds = vec![false; nodes.len()];
    let mut by_slot: Vec<&Edge> = edges.iter().filter(|edge| edge.from != edge.to).collect();
    by_slot.sort_by_key(|edge| edge.slot.unwrap_or(usize::MAX));
    for edge in by_slot {
        children[edge.to].push(edge.from);
        feeds[edge.from] = true;
    }
    let mut tree = Tree {
        children: &children,
        heights,
        placed: nodes.iter().map(|_| None).collect(),
    };
    let roots = (0..nodes.len()).filter(|&node| !feeds[node]);
    let mut top = MARGIN;
    for node in roots.chain(0..nodes.len()) {
        if tree.placed[node].is_none() {
            top += tree.place(node, 0, top) + ROW_GAP;
        }
    }
    let placed: Vec<Placement> = tree.placed.into_iter().flatten().collect();
    let deepest = placed.iter().map(|at| at.column).max().unwrap_or(0);
    placed
        .into_iter()
        .map(|at| Placement {
            column: deepest - at.column,
            top: at.top,
        })
        .collect()
}

fn place_diagram(nodes: &[CanvasNode], edges: &[Edge], heights: &[f32]) -> Vec<Placement> {
    let mut layers: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut queue = VecDeque::new();
    if !nodes.is_empty() {
        layers[0] = Some(0);
        queue.push_back(0);
    }
    while let Some(node) = queue.pop_front() {
        let next = layers[node].map_or(0, |layer| layer + 1);
        for edge in edges.iter().filter(|edge| edge.from == node) {
            if layers[edge.to].is_none() {
                layers[edge.to] = Some(next);
                queue.push_back(edge.to);
            }
        }
    }
    let last = layers.iter().flatten().max().map_or(0, |layer| layer + 1);
    let mut tops = vec![MARGIN; last + 1];
    layers
        .into_iter()
        .zip(heights)
        .map(|(layer, height)| {
            let column = layer.unwrap_or(last);
            let top = tops[column];
            tops[column] += height + ROW_GAP;
            Placement { column, top }
        })
        .collect()
}

impl CanvasMode {
    fn column_left(self, column: usize, node_width: f32) -> f32 {
        let gap = match self {
            Self::Flow => COLUMN_GAP,
            Self::Diagram => DIAGRAM_COLUMN_GAP,
        };
        MARGIN + column as f32 * (node_width + gap)
    }
}

fn boxes(
    nodes: &[CanvasNode],
    placements: &[Placement],
    heights: &[f32],
    mode: CanvasMode,
    placement: CanvasPlacement,
    node_width: f32,
) -> Vec<NodeBox> {
    nodes
        .iter()
        .zip(placements)
        .zip(heights)
        .map(|((node, at), &height)| {
            let laid_out = Vec2::new(mode.column_left(at.column, node_width), at.top);
            let min = match placement {
                CanvasPlacement::Auto => laid_out,
                CanvasPlacement::Manual => node.position.unwrap_or(laid_out),
            };
            let subtitle = if node.subtitle.is_some() {
                SUBTITLE_HEIGHT
            } else {
                0.0
            };
            let pins = mode == CanvasMode::Flow;
            let inputs = if pins {
                (0..node.inputs.len())
                    .map(|slot| {
                        let row = HEADER_HEIGHT + subtitle + (slot as f32 + 0.5) * PIN_ROW_HEIGHT;
                        min + Vec2::new(0.0, row)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let output =
                (pins && node.output).then(|| min + Vec2::new(node_width, HEADER_HEIGHT / 2.0));
            NodeBox {
                id: node.id,
                rect: UIBox {
                    min,
                    size: Vec2::new(node_width, height),
                },
                inputs,
                output,
            }
        })
        .collect()
}

impl Edge {
    fn flow_route(&self, boxes: &[NodeBox]) -> LinkRoute {
        let from = &boxes[self.from];
        let to = &boxes[self.to];
        let start = from
            .output
            .unwrap_or(from.rect.min + Vec2::new(from.rect.size.x, HEADER_HEIGHT / 2.0));
        let end = self
            .slot
            .and_then(|slot| to.inputs.get(slot).copied())
            .unwrap_or(to.rect.min + Vec2::new(0.0, HEADER_HEIGHT / 2.0));
        let reach = ((end.x - start.x).abs() / 2.0).clamp(MIN_REACH, MAX_REACH);
        let reach = if end.x > start.x {
            reach
        } else {
            reach.max(BACKWARD_REACH)
        };
        LinkRoute {
            link: self.link,
            curve: UICurve::new(
                start,
                start + Vec2::new(reach, 0.0),
                end - Vec2::new(reach, 0.0),
                end,
            ),
        }
    }
}

struct Attachment {
    edge: usize,
    leaving: bool,
    key: f32,
    link: usize,
}

#[derive(Default)]
struct NodeSides {
    left: Vec<Attachment>,
    right: Vec<Attachment>,
}

impl NodeSides {
    fn side(&mut self, side: Side) -> &mut Vec<Attachment> {
        match side {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        }
    }
}

struct EndPoints {
    start: Vec2,
    end: Vec2,
}

fn diagram_routes(edges: &[Edge], boxes: &[NodeBox]) -> Vec<LinkRoute> {
    let centre = |node: usize| boxes[node].rect.min.y + boxes[node].rect.size.y / 2.0;
    let courses: Vec<Course> = edges
        .iter()
        .map(|edge| Course::of(boxes[edge.from].rect, boxes[edge.to].rect))
        .collect();
    let mut sides: Vec<NodeSides> = boxes.iter().map(|_| NodeSides::default()).collect();
    for (index, (edge, course)) in edges.iter().zip(&courses).enumerate() {
        sides[edge.from].side(course.leaves()).push(Attachment {
            edge: index,
            leaving: true,
            key: centre(edge.to),
            link: edge.link,
        });
        sides[edge.to].side(course.enters()).push(Attachment {
            edge: index,
            leaving: false,
            key: centre(edge.from),
            link: edge.link,
        });
    }
    let mut ends: Vec<EndPoints> = edges
        .iter()
        .map(|_| EndPoints {
            start: Vec2::ZERO,
            end: Vec2::ZERO,
        })
        .collect();
    for (node, node_sides) in sides.iter_mut().enumerate() {
        let rect = boxes[node].rect;
        for side in [Side::Left, Side::Right] {
            let x = match side {
                Side::Left => rect.min.x,
                Side::Right => rect.max().x,
            };
            let side = node_sides.side(side);
            side.sort_by(|first, second| {
                first
                    .key
                    .total_cmp(&second.key)
                    .then(first.link.cmp(&second.link))
                    .then(second.leaving.cmp(&first.leaving))
            });
            let count = side.len() as f32;
            for (row, attachment) in side.iter().enumerate() {
                let y = rect.min.y + rect.size.y * (row as f32 + 1.0) / (count + 1.0);
                let point = Vec2::new(x, y);
                if attachment.leaving {
                    ends[attachment.edge].start = point;
                } else {
                    ends[attachment.edge].end = point;
                }
            }
        }
    }
    edges
        .iter()
        .zip(courses)
        .zip(ends)
        .map(|((edge, course), ends)| LinkRoute {
            link: edge.link,
            curve: course.curve(ends.start, ends.end).with_arrow(ARROW_LENGTH),
        })
        .collect()
}

/// Lays out `nodes` and `links`: a tree per root growing leftward in `Flow`, layers left to right in `Diagram`.
///
/// With [`CanvasPlacement::Manual`] a node that has a [`CanvasNode::position`] sits there
/// instead, and the links run between the boxes as placed. Every node box is `node_width` wide, in
/// logical pixels.
pub fn layout(
    nodes: &[CanvasNode],
    links: &[CanvasLink],
    mode: CanvasMode,
    placement: CanvasPlacement,
    node_width: f32,
) -> CanvasLayout {
    let edges = edges_of(nodes, links);
    let heights: Vec<f32> = nodes.iter().map(|node| node.node_height(mode)).collect();
    let placements = match mode {
        CanvasMode::Flow => place_flow(nodes, &edges, &heights),
        CanvasMode::Diagram => place_diagram(nodes, &edges, &heights),
    };
    let boxes = boxes(nodes, &placements, &heights, mode, placement, node_width);
    let links: Vec<LinkRoute> = match mode {
        CanvasMode::Flow => edges.iter().map(|edge| edge.flow_route(&boxes)).collect(),
        CanvasMode::Diagram => diagram_routes(&edges, &boxes),
    };
    let extent = boxes
        .iter()
        .map(|node| node.rect.max())
        .chain(links.iter().map(|route| route.curve.bounds().max()))
        .fold(Vec2::ZERO, Vec2::max);
    CanvasLayout {
        nodes: boxes,
        links,
        size: extent + Vec2::splat(MARGIN),
    }
}

/// Where [`layered`] puts one node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodePlacement {
    /// The node placed.
    pub node: CanvasNodeId,
    /// The top left corner of the node's box, in content space, as
    /// [`CanvasNode::with_position`] takes it.
    pub position: Vec2,
}

struct Layers {
    ranks: Vec<usize>,
    columns: Vec<Vec<usize>>,
    rows: Vec<usize>,
}

impl Layers {
    fn ranked(count: usize, edges: &[Edge]) -> Self {
        let forward = forward_edges(count, edges);
        let mut waiting = vec![0usize; count];
        for edge in &forward {
            waiting[edge.to] += 1;
        }
        let mut ranks = vec![0usize; count];
        let mut ready: Vec<usize> = (0..count).filter(|&node| waiting[node] == 0).collect();
        while let Some(node) = ready.pop() {
            for edge in forward.iter().filter(|edge| edge.from == node) {
                ranks[edge.to] = ranks[edge.to].max(ranks[node] + 1);
                waiting[edge.to] -= 1;
                if waiting[edge.to] == 0 {
                    ready.push(edge.to);
                }
            }
        }
        let depth = ranks.iter().max().map_or(0, |deepest| deepest + 1);
        let mut columns = vec![Vec::new(); depth];
        let mut rows = vec![0usize; count];
        for (node, &rank) in ranks.iter().enumerate() {
            rows[node] = columns[rank].len();
            columns[rank].push(node);
        }
        Self {
            ranks,
            columns,
            rows,
        }
    }

    fn median(&self, node: usize, edges: &[Edge], earlier: bool) -> f32 {
        let rank = self.ranks[node];
        let mut rows: Vec<usize> = edges
            .iter()
            .filter_map(|edge| {
                if edge.from == node {
                    Some(edge.to)
                } else if edge.to == node {
                    Some(edge.from)
                } else {
                    None
                }
            })
            .filter(|&other| (self.ranks[other] < rank) == earlier && self.ranks[other] != rank)
            .map(|other| self.rows[other])
            .collect();
        rows.sort_unstable();
        match rows.len() {
            0 => self.rows[node] as f32,
            count if count % 2 == 1 => rows[count / 2] as f32,
            count => (rows[count / 2 - 1] + rows[count / 2]) as f32 / 2.0,
        }
    }

    fn order(&mut self, column: usize, edges: &[Edge], earlier: bool) {
        let mut keyed: Vec<Keyed> = self.columns[column]
            .iter()
            .map(|&node| Keyed {
                node,
                key: self.median(node, edges, earlier),
            })
            .collect();
        keyed.sort_by(|first, second| first.key.total_cmp(&second.key));
        for (row, keyed) in keyed.iter().enumerate() {
            self.rows[keyed.node] = row;
            self.columns[column][row] = keyed.node;
        }
    }

    fn sweep(&mut self, edges: &[Edge]) {
        for column in 1..self.columns.len() {
            self.order(column, edges, true);
        }
        for column in (0..self.columns.len().saturating_sub(1)).rev() {
            self.order(column, edges, false);
        }
    }
}

struct Keyed {
    node: usize,
    key: f32,
}

struct Visit {
    node: usize,
    next: usize,
}

fn forward_edges(count: usize, edges: &[Edge]) -> Vec<&Edge> {
    let mut outgoing = vec![Vec::new(); count];
    let mut entered = vec![false; count];
    for edge in edges.iter().filter(|edge| edge.from != edge.to) {
        outgoing[edge.from].push(edge);
        entered[edge.to] = true;
    }
    let mut seen = vec![false; count];
    let mut open = vec![false; count];
    let mut forward = Vec::new();
    let sources = (0..count).filter(|&node| !entered[node]);
    for start in sources.chain(0..count) {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        open[start] = true;
        let mut path = vec![Visit {
            node: start,
            next: 0,
        }];
        while let Some(visit) = path.last_mut() {
            let node = visit.node;
            let Some(&edge) = outgoing[node].get(visit.next) else {
                open[node] = false;
                path.pop();
                continue;
            };
            visit.next += 1;
            if open[edge.to] {
                continue;
            }
            forward.push(edge);
            if !seen[edge.to] {
                seen[edge.to] = true;
                open[edge.to] = true;
                path.push(Visit {
                    node: edge.to,
                    next: 0,
                });
            }
        }
    }
    forward
}

const LAYER_SWEEPS: usize = 4;

/// Arranges `nodes` in columns along their `links` and answers a position for each, in the order
/// of `nodes`, for [`CanvasNode::with_position`] on a canvas whose placement is
/// [`CanvasPlacement::Manual`].
///
/// A node's column is the length of the longest path of links that reaches it from a node no
/// link runs into, so every link runs left to right, except the link that closes a cycle, which
/// counts for no column. The nodes of a column are ordered by the median row of their neighbours
/// in the columns beside it, which keeps links from crossing, and stack top to bottom. `mode`
/// gives each node's height and the space between columns, and `node_width` each node's width,
/// as in [`layout`]. A link whose ends name no node, or one node at both ends, places nothing.
pub fn layered(
    nodes: &[CanvasNode],
    links: &[CanvasLink],
    mode: CanvasMode,
    node_width: f32,
) -> Vec<NodePlacement> {
    let edges = edges_of(nodes, links);
    let mut layers = Layers::ranked(nodes.len(), &edges);
    for _ in 0..LAYER_SWEEPS {
        layers.sweep(&edges);
    }
    let mut positions = vec![Vec2::ZERO; nodes.len()];
    for (column, stacked) in layers.columns.iter().enumerate() {
        let mut top = MARGIN;
        for &node in stacked {
            positions[node] = Vec2::new(mode.column_left(column, node_width), top);
            top += nodes[node].node_height(mode) + ROW_GAP;
        }
    }
    nodes
        .iter()
        .zip(positions)
        .map(|(node, position)| NodePlacement {
            node: node.id,
            position,
        })
        .collect()
}
