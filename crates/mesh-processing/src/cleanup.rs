use std::fmt::{self, Display};

use concerto_mesh::{Mesh, Vertex};
use glam::{DVec3, Vec3};

use crate::normals::CornerNormals;
use crate::tangents::fill_tangents;
use crate::topology::Topology;

/// The crease angle in degrees an importer uses when its settings give none.
pub const DEFAULT_CREASE_ANGLE: f32 = 60.0;

const OVERDRAW_THRESHOLD: f32 = 1.05;

/// Turns the raw triangles of a source file into a valid, indexed mesh.
///
/// [`run`](Self::run) drops triangles that have no area, a non-finite vertex or an index out of
/// range, fills in the normals and tangents the source lacks, merges vertices that are equal in
/// every attribute, and orders triangles and vertices for the GPU. The surface keeps its shape:
/// holes, flipped faces and crossing triangles are counted in the [`CleanupReport`], not repaired.
///
/// # Examples
///
/// ```
/// use concerto_mesh::{Mesh, Vertex};
/// use concerto_mesh_processing::MeshCleanup;
///
/// let corner = |x: f32, y: f32| Vertex {
///     pos_coords: [x, y, 0.0],
///     ..Default::default()
/// };
/// let mut mesh = Mesh {
///     vertices: vec![
///         corner(0.0, 0.0),
///         corner(1.0, 0.0),
///         corner(1.0, 1.0),
///         corner(0.0, 0.0),
///         corner(1.0, 1.0),
///         corner(0.0, 1.0),
///     ],
///     indices: (0..6).collect(),
/// };
///
/// let report = MeshCleanup::new(60.0)?.run(&mut mesh);
///
/// assert_eq!(report.before.vertices, 6);
/// assert_eq!(mesh.vertices.len(), 4);
/// assert_eq!(mesh.vertices[0].normal, [0.0, 0.0, 1.0]);
/// # Ok::<(), concerto_mesh_processing::InvalidCreaseAngle>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshCleanup {
    crease_angle: f32,
    has_normals: bool,
    has_tangents: bool,
    keeps_triangle_order: bool,
}

impl MeshCleanup {
    /// A cleanup of a mesh that has neither normals nor tangents.
    ///
    /// Computed normals are smooth between faces up to `crease_angle` degrees apart and split
    /// where the angle is larger: 0 shades every face flat, 180 smooths every edge.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidCreaseAngle`] when `crease_angle` is not within 0 to 180.
    pub fn new(crease_angle: f32) -> Result<Self, InvalidCreaseAngle> {
        if !(0.0..=180.0).contains(&crease_angle) {
            return Err(InvalidCreaseAngle(crease_angle));
        }
        Ok(Self {
            crease_angle,
            has_normals: false,
            has_tangents: false,
            keeps_triangle_order: false,
        })
    }

    /// Sets whether the source gave the vertices normals, which are then kept where usable.
    pub fn with_normals(mut self, has_normals: bool) -> Self {
        self.has_normals = has_normals;
        self
    }

    /// Sets whether the source gave the vertices tangents, which are then kept where usable.
    ///
    /// A tangent only means something beside the normal it was made for, so without
    /// [`with_normals`](Self::with_normals) the source's tangents are computed again.
    pub fn with_tangents(mut self, has_tangents: bool) -> Self {
        self.has_tangents = has_tangents;
        self
    }

    /// Sets whether triangles stay in the source's order.
    ///
    /// An alpha-blended mesh draws its triangles in order, so reordering them changes the picture.
    pub fn with_triangle_order_kept(mut self, kept: bool) -> Self {
        self.keeps_triangle_order = kept;
        self
    }

    /// Cleans `mesh` and returns what changed and what is still wrong with it.
    ///
    /// A mesh without one usable triangle comes out empty.
    pub fn run(&self, mesh: &mut Mesh) -> CleanupReport {
        let before = MeshSize::of(mesh);
        let mut corners = usable_corners(mesh);
        let normals = CornerNormals::new(&corners, self.crease_angle);
        let computed = normals.fill(&mut corners, self.has_normals);
        fill_tangents(&mut corners, |corner| {
            self.has_tangents && !computed[corner]
        });
        self.index(mesh, &corners);
        CleanupReport {
            before,
            after: MeshSize::of(mesh),
            topology: Topology::of(mesh),
        }
    }

