use concerto_app::{App, Plugin};

use crate::LoreDatabase;

/// Lets a game load [`LoreDatabase`]s. It needs an `AssetServer`.
pub struct LorewrightPlugin;

impl Plugin for LorewrightPlugin {
    fn build(&self, app: &mut App) {
        app.register_asset::<LoreDatabase>();
    }
}
