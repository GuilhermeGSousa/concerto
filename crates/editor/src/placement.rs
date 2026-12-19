//! Placing assets in the open scene: which kinds can be placed, the `place_asset` MCP tool, and dragging a content tile into the viewport.
use concerto_app::{
    App, PlaceableAssets, Plugin,
    schedule_groups::{LateUpdate, Update},
};
use concerto_ecs::{
    Component, Entity, IntoSystemConfig, Query, Res, ResMut, Resource,
    command::CommandQueue,
    component::name::Name,
    events::event_reader::EventReader,
    query::filter::With,
    signal::{On, lifecycle::Add, listener::IntoListener},
};
use concerto_foundation::assets::{AssetId, registry::AssetRegistry};
use concerto_mcp::{AppMcpExt, McpTool, Needs, PendingCall, ToolCalls, ToolError, ToolRegistry};
use concerto_ui::node::UILayout;
use glam::Vec3;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    asset_editor::ActiveEditor,
    content::ContentAsset,
    drag_drop::{DragDropAppExt, DragSource, DropTarget, Dropped},
    entity_ids::{SceneEntities, resolve},
    hosted::{EditTarget, EditWorld, EditWorldSignals, HostRole, Hosted, HostedApp, PlayState},
    import_fold::shown_name,
    inspector::WriteRefusal,
    scene::SceneOpened,
    tools::placement::{AssetPlaced, FitReport, PlaceAsset, PlaceAt},
    viewport::ViewportRegion,
};

/// Places assets in the open scene: keeps [`PlaceableKinds`] and, when the editor serves MCP, adds the `place_asset` tool.
pub struct AssetPlacementPlugin;

impl Plugin for AssetPlacementPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(PlaceableKinds::default())
            .add_drag_payload::<AssetDrag>()
            .add_system(Update, note_placeable_kinds)
            .add_system(Update, offer_placeable_tiles.after(note_placeable_kinds))
            .add_listener(take_asset_drops);
    }

    fn finish(&self, app: &mut App) {
        if app.get_resource::<ToolRegistry>().is_none() {
            return;
        }
        app.add_tool::<PlaceAssetArgs, _>(
            McpTool::new("place_asset").needs(Needs::Scene),
            place_asset,
        )
        .add_system(LateUpdate, answer_placements);
    }
}

/// What a content tile of a placeable asset carries while it is dragged; dropped on the viewport, the asset is placed under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetDrag {
    /// The asset being dragged.
    pub id: AssetId,
}

