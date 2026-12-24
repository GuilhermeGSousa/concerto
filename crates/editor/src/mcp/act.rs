use std::path::PathBuf;

use concerto_app::{App, schedule_groups::LateUpdate};
use concerto_ecs::{
    Component, Entity, IntoSystemConfig, Query, Res, ResMut,
    command::CommandQueue,
    component::name::Name,
    events::event_reader::EventReader,
    query::filter::{With, Without},
    reflect::AppTypeRegistry,
};
use concerto_foundation::{
    assets::{
        Asset, AssetId,
        registry::{AssetEntry, AssetRegistry},
    },
    transform::{GlobalTransform, Transform},
};
use concerto_import::Importers;
use concerto_mcp::{
    AppMcpExt, McpServe, McpTool, Needs, PendingCall, ToolCalls, ToolError, answer_unanswered,
};
use concerto_reflect::{Reflect, ReflectedValue, TypeRegistry, to_json};
use concerto_render::components::camera::Camera;
use concerto_scene::scene::Scene;
use concerto_window::plugin::Window;
use glam::Vec3;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    asset_editor::{AssetEditorCommand, AssetEditorCommands, AssetEditorRegistry, EditorDocument},
    content::{self, AssetCreation},
    entity_ids::{SceneEntities, resolve},
    guard::{GuardChoice, UnsavedGuard},
    hosted::{EditTarget, EditWorld, EditWorldSignals, PlayState},
    import::{
        ImportFinished, ImportQueue, RowState, keep_project_sources_in_place, scan_content,
        stage_row, stage_sources, validate_rows,
    },
    project::{EditorCommand, EditorCommands, ProjectOpenFailed, ProjectOpened, ProjectState},
    scene::{SaveFailed, SceneOpenFailed, SceneOpened},
    tools::{
        camera::{
            EditorCamera, FlyCamera, FrameAll, FrameSelection, PlanView, SetCameraPose,
            ViewportCommands,
        },
        selection,
    },
};

use super::observe::{BoundsInputs, measured};

/// Opens the project in a directory of imported content, closing every open document, and waits until its catalogue is read.
#[derive(Deserialize, JsonSchema)]
pub struct OpenProject {
    /// The project's directory; a relative path is read from the editor's working directory.
    pub path: String,
    /// What to do with unsaved changes the call would lose; without it such a call fails with unsaved_changes.
    pub unsaved: Option<UnsavedChoice>,
}

/// Opens an asset of the project in its editor and waits until it has loaded; a scene replaces the one shown.
#[derive(Deserialize, JsonSchema)]
pub struct OpenAsset {
    /// The asset's address, such as content/level.gasset or content/hero/scene.gasset#mesh/0 for one stored in an import's file, or its id, as list_assets shows them.
    pub asset: String,
    /// What to do with unsaved changes the call would lose; without it such a call fails with unsaved_changes.
    pub unsaved: Option<UnsavedChoice>,
}

/// Creates an empty asset of a creatable kind in the project, as the Asset Browser's New does, and answers its address and id; open_asset then opens it.
#[derive(Deserialize, JsonSchema)]
pub struct CreateAsset {
    /// The kind of asset, such as Scene; an unknown kind answers the kinds that can be created.
    pub kind: String,
    /// The asset's name without an extension: letters, digits, spaces, - and _.
    pub name: String,
    /// The folder to create it in, such as content/rooms, made if it is missing; the content root without one.
    pub folder: Option<String>,
}

/// Imports a source file, such as a .glb, .obj, .bvh or .png, into the project, as the Import… dialog does, and answers the assets it wrote.
#[derive(Deserialize, JsonSchema)]
pub struct ImportSource {
    /// The source file; a relative path is read from the editor's working directory.
    pub source: String,
    /// Where the source is copied to in the project, such as assets/props/crate.glb, keeping its extension; assets/<file name> without one, or where it already is when it lies inside the project.
    pub destination: Option<String>,
    /// Changes to the importer's settings, as an object of the fields to change, such as {"scale": 0.5} for a .bvh; the others keep the values the project holds.
    pub settings: Option<serde_json::Value>,
    /// Changes to the settings of the asset an image source makes, such as {"compression": "Bc7", "max_size": "S512"}; the others keep the asset's current values.
    pub asset_settings: Option<serde_json::Value>,
}

