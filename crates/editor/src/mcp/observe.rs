use std::any::TypeId;

use concerto_app::App;
use concerto_ecs::{
    Entity, IntoSystemConfig, Query, Res,
    component::name::Name,
    entity::hierarchy::{ChildOf, Children},
    query::filter::{With, Without},
    signal::listener::GlobalListener,
    system::input::{ComponentMetadata, StaticSystemInput, SystemInputData},
};
use concerto_foundation::{
    assets::{
        asset_server::AssetServer,
        asset_store::AssetStore,
        registry::{AssetEntry, AssetRegistry},
    },
    transform::GlobalTransform,
};
use concerto_mcp::{
    AppMcpExt, McpRead, McpServe, McpTool, Needs, Reply, ToolCalls, ToolError, answer_unanswered,
    host::HostPicture, receive_read_only_calls,
};
use concerto_mesh::{Aabb, AabbSource, Mesh, MeshComponent};
use concerto_reflect::{Reflect, ReflectInternal, TypeRegistry, to_json};
use concerto_render::{gpu::Gpu, render_asset::render_texture::RenderTexture};
use concerto_scene::{
    link::{SceneLink, SceneLinkState},
    scene::Scene,
};
use glam::Vec3;
use image::{ImageFormat, RgbaImage, imageops::FilterType};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{
    BusyInputs,
    act::find_asset,
    is_busy,
    layout::{LayoutInputs, layout_line, viewport_line},
    value::value_names,
};
use crate::{
    asset_editor::{ActiveEditor, EditorDocument, Unsaved},
    built_in::BuiltInAsset,
    entity_ids::{SceneEntities, resolve},
    hierarchy::playing,
    hosted::{EditTarget, EditWorld, HostedApp, PausedPlay, PlayState},
    import_fold::{ImportFolds, is_import_face},
    inspector::{
        InspectedValues, InspectionSource, InspectorRegistry, LIST_LIMIT, ShownPath, cut_note,
        listed_paths, shown_paths,
    },
    links::{change_lines, link_row, state_text},
    placement::PlaceableKinds,
    project::ProjectState,
    tools::{
        camera::{FlyCamera, scene_bounds, subtree},
        links::OpenLinks,
        scene::SceneRoot,
        selection::Selection,
    },
};

/// The editor's build, as a `build:` line with the game's and engine's short SHAs or `dev`, and what it has open: the project, its documents, the active one and its values, the selection, the panels' sizes, the viewport's size, and whether it is busy.
#[derive(Deserialize, JsonSchema)]
pub struct Status {}

/// The open project's assets as `address · kind · id` lines, filtered and paged; a line marked `· placeable` is an asset place_asset can put in the scene, known once a scene has opened. An import shows as its scene alone, marked `· import of <source> with <n> parts`; its parts are listed only when kind or query asks for them, or with parts_of, and a part stored in the scene's file shows `address#name` for its address. The engine's built-in meshes, such as `engine/cube`, follow the project's when kind or query asks for them, each marked `· built in` with its name where an address would be.
#[derive(Deserialize, JsonSchema)]
pub struct ListAssets {
    /// Text to find in an asset's name, address or kind, ignoring case; in an import's part, in its file name or kind.
    pub query: Option<String>,
    /// The exact kind to keep, such as Scene, Mesh or Texture.
    pub kind: Option<String>,
    /// The project-relative folder to keep, such as content/meshes, with its subfolders.
    pub folder: Option<String>,
    /// An import's scene, by address or id, as a line marked `· import of` shows it, to list that import's parts instead.
    pub parts_of: Option<String>,
    /// How many assets to show.
    #[serde(default = "fifty")]
    pub limit: usize,
    /// How many matching assets to skip.
    #[serde(default)]
    pub offset: usize,
}

/// The open scene's entities as an indented tree, one `id name [components]` line each; while a game plays, the game's.
#[derive(Deserialize, JsonSchema)]
pub struct SceneTree {
    /// The entity to start from, such as 42v3, instead of the scene's top level.
    pub root: Option<String>,
    /// How many levels to show, counting the first entity's as one.
    #[serde(default = "three")]
    pub depth: usize,
    /// How many entities to show.
    #[serde(default = "two_hundred")]
    pub limit: usize,
}

/// The open scene's entities that match a name and a component, each with its path of names from the top.
#[derive(Deserialize, JsonSchema)]
pub struct FindEntities {
    /// Text to find in the entity's name, ignoring case.
    pub name: Option<String>,
    /// A component the entity carries, by short name such as Light or by full type path.
    pub component: Option<String>,
    /// How many matches to show.
    #[serde(default = "fifty")]
    pub limit: usize,
}

/// One entity's components, or one value of the front document, as JSON, each with its property paths, whether an inspector adapter edits each, and which name an enum to write whole; lists longer than 16 are cut.
#[derive(Deserialize, JsonSchema)]
pub struct Inspect {
    /// A value of the front document, by a name status lists under values; give it instead of entity and components.
    pub target: Option<String>,
    /// The entity, such as 42v3, as scene_tree shows it; needed unless target is given.
    pub entity: Option<String>,
    /// The components to show, by short name such as Transform or by full type path; all but the internal ones when absent, which `"internal"` in the answer names.
    pub components: Option<Vec<String>>,
}

/// The world-space bounds of an entity with everything under it, or of the whole scene, in metres, as `size <x> × <y> × <z> m · centre [x, y, z] · bottom centre [x, y, z]`: the merged boxes of the meshes there. A mesh has its box a frame after it loads, and until then the answer is busy, naming its entity; a MeshComponent that is not set or whose mesh failed to load never gets one and answers mesh_not_loaded.
#[derive(Deserialize, JsonSchema)]
pub struct Measure {
    /// The entity to measure with its descendants, such as 42v3, as scene_tree shows it; the whole scene without one.
    pub entity: Option<String>,
}

