use concerto_ecs::{
    CommandQueue, Entity, IntoSystem, Query, Res, System, World,
    entity::hierarchy::{ChildOf, Children},
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
};
use concerto_editor::asset_picker::{
    AssetPickerMenu, asset_name, open_asset_menu, picker_button, picker_caret, picker_label,
};
use concerto_editor::metrics::EditorMetrics;
use concerto_foundation::assets::{AssetId, registry::AssetRegistry};
use concerto_ui::{anchor::UIAnchoredPanel, items::UIItemActivated, theme::UITheme};

fn pick(_: AssetId) -> Listener<UIItemActivated> {
    (|_: On<UIItemActivated>| {}).into_listener()
}

fn open_menu(
    mut menus: Query<(Entity, &mut AssetPickerMenu, &mut UIAnchoredPanel)>,
    registry: Res<AssetRegistry>,
    theme: Res<UITheme>,
    metrics: Res<EditorMetrics>,
    buttons: Query<Entity>,
    mut cmd: CommandQueue,
) {
    let button = buttons.iter().next().unwrap();
    open_asset_menu(
        button, "Skeleton", None, None, pick, &mut menus, &registry, &theme, &metrics, &mut cmd,
    );
}

#[test]
fn an_extension_crate_opens_the_shared_asset_menu_and_reaches_the_pickers_parts() {
    let mut world = World::new();
    world.register_component::<ChildOf>();
    world.register_component::<Children>();
    world.insert_resource(AssetRegistry::default());
    world.insert_resource(UITheme::default());
    world.insert_resource(EditorMetrics::default());
    let theme = UITheme::default();
    world.spawn(picker_button(&theme));
    let _ = picker_label(&theme);
    let _ = picker_caret(&theme);
    let _ = asset_name(&AssetRegistry::default(), AssetId::new());
    let mut system = open_menu.into_system();
    system.initialize(&mut world);

    system.run_and_apply((), &mut world);

    assert_eq!(
        world
            .query::<&AssetPickerMenu, ()>()
            .iter(&mut world)
            .count(),
        1
    );
}
