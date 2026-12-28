use std::fmt::{self, Display};

use concerto_mesh::Mesh;
use glam::{DVec3, Vec3};
use parry3d::bounding_volume::Aabb;
use parry3d::math::Vector;
use parry3d::partitioning::{Bvh, BvhBuildStrategy};

use crate::normals::position_ids;

const TOUCH_TOLERANCE: f64 = 1e-6;

/// Defects of a mesh's surface that need an artist's judgement to repair.
///
/// Vertices at one position count as one, so a UV seam or a hard edge is not a defect. A mesh
/// may have any of these on purpose: a plane has open edges, and a prop put together from parts
/// has crossing triangles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Topology {
    /// The edges only one triangle uses: the rim of a hole or of an open surface.
    pub open_edges: usize,
    /// The edges more than two triangles share.
    pub non_manifold_edges: usize,
    /// The edges whose two triangles face opposite sides of the surface.
    pub flipped_edges: usize,
    /// The triangles that pass through another triangle they share no corner with.
    pub crossing_triangles: usize,
}

impl Topology {
    /// Counts the defects of `mesh`, whose every vertex is used by a triangle.
    ///
    /// # Panics
    ///
    /// Panics when an index is out of range of the vertices.
    pub fn of(mesh: &Mesh) -> Self {
        let positions = position_ids(&mesh.vertices, Some(&mesh.indices));
        let triangles: Vec<Triangle> = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|corners| Triangle::new(mesh, &positions, *corners))
            .collect();
        Self {
            crossing_triangles: count_crossing(&triangles),
            ..Self::of_edges(&triangles)
        }
    }

    fn of_edges(triangles: &[Triangle]) -> Self {
        let mut edges: Vec<Edge> = triangles.iter().flat_map(Triangle::edges).collect();
        edges.sort_unstable();
        let mut topology = Self::default();
        for shared in edges.chunk_by(Edge::is_same) {
            match shared {
                [_] => topology.open_edges += 1,
                [first, second] if first.ascending == second.ascending => {
                    topology.flipped_edges += 1;
                }
                [_, _] => {}
                _ => topology.non_manifold_edges += 1,
            }
        }
        topology
    }
}

impl Display for Topology {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} open, {} non-manifold and {} flipped edges, {} crossing triangles",
            self.open_edges, self.non_manifold_edges, self.flipped_edges, self.crossing_triangles
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    low: u32,
    high: u32,
    ascending: bool,
}

impl Edge {
    fn new(from: u32, to: u32) -> Self {
        Self {
            low: from.min(to),
            high: from.max(to),
            ascending: from < to,
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        self.low == other.low && self.high == other.high
    }
}

struct Triangle {
    positions: [u32; 3],
    points: [Vec3; 3],
}

impl Triangle {
    fn new(mesh: &Mesh, positions: &[u32], corners: [u32; 3]) -> Self {
        let corners = corners.map(|vertex| vertex as usize);
        Self {
            positions: corners.map(|vertex| positions[vertex]),
            points: corners.map(|vertex| Vec3::from(mesh.vertices[vertex].pos_coords)),
        }
    }

    fn edges(&self) -> [Edge; 3] {
        let [a, b, c] = self.positions;
        [Edge::new(a, b), Edge::new(b, c), Edge::new(c, a)]
    }

    fn aabb(&self) -> Aabb {
        let [a, b, c] = self.points;
        let corner = |point: Vec3| Vector::new(point.x, point.y, point.z);
        Aabb::new(corner(a.min(b).min(c)), corner(a.max(b).max(c)))
    }

    fn touches(&self, other: &Self) -> bool {
        self.positions
            .iter()
            .any(|position| other.positions.contains(position))
    }

    fn crosses(&self, other: &Self) -> bool {
        let origin = self.points[0].as_dvec3();
        let ours = self.points.map(|point| point.as_dvec3() - origin);
        let theirs = other.points.map(|point| point.as_dvec3() - origin);
        let magnitude = self
            .points
            .iter()
            .chain(&other.points)
            .map(|point| f64::from(point.abs().max_element()))
            .fold(0.0, f64::max);
        let tolerance = magnitude * TOUCH_TOLERANCE;
        let line = normal(ours).cross(normal(theirs)).normalize_or_zero();
        let (Some(ours), Some(theirs)) = (
            Span::on_plane(ours, theirs, line, tolerance),
            Span::on_plane(theirs, ours, line, tolerance),
        ) else {
            return false;
        };
        ours.end.min(theirs.end) - ours.start.max(theirs.start) > tolerance
    }
}

struct Span {
    start: f64,
    end: f64,
}

impl Span {
    fn on_plane(
        triangle: [DVec3; 3],
        plane: [DVec3; 3],
        line: DVec3,
        tolerance: f64,
    ) -> Option<Self> {
        let up = normal(plane);
        let heights = triangle.map(|point| {
            let height = up.dot(point - plane[0]);
            if height.abs() <= tolerance {
                0.0
            } else {
                height
            }
        });
        let above = heights.iter().any(|height| *height > 0.0);
        let below = heights.iter().any(|height| *height < 0.0);
        if !above || !below {
            return None;
        }
        let mut span = Self {
            start: f64::INFINITY,
            end: f64::NEG_INFINITY,
        };
        for from in 0..3 {
            let to = (from + 1) % 3;
            if heights[from] == 0.0 {
                span.include(line.dot(triangle[from]));
            } else if heights[from] * heights[to] < 0.0 {
                let at = heights[from] / (heights[from] - heights[to]);
                span.include(line.dot(triangle[from].lerp(triangle[to], at)));
            }
        }
        Some(span)
    }

    fn include(&mut self, at: f64) {
        self.start = self.start.min(at);
        self.end = self.end.max(at);
    }
}

fn normal([a, b, c]: [DVec3; 3]) -> DVec3 {
    (b - a).cross(c - a).normalize_or_zero()
}

fn count_crossing(triangles: &[Triangle]) -> usize {
    let boxes: Vec<Aabb> = triangles.iter().map(Triangle::aabb).collect();
    let tree = Bvh::from_leaves(BvhBuildStrategy::Binned, &boxes);
    let mut crossing = vec![false; triangles.len()];
    for (index, triangle) in triangles.iter().enumerate() {
        for other in tree.intersect_aabb(&boxes[index]) {
            let other = other as usize;
            if other > index
                && !(crossing[index] && crossing[other])
                && !triangle.touches(&triangles[other])
                && triangle.crosses(&triangles[other])
            {
                crossing[index] = true;
                crossing[other] = true;
            }
        }
    }
    crossing.iter().filter(|crosses| **crosses).count()
}