/// A PNG of the viewport, the scene being edited or the game playing, with the camera's pose while editing; or of the whole editor, panels included. With path the PNG is written to a file and the answer is one line.
#[derive(Deserialize, JsonSchema)]
pub struct Screenshot {
    /// What to picture: viewport or editor.
    pub target: ScreenshotTarget,
    /// The longest edge of the PNG in pixels; a larger picture is scaled down to it, a smaller one is kept.
    #[serde(default = "one_thousand_twenty_four")]
    pub max_edge: u32,
    /// A file to write the PNG to instead of answering it, in a folder that exists; a relative path is taken from the editor's working directory. The answer is then `wrote <path> · <width> × <height>`, with no picture.
    pub path: Option<String>,
}

/// What `screenshot` pictures.
#[derive(Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotTarget {
    /// The scene being edited, or the game while it plays, as the viewport draws it; needs an open scene.
    Viewport,
    /// The whole editor window, panels included.
    Editor,
}

fn fifty() -> usize {
    50
}

fn three() -> usize {
    3
}

fn two_hundred() -> usize {
    200
}

fn one_thousand_twenty_four() -> u32 {
    1024
}

pub(super) fn build(app: &mut App) {
    app.add_tool::<Status, _>(McpTool::read_only("status"), status)
        .add_system(McpServe, status_of_edit_target.before(answer_unanswered))
        .add_system(
            McpRead,
            status_of_edit_target
                .after(receive_read_only_calls)
                .before(answer_unanswered),
        )
        .add_tool::<ListAssets, _>(
            McpTool::read_only("list_assets").needs(Needs::Project),
            list_assets,
        )
        .add_tool::<SceneTree, _>(
            McpTool::read_only("scene_tree").needs(Needs::Scene),
            scene_tree,
        )
        .add_tool::<FindEntities, _>(
            McpTool::read_only("find_entities").needs(Needs::Scene),
            find_entities,
        )
        .add_tool::<Inspect, _>(McpTool::read_only("inspect").needs(Needs::Scene), inspect)
        .add_tool::<Measure, _>(McpTool::read_only("measure").needs(Needs::Scene), measure)
        .add_tool::<Screenshot, _>(
            McpTool::read_only("screenshot").needs(Needs::Scene),
            screenshot_editor,
        )
        .add_system(McpServe, screenshot_viewport.before(answer_unanswered))
        .add_system(
            McpRead,
            screenshot_viewport
                .after(receive_read_only_calls)
                .before(answer_unanswered),
        );
}

type StatusInputs = (
    Res<'static, ProjectState>,
    Option<Res<'static, AssetRegistry>>,
    Res<'static, ActiveEditor>,
    LayoutInputs,
    Query<
        'static,
        'static,
        (
            Entity,
            &'static EditorDocument,
            Option<&'static Unsaved>,
            Option<&'static PlayState>,
            Option<&'static PausedPlay>,
        ),
    >,
    BusyInputs,
    Query<'static, 'static, &'static InspectedValues>,
);

fn status(
    mut calls: ToolCalls<Status>,
    editor: StaticSystemInput<StatusInputs>,
    targets: Query<&HostedApp, With<EditTarget>>,
) {
    let editing = targets.iter().next().is_some();
    for (_, reply) in calls.read() {
        if !editing {
            reply.ok(describe(&editor, "none", None));
        }
    }
}

fn status_of_edit_target(
    mut calls: ToolCalls<Status>,
    editor: StaticSystemInput<StatusInputs>,
    selection: EditWorld<Option<Res<Selection>>>,
    names: EditWorld<Query<&Name>>,
    assets: EditWorld<Option<Res<AssetServer>>>,
    targets: Query<Entity, With<EditTarget>>,
) {
    let loading = targets
        .iter()
        .next()
        .filter(|_| assets.as_deref().is_some_and(AssetServer::is_loading));
    let selected = match selection.as_deref().and_then(Selection::entity) {
        Some(entity) => match names.get_entity(entity) {
            Some(name) => format!("{} {}", entity.to_id_string(), name.as_str()),
            None => entity.to_id_string(),
        },
        None => "none".to_owned(),
    };
    for (_, reply) in calls.read() {
        reply.ok(describe(&editor, &selected, loading));
    }
}

fn describe(
    editor: &SystemInputData<StatusInputs>,
    selection: &str,
    loading: Option<Entity>,
) -> String {
    let (project, registry, active, layout, documents, busy, values) = editor;
    let mut lines = vec![
        format!("build: {}", crate::run::BUILD.unwrap_or("dev")),
        match &project.project {
            Some(open) => format!("project: {}", open.root.display()),
            None => "project: none".to_owned(),
        },
        format!("project status: {}", project.line(registry.as_deref())),
    ];
    let mut open: Vec<_> = documents.iter().collect();
    open.sort_by_key(|(_, document, ..)| document.order);
    let held = |paused: Option<&PausedPlay>| paused.is_some_and(|paused| paused.holds());
    let waiting = loading.filter(|target| {
        documents
            .get_entity(*target)
            .is_some_and(|(.., paused)| held(paused))
    });
    if open.is_empty() {
        lines.push("documents: none".to_owned());
    } else {
        lines.push("documents:".to_owned());
        for (entity, document, unsaved, play, paused) in open {
            lines.push(describe_document(
                entity,
                document,
                unsaved.is_some(),
                play,
                paused.map(|_| waiting == Some(entity)),
            ));
        }
    }
    lines.push(format!(
        "active: {}",
        active
            .0
            .map_or_else(|| "none".to_owned(), |entity| entity.to_id_string())
    ));
    lines.push(format!("values: {}", value_names(active, values)));
    lines.push(format!("selection: {selection}"));
    lines.push(layout_line(layout));
    lines.push(viewport_line(layout));
    lines.push(format!(
        "busy: {}",
        if (loading.is_some() && waiting.is_none()) || is_busy(busy) {
            "yes"
        } else {
            "no"
        }
    ));
    lines.join("\n")
}

