use std::mem::offset_of;

use anyhow::ensure;
use concerto_mesh::{Mesh, Vertex, lod::MeshLod};
use meshopt::{SimplifyOptions, VertexDataAdapter};

const MAX_LODS: usize = 4;
const MAX_ERROR: f32 = 0.05;
const MAX_KEPT_FRACTION: f32 = 0.85;

const FIRST_ATTRIBUTE: usize = offset_of!(Vertex, uv_coords) / size_of::<f32>();
const UV_WEIGHT: f32 = 1.0;
const NORMAL_WEIGHT: f32 = 0.5;
const ATTRIBUTE_WEIGHTS: [f32; 5] = [
    UV_WEIGHT,
    UV_WEIGHT,
    NORMAL_WEIGHT,
    NORMAL_WEIGHT,
    NORMAL_WEIGHT,
];
const _: () = assert!(
    offset_of!(Vertex, normal) == offset_of!(Vertex, uv_coords) + size_of::<[f32; 2]>(),
    "the attribute weights expect the normal right after the texture coordinates"
);

/// Fills in a mesh's levels of detail.
///
/// [`run`](Self::run) makes up to four levels, each with about half the triangles of the one
/// before it, that keep the shape, the texture coordinates and the normals as close as they can.
/// Every level indexes the mesh's own vertices, so run it after [`MeshCleanup`], which reorders
/// them.
///
/// [`MeshCleanup`]: crate::MeshCleanup
///
/// # Examples
///
/// ```
/// use concerto_mesh::Mesh;
/// use concerto_mesh_processing::MeshLodsBuilder;
///
/// let mut mesh = Mesh::uv_sphere(1.0, 32, 64);
/// MeshLodsBuilder::default().run(&mut mesh)?;
///
/// assert!(mesh.lods[0].indices.len() < mesh.indices.len());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct MeshLodsBuilder {
    options: SimplifyOptions,
}

impl MeshLodsBuilder {
    /// Replaces the options that steer the simplifier.
    ///
    /// The default is `Sparse`, `ErrorClamped`, `LockBorder` and `Prune`: open borders stay in
    /// place, and small disconnected parts may disappear.
    pub fn with_options(mut self, options: SimplifyOptions) -> Self {
        self.options = options;
        self
    }

    /// Replaces the levels of detail of `mesh`, from the finest to the coarsest.
    ///
    /// The vertices and the full-detail indices stay as they are. There are fewer levels, or none,
    /// when the mesh cannot lose more triangles without visibly changing.
    ///
    /// # Errors
    ///
    /// Returns an error, and leaves `mesh` alone, when its indices are not whole triangles or one
    /// is out of range of its vertices.
    pub fn run(&self, mesh: &mut Mesh) -> anyhow::Result<()> {
        ensure!(
            mesh.indices.len().is_multiple_of(3),
            "{} indices do not make whole triangles",
            mesh.indices.len()
        );
        if let Some(&last) = mesh.indices.iter().max() {
            ensure!(
                (last as usize) < mesh.vertices.len(),
                "index {last} is out of range of {} vertices",
                mesh.vertices.len()
            );
        }

        mesh.lods = self.simplify(mesh)?;
        Ok(())
    }

    fn simplify(&self, mesh: &Mesh) -> anyhow::Result<Vec<MeshLod>> {
        let mut lods: Vec<MeshLod> = Vec::new();
        if mesh.indices.is_empty() {
            return Ok(lods);
        }
        let positions = VertexDataAdapter::new(
            bytemuck::cast_slice(&mesh.vertices),
            size_of::<Vertex>(),
            offset_of!(Vertex, pos_coords),
        )?;
        let attributes = &bytemuck::cast_slice::<Vertex, f32>(&mesh.vertices)[FIRST_ATTRIBUTE..];
        let unlocked = vec![false; mesh.vertices.len()];

        while lods.len() < MAX_LODS {
            let finer = lods.last().map_or(&mesh.indices, |lod| &lod.indices);
            let indices = meshopt::simplify_with_attributes_and_locks(
                finer,
                &positions,
                attributes,
                &ATTRIBUTE_WEIGHTS,
                size_of::<Vertex>(),
                &unlocked,
                finer.len() / 6 * 3,
                MAX_ERROR,
                self.options,
                None,
            );
            let most_kept = finer.len() as f32 * MAX_KEPT_FRACTION;
            if indices.is_empty() || indices.len() as f32 > most_kept {
                break;
            }
            lods.push(MeshLod { indices });
        }
        Ok(lods)
    }
}

impl Default for MeshLodsBuilder {
    fn default() -> Self {
        Self {
            options: SimplifyOptions::Sparse
                | SimplifyOptions::ErrorClamped
                | SimplifyOptions::LockBorder
                | SimplifyOptions::Prune,
        }
    }
}
