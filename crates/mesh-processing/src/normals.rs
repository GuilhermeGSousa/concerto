use concerto_mesh::Vertex;
use glam::{DVec3, Vec3};

const CREASE_TOLERANCE: f32 = 1e-5;
const MIN_LENGTH_SQUARED: f32 = 1e-12;

pub(crate) struct CornerNormals {
    faces: Vec<Vec3>,
    angles: Vec<f32>,
    positions: PositionGroups,
    crease_cosine: f32,
}

impl CornerNormals {
    pub(crate) fn new(corners: &[Vertex], crease_angle: f32) -> Self {
        let mut faces = Vec::with_capacity(corners.len() / 3);
        let mut angles = Vec::with_capacity(corners.len());
        for triangle in corners.as_chunks::<3>().0 {
            let points = triangle.map(|vertex| Vec3::from(vertex.pos_coords).as_dvec3());
            faces.push(face_normal(points));
            angles.extend([0, 1, 2].map(|corner| corner_angle(points, corner)));
        }
        Self {
            faces,
            angles,
            positions: PositionGroups::new(corners),
            crease_cosine: crease_angle.to_radians().cos(),
        }
    }

    pub(crate) fn fill(&self, corners: &mut [Vertex], has_normals: bool) -> Vec<bool> {
        corners
            .iter_mut()
            .enumerate()
            .map(|(corner, vertex)| {
                let given = Vec3::from(vertex.normal);
                let kept = has_normals && is_direction(given);
                let normal = if kept {
                    given.normalize()
                } else {
                    self.smooth(corner)
                };
                if !kept || !given.is_normalized() {
                    vertex.normal = (normal + 0.0).into();
                }
                !kept
            })
            .collect()
    }

    fn smooth(&self, corner: usize) -> Vec3 {
        let face = self.faces[corner / 3];
        let sum: Vec3 = self
            .positions
            .sharing(corner)
            .iter()
            .map(|&other| other as usize)
            .filter(|other| {
                self.faces[other / 3].dot(face) >= self.crease_cosine - CREASE_TOLERANCE
            })
            .map(|other| self.faces[other / 3] * self.angles[other])
            .sum();
        if is_direction(sum) {
            sum.normalize()
        } else {
            face
        }
    }
}

pub(crate) fn is_direction(vector: Vec3) -> bool {
    vector.is_finite() && vector.length_squared() > MIN_LENGTH_SQUARED
}

struct PositionGroups {
    group_of: Vec<u32>,
    starts: Vec<u32>,
    corners: Vec<u32>,
}

impl PositionGroups {
    fn new(corners: &[Vertex]) -> Self {
        let group_of = position_ids(corners, None);
        let groups = group_of.iter().max().map_or(0, |last| *last as usize + 1);
        let mut starts = vec![0u32; groups + 1];
        for &group in &group_of {
            starts[group as usize + 1] += 1;
        }
        for group in 0..groups {
            starts[group + 1] += starts[group];
        }
        let mut next = starts.clone();
        let mut sorted = vec![0u32; group_of.len()];
        for (corner, &group) in group_of.iter().enumerate() {
            sorted[next[group as usize] as usize] = corner as u32;
            next[group as usize] += 1;
        }
        Self {
            group_of,
            starts,
            corners: sorted,
        }
    }

    fn sharing(&self, corner: usize) -> &[u32] {
        let group = self.group_of[corner] as usize;
        &self.corners[self.starts[group] as usize..self.starts[group + 1] as usize]
    }
}

pub(crate) fn position_ids(vertices: &[Vertex], indices: Option<&[u32]>) -> Vec<u32> {
    if vertices.is_empty() {
        return Vec::new();
    }
    let positions: Vec<[f32; 3]> = vertices.iter().map(|vertex| vertex.pos_coords).collect();
    meshopt::generate_vertex_remap(&positions, indices).1
}

fn face_normal([a, b, c]: [DVec3; 3]) -> Vec3 {
    (b - a).cross(c - a).normalize().as_vec3()
}

fn corner_angle(points: [DVec3; 3], corner: usize) -> f32 {
    let at = points[corner];
    let next = points[(corner + 1) % 3] - at;
    let previous = points[(corner + 2) % 3] - at;
    next.angle_between(previous) as f32
}
