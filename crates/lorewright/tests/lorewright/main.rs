//! Tests of importing a Lorewright world and of querying it.

use std::path::{Path, PathBuf};

use concerto_app::{
    App,
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin},
};
use concerto_asset_import::{ImportContext, ImportError, Importer, NoSettings};
use concerto_foundation::assets::{asset_server::AssetServer, asset_store::AssetStore};
use concerto_lorewright::{LoreDatabase, LoreImporter, LorewrightPlugin};

mod queries;
mod refusals;

fn import(source: &Path) -> Result<Vec<u8>, ImportError> {
    let mut ctx = ImportContext::new(PathBuf::from("assets/world.lore"));
    LoreImporter.import(source, &NoSettings {}, None, &mut ctx)?;
    Ok(ctx.into_parts().sub_assets.remove(0).bytes)
}

fn with_saltreach(test: impl FnOnce(&LoreDatabase)) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/saltreach.lore");
    let lore: LoreDatabase = bincode::deserialize(&import(&source).unwrap()).unwrap();
    let mut app = App::new();
    app.register_plugin(MainSchedulePlugin)
        .register_plugin(TimePlugin)
        .register_plugin(AssetManagerPlugin)
        .register_plugin(LorewrightPlugin);
    app.finish_plugin_build();
    let handle = app.get_resource::<AssetServer>().unwrap().add(lore);
    app.update();
    let store = app.get_resource::<AssetStore<LoreDatabase>>().unwrap();
    test(store.get(&handle).expect("the world loads"));
}
