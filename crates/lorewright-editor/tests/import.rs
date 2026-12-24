//! A Lorewright world goes through the editor's importers into an asset a game reads.
use std::path::Path;
use std::time::{Duration, Instant};

use concerto_app::{
    App,
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin},
};
use concerto_editor::import::ImportPlugin;
use concerto_foundation::assets::{
    AssetId, ContentAssetRoot, asset_server::AssetServer, asset_store::AssetStore,
    registry::AssetRegistry,
};
use concerto_import::{Importers, config::ContentConfig};
use concerto_lorewright::{LoreAudience, LoreDatabase, LoreNote, LorewrightPlugin};

fn import(project: &Path) -> AssetId {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../lorewright/tests/fixtures/saltreach.lore");
    let mut editor = App::new();
    editor.register_plugin(ImportPlugin);
    concerto_lorewright_editor::install(&mut editor);
    let imported = editor
        .get_resource::<Importers>()
        .expect("the editor holds its importers")
        .import_source_into(
            &source,
            "assets/saltreach.lore",
            project,
            &ContentConfig::default(),
            Default::default(),
        )
        .expect("import succeeds");
    let [asset] = imported.assets.as_slice() else {
        panic!("a world is one asset, not {}", imported.assets.len());
    };
    assert_eq!(asset.location(), "content/saltreach/lore.gasset");
    asset.id
}

fn names<'a>(notes: impl Iterator<Item = LoreNote<'a>>) -> Vec<&'a str> {
    notes.map(|note| note.name()).collect()
}

#[test]
fn a_lorewright_world_imports_to_one_asset_whose_notes_a_game_reads_and_follows() {
    let project = tempfile::tempdir().unwrap();
    let id = import(project.path());
    assert_eq!(import(project.path()), id, "a re-import keeps the id");

    let mut app = App::new();
    app.register_plugin(MainSchedulePlugin)
        .register_plugin(TimePlugin)
        .register_plugin(AssetManagerPlugin)
        .register_plugin(LorewrightPlugin);
    app.finish_plugin_build();
    app.update();
    let server = app.get_resource::<AssetServer>().unwrap().clone();
    server.publish_content_source(
        ContentAssetRoot::Directory(project.path().to_path_buf()),
        AssetRegistry::from_content_tree(project.path(), "content", "gasset").unwrap(),
    );
    let handle = server.load::<LoreDatabase>(id);
    let started = Instant::now();
    while server.is_loading() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "load timed out"
        );
        std::thread::sleep(Duration::from_millis(1));
        app.update();
    }
    app.update();
    let store = app.get_resource::<AssetStore<LoreDatabase>>().unwrap();
    let lore = store.get(&handle).expect("the world loads");

    assert_eq!(lore.audience(), LoreAudience::Gm);
    assert_eq!(lore.notes().count(), 37);

    let city = lore.note("harrowmouth").unwrap();
    assert_eq!(city.path(), "Places/Harrowmouth.md");
    assert!(city.has_trait("Settlement"));
    assert_eq!(city.value("size"), Some("city"));
    assert_eq!(city.link("province"), lore.note("Greyfen"));
    assert_eq!(names(city.text_links()), ["The Drowning"]);
    assert!(city.text().starts_with("# Harrowmouth\n\n## Overview"));
    assert!(names(city.linked_from()).contains(&"Isolde Marrin"));

    let oda = lore.note("Oda Fenn").unwrap();
    assert_eq!(
        oda.values("friends").collect::<Vec<_>>(),
        ["Vel", "Vel", "The Heir", "Nobody Yet", "Wren Marrin"]
    );
    let friends: Vec<&str> = oda.links("friends").map(|note| note.path()).collect();
    assert_eq!(
        friends,
        ["Extras/Vel.md", "Old/Vel.md", "Story/The Heir.md"]
    );

    let old = lore.note("Old/Vel").unwrap();
    assert_eq!(old.number("population"), Some(120.0));
    assert_eq!(lore.note("Vel"), lore.note("Extras/Vel.md"));
    assert_eq!(lore.note("Atlantis"), None);
}
