/// One level of detail of a [`Mesh`](crate::Mesh): a coarser set of triangles over the same vertices.
#[derive(Default, concerto_asset_format::Tagged)]
pub struct MeshLod {
    /// Three indices into the mesh's [`vertices`](crate::Mesh::vertices) per triangle.
    pub indices: Vec<u32>,
}
