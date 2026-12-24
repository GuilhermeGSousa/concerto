use concerto_app::{plugins::Plugin, App};
use concerto_ecs::resource::Resource;
use concerto_foundation::assets::{asset_server::AssetServer, handle::AssetHandle};
use concerto_mesh::{shapes, Mesh};
use glam::Vec3;

/// The handles that keep the built-in meshes of [`concerto_mesh::shapes`] loaded for the `App`'s life.
#[derive(Resource)]
pub struct Shapes {
    /// The unit cube, under [`shapes::CUBE`].
    pub cube: AssetHandle<Mesh>,
    /// The unit cylinder, under [`shapes::CYLINDER`].
    pub cylinder: AssetHandle<Mesh>,
}

/// Puts the built-in meshes of [`concerto_mesh::shapes`] in the store under their fixed ids.
///
/// A scene that names one of those ids loads only in an `App` with this plugin, since the meshes
/// are in no file. Register it after [`RenderPlugin`](crate::plugin::RenderPlugin), which
/// registers [`Mesh`] as an asset.
///
/// # Panics
///
/// Panics during [`build`](Plugin::build) if the `App` has no [`AssetServer`] or [`Mesh`] is not
/// a registered asset.
pub struct ShapesPlugin;

impl Plugin for ShapesPlugin {
    fn build(&self, app: &mut App) {
        let server = app
            .get_resource::<AssetServer>()
            .expect("ShapesPlugin needs an AssetServer; register AssetManagerPlugin first");
        let shapes = Shapes {
            cube: server.insert_loaded(shapes::CUBE, Mesh::cuboid(Vec3::ONE)),
            cylinder: server.insert_loaded(shapes::CYLINDER, Mesh::cylinder(0.5, 0.5, 32)),
        };
        app.insert_resource(shapes);
    }
}
