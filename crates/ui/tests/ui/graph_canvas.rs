use concerto_ui::graph_canvas::{
    CanvasLink, CanvasMode, CanvasNode, CanvasNodeId, CanvasPlacement,
    layout::{CanvasLayout, layered, layout},
};
use glam::Vec2;
use proptest::prelude::*;

#[derive(Clone, Copy)]
enum Arrange {
    Auto,
    Layered,
}

impl Arrange {
    fn layout(self, nodes: &[CanvasNode], links: &[CanvasLink], mode: CanvasMode) -> CanvasLayout {
        match self {
            Self::Auto => layout(nodes, links, mode, CanvasPlacement::Auto),
            Self::Layered => {
                let placements = layered(nodes, links, mode);
                assert_eq!(placements.len(), nodes.len());
                let nodes: Vec<CanvasNode> = nodes
                    .iter()
                    .zip(placements)
                    .map(|(node, placement)| {
                        assert_eq!(placement.node, node.id);
                        node.clone().with_position(placement.position)
                    })
                    .collect();
                layout(&nodes, links, mode, CanvasPlacement::Manual)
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
    );
    let there = there_and_back.links[0];
    let back = there_and_back.links[1];
    assert_ne!(there.start.y, back.end.y);
    assert_ne!(there.end.y, back.start.y);
    assert_ne!(there.bend, back.bend);

    let beside = layout(
        &[node(1), node(2), node(3)],
        &[link(1, 2), link(1, 3), link(2, 3), link(3, 2)],
        CanvasMode::Diagram,
        CanvasPlacement::Auto,
    );
    let down = beside.links[2];
    let up = beside.links[3];
    assert_ne!(down.start.y, up.end.y);
    assert_ne!(down.end.y, up.start.y);
    assert_ne!(down.bend, up.bend);

    let spanning = layout(
        &[node(1), node(2), node(3)],
        &[link(1, 2), link(2, 3), link(3, 1)],
        CanvasMode::Diagram,
        CanvasPlacement::Auto,
    );
    let between = spanning.node(CanvasNodeId(2)).unwrap().rect;
    let round = spanning.links[2];
    assert_eq!(spanning.links[0].detour, None);
    assert!(
        round
            .detour
            .is_some_and(|detour| detour.lane > between.max().y)
    );
    assert!(
        round
            .segments()
            .iter()
            .all(|run| !run.bounds(1.0).intersection(between).has_area())
    );
    assert!(spanning.size.y > round.detour.unwrap().lane);

    let ends = [
        node(1).with_position(Vec2::new(0.0, 0.0)),
        node(2).with_position(Vec2::new(900.0, 0.0)),
    ];
    let lanes = [
        Lane {
            name: "a box the span crosses",
            between: Vec2::new(150.0, 40.0),
            under: true,
        },
        Lane {
            name: "a box in the span, below both ends",
            between: Vec2::new(400.0, 500.0),
            under: true,
        },
        Lane {
            name: "a box outside the span",
            between: Vec2::new(1200.0, 0.0),
            under: false,
        },
    ];
    for lane in lanes {
        let nodes = [
            ends[0].clone(),
            ends[1].clone(),
            node(3).with_position(lane.between),
        ];
        let placed = layout(
            &nodes,
            &[link(1, 2), link(2, 1)],
            CanvasMode::Diagram,
            CanvasPlacement::Manual,
        );
        let between = placed.node(CanvasNodeId(3)).unwrap().rect;
        assert_eq!(between.min, lane.between, "{}", lane.name);
        for route in &placed.links {
            assert_eq!(
                route
                    .detour
                    .is_some_and(|detour| detour.lane > between.max().y),
                lane.under,
                "{}",
                lane.name
            );
            assert_eq!(route.detour.is_some(), lane.under, "{}", lane.name);
        }
    }
}

struct Lane {
    name: &'static str,
    between: Vec2,
    under: bool,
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
