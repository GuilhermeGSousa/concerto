use concerto_ui::graph_canvas::{
    CanvasLink, CanvasMode, CanvasNode, CanvasNodeId, CanvasPart, CanvasPlacement,
    layout::{CanvasLayout, layered, layout},
};
use concerto_ui::node::UIBox;
use concerto_ui::theme::UITheme;
use glam::Vec2;
use proptest::prelude::*;

#[derive(Clone, Copy)]
enum Arrange {
    Auto,
    Layered,
}

fn node_width() -> f32 {
    UITheme::default().graph_node_width
}

impl Arrange {
    fn layout(self, nodes: &[CanvasNode], links: &[CanvasLink], mode: CanvasMode) -> CanvasLayout {
        match self {
            Self::Auto => layout(nodes, links, mode, CanvasPlacement::Auto, node_width()),
            Self::Layered => {
                let placements = layered(nodes, links, mode, node_width());
                assert_eq!(placements.len(), nodes.len());
                let nodes: Vec<CanvasNode> = nodes
                    .iter()
                    .zip(placements)
                    .map(|(node, placement)| {
                        assert_eq!(placement.node, node.id);
                        node.clone().with_position(placement.position)
                    })
                    .collect();
                layout(&nodes, links, mode, CanvasPlacement::Manual, node_width())
            }
        }
    }
}

struct Expected {
    id: u32,
    column: usize,
    row: usize,
}

struct Case {
    name: &'static str,
    arrange: Arrange,
    mode: CanvasMode,
    nodes: Vec<CanvasNode>,
    links: Vec<CanvasLink>,
    expected: Vec<Expected>,
}

fn node(id: u32) -> CanvasNode {
    CanvasNode::new(CanvasNodeId(id), format!("node {id}")).with_output()
}

fn taking(id: u32, inputs: usize) -> CanvasNode {
    (0..inputs).fold(node(id), |node, slot| node.with_input(format!("in {slot}")))
}

fn link(from: u32, to: u32) -> CanvasLink {
    CanvasLink::new(CanvasNodeId(from), CanvasNodeId(to))
}

fn at(id: u32, column: usize, row: usize) -> Expected {
    Expected { id, column, row }
}

fn columns(placed: &CanvasLayout) -> Vec<f32> {
    let mut lefts: Vec<f32> = placed.nodes.iter().map(|node| node.rect.min.x).collect();
    lefts.sort_by(f32::total_cmp);
    lefts.dedup();
    lefts
}

fn found(placed: &CanvasLayout) -> Vec<Expected> {
    let columns = columns(placed);
    placed
        .nodes
        .iter()
        .map(|node| Expected {
            id: node.id.0,
            column: columns
                .iter()
                .position(|left| *left == node.rect.min.x)
                .unwrap(),
            row: placed
                .nodes
                .iter()
                .filter(|other| {
                    other.rect.min.x == node.rect.min.x && other.rect.min.y < node.rect.min.y
                })
                .count(),
        })
        .collect()
}