fn describe_document(
    entity: Entity,
    document: &EditorDocument,
    unsaved: bool,
    play: Option<&PlayState>,
    paused_with_loads_waiting: Option<bool>,
) -> String {
    let mut line = format!(
        "  {} {} {}",
        entity.to_id_string(),
        document.asset_type,
        document
            .current
            .as_ref()
            .map_or("(nothing loaded)", |asset| asset.address.as_str())
    );
    if let Some(pending) = &document.pending {
        line.push_str(&format!(" · opening {}", pending.address));
    }
    match play {
        Some(PlayState::Editing) => line.push_str(" · editing"),
        Some(PlayState::Starting) => line.push_str(" · starting"),
        Some(PlayState::Playing) => line.push_str(" · playing"),
        None => {}
    }
    match paused_with_loads_waiting {
        Some(true) => line.push_str(" · paused · loads wait for step"),
        Some(false) => line.push_str(" · paused"),
        None => {}
    }
    if unsaved {
        line.push_str(" · unsaved");
    }
    if !document.status.is_empty() {
        line.push_str(&format!(" · \"{}\"", document.status));
    }
    line
}

fn list_assets(
    mut calls: ToolCalls<ListAssets>,
    state: Res<ProjectState>,
    registry: Res<AssetRegistry>,
    placeable: Option<Res<PlaceableKinds>>,
) {
    for (arguments, reply) in calls.read() {
        if state.project.is_some() {
            match list(&registry, placeable.as_deref(), &arguments) {
                Ok(listing) => reply.ok(listing),
                Err(error) => reply.err(error),
            }
        }
    }
}

fn counted(count: usize) -> String {
    if count == 1 {
        "1 asset".to_owned()
    } else {
        format!("{count} assets")
    }
}

fn import_face<'a>(registry: &'a AssetRegistry, asset: &str) -> Result<&'a AssetEntry, ToolError> {
    let entry = find_asset(registry, asset)?;
    if is_import_face(entry) {
        Ok(entry)
    } else {
        Err(ToolError::new(
            "not_an_import",
            format!(
                "`{asset}` is not an import's scene; give the address or id of a line list_assets marks `· import of`."
            ),
        ))
    }
}

fn filtered<'a>(
    registry: &'a AssetRegistry,
    folds: &ImportFolds<'a>,
    arguments: &ListAssets,
) -> Result<Vec<&'a AssetEntry>, ToolError> {
    let query = arguments.query.as_deref().unwrap_or("").to_lowercase();
    let folder = arguments.folder.as_deref();
    let kind = arguments.kind.as_deref();
    let parts_of = arguments
        .parts_of
        .as_deref()
        .map(|asset| import_face(registry, asset))
        .transpose()?;
    let unfolded = kind.is_some() || !query.is_empty();
    Ok(registry
        .iter()
        .filter(|asset| {
            let face = folds.face_of(asset).map(|face| face.id);
            match parts_of {
                Some(wanted) => face == Some(wanted.id),
                None => unfolded || face.is_none(),
            }
        })
        .filter(|asset| {
            folder.is_none_or(|folder| {
                folder.is_empty()
                    || asset.folder() == folder
                    || asset
                        .folder()
                        .strip_prefix(folder)
                        .is_some_and(|suffix| suffix.starts_with('/'))
            })
        })
        .filter(|asset| kind.is_none_or(|kind| asset.kind == kind))
        .filter(|asset| folds.matches(asset, &query))
        .collect())
}

impl ImportFolds<'_> {
    fn fold_mark(&self, asset: &AssetEntry) -> String {
        if let Some(face) = self.face_of(asset) {
            return format!(" · part of {}", face.address);
        }
        match &asset.provenance {
            Some(provenance) if is_import_face(asset) => {
                let counted = match self.parts_of(asset.id).len() {
                    0 => "no parts".to_owned(),
                    1 => "1 part".to_owned(),
                    parts => format!("{parts} parts"),
                };
                format!(" · import of {} with {counted}", provenance.source)
            }
            _ => String::new(),
        }
    }
}

fn list(
    registry: &AssetRegistry,
    placeable: Option<&PlaceableKinds>,
    arguments: &ListAssets,
) -> Result<String, ToolError> {
    let folds = ImportFolds::new(registry);
    let matches = filtered(registry, &folds, arguments)?;
    let built_in = arguments.built_in();
    let total = matches.len() + built_in.len();
    if total == 0 {
        return Ok(format!(
            "No assets match. The project has {}.",
            counted(registry.iter().count())
        ));
    }
    let found = if total == 1 {
        "1 asset matches".to_owned()
    } else {
        format!("{} match", counted(total))
    };
    let limit = arguments.limit.max(1);
    let offset = arguments.offset;
    let stored = matches.iter().map(|asset| {
        let mark = if placeable.is_some_and(|kinds| kinds.contains(&asset.kind)) {
            " · placeable"
        } else {
            ""
        };
        format!(
            "{} · {} · {}{mark}{}",
            asset.location(),
            asset.kind,
            asset.id.simple_hex(),
            folds.fold_mark(asset)
        )
    });
    let engine = built_in.iter().map(|asset| {
        format!(
            "{} · {} · {} · built in",
            asset.name,
            asset.kind,
            asset.id.simple_hex()
        )
    });
    let shown: Vec<String> = stored.chain(engine).skip(offset).take(limit).collect();
    if shown.is_empty() {
        return Ok(format!("{found}; offset {offset} is past the last."));
    }
    let next = offset + shown.len();
    let mut lines = vec![format!("{found}; showing {}–{next}:", offset + 1)];
    lines.extend(shown);
    if next < total {
        lines.push(format!(
            "… {} more: list_assets {}",
            total - next,
            arguments.continuation(next, limit)
        ));
    }
    Ok(lines.join("\n"))
}