/// Closes an open document.
#[derive(Deserialize, JsonSchema)]
pub struct CloseDocument {
    /// The document's id, such as 3v1, as status lists it.
    pub document: String,
    /// What to do with unsaved changes the call would lose; without it such a call fails with unsaved_changes.
    pub unsaved: Option<UnsavedChoice>,
}

/// What a call does with unsaved changes it would lose; a call that loses none ignores it.
#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum UnsavedChoice {
    /// Save them first, then carry on; a save that fails answers save_failed.
    Save,
    /// Drop them and carry on.
    Discard,
}

impl From<UnsavedChoice> for GuardChoice {
    fn from(choice: UnsavedChoice) -> Self {
        match choice {
            UnsavedChoice::Save => GuardChoice::Save,
            UnsavedChoice::Discard => GuardChoice::Discard,
        }
    }
}

/// Selects an entity of the open scene, or clears the selection when no entity is given.
#[derive(Deserialize, JsonSchema)]
pub struct Select {
    /// The entity to select, such as 42v3, as scene_tree shows it.
    pub entity: Option<String>,
}

/// Moves the editor camera to show an entity and its children, selecting it, or the whole scene when no entity is given, and puts the default lens back.
#[derive(Deserialize, JsonSchema)]
pub struct Frame {
    /// The entity to frame, such as 42v3, as scene_tree shows it.
    pub entity: Option<String>,
}

/// Places the editor camera at a position, facing a point or turned by yaw and pitch, through a lens when one is given, and answers the pose it took.
#[derive(Deserialize, JsonSchema)]
pub struct SetCamera {
    /// Where the camera goes, as [x, y, z] in metres.
    pub position: [f32; 3],
    /// A point to face, as [x, y, z]; give this or yaw and pitch.
    pub look_at: Option<[f32; 3]>,
    /// Radians around world up: 0 faces -Z and a positive yaw turns left. Give it with pitch, or look_at instead.
    pub yaw: Option<f32>,
    /// Radians up from level, kept within ±1.55. Give it with yaw, or look_at instead.
    pub pitch: Option<f32>,
    /// The lens: the vertical field of view in radians, from 0.01 to 3. Without it the lens stays as it is; frame puts the default, 0.785, back.
    pub fovy: Option<f32>,
}

/// Puts the editor camera above an entity and everything under it, or above the whole scene, looking down through a 10° lens far enough to hold it with a margin, so the viewport reads as a plan. Answers the pose and, on a second line, `1 px = 0.0340 m · up is -Z · right is +X`: the scale of the viewport's picture at full size, to three significant figures, at the height of the middle of what it shows. frame puts the default lens back.
#[derive(Deserialize, JsonSchema)]
pub struct PlanViewArgs {
    /// The entity to look down on, such as 42v3, as scene_tree shows it; the whole scene without one.
    pub entity: Option<String>,
}

#[derive(Component)]
struct OpeningProject {
    requested: PathBuf,
    canonical: Option<PathBuf>,
}

#[derive(Component)]
struct OpeningAsset {
    asset: AssetEntry,
    kind: &'static str,
    document: Option<Entity>,
}

#[derive(Component)]
struct CreatingAsset {
    kind: &'static str,
    name: String,
}

#[derive(Component)]
struct ImportingSource {
    destination: String,
}

#[derive(Component)]
struct ClosingDocument(Entity);

#[derive(Component)]
struct Guarded(Option<GuardChoice>);

impl Guarded {
    fn new(unsaved: Option<UnsavedChoice>) -> Self {
        Self(unsaved.map(GuardChoice::from))
    }
}

#[derive(Component)]
struct CancelledPrompt(Vec<String>);

#[derive(Component)]
struct SavingFirst(Vec<Entity>);

#[derive(Component)]
enum AwaitingPose {
    Framed(String),
    Placed,
    Plan(Vec3),
}