/// The asset kinds the recipe registered with `register_placeable_asset`, as of the last scene opened; empty before any has.
#[derive(Resource, Default)]
pub struct PlaceableKinds(Vec<&'static str>);

impl PlaceableKinds {
    /// Whether assets of the kind named `kind` can be placed.
    pub fn contains(&self, kind: &str) -> bool {
        self.0.contains(&kind)
    }

    /// The kinds, in the order the recipe registered them.
    pub fn iter(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.0.iter().copied()
    }
}

fn note_placeable_kinds(
    mut opened: EventReader<SceneOpened>,
    hosted: Query<&HostedApp>,
    mut kinds: ResMut<PlaceableKinds>,
) {
    for event in opened.read() {
        let Some(app) = hosted
            .get_entity(event.document)
            .filter(|app| app.role() == HostRole::Edit)
        else {
            continue;
        };
        let found: Vec<&'static str> = app
            .world()
            .get_resource::<PlaceableAssets>()
            .map(|placeable| placeable.iter().map(|kind| kind.kind).collect())
            .unwrap_or_default();
        if kinds.0 != found {
            kinds.0 = found;
        }
    }
}

fn offer_placeable_tiles(
    kinds: Res<PlaceableKinds>,
    registry: Res<AssetRegistry>,
    active: Res<ActiveEditor>,
    states: Query<&PlayState>,
    tiles: Query<(Entity, &ContentAsset, Option<&DragSource<AssetDrag>>)>,
    mut cmd: CommandQueue,
) {
    let playing = active
        .0
        .and_then(|document| states.get_entity(document))
        .is_some_and(|state| state.is_on());
    for (tile, asset, source) in tiles.iter() {
        let wanted = registry
            .get(asset.id)
            .filter(|entry| !playing && kinds.contains(&entry.kind))
            .map(|entry| DragSource::new(AssetDrag { id: entry.id }, shown_name(entry)));
        match (source, wanted) {
            (None, Some(wanted)) => cmd.insert(wanted, tile),
            (Some(source), wanted)
                if wanted.as_ref().is_none_or(|wanted| {
                    wanted.payload != source.payload || wanted.label != source.label
                }) =>
            {
                cmd.remove::<DragSource<AssetDrag>>(tile)
            }
            _ => {}
        }
    }
}

fn take_asset_drops(on: On<Add<ViewportRegion>>, mut cmd: CommandQueue) {
    cmd.insert(
        (
            DropTarget::<AssetDrag>::new(),
            place_dropped_asset.into_listener(),
        ),
        on.signal().entity,
    );
}

fn place_dropped_asset(
    on: On<Dropped<AssetDrag>>,
    regions: Query<&UILayout, With<ViewportRegion>>,
    mut scene: EditWorldSignals,
) {
    let Some(layout) = regions.get_entity(on.entity()) else {
        return;
    };
    let dropped = on.signal();
    scene.trigger(
        PlaceAsset::new(dropped.payload.id)
            .with_at(PlaceAt::Pointer(dropped.position - layout.rect.min)),
    );
}

/// Places an asset in the open scene as a new entity named as list_assets and the Asset Browser show the asset, its file's name or for an import's scene its source's, selects it, and answers `placed <name> as entity <id>`. With placements it places one entity per entry and answers one line per entry in the order given, that line or `refused: <reason>`, with the last one placed selected. With fit_to the answer adds a line, `fit scale 0.84 · fills 100% × 87% × 96% of 0.50 × 3.00 × 0.50 m`: the scale the asset got and how much of the target's size it fills along each of the target's axes. An asset dropped or fitted that has no mesh, has nothing below it, or does not get its bounds in time is refused and leaves no entity.
#[derive(Deserialize, JsonSchema)]
pub struct PlaceAssetArgs {
    /// The asset, by id or by content address such as content/props/crate.gasset or content/props/crate/scene.gasset#mesh/0, one list_assets marks placeable.
    pub asset: String,
    /// The parent, such as 42v3, as scene_tree shows it; the scene root without one.
    pub parent: Option<String>,
    /// Where the entity goes, [x, y, z] in world space; the parent's origin without one.
    pub position: Option<[f32; 3]>,
    /// Radians around world up, in world space, as set_camera reads it: a positive yaw turns left. Without one the entity is turned as its parent is.
    pub yaw: Option<f32>,
    /// The entity's scale on every axis in world space, a positive number; 1 is the asset's own size. Without one the entity is sized as its parent is.
    pub scale: Option<f32>,
    /// Several entities of the asset in one call, 1 to 256 entries of {position, yaw, scale}. Give it in place of position, yaw and scale.
    pub placements: Option<Vec<AssetPlacement>>,
    /// true rests the asset's lowest point on the first mesh of the scene straight below position, which needs no collider; give a position above the surface. With placements it applies to every entry, and no entry lands on another of the call.
    pub drop: Option<bool>,
    /// An entity to fit the asset into, such as 42v3, a greybox box for one: the asset is turned as that entity is, scaled on every axis to the largest size that stays inside its bounds, measured along its own axes, and put with its bottom centre on the entity's. The entity is not changed. Give it without position, yaw, scale, drop and placements.
    pub fit_to: Option<String>,
}

/// Where one entity of `place_asset`'s `placements` goes.
#[derive(Deserialize, JsonSchema)]
pub struct AssetPlacement {
    /// Where the entity goes, [x, y, z] in world space.
    pub position: [f32; 3],
    /// Radians around world up, in world space, as set_camera reads it: a positive yaw turns left. Without one the entity is turned as its parent is.
    pub yaw: Option<f32>,
    /// The entity's scale on every axis in world space, a positive number; 1 is the asset's own size. Without one the entity is sized as its parent is.
    pub scale: Option<f32>,
}

const MOST_PLACEMENTS: usize = 256;

impl PlaceAssetArgs {
    fn requests(
        &self,
        asset: AssetId,
        parent: Option<Entity>,
        fit_to: Option<Entity>,
    ) -> Result<Vec<PlaceAsset>, String> {
        let dropped = self.drop == Some(true);
        let alone = [
            self.position.map(|_| "position"),
            self.yaw.map(|_| "yaw"),
            self.scale.map(|_| "scale"),
        ];
        if let Some(target) = fit_to {
            let set = [
                dropped.then_some("drop"),
                self.placements.as_ref().map(|_| "placements"),
            ];
            if let Some(name) = alone.into_iter().chain(set).flatten().next() {
                return Err(format!(
                    "fit_to cannot be given with {name}: the fit decides where the asset goes, its turn and its size. Leave {name} out, or leave fit_to out to place the asset yourself."
                ));
            }
            return Ok(vec![PlaceAsset {
                parent,
                ..PlaceAsset::new(asset).with_fit_to(target)
            }]);
        }
        let Some(placements) = &self.placements else {
            if dropped && self.position.is_none() {
                return Err(
                    "drop needs a position to drop from: give position, a point above the surface, or placements."
                        .into(),
                );
            }
            return Self::request(asset, parent, self.position, self.yaw, self.scale)
                .map(|request| vec![request.with_drop(dropped)]);
        };
        if let Some(name) = alone.into_iter().flatten().next() {
            return Err(format!(
                "placements cannot be given with {name}: put each entity's {name} in its entry of placements, or leave placements out to place one entity."
            ));
        }
        if placements.is_empty() || placements.len() > MOST_PLACEMENTS {
            return Err(format!(
                "placements takes 1 to {MOST_PLACEMENTS} entries and got {}; split a longer list over several calls.",
                placements.len()
            ));
        }
        placements
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                Self::request(asset, parent, Some(entry.position), entry.yaw, entry.scale)
                    .map(|request| request.with_drop(dropped))
                    .map_err(|reason| format!("placements[{index}]: {reason}"))
            })
            .collect()
    }

    fn request(
        asset: AssetId,
        parent: Option<Entity>,
        position: Option<[f32; 3]>,
        yaw: Option<f32>,
        scale: Option<f32>,
    ) -> Result<PlaceAsset, String> {
        let at = match position.map(Vec3::from_array) {
            Some(position) if position.is_finite() => PlaceAt::Position(position),
            Some(_) => {
                return Err(
                    "position needs three finite numbers, [x, y, z] in world space.".into(),
                );
            }
            None => PlaceAt::Origin,
        };
        if yaw.is_some_and(|yaw| !yaw.is_finite()) {
            return Err(
                "yaw needs a finite number of radians; 0 leaves the asset unturned in world space, and leaving yaw out turns it as its parent is."
                    .into(),
            );
        }
        if scale.is_some_and(|scale| !(scale.is_finite() && scale > 0.0)) {
            return Err(
                "scale needs a positive finite number; 1 is the asset's own size in world space, and leaving scale out sizes it as its parent is."
                    .into(),
            );
        }
        Ok(PlaceAsset {
            parent,
            at,
            yaw,
            scale,
            ..PlaceAsset::new(asset)
        })
    }
}