impl ListAssets {
    fn built_in(&self) -> Vec<BuiltInAsset> {
        let query = self.query.as_deref().unwrap_or("").to_lowercase();
        let asked = self.kind.is_some() || !query.is_empty();
        let in_folder = self
            .folder
            .as_deref()
            .is_some_and(|folder| !folder.is_empty());
        if !asked || in_folder || self.parts_of.is_some() {
            return Vec::new();
        }
        BuiltInAsset::all()
            .filter(|asset| self.kind.as_deref().is_none_or(|kind| asset.kind == kind))
            .filter(|asset| {
                [asset.name, asset.kind]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            })
            .collect()
    }

    fn continuation(&self, offset: usize, limit: usize) -> Value {
        let mut call = Map::new();
        if let Some(folder) = &self.folder {
            call.insert("folder".into(), folder.clone().into());
        }
        if let Some(kind) = &self.kind {
            call.insert("kind".into(), kind.clone().into());
        }
        call.insert("limit".into(), limit.into());
        call.insert("offset".into(), offset.into());
        if let Some(parts_of) = &self.parts_of {
            call.insert("parts_of".into(), parts_of.clone().into());
        }
        if let Some(query) = &self.query {
            call.insert("query".into(), query.clone().into());
        }
        Value::Object(call)
    }
}

type EditTargetDocument = Query<
    'static,
    'static,
    (&'static EditorDocument, Option<&'static PlayState>),
    With<EditTarget>,
>;

type TopLevel = Query<'static, 'static, Entity, (Without<ChildOf>, Without<GlobalListener>)>;

struct SceneView<'a> {
    starts: Vec<Entity>,
    children: &'a dyn Fn(Entity) -> Vec<Entity>,
    name: &'a dyn Fn(Entity) -> Option<&'a str>,
    label: &'a dyn Fn(Entity) -> String,
    components: &'a dyn Fn(Entity) -> Vec<(&'static str, &'static str)>,
    link: &'a dyn Fn(Entity) -> Option<String>,
    linked: &'a dyn Fn(Entity) -> bool,
    links: Links,
}

enum Links {
    Expanded,
    Collapsed { open: Option<Entity> },
}

impl SceneView<'_> {
    fn tree(&self, arguments: &SceneTree) -> String {
        if self.starts.is_empty() {
            return "The scene has no entities.".to_owned();
        }
        let depth = arguments.depth.max(1);
        let mut lines = TreeLines {
            view: self,
            depth,
            limit: arguments.limit.max(1),
            shown: 0,
            lines: Vec::new(),
        };
        for &start in &self.starts {
            lines.walk(start, 0);
        }
        let total: usize = self
            .starts
            .iter()
            .map(|&start| self.within(start, 0, depth))
            .sum();
        let shown = lines.shown;
        let mut lines = lines.lines;
        if shown < total {
            lines.push(format!(
                "… {} more within depth {depth}: scene_tree {}",
                total - shown,
                tree_call(
                    arguments.root.as_ref().and(self.starts.first().copied()),
                    depth,
                    total
                )
            ));
        }
        lines.join("\n")
    }

    fn search(
        &self,
        entity: Entity,
        path: &mut Vec<String>,
        visit: &mut dyn FnMut(Entity, &[String]),
    ) {
        path.push((self.label)(entity));
        visit(entity, path);
        for child in self.children_of(entity) {
            self.search(child, path, visit);
        }
        path.pop();
    }

    fn line(&self, entity: Entity, label: &str) -> String {
        let id = entity.to_id_string();
        let mut line = match (self.link)(entity) {
            Some(link) => format!("{id} {label} {link}"),
            None => {
                let names: Vec<_> = (self.components)(entity)
                    .into_iter()
                    .map(|(short, _)| short)
                    .collect();
                format!("{id} {label} [{}]", names.join(", "))
            }
        };
        if (self.linked)(entity) {
            line.push_str(" (linked)");
        }
        line
    }

    fn children_of(&self, entity: Entity) -> Vec<Entity> {
        match self.links {
            Links::Collapsed { open } if open != Some(entity) && (self.link)(entity).is_some() => {
                Vec::new()
            }
            _ => (self.children)(entity),
        }
    }

    fn subtree(&self, entity: Entity) -> usize {
        1 + self
            .children_of(entity)
            .into_iter()
            .map(|child| self.subtree(child))
            .sum::<usize>()
    }

    fn within(&self, entity: Entity, level: usize, depth: usize) -> usize {
        if level >= depth {
            return 0;
        }
        1 + self
            .children_of(entity)
            .into_iter()
            .map(|child| self.within(child, level + 1, depth))
            .sum::<usize>()
    }
}

fn top_of_scene(
    playing: bool,
    roots: &Query<Entity, With<SceneRoot>>,
    top_level: &SystemInputData<TopLevel>,
) -> Vec<Entity> {
    let mut starts: Vec<Entity> = if playing {
        top_level.iter().collect()
    } else {
        roots.iter().collect()
    };
    starts.sort_by_key(|entity| (entity.index(), entity.generation()));
    starts
}

