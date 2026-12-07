//! Where a canvas puts its nodes and how its links run, in content space: [`CanvasLayout`] and the
//! boxes and routes it holds.
use std::collections::{HashMap, VecDeque};

use crate::node::UIBox;
use glam::Vec2;

use super::{CanvasLink, CanvasMode, CanvasNode, CanvasNodeId, CanvasPart, CanvasPlacement};

/// Width of every node box, in logical pixels.
pub const NODE_WIDTH: f32 = 224.0;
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

const FORWARD_BEND: f32 = 110.0;
const BACKWARD_BEND: f32 = 110.0;
const LOOP_BEND: f32 = 40.0;
const LOOP_OFFSET: f32 = 8.0;
const DETOUR_TURN: f32 = 60.0;
const FORWARD_LANE: f32 = 12.0;
const BACKWARD_LANE: f32 = 20.0;

/// Which way a link's arrowhead points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowDirection {
    /// Points left.
    Left,
    /// Points right.
    Right,
}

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

/// One straight run of a link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    /// Where the run starts.
    pub from: Vec2,
    /// Where the run ends.
    pub to: Vec2,
}

impl Segment {
    /// The axis-aligned box that covers the run, `thickness` across.
    pub fn bounds(self, thickness: f32) -> UIBox {
        let half = Vec2::splat(thickness / 2.0);
        let min = self.from.min(self.to) - half;
        let max = self.from.max(self.to) + half;
        UIBox {
            min,
            size: max - min,
        }
    }
}

/// The way a link takes round the boxes between its ends: up or down at `turn`, then along `lane`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detour {
    /// The x of the vertical run that leaves the start's height.
    pub turn: f32,
    /// The y of the horizontal run that passes the boxes between.
    pub lane: f32,
}

/// A link's path: out of `start`, along to `bend`, up or down, and along to `end`.
///
/// With a `detour`, the path first goes round the boxes between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkRoute {
    /// The link's index in the canvas's `links`.
    pub link: usize,
    /// Where the link leaves its first node.
    pub start: Vec2,
    /// The x of the vertical run.
    pub bend: f32,
    /// Where the link reaches its second node.
    pub end: Vec2,
    /// The direction of the arrowhead at `end`, or `None` for a link without one, as in `Flow`.
    pub arrow: Option<ArrowDirection>,
    /// Set on a diagram link that spans more than one column.
    pub detour: Option<Detour>,
}

impl LinkRoute {
    /// A route between two points that bends halfway, as the connect drag draws.
    pub fn between(start: Vec2, end: Vec2) -> Self {
        Self {
            link: 0,
            start,
            bend: (start.x + end.x) / 2.0,
            end,
            arrow: None,
            detour: None,
        }
    }

    /// The runs, in order, horizontal and vertical by turns: three, or five with a `detour`.
    pub fn segments(&self) -> Vec<Segment> {
        let mut corners = vec![self.start];
        match self.detour {
            Some(detour) => corners.extend([
                Vec2::new(detour.turn, self.start.y),
                Vec2::new(detour.turn, detour.lane),
                Vec2::new(self.bend, detour.lane),
            ]),
            None => corners.push(Vec2::new(self.bend, self.start.y)),
        }
        corners.extend([Vec2::new(self.bend, self.end.y), self.end]);
        corners
            .windows(2)
            .map(|run| Segment {
                from: run[0],
                to: run[1],
            })
            .collect()
    }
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
            .find(|route| {
                route
                    .segments()
                    .iter()
                    .any(|segment| segment.bounds(LINK_REACH * 2.0).contains(point))
            })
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
    fn column_left(self, column: usize) -> f32 {
        let gap = match self {
            Self::Flow => COLUMN_GAP,
            Self::Diagram => DIAGRAM_COLUMN_GAP,
        };
        MARGIN + column as f32 * (NODE_WIDTH + gap)
    }
}

