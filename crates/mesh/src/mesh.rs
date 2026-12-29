use concerto_ecs::{
    reflect::{ReflectComponent, ReflectSceneComponent},
    Component,
};
use concerto_foundation::assets::{handle::AssetHandle, Asset, LoadableAsset};
use concerto_reflect::{Reflect, ReflectDefault};
use glam::{Mat4, Vec3};

use crate::{lod::MeshLod, vertex::Vertex};

/// An indexed triangle mesh.
#[derive(Asset, Default, concerto_asset_format::Tagged)]
pub struct Mesh {
    /// The vertices, in mesh-local space.
    pub vertices: Vec<Vertex>,
    /// Three indices into `vertices` per triangle.
    pub indices: Vec<u32>,
    /// The coarser versions of the mesh, from the finest to the coarsest.
    ///
    /// The full-detail triangles are in `indices`, not here. Empty when the mesh has no levels of
    /// detail.
    #[tagged(default)]
    pub lods: Vec<MeshLod>,
}

/// An axis-aligned bounding box in mesh-local or world space.
#[derive(Debug, Clone, Copy, PartialEq, Component)]
pub struct Aabb {
    /// The corner with the smallest coordinate on each axis.
    pub min: Vec3,
    /// The corner with the largest coordinate on each axis.
    pub max: Vec3,
}

impl Aabb {
    /// Returns the point midway between the corners.
    pub fn center(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Returns the full size of the box on each axis.
    pub fn extent(self) -> Vec3 {
        self.max - self.min
    }

    /// The world-space box containing all eight corners transformed by `transform`.
    ///
    /// It remains correct for rotation and non-uniform scale.
    pub fn transformed(self, transform: Mat4) -> Self {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for x in [self.min.x, self.max.x] {
            for y in [self.min.y, self.max.y] {
                for z in [self.min.z, self.max.z] {
                    let point = transform.transform_point3(Vec3::new(x, y, z));
                    min = min.min(point);
                    max = max.max(point);
                }
            }
        }
        Self { min, max }
    }
}

impl LoadableAsset for Mesh {}

impl Mesh {
    /// Creates a mesh without levels of detail from its vertices and three indices per triangle.
    pub fn new(vertices: Vec<Vertex>, indices: Vec<u32>) -> Self {
        Self {
            vertices,
            indices,
            ..Default::default()
        }
    }

    /// Computes this mesh's local-space bounds from its vertex positions.
    ///
    /// Returns `None` for an empty mesh. Callers that inspect the same loaded
    /// asset repeatedly should cache this value by asset id.
    pub fn local_aabb(&self) -> Option<Aabb> {
        let first = self.vertices.first()?;
        let mut min = Vec3::from(first.pos_coords);
        let mut max = min;
        for vertex in &self.vertices[1..] {
            let point = Vec3::from(vertex.pos_coords);
            min = min.min(point);
            max = max.max(point);
        }
        Some(Aabb { min, max })
    }
}

/// Draws a [`Mesh`] at the entity's transform.
#[derive(Component, Reflect, Default)]
#[reflect(Component, Default, SceneComponent)]
pub struct MeshComponent {
    /// The mesh to draw.
    pub handle: AssetHandle<Mesh>,
}