fn components_of(
    components: &ComponentMetadata,
    entity: Entity,
) -> Vec<(&'static str, &'static str)> {
    let mut found: Vec<_> = components
        .component_ids(entity)
        .iter()
        .filter_map(|&id| components.registration(id))
        .map(|registration| (registration.short_name(), registration.type_path()))
        .collect();
    found.sort_unstable();
    found
}

fn children_of(children: &Query<&Children>, entity: Entity) -> Vec<Entity> {
    children
        .get_entity(entity)
        .map(|children| children.iter().copied().collect())
        .unwrap_or_default()
}

fn scene_tree(
    mut calls: ToolCalls<SceneTree>,
    roots: EditWorld<Query<Entity, With<SceneRoot>>>,
    top_level: EditWorld<TopLevel>,
    children: EditWorld<Query<&Children>>,
    names: EditWorld<Query<&Name>>,
    entities: EditWorld<SceneEntities>,
    components: EditWorld<ComponentMetadata>,
    documents: StaticSystemInput<EditTargetDocument>,
    links: EditWorld<Query<(&SceneLink, &SceneLinkState)>>,
    registry: Option<Res<AssetRegistry>>,
) {
    let Some((document, play)) = documents.iter().next() else {
        return;
    };
    let address = scene_address(document);
    let playing = play == Some(&PlayState::Playing);
    let kids = |entity| children_of(&children, entity);
    let name = |entity| names.get_entity(entity).map(|name| name.as_str());
    let label = |entity| label_of(entity, &roots, &names, address);
    let carried = |entity| components_of(&components, entity);
    let link = |entity| {
        links
            .get_entity(entity)
            .map(|(link, state)| link_row(link, state, registry.as_deref()))
    };
    let linked = |entity| {
        entities
            .get_entity(entity)
            .is_some_and(|(.., node)| node.is_some())
    };
    for (arguments, reply) in calls.read() {
        let starts = match &arguments.root {
            Some(id) => match resolve(id, &entities) {
                Ok(entity) => vec![entity],
                Err(error) => {
                    reply.err(error);
                    continue;
                }
            },
            None => top_of_scene(playing, &roots, &top_level),
        };
        let links = match playing {
            true => Links::Expanded,
            false => Links::Collapsed {
                open: arguments.root.is_some().then(|| starts[0]),
            },
        };
        let view = SceneView {
            starts,
            children: &kids,
            name: &name,
            label: &label,
            components: &carried,
            link: &link,
            linked: &linked,
            links,
        };
        reply.ok(view.tree(&arguments));
    }
}

fn find_entities(
    mut calls: ToolCalls<FindEntities>,
    roots: EditWorld<Query<Entity, With<SceneRoot>>>,
    top_level: EditWorld<TopLevel>,
    children: EditWorld<Query<&Children>>,
    names: EditWorld<Query<&Name>>,
    components: EditWorld<ComponentMetadata>,
    documents: StaticSystemInput<EditTargetDocument>,
    links: EditWorld<Query<(&SceneLink, &SceneLinkState)>>,
    entities: EditWorld<SceneEntities>,
    registry: Option<Res<AssetRegistry>>,
) {
    let Some((document, play)) = documents.iter().next() else {
        return;
    };
    let address = scene_address(document);
    let playing = play == Some(&PlayState::Playing);
    let kids = |entity| children_of(&children, entity);
    let name = |entity| names.get_entity(entity).map(|name| name.as_str());
    let label = |entity| label_of(entity, &roots, &names, address);
    let carried = |entity| components_of(&components, entity);
    let link = |entity| {
        links
            .get_entity(entity)
            .map(|(link, state)| link_row(link, state, registry.as_deref()))
    };
    let linked = |entity| {
        entities
            .get_entity(entity)
            .is_some_and(|(.., node)| node.is_some())
    };
    for (arguments, reply) in calls.read() {
        let view = SceneView {
            starts: top_of_scene(playing, &roots, &top_level),
            children: &kids,
            name: &name,
            label: &label,
            components: &carried,
            link: &link,
            linked: &linked,
            links: Links::Expanded,
        };
        reply.ok(view.find(&arguments));
    }
}

fn scene_address(document: &EditorDocument) -> &str {
    document
        .current
        .as_ref()
        .map_or("(scene)", |asset| asset.address.as_str())
}

fn label_of(
    entity: Entity,
    roots: &Query<Entity, With<SceneRoot>>,
    names: &Query<&Name>,
    address: &str,
) -> String {
    if roots.get_entity(entity).is_some() {
        return address.to_owned();
    }
    names
        .get_entity(entity)
        .filter(|name| !name.as_str().is_empty())
        .map_or_else(|| "(unnamed)".to_owned(), |name| name.as_str().to_owned())
}

struct TreeLines<'a, 'b> {
    view: &'a SceneView<'b>,
    depth: usize,
    limit: usize,
    shown: usize,
    lines: Vec<String>,
}

impl TreeLines<'_, '_> {
    fn walk(&mut self, entity: Entity, level: usize) {
        if self.shown >= self.limit {
            return;
        }
        self.shown += 1;
        let indent = "  ".repeat(level);
        let line = self.view.line(entity, &(self.view.label)(entity));
        self.lines.push(format!("{indent}{line}"));
        let children = self.view.children_of(entity);
        if children.is_empty() {
            return;
        }
        if level + 1 >= self.depth {
            let below = self.view.subtree(entity) - 1;
            self.lines.push(format!(
                "{indent}  … {below} more below: scene_tree {}",
                tree_call(Some(entity), self.depth.max(2), self.limit)
            ));
            return;
        }
        for child in children {
            self.walk(child, level + 1);
        }
    }
}