    fn index(&self, mesh: &mut Mesh, corners: &[Vertex]) {
        if corners.is_empty() {
            mesh.vertices.clear();
            mesh.indices.clear();
            return;
        }
        let (count, mut indices) = meshopt::generate_vertex_remap(corners, None);
        let vertices = meshopt::remap_vertex_buffer(corners, count, &indices);
        if !self.keeps_triangle_order {
            let positions: Vec<[f32; 3]> =
                vertices.iter().map(|vertex| vertex.pos_coords).collect();
            meshopt::optimize_vertex_cache_in_place(&mut indices, count);
            meshopt::optimize_overdraw_in_place_decoder(
                &mut indices,
                &positions,
                OVERDRAW_THRESHOLD,
            );
        }
        mesh.vertices = meshopt::optimize_vertex_fetch(&mut indices, &vertices);
        mesh.indices = indices;
    }
}

/// The error of a crease angle outside 0 to 180 degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InvalidCreaseAngle(pub f32);

impl Display for InvalidCreaseAngle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "crease_angle must be from 0 to 180 degrees, got {}",
            self.0
        )
    }
}

impl std::error::Error for InvalidCreaseAngle {}

/// How many vertices and triangles a mesh has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshSize {
    /// The number of vertices.
    pub vertices: usize,
    /// The number of triangles.
    pub triangles: usize,
}

impl MeshSize {
    /// The size of `mesh`.
    pub fn of(mesh: &Mesh) -> Self {
        Self {
            vertices: mesh.vertices.len(),
            triangles: mesh.indices.len() / 3,
        }
    }
}

/// What a [`MeshCleanup`] did to a mesh, and the defects it left in it.
///
/// It displays as one line for a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupReport {
    /// The mesh's size as the source gave it.
    pub before: MeshSize,
    /// The mesh's size now.
    pub after: MeshSize,
    /// The defects the cleaned mesh has.
    pub topology: Topology,
}

impl Display for CleanupReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} -> {} vertices, {} -> {} triangles; {}",
            self.before.vertices,
            self.after.vertices,
            self.before.triangles,
            self.after.triangles,
            self.topology
        )
    }
}

fn usable_corners(mesh: &Mesh) -> Vec<Vertex> {
    let mut corners = Vec::with_capacity(mesh.indices.len());
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let [Some(a), Some(b), Some(c)] = triangle.map(|index| mesh.vertices.get(index as usize))
        else {
            continue;
        };
        let triangle = [a, b, c];
        if triangle.iter().all(|vertex| is_finite(vertex)) && has_area(triangle) {
            corners.extend(triangle.map(with_positive_zeros));
        }
    }
    corners
}

fn is_finite(vertex: &Vertex) -> bool {
    vertex
        .pos_coords
        .iter()
        .chain(&vertex.uv_coords)
        .chain(&vertex.bone_weights)
        .all(|value| value.is_finite())
}

fn has_area(triangle: [&Vertex; 3]) -> bool {
    let [a, b, c] = triangle.map(|vertex| Vec3::from(vertex.pos_coords).as_dvec3());
    (b - a).cross(c - a) != DVec3::ZERO
}

fn with_positive_zeros(vertex: &Vertex) -> Vertex {
    Vertex {
        pos_coords: vertex.pos_coords.map(|value| value + 0.0),
        uv_coords: vertex.uv_coords.map(|value| value + 0.0),
        normal: vertex.normal.map(|value| value + 0.0),
        tangent: vertex.tangent.map(|value| value + 0.0),
        bitangent: vertex.bitangent.map(|value| value + 0.0),
        bone_indices: vertex.bone_indices,
        bone_weights: vertex.bone_weights.map(|value| value + 0.0),
    }
}