pub(super) fn build(app: &mut App) {
    app.add_tool::<OpenProject, _>(McpTool::new("open_project"), open_project)
        .add_tool::<OpenAsset, _>(McpTool::new("open_asset").needs(Needs::Project), open_asset)
        .add_tool::<CreateAsset, _>(
            McpTool::new("create_asset").needs(Needs::Project),
            create_asset,
        )
        .add_tool::<ImportSource, _>(
            McpTool::new("import_source").needs(Needs::Project),
            import_source,
        )
        .add_tool::<CloseDocument, _>(McpTool::new("close_document"), close_document)
        .add_tool::<Select, _>(McpTool::new("select").needs(Needs::Scene), select)
        .add_tool::<Frame, _>(McpTool::new("frame").needs(Needs::Scene), frame)
        .add_tool::<SetCamera, _>(McpTool::new("set_camera").needs(Needs::Scene), set_camera)
        .add_tool::<PlanViewArgs, _>(McpTool::new("plan_view").needs(Needs::Scene), plan_view)
        .add_system(
            McpServe,
            answer_posed
                .before(frame)
                .before(set_camera)
                .before(plan_view)
                .before(answer_unanswered),
        )
        .add_system(
            LateUpdate,
            (
                answer_raised_prompt,
                answer_failed_saves,
                answer_project_opens,
                answer_asset_opens,
                answer_asset_creations,
                answer_imports,
                answer_closes,
            ),
        );
}

fn busy() -> ToolError {
    ToolError::new(
        "busy",
        "A project is opening; call status until it says busy: no, then try again.",
    )
}

impl ProjectState {
    fn project_opening(&self, commands: &EditorCommands) -> bool {
        self.busy()
            || commands
                .0
                .iter()
                .any(|command| matches!(command, EditorCommand::OpenProject(_)))
    }
}

fn open_project(
    mut calls: ToolCalls<OpenProject>,
    state: Res<ProjectState>,
    mut commands: ResMut<EditorCommands>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        if state.project_opening(&commands) {
            reply.err(busy());
            continue;
        }
        let requested = PathBuf::from(&arguments.path);
        commands
            .0
            .push_back(EditorCommand::OpenProject(requested.clone()));
        cmd.spawn((
            PendingCall::new(reply, "the project to open"),
            OpeningProject {
                canonical: requested.canonicalize().ok(),
                requested,
            },
            Guarded::new(arguments.unsaved),
        ));
    }
}

fn counted(count: usize, one: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {one}s")
    }
}

fn answer_project_opens(
    mut opened: EventReader<ProjectOpened>,
    mut failed: EventReader<ProjectOpenFailed>,
    state: Res<ProjectState>,
    registry: Res<AssetRegistry>,
    waiting: Query<(Entity, &PendingCall, &OpeningProject), Without<CancelledPrompt>>,
    mut cmd: CommandQueue,
) {
    for event in opened.read() {
        for (entity, pending, opening) in waiting.iter() {
            if opening.canonical.as_ref() != Some(&event.root) {
                continue;
            }
            let summary = state
                .project
                .as_ref()
                .filter(|project| project.root == event.root)
                .map(|_| {
                    format!(
                        ": {}, {}",
                        counted(registry.iter().count(), "asset"),
                        counted(registry.of_type::<Scene>().count(), "scene")
                    )
                })
                .unwrap_or_default();
            pending
                .reply
                .ok(format!("Opened {}{summary}.", event.root.display()));
            cmd.despawn(entity);
        }
    }
    for event in failed.read() {
        for (entity, pending, opening) in waiting.iter() {
            if opening.requested == event.root {
                pending
                    .reply
                    .err(ToolError::new("open_failed", event.message.clone()));
                cmd.despawn(entity);
            }
        }
    }
}

pub(super) fn find_asset<'a>(
    registry: &'a AssetRegistry,
    asset: &str,
) -> Result<&'a AssetEntry, ToolError> {
    registry
        .id_for_location(asset)
        .or_else(|| AssetId::from_simple_hex(asset).ok())
        .and_then(|id| registry.get(id))
        .ok_or_else(|| {
            ToolError::new(
                "unknown_asset",
                format!("No asset `{asset}` in the project; list_assets shows addresses and ids."),
            )
        })
}

fn opened(asset: &AssetEntry, document: Entity) -> String {
    format!(
        "Opened {} in document {}.",
        asset.address,
        document.to_id_string()
    )
}