fn tree_call(root: Option<Entity>, depth: usize, limit: usize) -> Value {
    let mut call = Map::new();
    call.insert("depth".into(), depth.into());
    call.insert("limit".into(), limit.into());
    if let Some(root) = root {
        call.insert("root".into(), root.to_id_string().into());
    }
    Value::Object(call)
}

impl SceneView<'_> {
    fn find(&self, arguments: &FindEntities) -> String {
        let name = arguments.name.as_deref().map(str::to_lowercase);
        let wanted = arguments.component.as_deref();
        let mut found = Vec::new();
        let mut path = Vec::new();
        for &start in &self.starts {
            self.search(start, &mut path, &mut |entity, path| {
                let named = name.as_deref().is_none_or(|name| {
                    (self.name)(entity)
                        .is_some_and(|candidate| candidate.to_lowercase().contains(name))
                });
                let carries = wanted.is_none_or(|wanted| {
                    (self.components)(entity)
                        .iter()
                        .any(|(short, full)| short.eq_ignore_ascii_case(wanted) || *full == wanted)
                });
                if named && carries {
                    found.push(self.line(entity, &path.join(" > ")));
                }
            });
        }
        if found.is_empty() {
            return "No entities match.".to_owned();
        }
        let limit = arguments.limit.max(1);
        let mut lines = vec![if found.len() == 1 {
            "1 entity matches:".to_owned()
        } else {
            format!("{} entities match:", found.len())
        }];
        lines.extend(found.iter().take(limit).cloned());
        if found.len() > limit {
            let mut call = Map::new();
            if let Some(component) = &arguments.component {
                call.insert("component".into(), component.clone().into());
            }
            call.insert("limit".into(), found.len().into());
            if let Some(name) = &arguments.name {
                call.insert("name".into(), name.clone().into());
            }
            lines.push(format!(
                "… {} more: find_entities {}",
                found.len() - limit,
                Value::Object(call)
            ));
        }
        lines.join("\n")
    }
}

fn inspect(
    mut calls: ToolCalls<Inspect>,
    source: EditWorld<InspectionSource>,
    entities: EditWorld<SceneEntities>,
    names: EditWorld<Query<&Name>>,
    links: EditWorld<Query<(&SceneLink, &SceneLinkState)>>,
    scenes: EditWorld<Option<Res<AssetStore<Scene>>>>,
    open: EditWorld<Option<Res<OpenLinks>>>,
    (active, states): (Res<ActiveEditor>, Query<&PlayState>),
    registry: Res<InspectorRegistry>,
) {
    for (arguments, reply) in calls.read() {
        let (None, Some(entity)) = (&arguments.target, &arguments.entity) else {
            continue;
        };
        let answer = resolve(entity, &entities).and_then(|entity| {
            let link = links.get_entity(entity).map(|(link, state)| LinkLines {
                state: state_text(state),
                nodes: if playing(&active, &states)
                    || open.as_deref().is_some_and(|open| open.is_open(entity))
                {
                    "shown"
                } else {
                    "hidden"
                },
                changes: change_lines(link, state, &source.types(), scenes.as_deref()),
            });
            inspection(&source, &registry, &names, entity, &arguments, link)
        });
        match answer {
            Ok(text) => reply.ok(text),
            Err(error) => reply.err(error),
        }
    }
}

pub(super) type BoundsInputs = (
    Query<'static, 'static, Entity, With<SceneRoot>>,
    TopLevel,
    Query<'static, 'static, &'static Children>,
    Query<'static, 'static, (Entity, &'static Aabb, &'static GlobalTransform)>,
    Query<
        'static,
        'static,
        (Entity, &'static MeshComponent, Option<&'static Name>),
        (Without<Aabb>, Without<AabbSource>),
    >,
    Option<Res<'static, AssetServer>>,
    Option<Res<'static, AssetStore<Mesh>>>,
);

pub(super) fn measured(
    (roots, top_level, children, bounded, unmeasured, server, meshes): &SystemInputData<
        BoundsInputs,
    >,
    entity: Option<Entity>,
    playing: bool,
) -> Result<Aabb, ToolError> {
    let starts = match entity {
        Some(entity) => vec![entity],
        None => top_of_scene(playing, roots, top_level),
    };
    let within = subtree(starts, |entity| children.get_entity(entity));
    let what = entity.map_or_else(|| "the scene".to_owned(), |entity| entity.to_id_string());
    let without = || {
        unmeasured
            .iter()
            .filter(|(entity, ..)| within.contains(entity))
    };
    let named = |entity: Entity, name: Option<&Name>| {
        let id = entity.to_id_string();
        name.map_or_else(|| id.clone(), |name| format!("{id} {}", name.as_str()))
    };
    let never_loads = |mesh: &MeshComponent| {
        let id = mesh.handle.id();
        let stored = meshes
            .as_deref()
            .is_some_and(|meshes| meshes.get(&mesh.handle).is_some());
        let coming = server
            .as_deref()
            .is_none_or(|server| server.is_loading_or_loaded(id));
        id.is_nil() || !(stored || coming)
    };
    if let Some((entity, mesh, name)) = without().find(|(_, mesh, _)| never_loads(mesh)) {
        let why = if mesh.handle.id().is_nil() {
            "has no mesh set"
        } else {
            "names a mesh that is neither loaded nor loading, as one that failed to load is; see the log"
        };
        return Err(ToolError::new(
            "mesh_not_loaded",
            format!(
                "Cannot measure {what}: the MeshComponent of entity {} {why}, so it never gets its bounds. Set its handle with set_property, or remove it with remove_component or delete_entity, then measure again.",
                named(entity, name)
            ),
        ));
    }
    if let Some((entity, _, name)) = without().next() {
        return Err(ToolError::new(
            "busy",
            format!(
                "Not every mesh under {what} has its bounds yet, {} without, the first on entity {}: a mesh gets them a frame after it loads. Try again after a call that runs a frame, such as select.",
                without().count(),
                named(entity, name)
            ),
        ));
    }
    scene_bounds(bounded, Some(&within)).ok_or_else(|| {
        ToolError::new(
            "nothing_to_measure",
            format!(
                "Nothing to measure: no entity under {what} has a mesh. Call find_entities with component MeshComponent for the entities that have one."
            ),
        )
    })
}

