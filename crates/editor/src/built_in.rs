use concerto_foundation::assets::{Asset, AssetId};
use concerto_mesh::{Mesh, shapes::BuiltInMesh};

/// An asset the engine keeps loaded under a fixed id, which no file holds and the catalogue lacks.
#[derive(Clone, Copy)]
pub(crate) struct BuiltInAsset {
    /// The fixed id a handle to the asset holds.
    pub(crate) id: AssetId,
    /// The name shown where a file's address would be, such as `engine/cube`.
    pub(crate) name: &'static str,
    /// The asset's kind, as [`Asset::name`] gives it.
    pub(crate) kind: &'static str,
}

impl BuiltInAsset {
    /// Every built-in asset: the meshes of [`concerto_mesh::shapes`].
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        BuiltInMesh::all().iter().map(|mesh| Self {
            id: mesh.id,
            name: mesh.name,
            kind: Mesh::name(),
        })
    }

    /// The built-in asset with `id`, or `None` when `id` names something else.
    pub(crate) fn of(id: AssetId) -> Option<Self> {
        Self::all().find(|asset| asset.id == id)
    }

    /// The built-in assets of `kind`.
    pub(crate) fn of_kind(kind: &str) -> impl Iterator<Item = Self> {
        Self::all().filter(move |asset| asset.kind == kind)
    }
}