fn open_asset(
    mut calls: ToolCalls<OpenAsset>,
    state: Res<ProjectState>,
    registry: Res<AssetRegistry>,
    editors: Res<AssetEditorRegistry>,
    mut documents: Query<(Entity, &mut EditorDocument)>,
    mut commands: ResMut<EditorCommands>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        if state.project_opening(&commands) {
            reply.err(busy());
            continue;
        }
        if state.project.is_none() {
            continue;
        }
        let asset = match find_asset(&registry, &arguments.asset) {
            Ok(asset) => asset.clone(),
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let Some(kind) = editors.editor_kind(&asset.kind) else {
            reply.err(ToolError::new(
                "open_failed",
                format!(
                    "{} is a {}, which has no editor; list_assets kind=Scene shows what opens.",
                    asset.address, asset.kind
                ),
            ));
            continue;
        };
        commands.0.push_back(EditorCommand::OpenAsset(asset.id));
        let document = documents
            .iter_mut()
            .find(|(_, document)| document.asset_type == kind)
            .map(|(entity, _)| entity);
        if let Some(entity) = document
            && let Some((_, mut shown)) = documents.get_entity_mut(entity)
        {
            if shown
                .current
                .as_ref()
                .is_some_and(|current| current.id == asset.id)
            {
                reply.ok(opened(&asset, entity));
                continue;
            }
            if shown
                .failed
                .as_ref()
                .is_some_and(|failed| failed.id == asset.id)
            {
                shown.failed = None;
            }
        }
        cmd.spawn((
            PendingCall::new(reply, "the asset to open"),
            OpeningAsset {
                asset,
                kind,
                document,
            },
            Guarded::new(arguments.unsaved),
        ));
    }
}

fn answer_asset_opens(
    mut opened_scenes: EventReader<SceneOpened>,
    mut failed_scenes: EventReader<SceneOpenFailed>,
    documents: Query<(Entity, &EditorDocument)>,
    waiting: Query<(Entity, &PendingCall, &OpeningAsset), Without<CancelledPrompt>>,
    mut cmd: CommandQueue,
) {
    let awaits = |opening: &OpeningAsset, document: Entity, asset: &AssetEntry| {
        opening.asset.id == asset.id && opening.document.is_none_or(|known| known == document)
    };
    for event in opened_scenes.read() {
        for (entity, pending, opening) in waiting.iter() {
            if awaits(opening, event.document, &event.asset) {
                pending.reply.ok(opened(&opening.asset, event.document));
                cmd.despawn(entity);
            }
        }
    }
    for event in failed_scenes.read() {
        for (entity, pending, opening) in waiting.iter() {
            if awaits(opening, event.document, &event.asset) {
                pending
                    .reply
                    .err(ToolError::new("open_failed", event.message.clone()));
                cmd.despawn(entity);
            }
        }
    }
    for (entity, pending, opening) in waiting.iter() {
        if opening.kind == Scene::name() {
            continue;
        }
        let shown = documents.iter().find(|(_, document)| {
            document.asset_type == opening.kind
                && document
                    .current
                    .as_ref()
                    .is_some_and(|asset| asset.id == opening.asset.id)
        });
        if let Some((document, _)) = shown {
            pending.reply.ok(opened(&opening.asset, document));
            cmd.despawn(entity);
            continue;
        }
        let failed = documents.iter().find(|(_, document)| {
            document.asset_type == opening.kind
                && document
                    .failed
                    .as_ref()
                    .is_some_and(|asset| asset.id == opening.asset.id)
        });
        if let Some((_, document)) = failed {
            pending
                .reply
                .err(ToolError::new("open_failed", document.status.clone()));
            cmd.despawn(entity);
        }
    }
}

fn create_asset(
    mut calls: ToolCalls<CreateAsset>,
    state: Res<ProjectState>,
    editors: Res<AssetEditorRegistry>,
    commands: Res<EditorCommands>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        if state.project_opening(&commands) {
            reply.err(busy());
            continue;
        }
        if state.project.is_none() {
            continue;
        }
        let Some(kind) = editors
            .creatable()
            .map(|(kind, _)| kind)
            .find(|kind| kind.eq_ignore_ascii_case(&arguments.kind))
        else {
            let kinds: Vec<&str> = editors.creatable().map(|(kind, _)| kind).collect();
            reply.err(ToolError::new(
                "unknown_kind",
                format!(
                    "No asset of kind `{}` can be created; the kinds that can are: {}.",
                    arguments.kind,
                    kinds.join(", ")
                ),
            ));
            continue;
        };
        cmd.trigger(content::CreateAsset {
            kind: kind.into(),
            folder: arguments.folder.clone(),
            name: arguments.name.clone(),
            open: false,
        });
        cmd.spawn((
            PendingCall::new(reply, "the asset to be created"),
            CreatingAsset {
                kind,
                name: arguments.name.clone(),
            },
        ));
    }
}