fn hundredths(point: Vec3) -> [f32; 3] {
    point
        .to_array()
        .map(|value| (value * 100.0).round() / 100.0 + 0.0)
}

fn measured_line(bounds: Aabb) -> String {
    let [width, height, depth] = hundredths(bounds.extent());
    let [x, y, z] = hundredths(bounds.center());
    let [_, bottom, _] = hundredths(bounds.min);
    format!(
        "size {width:.2} × {height:.2} × {depth:.2} m · centre [{x:.2}, {y:.2}, {z:.2}] · bottom centre [{x:.2}, {bottom:.2}, {z:.2}]"
    )
}

fn measure(
    mut calls: ToolCalls<Measure>,
    entities: EditWorld<SceneEntities>,
    scene: EditWorld<BoundsInputs>,
    documents: StaticSystemInput<EditTargetDocument>,
) {
    let playing = documents
        .iter()
        .any(|(_, play)| play == Some(&PlayState::Playing));
    for (arguments, reply) in calls.read() {
        let answer = arguments
            .entity
            .as_deref()
            .map(|id| resolve(id, &entities))
            .transpose()
            .and_then(|entity| measured(&scene, entity, playing));
        match answer {
            Ok(bounds) => reply.ok(measured_line(bounds)),
            Err(error) => reply.err(error),
        }
    }
}

struct LinkLines {
    state: String,
    nodes: &'static str,
    changes: Vec<String>,
}

pub(super) fn names_component(short: &str, full: &str, name: &str) -> bool {
    short.eq_ignore_ascii_case(name) || full == name
}

fn inspection(
    source: &InspectionSource,
    registry: &InspectorRegistry,
    names: &Query<&Name>,
    entity: Entity,
    arguments: &Inspect,
    link: Option<LinkLines>,
) -> Result<String, ToolError> {
    let mut carried: Vec<_> = source
        .visible_components(entity)
        .into_iter()
        .filter_map(|(id, short)| Some((short, source.types().get(id)?.type_path(), id)))
        .collect();
    carried.sort_unstable();
    let mut internal = Vec::new();
    if arguments.components.is_none() {
        let types = source.types();
        let (hidden, shown): (Vec<_>, Vec<_>) = carried
            .into_iter()
            .partition(|(_, _, id)| types.get_type_data::<ReflectInternal>(*id).is_some());
        internal = hidden.into_iter().map(|(short, _, _)| short).collect();
        carried = shown;
    }
    if let Some(requested) = &arguments.components {
        let missing: Vec<&str> = requested
            .iter()
            .filter(|name| {
                !carried
                    .iter()
                    .any(|(short, full, _)| names_component(short, full, name))
            })
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            let present: Vec<&str> = carried.iter().map(|(short, _, _)| *short).collect();
            return Err(ToolError::new(
                "unknown_component",
                format!(
                    "{} carries no {}; it carries {}.",
                    entity.to_id_string(),
                    missing.join(", "),
                    if present.is_empty() {
                        "none".to_owned()
                    } else {
                        present.join(", ")
                    }
                ),
            ));
        }
    }
    let components: Vec<Value> = carried
        .into_iter()
        .filter(|(short, full, _)| {
            arguments.components.as_ref().is_none_or(|requested| {
                requested
                    .iter()
                    .any(|name| names_component(short, full, name))
            })
        })
        .map(|(short, full, id)| source.component_json(registry, entity, short, full, id))
        .collect();
    let mut answer = Map::new();
    answer.insert("entity".into(), entity.to_id_string().into());
    if let Some(name) = names.get_entity(entity) {
        answer.insert("name".into(), name.as_str().into());
    }
    answer.insert("components".into(), components.into());
    if !internal.is_empty() {
        answer.insert("internal".into(), internal.into());
    }
    if let Some(link) = link {
        answer.insert("state".into(), link.state.into());
        answer.insert("nodes".into(), link.nodes.into());
        answer.insert("changes".into(), link.changes.into());
    }
    Ok(Value::Object(answer).to_string())
}

impl InspectionSource<'_> {
    pub(super) fn component_json(
        &self,
        registry: &InspectorRegistry,
        entity: Entity,
        short: &str,
        full: &str,
        id: TypeId,
    ) -> Value {
        let mut component = Map::new();
        component.insert("name".into(), short.into());
        component.insert("type".into(), full.into());
        match self.read(entity, id) {
            Some(value) => insert_value(&mut component, value, &self.types(), registry),
            None => insert_unavailable(&mut component),
        }
        Value::Object(component)
    }
}

