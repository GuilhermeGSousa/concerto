use concerto_foundation::assets::AssetId;

/// The id of the unit cube, `engine/cube`: [`Mesh::cuboid`](crate::Mesh::cuboid) of size 1 on each axis.
pub const CUBE: AssetId = AssetId::from_bytes([
    182, 45, 57, 111, 228, 175, 68, 27, 132, 230, 241, 46, 229, 171, 67, 231,
]);

/// The id of the unit cylinder, `engine/cylinder`: [`Mesh::cylinder`](crate::Mesh::cylinder) of diameter 1 and height 1, with 32 segments.
pub const CYLINDER: AssetId = AssetId::from_bytes([
    32, 10, 2, 51, 36, 235, 67, 115, 173, 125, 200, 231, 174, 116, 44, 70,
]);

static ALL: [BuiltInMesh; 2] = [
    BuiltInMesh {
        id: CUBE,
        name: "engine/cube",
    },
    BuiltInMesh {
        id: CYLINDER,
        name: "engine/cylinder",
    },
];

/// A mesh the engine puts in the store under a fixed id, with the name tools show for it.
///
/// It has no file and no entry in the content registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltInMesh {
    /// The fixed id a scene saves in a handle to the mesh.
    pub id: AssetId,
    /// The name that stands for the mesh where a file's address would, such as `engine/cube`.
    pub name: &'static str,
}

impl BuiltInMesh {
    /// The built-in mesh with `id`, or `None` when `id` names something else.
    pub fn of(id: AssetId) -> Option<&'static BuiltInMesh> {
        Self::all().iter().find(|mesh| mesh.id == id)
    }

    /// Every built-in mesh.
    pub fn all() -> &'static [BuiltInMesh] {
        &ALL
    }
}