fn answer_asset_creations(
    mut creations: EventReader<AssetCreation>,
    waiting: Query<(Entity, &PendingCall, &CreatingAsset)>,
    mut cmd: CommandQueue,
) {
    for creation in creations.read() {
        let Some((entity, pending, creating)) = waiting.iter().find(|(_, _, creating)| {
            creating.kind == creation.kind
                && creation
                    .address
                    .ends_with(&format!("/{}.gasset", creating.name))
        }) else {
            continue;
        };
        match &creation.result {
            Ok(id) => pending.reply.ok(format!(
                "Created {} · {} · {}. Open it with open_asset.",
                creation.address,
                creating.kind,
                id.simple_hex()
            )),
            Err(message) => pending.reply.err(ToolError::new(
                "create_failed",
                format!(
                    "{message}. Give a name of letters, digits, spaces, - and _ that list_assets does not show in that folder, and a folder inside the content root."
                ),
            )),
        }
        cmd.despawn(entity);
    }
}

fn import_source(
    mut calls: ToolCalls<ImportSource>,
    state: Res<ProjectState>,
    commands: Res<EditorCommands>,
    mut queue: ResMut<ImportQueue>,
    importers: Res<Importers>,
    types: Res<AppTypeRegistry>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        if state.project_opening(&commands) {
            reply.err(busy());
            continue;
        }
        let Some(root) = state.project.as_ref().map(|project| project.root.clone()) else {
            continue;
        };
        let source = PathBuf::from(&arguments.source);
        if !source.is_file() {
            reply.err(ToolError::new(
                "unknown_source",
                format!(
                    "No file at {}; give a path to a source file, absolute or from the editor's working directory.",
                    source.display()
                ),
            ));
            continue;
        }
        let mut rows = stage_sources(vec![source]);
        match &arguments.destination {
            Some(destination) => rows[0].destination = destination.clone(),
            None => keep_project_sources_in_place(&mut rows, &root),
        }
        stage_row(&mut rows[0], &scan_content(&root), &importers);
        validate_rows(&mut rows, &root, &importers);
        if let RowState::Rejected(reason) = &rows[0].state {
            reply.err(ToolError::new(
                "import_refused",
                format!(
                    "{} cannot be imported to {}: {reason}. A destination is a file inside the project with the source's extension.",
                    arguments.source, rows[0].destination
                ),
            ));
            continue;
        }
        let (Some(Ok(staged)), Some(importer)) = (
            &rows[0].staged,
            importers.for_extension(
                &rows[0]
                    .source
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy(),
            ),
        ) else {
            continue;
        };
        let types = types.read();
        let settings = patched(
            "settings",
            arguments.settings.as_ref(),
            Some(importer.clone_settings(staged.settings.as_ref())),
            &types,
        );
        let asset_settings = patched(
            "asset_settings",
            arguments.asset_settings.as_ref(),
            staged
                .asset_settings
                .as_deref()
                .map(|value| importer.clone_settings(value)),
            &types,
        );
        match (settings, asset_settings) {
            (Ok(settings), Ok(asset_settings)) => {
                rows[0].settings = settings;
                rows[0].asset_settings = asset_settings;
            }
            (Err(reason), _) | (_, Err(reason)) => {
                reply.err(ToolError::new(
                    "invalid_arguments",
                    format!("{}: {reason}", arguments.source),
                ));
                continue;
            }
        }
        let destination = rows[0].destination.clone();
        queue.enqueue(rows);
        cmd.spawn((
            PendingCall::new(reply, "the import to finish"),
            ImportingSource { destination },
        ));
    }
}

fn patched(
    argument: &str,
    patch: Option<&serde_json::Value>,
    current: Option<Box<dyn Reflect>>,
    types: &TypeRegistry,
) -> Result<Option<Box<dyn Reflect>>, String> {
    let Some(patch) = patch else {
        return Ok(None);
    };
    let Some(mut value) = current else {
        return Err(format!(
            "its importer has no {argument}; leave out {argument}"
        ));
    };
    let shown = to_json(value.as_ref(), types);
    let refused = |reason: String| {
        format!(
            "in {argument}, {reason}; the current {argument} are {shown}. Give an object of the fields to change."
        )
    };
    let type_id = (value.as_ref() as &dyn std::any::Any).type_id();
    let stored = ReflectedValue::from_json(patch, type_id, types).map_err(&refused)?;
    let warnings = stored.apply(value.as_mut());
    if let Some(warning) = warnings.first() {
        return Err(refused(warning.to_string()));
    }
    Ok(Some(value))
}