#[test]
fn a_canvas_lays_out_trees_leftward_and_diagrams_in_layers() {
    let cases = [
        Case {
            name: "a tree grows leftward with its inputs in slot order",
            arrange: Arrange::Auto,
            mode: CanvasMode::Flow,
            nodes: vec![node(1), node(2), taking(3, 2), taking(4, 1)],
            links: vec![
                link(2, 3).with_slot(1),
                link(1, 3).with_slot(0),
                link(3, 4).with_slot(0),
            ],
            expected: vec![at(1, 0, 0), at(2, 0, 1), at(3, 1, 0), at(4, 2, 0)],
        },
        Case {
            name: "roots stack in node order with their trees",
            arrange: Arrange::Auto,
            mode: CanvasMode::Flow,
            nodes: vec![taking(1, 1), taking(2, 1), node(3), node(4), node(5)],
            links: vec![link(4, 2).with_slot(0), link(3, 1).with_slot(0)],
            expected: vec![
                at(1, 1, 0),
                at(2, 1, 1),
                at(3, 0, 0),
                at(4, 0, 1),
                at(5, 1, 2),
            ],
        },
        Case {
            name: "layers follow the distance from the first node",
            arrange: Arrange::Auto,
            mode: CanvasMode::Diagram,
            nodes: vec![node(1), node(2), node(3), node(4), node(5), node(6)],
            links: vec![
                link(1, 3),
                link(1, 2),
                link(2, 4),
                link(3, 4),
                link(4, 1),
                link(6, 1),
                link(9, 1),
            ],
            expected: vec![
                at(1, 0, 0),
                at(2, 1, 0),
                at(3, 1, 1),
                at(4, 2, 0),
                at(5, 3, 0),
                at(6, 3, 1),
            ],
        },
        Case {
            name: "layered columns follow the longest path from the sources",
            arrange: Arrange::Layered,
            mode: CanvasMode::Flow,
            nodes: vec![node(1), node(2), taking(3, 2), node(4)],
            links: vec![link(1, 3), link(1, 2), link(2, 3), link(9, 3)],
            expected: vec![at(1, 0, 0), at(2, 1, 0), at(3, 2, 0), at(4, 0, 1)],
        },
        Case {
            name: "layered ranking ignores a cycle's back edge and a link to itself",
            arrange: Arrange::Layered,
            mode: CanvasMode::Diagram,
            nodes: vec![node(1), node(2), node(3)],
            links: vec![link(3, 1), link(2, 2), link(1, 2), link(2, 3)],
            expected: vec![at(1, 0, 0), at(2, 1, 0), at(3, 2, 0)],
        },
        Case {
            name: "layered rows follow the median of their neighbours",
            arrange: Arrange::Layered,
            mode: CanvasMode::Diagram,
            nodes: vec![node(1), node(2), node(3), node(4), node(5), node(6)],
            links: vec![link(1, 5), link(2, 4), link(3, 4), link(1, 6), link(2, 6)],
            expected: vec![
                at(1, 0, 0),
                at(2, 0, 1),
                at(3, 0, 2),
                at(4, 1, 2),
                at(5, 1, 0),
                at(6, 1, 1),
            ],
        },
    ];
    for case in cases {
        let placed = case.arrange.layout(&case.nodes, &case.links, case.mode);
        let found = found(&placed);
        assert_eq!(found.len(), case.expected.len(), "{}", case.name);
        for (found, expected) in found.iter().zip(&case.expected) {
            assert_eq!(found.id, expected.id, "{}", case.name);
            assert_eq!(
                found.column, expected.column,
                "{}: node {}",
                case.name, expected.id
            );
            assert_eq!(
                found.row, expected.row,
                "{}: node {}",
                case.name, expected.id
            );
        }
    }

    let there_and_back = layout(
        &[node(1), node(2)],
        &[link(1, 2), link(2, 1)],
        CanvasMode::Diagram,
        CanvasPlacement::Auto,
        node_width(),
    );
    let one = there_and_back.node(CanvasNodeId(1)).unwrap().rect;
    let two = there_and_back.node(CanvasNodeId(2)).unwrap().rect;
    let there = there_and_back.links[0].curve;
    let back = there_and_back.links[1].curve;
    assert_eq!(there.from.x, one.max().x);
    assert_eq!(there.to.x, two.min.x);
    assert_eq!(back.from.x, two.min.x);
    assert_eq!(back.to.x, one.max().x);
    assert!(there.arrow.is_some() && back.arrow.is_some());
    let middle = there.point_at(0.5);
    assert_eq!(there_and_back.part_at(middle), CanvasPart::Link(0));
    assert_eq!(
        there_and_back.part_at(middle + Vec2::new(0.0, 20.0)),
        CanvasPart::Empty
    );

    let beside = layout(
        &[node(1), node(2), node(3)],
        &[link(1, 2), link(1, 3), link(2, 3), link(3, 2)],
        CanvasMode::Diagram,
        CanvasPlacement::Auto,
        node_width(),
    );
    let down = beside.links[2].curve;
    let up = beside.links[3].curve;
    let right = beside.node(CanvasNodeId(2)).unwrap().rect.max().x;
    assert!([down.from.x, down.to.x, up.from.x, up.to.x] == [right; 4]);
    assert_ne!(down.from, up.to);
    assert_ne!(down.to, up.from);

    let fanned = Arrange::Layered.layout(
        &[node(1), node(2), node(3), node(4), node(5)],
        &[
            link(1, 4),
            link(1, 2),
            link(1, 3),
            link(4, 5),
            link(2, 5),
            link(3, 5),
        ],
        CanvasMode::Diagram,
    );
    let centre = |id: CanvasNodeId| {
        let rect = fanned.node(id).unwrap().rect;
        rect.min.y + rect.size.y / 2.0
    };
    let links = [
        link(1, 4),
        link(1, 2),
        link(1, 3),
        link(4, 5),
        link(2, 5),
        link(3, 5),
    ];
    let source = fanned.node(CanvasNodeId(1)).unwrap().rect;
    let sink = fanned.node(CanvasNodeId(5)).unwrap().rect;
    let mut out: Vec<Spread> = links[..3]
        .iter()
        .zip(&fanned.links[..3])
        .map(|(link, route)| Spread {
            other: centre(link.to),
            end: route.curve.from,
        })
        .collect();
    let mut into: Vec<Spread> = links[3..]
        .iter()
        .zip(&fanned.links[3..])
        .map(|(link, route)| Spread {
            other: centre(link.from),
            end: route.curve.to,
        })
        .collect();
    Spread::along(&mut out, source.max().x, source);
    Spread::along(&mut into, sink.min.x, sink);
    for (index, route) in fanned.links.iter().enumerate() {
        assert_eq!(
            fanned.part_at(route.curve.point_at(0.5)),
            CanvasPart::Link(index)
        );
    }
}