fn boxes(
    nodes: &[CanvasNode],
    placements: &[Placement],
    heights: &[f32],
    mode: CanvasMode,
    placement: CanvasPlacement,
) -> Vec<NodeBox> {
    nodes
        .iter()
        .zip(placements)
        .zip(heights)
        .map(|((node, at), &height)| {
            let laid_out = Vec2::new(mode.column_left(at.column), at.top);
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
                (pins && node.output).then(|| min + Vec2::new(NODE_WIDTH, HEADER_HEIGHT / 2.0));
            NodeBox {
                id: node.id,
                rect: UIBox {
                    min,
                    size: Vec2::new(NODE_WIDTH, height),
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
            .unwrap_or(from.rect.min + Vec2::new(NODE_WIDTH, HEADER_HEIGHT / 2.0));
        let end = self
            .slot
            .and_then(|slot| to.inputs.get(slot).copied())
            .unwrap_or(to.rect.min + Vec2::new(0.0, HEADER_HEIGHT / 2.0));
        let bend = if end.x > start.x {
            (start.x + end.x) / 2.0
        } else {
            start.x + COLUMN_GAP / 2.0
        };
        LinkRoute {
            link: self.link,
            start,
            bend,
            end,
            arrow: None,
            detour: None,
        }
    }

    fn diagram_route(&self, boxes: &[NodeBox]) -> LinkRoute {
        let from = boxes[self.from].rect;
        let to = boxes[self.to].rect;
        let lane = lane_under(boxes, from, to);
        let upper = |rect: UIBox| rect.min.y + rect.size.y / 3.0;
        let lower = |rect: UIBox| rect.min.y + rect.size.y * 2.0 / 3.0;
        if to.min.x > from.min.x {
            LinkRoute {
                link: self.link,
                start: Vec2::new(from.max().x, upper(from)),
                bend: to.min.x - FORWARD_BEND,
                end: Vec2::new(to.min.x, upper(to)),
                arrow: Some(ArrowDirection::Right),
                detour: lane.map(|lane| Detour {
                    turn: from.max().x + DETOUR_TURN,
                    lane: lane + FORWARD_LANE,
                }),
            }
        } else if to.min.x < from.min.x {
            LinkRoute {
                link: self.link,
                start: Vec2::new(from.min.x, lower(from)),
                bend: to.max().x + BACKWARD_BEND,
                end: Vec2::new(to.max().x, lower(to)),
                arrow: Some(ArrowDirection::Left),
                detour: lane.map(|lane| Detour {
                    turn: from.min.x - DETOUR_TURN,
                    lane: lane + BACKWARD_LANE,
                }),
            }
        } else {
            let offset = if to.min.y < from.min.y {
                LOOP_OFFSET
            } else {
                -LOOP_OFFSET
            };
            LinkRoute {
                link: self.link,
                start: Vec2::new(from.max().x, upper(from)),
                bend: from.max().x + LOOP_BEND + offset,
                end: Vec2::new(to.max().x, lower(to)),
                arrow: Some(ArrowDirection::Left),
                detour: None,
            }
        }
    }
}

fn lane_under(boxes: &[NodeBox], from: UIBox, to: UIBox) -> Option<f32> {
    let left = from.min.x.min(to.min.x);
    let right = from.min.x.max(to.min.x);
    boxes
        .iter()
        .filter(|node| node.rect.min.x > left && node.rect.min.x < right)
        .map(|node| node.rect.max().y)
        .reduce(f32::max)
}

/// Lays out `nodes` and `links`: a tree per root growing leftward in `Flow`, layers left to right in `Diagram`.
///
/// With [`CanvasPlacement::Manual`] a node that has a [`CanvasNode::position`] sits there
/// instead, and the links run between the boxes as placed.
pub fn layout(
    nodes: &[CanvasNode],
    links: &[CanvasLink],
    mode: CanvasMode,
    placement: CanvasPlacement,
) -> CanvasLayout {
    let edges = edges_of(nodes, links);
    let heights: Vec<f32> = nodes.iter().map(|node| node.node_height(mode)).collect();
    let placements = match mode {
        CanvasMode::Flow => place_flow(nodes, &edges, &heights),
        CanvasMode::Diagram => place_diagram(nodes, &edges, &heights),
    };
    let boxes = boxes(nodes, &placements, &heights, mode, placement);
    let links: Vec<LinkRoute> = edges
        .iter()
        .map(|edge| match mode {
            CanvasMode::Flow => edge.flow_route(&boxes),
            CanvasMode::Diagram => edge.diagram_route(&boxes),
        })
        .collect();
    let extent = boxes
        .iter()
        .fold(Vec2::ZERO, |extent, node| extent.max(node.rect.max()));
    let lowest = links
        .iter()
        .filter_map(|route| route.detour)
        .fold(extent.y, |lowest, detour| lowest.max(detour.lane));
    let extent = Vec2::new(extent.x, lowest);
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
/// gives each node's height and the space between columns, as in [`layout`]. A link whose ends
/// name no node, or one node at both ends, places nothing.
pub fn layered(nodes: &[CanvasNode], links: &[CanvasLink], mode: CanvasMode) -> Vec<NodePlacement> {
    let edges = edges_of(nodes, links);
    let mut layers = Layers::ranked(nodes.len(), &edges);
    for _ in 0..LAYER_SWEEPS {
        layers.sweep(&edges);
    }
    let mut positions = vec![Vec2::ZERO; nodes.len()];
    for (column, stacked) in layers.columns.iter().enumerate() {
        let mut top = MARGIN;
        for &node in stacked {
            positions[node] = Vec2::new(mode.column_left(column), top);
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
