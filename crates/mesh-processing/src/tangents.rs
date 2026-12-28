use bevy_mikktspace::{Geometry, TangentSpace, generate_tangents};
use concerto_mesh::Vertex;
use glam::Vec3;

use crate::normals::is_direction;

pub(crate) fn fill_tangents(corners: &mut [Vertex], is_given: impl Fn(usize) -> bool) {
    let missing: Vec<bool> = corners
        .iter()
        .enumerate()
        .map(|(corner, vertex)| !is_given(corner) || !has_usable_tangent(vertex))
        .collect();
    if !missing.contains(&true) {
        return;
    }
    let has_uvs = corners.iter().any(|vertex| vertex.uv_coords != [0.0; 2]);
    let mut soup = Soup {
        corners,
        missing: &missing,
    };
    soup.clear_missing();
    if has_uvs {
        generate_tangents(&mut soup).expect("tangent generation has no failing case");
    }
    soup.fill_undefined();
}

fn has_usable_tangent(vertex: &Vertex) -> bool {
    let normal = Vec3::from(vertex.normal);
    is_direction(normal.cross(Vec3::from(vertex.tangent)))
        && is_direction(normal.cross(Vec3::from(vertex.bitangent)))
}

fn set_tangent(vertex: &mut Vertex, tangent: Vec3, handedness: f32) {
    let bitangent = Vec3::from(vertex.normal).cross(tangent) * handedness;
    vertex.tangent = (tangent + 0.0).into();
    vertex.bitangent = (bitangent + 0.0).into();
}

struct Soup<'a> {
    corners: &'a mut [Vertex],
    missing: &'a [bool],
}

impl Soup<'_> {
    fn corner(&self, face: usize, corner: usize) -> &Vertex {
        &self.corners[face * 3 + corner]
    }

    fn missing_corners(&mut self) -> impl Iterator<Item = &mut Vertex> {
        self.corners
            .iter_mut()
            .zip(self.missing)
            .filter(|(_, missing)| **missing)
            .map(|(vertex, _)| vertex)
    }

    fn clear_missing(&mut self) {
        for vertex in self.missing_corners() {
            vertex.tangent = [0.0; 3];
            vertex.bitangent = [0.0; 3];
        }
    }

    fn fill_undefined(&mut self) {
        for vertex in self.missing_corners() {
            if !has_usable_tangent(vertex) {
                let normal = Vec3::from(vertex.normal);
                set_tangent(vertex, normal.any_orthonormal_vector(), 1.0);
            }
        }
    }
}

impl Geometry for Soup<'_> {
    fn num_faces(&self) -> usize {
        self.corners.len() / 3
    }

    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }

    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.corner(face, vert).pos_coords
    }

    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.corner(face, vert).normal
    }

    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.corner(face, vert).uv_coords
    }

    fn set_tangent(&mut self, tangent_space: Option<TangentSpace>, face: usize, vert: usize) {
        let corner = face * 3 + vert;
        if let Some(space) = tangent_space.filter(|_| self.missing[corner]) {
            let [x, y, z, sign] = space.tangent_encoded();
            set_tangent(&mut self.corners[corner], Vec3::new(x, y, z), -sign);
        }
    }
}