#[derive(Component)]
struct Placing {
    document: Entity,
    listed: bool,
    entries: Vec<PlacingEntry>,
}

struct PlacingEntry {
    request: PlaceAsset,
    outcome: Option<Result<Entity, String>>,
    fit: Option<FitReport>,
}

impl Placing {
    fn awaits(&self, document: Entity, placed: &AssetPlaced) -> Option<usize> {
        self.entries.iter().position(|entry| {
            self.document == document && entry.outcome.is_none() && entry.request == placed.request
        })
    }

    fn answer(&self, name: impl Fn(Entity) -> String) -> Option<Result<String, ToolError>> {
        let outcomes: Vec<&Result<Entity, String>> = self
            .entries
            .iter()
            .map(|entry| entry.outcome.as_ref())
            .collect::<Option<_>>()?;
        if let (false, [Err(reason)]) = (self.listed, outcomes.as_slice()) {
            return Some(Err(WriteRefusal::refused(reason).into()));
        }
        let lines: Vec<String> = outcomes
            .into_iter()
            .map(|outcome| match outcome {
                Ok(entity) => format!(
                    "placed {} as entity {}",
                    name(*entity),
                    entity.to_id_string()
                ),
                Err(reason) => format!("refused: {reason}"),
            })
            .chain(
                self.entries
                    .iter()
                    .filter_map(|entry| entry.fit.map(|fit| fit.to_string())),
            )
            .collect();
        Some(Ok(lines.join("\n")))
    }

    fn reply(&self, pending: &PendingCall, names: &Query<&Name>) -> bool {
        let name = |entity| {
            names
                .get_entity(entity)
                .map_or("it", Name::as_str)
                .to_owned()
        };
        match self.answer(name) {
            Some(Ok(lines)) => pending.reply.ok(lines),
            Some(Err(refusal)) => pending.reply.err(refusal),
            None => return false,
        }
        true
    }
}

fn place_asset(
    mut calls: ToolCalls<PlaceAssetArgs>,
    registry: Res<AssetRegistry>,
    entities: EditWorld<SceneEntities>,
    targets: Query<Entity, With<EditTarget>>,
    mut scene: EditWorldSignals,
    mut cmd: CommandQueue,
) {
    let Some(document) = targets.iter().next() else {
        return;
    };
    for (arguments, reply) in calls.read() {
        let Some(asset) = registry
            .id_for_location(&arguments.asset)
            .or_else(|| AssetId::from_simple_hex(&arguments.asset).ok())
        else {
            reply.err(ToolError::new(
                "unknown_asset",
                format!(
                    "no asset at {}; list_assets shows what exists",
                    arguments.asset
                ),
            ));
            continue;
        };
        let parent = match arguments.parent.as_deref().map(|id| resolve(id, &entities)) {
            Some(Ok(parent)) => Some(parent),
            Some(Err(error)) => {
                reply.err(error);
                continue;
            }
            None => None,
        };
        let fit_to = match arguments.fit_to.as_deref().map(|id| resolve(id, &entities)) {
            Some(Ok(target)) => Some(target),
            Some(Err(error)) => {
                reply.err(error);
                continue;
            }
            None => None,
        };
        let requests = match arguments.requests(asset, parent, fit_to) {
            Ok(requests) => requests,
            Err(reason) => {
                reply.err(ToolError::new("invalid_arguments", reason));
                continue;
            }
        };
        for request in &requests {
            scene.trigger(request.clone());
        }
        cmd.spawn((
            PendingCall::new(reply, "the asset to be placed"),
            Placing {
                document,
                listed: arguments.placements.is_some(),
                entries: requests
                    .into_iter()
                    .map(|request| PlacingEntry {
                        request,
                        outcome: None,
                        fit: None,
                    })
                    .collect(),
            },
        ));
    }
}