struct Spread {
    other: f32,
    end: Vec2,
}

impl Spread {
    fn along(spread: &mut [Spread], side: f32, rect: UIBox) {
        spread.sort_by(|first, second| first.other.total_cmp(&second.other));
        assert!(spread.iter().all(|spread| spread.end.x == side));
        assert!(spread.windows(2).all(|pair| pair[0].end.y < pair[1].end.y));
        assert!(
            spread
                .iter()
                .all(|spread| spread.end.y > rect.min.y && spread.end.y < rect.max().y)
        );
    }
}

fn overlapping(placed: &CanvasLayout) -> Option<String> {
    placed.nodes.iter().enumerate().find_map(|(index, first)| {
        placed.nodes[index + 1..]
            .iter()
            .find(|second| first.rect.intersection(second.rect).has_area())
            .map(|second| format!("{:?} overlaps {:?}", first, second))
    })
}

proptest! {
    #[test]
    fn no_two_nodes_overlap_and_a_flow_node_is_left_of_its_parent(
        parents in prop::collection::vec(0usize..64, 1..14),
        subtitled in prop::collection::vec(any::<bool>(), 14),
        extra_from in prop::collection::vec(0usize..64, 0..10),
        extra_to in prop::collection::vec(0usize..64, 0..10),
    ) {
        let count = parents.len();
        let parent_of = |child: usize| Some(parents[child] % (child + 1)).filter(|parent| *parent != child);
        let mut inputs = vec![0usize; count];
        let mut links = Vec::new();
        for child in 0..count {
            if let Some(parent) = parent_of(child) {
                links.push(link(child as u32, parent as u32).with_slot(inputs[parent]));
                inputs[parent] += 1;
            }
        }
        let nodes: Vec<CanvasNode> = (0..count)
            .map(|index| {
                let node = taking(index as u32, inputs[index]);
                if subtitled[index] { node.with_subtitle("clip") } else { node }
            })
            .collect();

        for arrange in [Arrange::Auto, Arrange::Layered] {
            let flow = arrange.layout(&nodes, &links, CanvasMode::Flow);
            prop_assert_eq!(overlapping(&flow), None);
            for child in 0..count {
                if let Some(parent) = parent_of(child) {
                    let child_box = flow.node(CanvasNodeId(child as u32)).unwrap().rect;
                    let parent_box = flow.node(CanvasNodeId(parent as u32)).unwrap().rect;
                    prop_assert!(child_box.max().x < parent_box.min.x, "{child} is not left of {parent}");
                }
            }
        }

        for (from, to) in extra_from.iter().zip(&extra_to) {
            links.push(link((from % count) as u32, (to % count) as u32));
        }
        for arrange in [Arrange::Auto, Arrange::Layered] {
            prop_assert_eq!(overlapping(&arrange.layout(&nodes, &links, CanvasMode::Flow)), None);
            prop_assert_eq!(overlapping(&arrange.layout(&nodes, &links, CanvasMode::Diagram)), None);
        }
    }
}