/// Adds `value` and `paths` to an answer's JSON.
pub(super) fn insert_value(
    answer: &mut Map<String, Value>,
    value: &dyn Reflect,
    types: &TypeRegistry,
    registry: &InspectorRegistry,
) {
    answer.insert("value".into(), bounded(to_json(value, types)));
    let rows = registry.collect(value, types);
    let listed = listed_paths(value, &rows);
    let paths: Vec<Value> = shown_paths(&listed)
        .iter()
        .map(|shown| {
            let listed = match shown {
                ShownPath::Listed(listed) => listed,
                ShownPath::Cut { list, total } => return cut_note(list, *total).into(),
            };
            let mut path = Map::new();
            path.insert("path".into(), listed.path.to_string().into());
            path.insert("adapter".into(), listed.adapter().is_some().into());
            if listed.names_enum {
                path.insert("enum".into(), true.into());
            }
            Value::Object(path)
        })
        .collect();
    answer.insert("paths".into(), paths.into());
}

/// Marks an answer's JSON as having no value to show.
pub(super) fn insert_unavailable(answer: &mut Map<String, Value>) {
    answer.insert("value".into(), Value::Null);
    answer.insert("unavailable".into(), true.into());
}

fn bounded(value: Value) -> Value {
    match value {
        Value::Array(elements) => {
            let total = elements.len();
            let mut kept: Vec<Value> = elements.into_iter().take(LIST_LIMIT).map(bounded).collect();
            if total > LIST_LIMIT {
                kept.push(format!("… {} more, {total} in all", total - LIST_LIMIT).into());
            }
            Value::Array(kept)
        }
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, bounded(value)))
                .collect(),
        ),
        other => other,
    }
}

fn screenshot_editor(
    mut calls: ToolCalls<Screenshot>,
    gpu: Res<Gpu>,
    host: Option<Res<HostPicture>>,
) {
    for (arguments, reply) in calls.read() {
        if arguments.target == ScreenshotTarget::Editor {
            let drawn = host.as_deref().and_then(|host| host.0.get());
            answer_picture(reply, &gpu, drawn, &arguments, "");
        }
    }
}

fn screenshot_viewport(
    mut calls: ToolCalls<Screenshot>,
    gpu: Res<Gpu>,
    targets: Query<&HostedApp, With<EditTarget>>,
    fly: EditWorld<Option<Res<FlyCamera>>>,
) {
    let Some(target) = targets.iter().next() else {
        return;
    };
    let pose = fly
        .as_deref()
        .map(FlyCamera::describe_pose)
        .unwrap_or_default();
    for (arguments, reply) in calls.read() {
        if arguments.target == ScreenshotTarget::Viewport {
            let drawn = target.picture().get();
            answer_picture(reply, &gpu, drawn, &arguments, &pose);
        }
    }
}

fn answer_picture(
    reply: &Reply,
    gpu: &Gpu,
    drawn: Option<RenderTexture>,
    shot: &Screenshot,
    text: &str,
) {
    if shot.max_edge == 0 {
        reply.err(ToolError::new(
            "invalid_arguments",
            "max_edge is the PNG's longest edge in pixels; give 1 or more.",
        ));
        return;
    }
    let Some(drawn) = drawn else {
        reply.err(ToolError::new(
            "busy",
            "Nothing has been drawn there yet; try again after a call that runs a frame, such as frame.",
        ));
        return;
    };
    let picture = fitted(gpu.read_texture(drawn.texture()), shot.max_edge);
    let mut png = std::io::Cursor::new(Vec::new());
    if let Err(error) = picture.write_to(&mut png, ImageFormat::Png) {
        reply.err(ToolError::new(
            "internal",
            format!("The picture did not encode as PNG: {error}"),
        ));
        return;
    }
    let Some(path) = &shot.path else {
        reply.ok_image(png.get_ref(), text);
        return;
    };
    match std::fs::write(path, png.get_ref()) {
        Ok(()) => reply.ok(format!(
            "wrote {path} · {} × {}",
            picture.width(),
            picture.height()
        )),
        Err(error) => reply.err(ToolError::new(
            "invalid_arguments",
            format!(
                "The picture was not written to {path}: {error}. Give a path in a folder that exists and can be written to."
            ),
        )),
    }
}

fn fitted(picture: RgbaImage, max_edge: u32) -> RgbaImage {
    let (width, height) = picture.dimensions();
    let longest = width.max(height);
    if longest <= max_edge {
        return picture;
    }
    let scaled = |edge: u32| {
        let edge =
            (u64::from(edge) * u64::from(max_edge) + u64::from(longest) / 2) / u64::from(longest);
        u32::try_from(edge).unwrap_or(max_edge).max(1)
    };
    image::imageops::resize(&picture, scaled(width), scaled(height), FilterType::Nearest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Reflect, Default)]
    struct Stride {
        length: f32,
    }

    #[derive(Reflect, Default)]
    struct Track {
        strides: Vec<Stride>,
        grid: Vec<Vec<f32>>,
        gain: f32,
    }

    fn shown(track: &Track) -> Vec<String> {
        let mut types = TypeRegistry::default();
        types.register::<Track>();
        let rows = InspectorRegistry::default().collect(track, &types);
        shown_paths(&listed_paths(track, &rows))
            .iter()
            .map(|shown| match shown {
                ShownPath::Listed(listed) => listed.path.to_string(),
                ShownPath::Cut { list, total } => cut_note(list, *total),
            })
            .collect()
    }

    fn strides(count: usize) -> Vec<Stride> {
        (0..count).map(|_| Stride::default()).collect()
    }

    #[test]
    fn a_struct_elements_fields_are_paths_and_a_long_list_shows_its_first_sixteen() {
        let track = Track {
            strides: strides(20),
            ..Track::default()
        };

        let mut expected = vec!["strides".to_owned()];
        expected.extend((0..16).map(|index| format!("strides.{index}.length")));
        expected.push("… 4 more of strides, 20 in all".to_owned());
        expected.extend(["grid".to_owned(), "gain".to_owned()]);
        assert_eq!(shown(&track), expected);
    }
}