fn answer_imports(
    mut finished: EventReader<ImportFinished>,
    waiting: Query<(Entity, &PendingCall, &ImportingSource)>,
    mut cmd: CommandQueue,
) {
    for event in finished.read() {
        let Some((entity, pending, _)) = waiting
            .iter()
            .find(|(_, _, importing)| importing.destination == event.destination)
        else {
            continue;
        };
        match &event.result {
            Ok(imported) => {
                let mut answer = format!(
                    "Imported {}: {}, {}.",
                    event.destination,
                    counted(imported.assets.len(), "asset"),
                    counted(imported.siblings.len(), "sibling file")
                );
                for asset in &imported.assets {
                    answer.push_str(&format!(
                        "\n{} · {} · {}",
                        asset.location(),
                        asset.kind,
                        asset.id.simple_hex()
                    ));
                }
                if !event.settings.is_empty() {
                    answer.push_str(&format!("\n\n{}", event.settings.trim_end()));
                }
                pending.reply.ok(answer);
            }
            Err(reason) => pending.reply.err(ToolError::new(
                "import_failed",
                format!("{} was not imported: {reason}", event.destination),
            )),
        }
        cmd.despawn(entity);
    }
}

pub(super) fn unknown_document(id: &str) -> ToolError {
    ToolError::new(
        "unknown_entity",
        format!("No open document `{id}`; status lists the documents and their ids."),
    )
}

fn close_document(
    mut calls: ToolCalls<CloseDocument>,
    documents: Query<Entity, With<EditorDocument>>,
    mut requests: ResMut<AssetEditorCommands>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let id = &arguments.document;
        let Some(document) =
            Entity::parse_id(id).filter(|&entity| documents.get_entity(entity).is_some())
        else {
            reply.err(unknown_document(id));
            continue;
        };
        requests.0.push_back(AssetEditorCommand::Close(document));
        cmd.spawn((
            PendingCall::new(reply, "the document to close"),
            ClosingDocument(document),
            Guarded::new(arguments.unsaved),
        ));
    }
}

fn answer_closes(
    documents: Query<&EditorDocument>,
    waiting: Query<(Entity, &PendingCall, &ClosingDocument), Without<CancelledPrompt>>,
    mut cmd: CommandQueue,
) {
    for (entity, pending, closing) in waiting.iter() {
        if documents.get_entity(closing.0).is_none() {
            pending
                .reply
                .ok(format!("Closed document {}.", closing.0.to_id_string()));
            cmd.despawn(entity);
        }
    }
}

pub(super) fn describe_document(entity: Entity, documents: &Query<&EditorDocument>) -> String {
    let address = documents.get_entity(entity).map(|document| {
        document
            .current
            .as_ref()
            .map_or(document.title.as_str(), |asset| asset.address.as_str())
            .to_owned()
    });
    match address {
        Some(address) => format!("{} {address}", entity.to_id_string()),
        None => entity.to_id_string(),
    }
}

fn answer_raised_prompt(
    mut guard: ResMut<UnsavedGuard>,
    raising: Query<(Entity, &Guarded), (With<PendingCall>, Without<CancelledPrompt>)>,
    cancelled: Query<(Entity, &PendingCall, &CancelledPrompt)>,
    documents: Query<&EditorDocument>,
    mut cmd: CommandQueue,
) {
    if !guard.asking() {
        for (entity, pending, prompt) in cancelled.iter() {
            pending.reply.err(ToolError::new(
                "unsaved_changes",
                format!(
                    "The call would discard unsaved changes in {}, so it was cancelled; save them first.",
                    prompt.0.join(", ")
                ),
            ));
            cmd.despawn(entity);
        }
        return;
    }
    let Some((call, guarded)) = raising.iter().next() else {
        return;
    };
    if let Some(choice) = guarded.0 {
        if choice == GuardChoice::Save {
            cmd.insert(SavingFirst(guard.documents().to_vec()), call);
        }
        guard.choose(choice);
        return;
    }
    let named = guard
        .documents()
        .iter()
        .map(|&document| describe_document(document, &documents))
        .collect();
    guard.choose(GuardChoice::Cancel);
    cmd.insert(CancelledPrompt(named), call);
}

