use concerto_app::{plugins::Plugin, App};

use crate::network::Network;

/// Registers the [`Network`] asset. It needs an `AssetServer`.
pub struct NeuralPlugin;

impl Plugin for NeuralPlugin {
    fn build(&self, app: &mut App) {
        app.register_asset::<Network>();
    }
}