fn answer_placements(
    mut placed: EventReader<Hosted<AssetPlaced>>,
    mut waiting: Query<(Entity, &PendingCall, &mut Placing)>,
    names: EditWorld<Query<&Name>>,
    mut cmd: CommandQueue,
) {
    for Hosted { document, event } in placed.read() {
        for (call, pending, mut placing) in waiting.iter_mut() {
            let Some(entry) = placing.awaits(*document, event) else {
                continue;
            };
            placing.entries[entry].outcome = Some(event.result.clone());
            placing.entries[entry].fit = event.fit;
            if placing.reply(pending, &names) {
                cmd.despawn(call);
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use concerto_app::edit_time::AtEditTime;
    use concerto_app::main_schedule::MainSchedulePlugin;
    use concerto_app::plugins::TimePlugin;
    use concerto_ecs::{
        World,
        entity::hierarchy::{ChildOf, Children},
        events::event_channel::EventChannel,
        signal::{On, Signal},
    };
    use concerto_foundation::assets::handle::AssetHandle;
    use concerto_foundation::{
        assets::{
            asset_server::AssetServer,
            content::{ImportProvenance, save_content_asset_into},
            registry::AssetRegistry,
        },
        transform::{GlobalTransform, Transform},
    };
    use concerto_mcp::{McpPlugin, ServerHandle};
    use concerto_mesh::{Mesh, MeshComponent, update_mesh_bounds};
    use concerto_render::components::camera::Camera;
    use concerto_scene::node_id::NodeId;
    use concerto_scene::scene::{Scene, SceneLinkData, SceneNode};
    use concerto_ui::{
        interaction::UIInputState,
        node::{UIBox, UILayout},
        theme::UITheme,
    };
    use concerto_window::plugin::{Window, WindowPlugin};
    use glam::{Mat4, Quat, Vec2};
    use rmcp::{ServiceExt, model::CallToolRequestParams};
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        asset_editor::ActiveEditor,
        content::ContentAsset,
        drag_drop::{DragDropPlugin, DragSource, Dropped},
        hosted::{
            HostedEventsAppExt, HostedPlugin, PlayState, SetEditTarget,
            input::{ViewportShown, ViewportView},
            testing::{hosted_now, scene_recipe},
            trigger_on,
        },
        mcp::EditorMcpPlugin,
        project::{Project, ProjectState},
        tools::{
            EditToolsCorePlugin,
            camera::{EditorCamera, ViewportPointer},
            picking::world_to_viewport,
            placement::SettleLimit,
            scene::SceneRoot,
        },
        viewport::ViewportRegion,
    };

    struct Opened {
        root: Entity,
        anchor: Entity,
        pillar: Entity,
        turned_pillar: Entity,
    }

    const PICTURE: Vec2 = Vec2::new(640.0, 480.0);
    const PICTURE_AT: Vec2 = Vec2::new(300.0, 40.0);
    const EYE: Vec3 = Vec3::new(0.0, 2.0, 6.0);
    const ANCHOR_YAW: f32 = std::f32::consts::FRAC_PI_2;
    const ANCHOR_SCALE: f32 = 2.0;
    const PILLAR: Vec3 = Vec3::new(0.5, 3.0, 0.5);
    const PILLAR_AT: Vec3 = Vec3::new(20.0, 1.5, 0.0);
    const TURNED_PILLAR_AT: Vec3 = Vec3::new(30.0, 1.5, 0.0);
    const PILLAR_YAW: f32 = std::f32::consts::FRAC_PI_4;
    const SLAB_AT: Vec3 = Vec3::new(50.0, 4.0, 0.0);
    const SLAB: Vec3 = Vec3::new(10.0, 1.0, 10.0);
    const SLAB_TOP: f32 = 4.5;
    const BLOCK: Vec3 = Vec3::new(1.0, 2.0, 0.5);
    const BLOCK_AT: Vec3 = Vec3::new(0.5, 2.0, 0.0);
    const BLOCK_BOTTOM: Vec3 = Vec3::new(0.5, 1.0, 0.0);
    const SETTLE_LIMIT: Duration = Duration::from_secs(2);

    fn picture_camera() -> Camera {
        Camera {
            aspect: PICTURE.x / PICTURE.y,
            ..Default::default()
        }
    }

    struct ShowAPicture;
    impl Signal for ShowAPicture {}

    fn show_a_picture(_: On<ShowAPicture>, mut cmd: CommandQueue) {
        cmd.spawn((
            EditorCamera,
            picture_camera(),
            Transform::from_translation(EYE),
        ));
        cmd.insert_resource(ViewportPointer {
            size: PICTURE,
            ..Default::default()
        });
    }

    fn scene(app: &App, document: Entity) -> &World {
        app.main()
            .world()
            .get_component_for_entity::<HostedApp>(document)
            .unwrap()
            .world()
    }

    fn dragged(app: &App, tile: Entity) -> Option<DragSource<AssetDrag>> {
        app.main()
            .world()
            .get_component_for_entity::<DragSource<AssetDrag>>(tile)
            .cloned()
    }

    fn open_a_scene(app: &mut App) -> Opened {
        app.register_plugin(EditToolsCorePlugin)
            .insert_resource(SettleLimit(SETTLE_LIMIT))
            .register_asset::<Mesh>()
            .add_system(Update, update_mesh_bounds.at_edit_time())
            .add_listener(show_a_picture.at_edit_time());
        let cube = app
            .get_resource::<AssetServer>()
            .unwrap()
            .insert_loaded(AssetId::new(), Mesh::cuboid(Vec3::ONE));
        let world = app.main_mut().world_mut();
        world.register_type::<MeshComponent>();
        world.register_type::<AssetHandle<Mesh>>();
        let root = world.spawn((
            Name::new("root"),
            Transform::IDENTITY,
            GlobalTransform::new(Mat4::IDENTITY),
            SceneRoot,
        ));
        let anchor = world.spawn((
            Name::new("anchor"),
            Transform::from_translation_rotation_scale(
                Vec3::new(10.0, 0.0, 0.0),
                Quat::from_rotation_y(ANCHOR_YAW),
                Vec3::splat(ANCHOR_SCALE),
            ),
            GlobalTransform::new(Mat4::IDENTITY),
        ));
        world.entity_mut(root).add_child(anchor);
        let [pillar, turned_pillar, _slab] = [
            Transform::from_translation_rotation_scale(PILLAR_AT, Quat::IDENTITY, PILLAR),
            Transform::from_translation_rotation_scale(
                TURNED_PILLAR_AT,
                Quat::from_rotation_y(PILLAR_YAW),
                PILLAR,
            ),
            Transform::from_translation_rotation_scale(SLAB_AT, Quat::IDENTITY, SLAB),
        ]
        .map(|transform| {
            let greybox = world.spawn((
                transform,
                GlobalTransform::new(Mat4::IDENTITY),
                MeshComponent {
                    handle: cube.clone(),
                },
            ));
            world.entity_mut(root).add_child(greybox);
            greybox
        });
        Opened {
            root,
            anchor,
            pillar,
            turned_pillar,
        }
    }

    struct Answer {
        failed: bool,
        text: String,
    }

    struct Call {
        tool: &'static str,
        arguments: Value,
    }

    fn serve(app: &mut App, calls: Vec<Call>) -> Vec<Answer> {
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let _server = ServerHandle::spawn(app, server_io);
        let client = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async move {
                    let client = ().serve(client_io).await.expect("the client connects");
                    let mut answers = Vec::new();
                    for call in calls {
                        let result = client
                            .call_tool(
                                CallToolRequestParams::new(call.tool)
                                    .with_arguments(call.arguments.as_object().cloned().unwrap()),
                            )
                            .await
                            .unwrap();
                        answers.push(Answer {
                            failed: result.is_error == Some(true),
                            text: result
                                .content
                                .iter()
                                .filter_map(|block| block.as_text().map(|text| text.text.clone()))
                                .collect(),
                        });
                    }
                    client.cancel().await.unwrap();
                    answers
                })
        });
        let deadline = Instant::now() + Duration::from_secs(60);
        while !client.is_finished() {
            assert!(Instant::now() < deadline, "the client did not finish");
            app.update();
            std::thread::sleep(Duration::from_millis(1));
        }
        client.join().expect("the client's calls are answered")
    }

    fn place(arguments: Value) -> Call {
        Call {
            tool: "place_asset",
            arguments,
        }
    }

    fn placed(answer: &Answer, name: &str) -> Entity {
        assert!(!answer.failed, "{}", answer.text);
        placed_by(&answer.text, name)
    }

    fn placed_by(line: &str, name: &str) -> Entity {
        let id = line
            .strip_prefix(&format!("placed {name} as entity "))
            .unwrap_or_else(|| panic!("{line}"));
        Entity::parse_id(id).unwrap()
    }

    fn error(answer: &Answer) -> Value {
        assert!(answer.failed, "{}", answer.text);
        serde_json::from_str(&answer.text).unwrap()
    }

    fn place_the_same_asset_by_pointer(waiting: Query<&Placing>, mut scene: EditWorldSignals) {
        for entry in waiting.iter().filter_map(|placing| placing.entries.first()) {
            scene.trigger(
                PlaceAsset::new(entry.request.asset).with_at(PlaceAt::Pointer(glam::Vec2::ZERO)),
            );
        }
    }

    #[test]
    fn place_asset_puts_an_asset_in_the_scene_and_list_assets_marks_what_it_takes() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let mut registry = AssetRegistry::new();
        let node = |name: &str| SceneNode {
            id: NodeId::from_name_path(name),
            name: name.into(),
            children: vec![],
            components: vec![],
            link: None,
        };
        let pair = save_content_asset_into(
            &Scene {
                nodes: vec![node("left"), node("right")],
                referenced_assets: vec![],
            },
            dir,
            "content/props/pair/scene.gasset",
            &mut registry,
        )
        .unwrap();
        let mut face = registry.get(pair).unwrap().clone();
        face.provenance = Some(ImportProvenance {
            source: "assets/props/pair.glb".into(),
            sub_asset: "scene".into(),
        });
        registry.insert(face);
        let mesh = save_content_asset_into(
            &Mesh {
                vertices: vec![],
                indices: vec![],
            },
            dir,
            "content/props/crate.gasset",
            &mut registry,
        )
        .unwrap();

        let block_mesh = save_content_asset_into(
            &Mesh::cuboid(BLOCK),
            dir,
            "content/props/block_mesh.gasset",
            &mut registry,
        )
        .unwrap();
        let mut block_node = node("block");
        block_node
            .push_component(&Transform::from_translation(BLOCK_AT))
            .unwrap();
        block_node
            .push_component(&MeshComponent {
                handle: AssetHandle::weak(block_mesh),
            })
            .unwrap();
        let block = save_content_asset_into(
            &Scene {
                nodes: vec![block_node],
                referenced_assets: vec![block_mesh],
            },
            dir,
            "content/props/block.gasset",
            &mut registry,
        )
        .unwrap();

        let mut hollow_node = node("hollow");
        hollow_node
            .push_component(&MeshComponent {
                handle: AssetHandle::default(),
            })
            .unwrap();
        let hollow = save_content_asset_into(
            &Scene {
                nodes: vec![hollow_node],
                referenced_assets: vec![],
            },
            dir,
            "content/props/hollow.gasset",
            &mut registry,
        )
        .unwrap();
        let looped = save_content_asset_into(
            &Scene {
                nodes: vec![],
                referenced_assets: vec![],
            },
            dir,
            "content/props/loop.gasset",
            &mut registry,
        )
        .unwrap();
        let mut inner = node("inner");
        inner.link = Some(SceneLinkData {
            scene: looped,
            changes: vec![],
        });
        save_content_asset_into(
            &Scene {
                nodes: vec![inner],
                referenced_assets: vec![],
            },
            dir,
            "content/props/loop.gasset",
            &mut registry,
        )
        .unwrap();

        let mut opened = None;
        let hosted = hosted_now(scene_recipe, |app| opened = Some(open_a_scene(app)));
        let Opened {
            root,
            anchor,
            pillar,
            turned_pillar,
        } = opened.unwrap();
        hosted
            .world()
            .get_resource::<AssetServer>()
            .unwrap()
            .publish_project_content(dir, registry.clone())
            .unwrap();

        let mut project = ProjectState::default();
        project.project = Some(Project {
            root: dir.to_path_buf(),
            content_root: "content".into(),
            default_scene: None,
        });
        let mut app = App::new();
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(TimePlugin)
            .register_plugin(WindowPlugin)
            .insert_resource(Window::new((1280, 720), 1.0))
            .insert_resource(ActiveEditor::default())
            .insert_resource(project)
            .insert_resource(registry.clone())
            .insert_resource(UITheme::default())
            .insert_resource(UIInputState::default())
            .register_plugin(DragDropPlugin)
            .register_plugin(HostedPlugin)
            .register_event::<SceneOpened>()
            .forward_hosted_event::<AssetPlaced>()
            .register_plugin(AssetPlacementPlugin)
            .register_plugin(McpPlugin)
            .register_plugin(EditorMcpPlugin)
            .add_system(Update, place_the_same_asset_by_pointer);
        app.finish_plugin_build();
        app.insert_resource(ViewportShown(Some(ViewportView {
            origin: glam::Vec2::ZERO,
            size: (640, 480),
            over: true,
            typing: false,
        })));
        let world = app.main_mut().world_mut();
        let document = world.spawn(hosted);
        world.get_resource_mut::<ActiveEditor>().unwrap().0 = Some(document);
        world.trigger(SetEditTarget(Some(document)));
        let shown = UIBox {
            min: PICTURE_AT,
            size: PICTURE,
        };
        let region = world.spawn((
            ViewportRegion,
            UILayout {
                rect: shown,
                content_rect: shown,
                clip_rect: shown,
                paint_order: 0,
            },
        ));
        let pair_tile = world.spawn(ContentAsset { id: pair });
        let mesh_tile = world.spawn(ContentAsset { id: mesh });
        app.update();
        app.update();
        for tile in [pair_tile, mesh_tile] {
            assert!(
                dragged(&app, tile).is_none(),
                "nothing is known to be placeable before a scene opens"
            );
        }
        app.main_mut()
            .world_mut()
            .get_resource_mut::<EventChannel<SceneOpened>>()
            .unwrap()
            .push_event(SceneOpened {
                document,
                asset: registry.get(pair).unwrap().clone(),
            });

        let answers = serve(
            &mut app,
            vec![
                place(json!({ "asset": "content/props/pair/scene.gasset" })),
                place(json!({
                    "asset": pair.simple_hex(),
                    "parent": anchor.to_id_string(),
                    "position": [12.0, 1.0, -3.0],
                })),
                place(json!({
                    "asset": "content/props/pair/scene.gasset",
                    "parent": anchor.to_id_string(),
                })),
                place(json!({ "asset": pair.simple_hex(), "position": [1.0, 0.0, 2.0] })),
                place(json!({ "asset": "content/props/missing.gasset" })),
                place(json!({ "asset": "content/props/crate.gasset" })),
                place(json!({ "asset": "content/props/pair/scene.gasset", "parent": "9999v1" })),
                Call {
                    tool: "list_assets",
                    arguments: json!({}),
                },
                place(json!({
                    "asset": pair.simple_hex(),
                    "parent": anchor.to_id_string(),
                    "position": [4.0, 1.0, 5.0],
                    "yaw": 0.5,
                    "scale": 2.0,
                })),
                place(json!({
                    "asset": pair.simple_hex(),
                    "parent": anchor.to_id_string(),
                    "placements": [
                        { "position": [0.0, 0.0, 10.0] },
                        { "position": [0.0, 0.0, 10.0] },
                        { "position": [2.0, 0.0, 10.0], "yaw": -1.0, "scale": 0.5 },
                        { "position": [4.0, 0.0, 10.0], "yaw": 0.5 },
                        { "position": [6.0, 0.0, 10.0], "scale": 0.5 },
                    ],
                })),
                place(json!({
                    "asset": "content/props/crate.gasset",
                    "placements": [{ "position": [0.0, 0.0, 0.0] }, { "position": [1.0, 0.0, 0.0] }],
                })),
                place(json!({
                    "asset": pair.simple_hex(),
                    "position": [0.0, 0.0, 0.0],
                    "placements": [{ "position": [0.0, 0.0, 0.0] }],
                })),
                place(json!({
                    "asset": pair.simple_hex(),
                    "placements": vec![json!({ "position": [0.0, 0.0, 0.0] }); 257],
                })),
                place(json!({ "asset": pair.simple_hex(), "scale": 0.0 })),
                place(json!({ "asset": pair.simple_hex(), "yaw": 1e39 })),
                place(json!({ "asset": block.simple_hex(), "drop": true })),
                place(json!({
                    "asset": block.simple_hex(),
                    "fit_to": pillar.to_id_string(),
                    "position": [0.0, 0.0, 0.0],
                })),
                place(json!({
                    "asset": block.simple_hex(),
                    "fit_to": pillar.to_id_string(),
                    "placements": [{ "position": [0.0, 0.0, 0.0] }],
                })),
                place(json!({ "asset": block.simple_hex(), "fit_to": pillar.to_id_string() })),
                place(json!({
                    "asset": block.simple_hex(),
                    "parent": anchor.to_id_string(),
                    "fit_to": turned_pillar.to_id_string(),
                })),
                place(json!({
                    "asset": block.simple_hex(),
                    "drop": true,
                    "placements": [
                        { "position": [50.0, 20.0, 0.0] },
                        { "position": [50.5, 30.0, 0.0], "scale": 2.0 },
                    ],
                })),
                place(json!({
                    "asset": block.simple_hex(),
                    "position": [500.0, 20.0, 0.0],
                    "drop": true,
                })),
                place(json!({ "asset": pair.simple_hex(), "fit_to": pillar.to_id_string() })),
                place(json!({ "asset": hollow.simple_hex(), "fit_to": pillar.to_id_string() })),
                place(json!({
                    "asset": block.simple_hex(),
                    "position": [53.0, 20.0, 3.0],
                    "drop": true,
                })),
                place(json!({
                    "asset": looped.simple_hex(),
                    "position": [53.0, 20.0, -3.0],
                    "drop": true,
                })),
            ],
        );

        let mut listed: Vec<&str> = answers[7].text.lines().skip(1).collect();
        listed.sort_unstable();
        assert_eq!(
            listed,
            [
                format!(
                    "content/props/block.gasset · Scene · {} · placeable",
                    block.simple_hex()
                ),
                format!(
                    "content/props/block_mesh.gasset · Mesh · {}",
                    block_mesh.simple_hex()
                ),
                format!("content/props/crate.gasset · Mesh · {}", mesh.simple_hex()),
                format!(
                    "content/props/hollow.gasset · Scene · {} · placeable",
                    hollow.simple_hex()
                ),
                format!(
                    "content/props/loop.gasset · Scene · {} · placeable",
                    looped.simple_hex()
                ),
                format!(
                    "content/props/pair/scene.gasset · Scene · {} · placeable · import of assets/props/pair.glb with no parts",
                    pair.simple_hex()
                ),
            ]
        );

        let world = scene(&app, document);
        let parent = |entity| {
            world
                .get_component_for_entity::<ChildOf>(entity)
                .map(ChildOf::parent)
        };
        let local = |entity| {
            world
                .get_component_for_entity::<Transform>(entity)
                .unwrap()
                .translation
        };
        let at = |entity| {
            world
                .get_component_for_entity::<GlobalTransform>(entity)
                .unwrap()
                .matrix()
                .transform_point3(Vec3::ZERO)
        };
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-3;

        let first = placed(&answers[0], "pair");
        assert_eq!(parent(first), Some(root));
        assert!(near(local(first), Vec3::ZERO));
        assert_eq!(
            world
                .get_component_for_entity::<Children>(first)
                .map(|children| children.iter().count()),
            Some(2)
        );
        let crated = placed(&answers[1], "pair");
        assert_eq!(parent(crated), Some(anchor));
        assert!(near(at(crated), Vec3::new(12.0, 1.0, -3.0)));
        let hung = placed(&answers[2], "pair");
        assert_eq!(parent(hung), Some(anchor));
        assert!(near(local(hung), Vec3::ZERO));
        assert!(near(at(hung), Vec3::new(10.0, 0.0, 0.0)));
        let second = placed(&answers[3], "pair");
        assert_eq!(parent(second), Some(root));
        assert!(near(local(second), Vec3::new(1.0, 0.0, 2.0)));

        let shows = |entity: Entity, scale: f32, yaw: f32, position: Vec3| {
            world
                .get_component_for_entity::<GlobalTransform>(entity)
                .unwrap()
                .matrix()
                .abs_diff_eq(
                    Mat4::from_scale_rotation_translation(
                        Vec3::splat(scale),
                        Quat::from_rotation_y(yaw),
                        position,
                    ),
                    1e-3,
                )
        };
        let turned = placed(&answers[8], "pair");
        assert!(shows(turned, 2.0, 0.5, Vec3::new(4.0, 1.0, 5.0)));
        assert!(!answers[9].failed, "{}", answers[9].text);
        let row: Vec<Entity> = answers[9]
            .text
            .lines()
            .map(|line| placed_by(line, "pair"))
            .collect();
        assert_eq!(row.len(), 5, "{}", answers[9].text);
        assert_ne!(row[0], row[1], "two entries alike are two entities");
        for inheriting in [crated, hung, row[0], row[1]] {
            let local = world
                .get_component_for_entity::<Transform>(inheriting)
                .unwrap();
            assert!(
                local.rotation.abs_diff_eq(Quat::IDENTITY, 1e-4)
                    && local.scale.abs_diff_eq(Vec3::ONE, 1e-4),
                "with no yaw and no scale the entity keeps its parent's: {:?} {:?}",
                local.rotation,
                local.scale
            );
        }
        let along = Vec3::new(0.0, 0.0, 10.0);
        assert!(shows(row[0], ANCHOR_SCALE, ANCHOR_YAW, along));
        assert!(shows(row[1], ANCHOR_SCALE, ANCHOR_YAW, along));
        assert!(shows(row[2], 0.5, -1.0, Vec3::new(2.0, 0.0, 10.0)));
        assert!(shows(row[3], ANCHOR_SCALE, 0.5, Vec3::new(4.0, 0.0, 10.0)));
        assert!(shows(row[4], 0.5, ANCHOR_YAW, Vec3::new(6.0, 0.0, 10.0)));
        assert_eq!(
            world
                .get_component_for_entity::<Children>(anchor)
                .map(|children| children.iter().copied().take(8).collect::<Vec<_>>()),
            Some(vec![
                crated, hung, turned, row[0], row[1], row[2], row[3], row[4]
            ])
        );
        assert!(!answers[10].failed, "{}", answers[10].text);
        let refusals: Vec<&str> = answers[10].text.lines().collect();
        assert_eq!(refusals.len(), 2, "{}", answers[10].text);
        for line in refusals {
            assert!(line.starts_with("refused: "), "{line}");
        }

        assert_eq!(error(&answers[4])["code"], "unknown_asset");
        assert_eq!(error(&answers[5])["code"], "refused");
        assert_eq!(error(&answers[6])["code"], "unknown_entity");
        let mixed = error(&answers[11]);
        assert_eq!(mixed["code"], "invalid_arguments");
        for named in ["placements", "position"] {
            assert!(
                mixed["message"].as_str().unwrap().contains(named),
                "{mixed}"
            );
        }
        let many = error(&answers[12]);
        assert_eq!(many["code"], "invalid_arguments");
        assert!(many["message"].as_str().unwrap().contains("256"), "{many}");
        for answer in &answers[13..16] {
            assert_eq!(error(answer)["code"], "invalid_arguments");
        }
        for (answer, other) in answers[16..18].iter().zip(["position", "placements"]) {
            let mixed = error(answer);
            assert_eq!(mixed["code"], "invalid_arguments");
            for named in ["fit_to", other] {
                assert!(
                    mixed["message"].as_str().unwrap().contains(named),
                    "{mixed}"
                );
            }
        }

        assert!(!answers[18].failed, "{}", answers[18].text);
        let fitted: Vec<&str> = answers[18].text.lines().collect();
        assert_eq!(
            fitted[1..],
            ["fit scale 0.50 · fills 100% × 33% × 50% of 0.50 × 3.00 × 0.50 m"],
            "{}",
            answers[18].text
        );
        let upright = placed_by(fitted[0], "block");
        let pillar_bottom = PILLAR_AT - Vec3::Y * PILLAR.y * 0.5;
        assert!(shows(upright, 0.5, 0.0, pillar_bottom - BLOCK_BOTTOM * 0.5));
        assert!(!answers[19].failed, "{}", answers[19].text);
        let turned_fit: Vec<&str> = answers[19].text.lines().collect();
        assert_eq!(
            turned_fit[1..],
            fitted[1..],
            "a turned box is as roomy as the same box unturned"
        );
        let leaning = placed_by(turned_fit[0], "block");
        assert_eq!(parent(leaning), Some(anchor));
        let turned_bottom = TURNED_PILLAR_AT - Vec3::Y * PILLAR.y * 0.5;
        assert!(shows(
            leaning,
            0.5,
            PILLAR_YAW,
            turned_bottom - Quat::from_rotation_y(PILLAR_YAW) * BLOCK_BOTTOM * 0.5
        ));
        for target in [pillar, turned_pillar] {
            assert!(
                world
                    .get_component_for_entity::<Transform>(target)
                    .unwrap()
                    .scale
                    .abs_diff_eq(PILLAR, 1e-6),
                "a fit leaves its target as it is"
            );
        }

        assert!(!answers[20].failed, "{}", answers[20].text);
        let stack: Vec<Entity> = answers[20]
            .text
            .lines()
            .map(|line| placed_by(line, "block"))
            .collect();
        for (dropped, scale) in stack.iter().zip([1.0, 2.0]) {
            let lowest = at(*dropped).y + BLOCK_BOTTOM.y * scale;
            assert!(
                (lowest - SLAB_TOP).abs() < 1e-3,
                "an entry dropped over another of its call rests on the slab, not on it: {lowest}"
            );
        }
        let nothing_below = error(&answers[21]);
        assert_eq!(nothing_below["code"], "refused", "{nothing_below}");
        let unmeasured = error(&answers[22]);
        assert_eq!(unmeasured["code"], "refused", "{unmeasured}");
        let never_measured = error(&answers[23]);
        assert_eq!(never_measured["code"], "refused", "{never_measured}");
        let limit = format!("{SETTLE_LIMIT:?}");
        for said in ["hollow", "no bounds", limit.as_str()] {
            assert!(
                never_measured["message"].as_str().unwrap().contains(said),
                "the edit world gives up at its limit and says what it waited for: {never_measured}"
            );
        }
        let after = placed(&answers[24], "block");
        assert!(
            (at(after).y + BLOCK_BOTTOM.y - SLAB_TOP).abs() < 1e-3,
            "a drop placed after one that was given up is seated: {:?}",
            at(after)
        );
        let looping = error(&answers[25]);
        assert_eq!(looping["code"], "refused", "{looping}");
        assert!(
            looping["message"]
                .as_str()
                .unwrap()
                .contains("links itself"),
            "{looping}"
        );
        assert_eq!(
            world
                .get_component_for_entity::<Children>(root)
                .map(|children| children.iter().copied().collect::<Vec<_>>())
                .map(|children| children[6..].to_vec()),
            Some(vec![upright, stack[0], stack[1], after]),
            "what could not be dropped or measured is gone"
        );

        let source = dragged(&app, pair_tile).expect("a tile of a placeable asset can be dragged");
        assert_eq!(source.payload, AssetDrag { id: pair });
        assert_eq!(source.label, "pair");
        assert!(dragged(&app, mesh_tile).is_none());

        app.main_mut()
            .world_mut()
            .insert(PlayState::Playing, document);
        app.update();
        app.update();
        assert!(
            dragged(&app, pair_tile).is_none(),
            "no tile can be dragged while the game plays"
        );
        app.main_mut()
            .world_mut()
            .insert(PlayState::Editing, document);
        app.update();
        app.update();
        assert!(dragged(&app, pair_tile).is_some());

        trigger_on(app.main_mut().world_mut(), document, ShowAPicture);
        let pointer = Vec2::new(400.0, 300.0);
        app.main_mut().world_mut().trigger_on(
            region,
            Dropped {
                payload: AssetDrag { id: pair },
                position: PICTURE_AT + pointer,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        let dropped = loop {
            app.update();
            let children: Vec<Entity> = scene(&app, document)
                .get_component_for_entity::<Children>(root)
                .map(|children| children.iter().copied().collect())
                .unwrap_or_default();
            if children.len() == 11 {
                break children[10];
            }
            assert!(
                Instant::now() < deadline,
                "the dropped asset was never placed"
            );
        };
        let world = scene(&app, document);
        assert_eq!(
            world
                .get_component_for_entity::<Name>(dropped)
                .map(Name::as_str),
            Some("pair")
        );
        let landed = world
            .get_component_for_entity::<Transform>(dropped)
            .unwrap()
            .translation;
        assert!(landed.y.abs() < 1e-3, "{landed:?} is not on the ground");
        let view_proj = picture_camera().build_projection_matrix()
            * Transform::from_translation(EYE).compute_matrix().inverse();
        let seen = world_to_viewport(landed, PICTURE, view_proj).unwrap();
        assert!(
            (seen - pointer).length() < 0.5,
            "{landed:?} shows at {seen:?}, not under the pointer at {pointer:?}"
        );
    }
}