fn answer_failed_saves(
    mut failed: EventReader<SaveFailed>,
    waiting: Query<(Entity, &PendingCall, &SavingFirst)>,
    mut cmd: CommandQueue,
) {
    let failures: Vec<&SaveFailed> = failed.read().collect();
    for (entity, pending, saving) in waiting.iter() {
        if let Some(failure) = failures
            .iter()
            .find(|failure| saving.0.contains(&failure.document))
        {
            pending
                .reply
                .err(ToolError::new("save_failed", failure.message.clone()));
            cmd.despawn(entity);
        }
    }
}

pub(super) fn label(entity: Entity, names: &Query<&Name>) -> String {
    match names.get_entity(entity) {
        Some(name) if !name.as_str().is_empty() => {
            format!("{} {}", entity.to_id_string(), name.as_str())
        }
        _ => entity.to_id_string(),
    }
}

fn select(
    mut calls: ToolCalls<Select>,
    entities: EditWorld<SceneEntities>,
    names: EditWorld<Query<&Name>>,
    mut scene: EditWorldSignals,
) {
    for (arguments, reply) in calls.read() {
        match arguments.entity.as_deref().map(|id| resolve(id, &entities)) {
            Some(Ok(entity)) => {
                scene.trigger(selection::Select(Some(entity)));
                reply.ok(format!("Selected {}.", label(entity, &names)));
            }
            Some(Err(error)) => reply.err(error),
            None => {
                scene.trigger(selection::Select(None));
                reply.ok("Selection cleared.");
            }
        }
    }
}

fn playing(targets: &Query<&PlayState, With<EditTarget>>) -> bool {
    targets.iter().any(|state| *state == PlayState::Playing)
}

fn camera_refused() -> ToolError {
    ToolError::new(
        "refused",
        "The game is playing and has no editor camera; stop the game to place the camera.",
    )
}

fn frame(
    mut calls: ToolCalls<Frame>,
    entities: EditWorld<SceneEntities>,
    names: EditWorld<Query<&Name>>,
    targets: Query<&PlayState, With<EditTarget>>,
    mut scene: EditWorldSignals,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        if playing(&targets) {
            reply.err(camera_refused());
            continue;
        }
        let framed = match arguments.entity.as_deref().map(|id| resolve(id, &entities)) {
            Some(Ok(entity)) => {
                scene.trigger(selection::Select(Some(entity)));
                scene.trigger(FrameSelection);
                label(entity, &names)
            }
            Some(Err(error)) => {
                reply.err(error);
                continue;
            }
            None => {
                scene.trigger(FrameAll);
                "the whole scene".to_owned()
            }
        };
        cmd.spawn((
            PendingCall::new(reply, "the camera to frame"),
            AwaitingPose::Framed(framed),
        ));
    }
}

fn invalid_pose(message: &str) -> ToolError {
    ToolError::new("invalid_arguments", message)
}

impl SetCamera {
    fn pose_of(&self) -> Result<SetCameraPose, ToolError> {
        let finite = self
            .position
            .iter()
            .chain(self.look_at.iter().flatten())
            .chain(&self.yaw)
            .chain(&self.pitch)
            .chain(&self.fovy)
            .all(|number| number.is_finite());
        if !finite {
            return Err(invalid_pose(
                "position, look_at, yaw, pitch and fovy must be finite numbers within f32's range, about ±3.4e38.",
            ));
        }
        let lens = FlyCamera::MIN_FOVY..=FlyCamera::MAX_FOVY;
        if self.fovy.is_some_and(|fovy| !lens.contains(&fovy)) {
            return Err(invalid_pose(&format!(
                "fovy is the vertical field of view in radians; give a number from {} to {}.",
                FlyCamera::MIN_FOVY,
                FlyCamera::MAX_FOVY
            )));
        }
        let position = Vec3::from_array(self.position);
        let pose = match (self.look_at, self.yaw, self.pitch) {
            (Some(target), None, None) => {
                SetCameraPose::looking_at(position, Vec3::from_array(target)).ok_or_else(|| {
                    invalid_pose("look_at is the camera's own position; give a point away from it.")
                })
            }
            (None, Some(yaw), Some(pitch)) => Ok(SetCameraPose {
                position,
                yaw,
                pitch,
                fovy: None,
            }),
            _ => Err(invalid_pose(
                "Give either look_at, or yaw and pitch together, but not both.",
            )),
        }?;
        Ok(SetCameraPose {
            fovy: self.fovy,
            ..pose
        })
    }
}

fn set_camera(
    mut calls: ToolCalls<SetCamera>,
    targets: Query<&PlayState, With<EditTarget>>,
    mut scene: EditWorldSignals,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        if playing(&targets) {
            reply.err(camera_refused());
            continue;
        }
        match arguments.pose_of() {
            Ok(pose) => {
                scene.trigger(pose);
                cmd.spawn((
                    PendingCall::new(reply, "the camera to move"),
                    AwaitingPose::Placed,
                ));
            }
            Err(error) => reply.err(error),
        }
    }
}

fn plan_view(
    mut calls: ToolCalls<PlanViewArgs>,
    entities: EditWorld<SceneEntities>,
    bounds: EditWorld<BoundsInputs>,
    targets: Query<&PlayState, With<EditTarget>>,
    mut scene: EditWorldSignals,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        if playing(&targets) {
            reply.err(camera_refused());
            continue;
        }
        let entity = match arguments.entity.as_deref().map(|id| resolve(id, &entities)) {
            Some(Ok(entity)) => Some(entity),
            Some(Err(error)) => {
                reply.err(error);
                continue;
            }
            None => None,
        };
        match measured(&bounds, entity, false) {
            Ok(measured) => {
                scene.trigger(PlanView { entity });
                cmd.spawn((
                    PendingCall::new(reply, "the camera to move"),
                    AwaitingPose::Plan(measured.center()),
                ));
            }
            Err(error) => reply.err(error),
        }
    }
}

fn shown(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0 + 0.0
}

impl FlyCamera {
    pub(super) fn describe_pose(&self) -> String {
        let [x, y, z] = self.position.to_array().map(shown);
        let [fx, fy, fz] = self.forward().to_array().map(shown);
        format!(
            "Camera at ({x:.3}, {y:.3}, {z:.3}), yaw {:.3}, pitch {:.3}, fovy {:.3}, looking along ({fx:.3}, {fy:.3}, {fz:.3}).",
            shown(self.yaw),
            shown(self.pitch),
            shown(self.fovy)
        )
    }

    fn describe_plan(&self, centre: Vec3, picture_height: u32) -> String {
        let scale = self.metres_per_pixel(centre, picture_height as f32);
        let decimals = (2.0 - scale.log10().floor()).clamp(3.0, 9.0) as usize;
        format!("1 px = {scale:.decimals$} m · up is -Z · right is +X")
    }
}

fn answer_posed(
    waiting: Query<(Entity, &PendingCall, &AwaitingPose)>,
    fly: EditWorld<Option<Res<FlyCamera>>>,
    requests: EditWorld<Option<Res<ViewportCommands>>>,
    cameras: EditWorld<Query<(&Camera, &Transform, &GlobalTransform), With<EditorCamera>>>,
    window: EditWorld<Option<Res<Window>>>,
    mut cmd: CommandQueue,
) {
    let (Some(fly), Some(requests), Some(window)) =
        (fly.as_deref(), requests.as_deref(), window.as_deref())
    else {
        return;
    };
    let framing = requests.frame_selection || requests.frame_all;
    let placed = cameras
        .iter()
        .next()
        .is_some_and(|(camera, transform, drawn)| {
            fly.placed(camera, transform) && drawn.matrix() == transform.compute_matrix()
        });
    if framing || !placed {
        return;
    }
    for (entity, pending, awaiting) in waiting.iter() {
        let pose = fly.describe_pose();
        pending.reply.ok(match awaiting {
            AwaitingPose::Framed(framed) => format!("Framed {framed}. {pose}"),
            AwaitingPose::Placed => pose,
            AwaitingPose::Plan(centre) => {
                format!("{pose}\n{}", fly.describe_plan(*centre, window.size().1))
            }
        });
        cmd.despawn(entity);
    }
}
