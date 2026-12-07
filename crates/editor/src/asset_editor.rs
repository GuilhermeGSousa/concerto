//! Lifecycle and registration for asset editors.

use anyhow::{Result, bail};
use concerto_app::{App, InspectedAsset};
use concerto_ecs::events::{event_reader::EventReader, event_writer::EventWriter};
use concerto_ecs::{
    Component, Entity, Query, Resource,
    command::{CommandQueue, EntityCommandQueue},
    resource::{Res, ResMut},
};
use concerto_foundation::assets::content::save_content_asset_into;
use concerto_foundation::assets::{Asset, AssetId, CreatableAsset};
use concerto_window::input::actions::ActionFired;
use derive_more::Deref;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

use concerto_foundation::assets::registry::{AssetEntry, AssetRegistry};

use crate::import_fold::qualified_name;
use crate::inspected_asset::InspectedAssetEditor;
use crate::project::AssetsWritten;
use crate::scene::{SaveFailed, SceneSaved};
use crate::tool_editor::{ToolDocument, ToolEditorRegistry};

/// Installs an editor's components when its document is created.
pub trait AssetEditor: Send + Sync + 'static {
    /// Inserts this editor's components on a new document; `editor` is the document's entity.
    fn build(&self, _editor: &mut EntityCommandQueue) {}
    /// Whether this editor's tabs show a close button.
    fn closable(&self) -> bool {
        true
    }
    /// The preview `App` this editor's documents host, if any.
    fn preview(&self) -> Option<PreviewSpec> {
        None
    }
    /// Whether this editor's documents get a host in the left panel's region, in place of the hierarchy.
    fn left_host(&self) -> bool {
        true
    }
    /// Whether this editor's documents get a host in the bottom strip, beside the Asset Browser.
    fn bottom_host(&self) -> bool {
        false
    }
    /// Whether this editor's tabs show their inspected values as the tab's main content.
    fn form(&self) -> bool {
        false
    }
}

/// What an asset editor's preview `App` adds to the game's recipe.
#[derive(Clone, Copy)]
pub struct PreviewSpec {
    /// Adds the editor's preview plugins to the `App`, after the game's recipe.
    pub build: fn(&mut App),
}

/// Writes a new asset of one creatable type.
pub struct Creator(Box<dyn Fn(&Path, &str, &mut AssetRegistry) -> Result<AssetId> + Send + Sync>);

impl Creator {
    /// Writes a new asset at `project_root/address`, records it in `registry`, and returns its id.
    ///
    /// # Errors
    ///
    /// Returns an error when the asset cannot be written or recorded.
    pub fn create(
        &self,
        project_root: &Path,
        address: &str,
        registry: &mut AssetRegistry,
    ) -> Result<AssetId> {
        (self.0)(project_root, address, registry)
    }
}

/// Registered asset editor implementations, keyed by asset type.
#[derive(Resource, Default)]
pub struct AssetEditorRegistry {
    editors: HashMap<&'static str, Box<dyn AssetEditor>>,
    creators: BTreeMap<&'static str, Creator>,
}

pub(crate) const MAX_NEW_NUMBER: usize = 999;

pub(crate) fn new_asset_name(kind: &str, number: usize) -> String {
    match number {
        0 => format!("New {kind}"),
        number => format!("New {kind} {number}"),
    }
}

/// Checks `name` against the rules for an asset name typed in the editor.
///
/// # Errors
///
/// Returns a message for the user when `name` is empty, holds anything but ASCII letters,
/// digits, spaces, `-` and `_`, is longer than 64 characters, starts or ends with a space, or
/// is a name Windows reserves for devices, such as `CON` or `COM1`.
pub fn valid_asset_name(name: &str) -> Result<(), String> {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if name.is_empty() {
        return Err("A name cannot be empty".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
    {
        return Err("A name holds only letters, digits, spaces, - and _".into());
    }
    if name.len() > 64 {
        return Err("A name holds at most 64 characters".into());
    }
    if name.starts_with(' ') || name.ends_with(' ') {
        return Err("A name cannot start or end with a space".into());
    }
    if RESERVED
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
    {
        return Err(format!("{name} is a reserved name on Windows"));
    }
    Ok(())
}

impl AssetEditorRegistry {
    /// Registers `E` as the editor of documents of the asset type `T`.
    ///
    /// # Errors
    ///
    /// Returns an error when `T` already has an editor.
    pub fn register<T: Asset, E: AssetEditor + Default>(&mut self) -> Result<()> {
        if self.editors.contains_key(T::name()) {
            bail!("an editor is already registered for {}", T::name());
        }
        self.editors.insert(T::name(), Box::new(E::default()));
        Ok(())
    }

    /// Registers `E` for `T`, and lets the editor create a new `T` with `T::new_asset`.
    ///
    /// # Errors
    ///
    /// Returns an error when `T` already has an editor, or when the name of a new `T`,
    /// such as `New <kind> 999`, is not a valid asset name.
    pub fn register_creatable<T: CreatableAsset, E: AssetEditor + Default>(
        &mut self,
    ) -> Result<()> {
        let longest = new_asset_name(T::name(), MAX_NEW_NUMBER);
        if let Err(error) = valid_asset_name(&longest) {
            bail!("{longest} is not a valid asset name: {error}");
        }
        self.register::<T, E>()?;
        self.creators.insert(
            T::name(),
            Creator(Box::new(|root, address, registry| {
                save_content_asset_into(&T::new_asset(), root, address, registry)
            })),
        );
        Ok(())
    }

    /// Gives `record`'s kind the generic inspector editor and makes it creatable.
    ///
    /// Does nothing when the kind has an editor already. When the name of a new asset of the
    /// kind is not a valid asset name, logs a warning and registers nothing.
    pub fn register_inspected(&mut self, record: InspectedAsset) {
        if self.editors.contains_key(record.kind) {
            return;
        }
        let longest = new_asset_name(record.kind, MAX_NEW_NUMBER);
        if let Err(error) = valid_asset_name(&longest) {
            log::warn!(
                "{} is not offered for editing: {longest} is not a valid asset name: {error}",
                record.kind
            );
            return;
        }
        self.editors
            .insert(record.kind, Box::new(InspectedAssetEditor { record }));
        self.creators.insert(
            record.kind,
            Creator(Box::new(move |root, address, registry| {
                (record.create)(root, address, registry)
            })),
        );
    }

    /// The creatable asset kinds and their creators, ordered by kind.
    pub fn creatable(&self) -> impl Iterator<Item = (&'static str, &Creator)> {
        self.creators.iter().map(|(kind, creator)| (*kind, creator))
    }

    /// Returns the registered asset kind matching `kind`, if it has an editor.
    pub fn editor_kind(&self, kind: &str) -> Option<&'static str> {
        self.editors.get_key_value(kind).map(|(kind, _)| *kind)
    }

    /// Whether a tab of `kind` shows a close button; a kind with no editor does.
    pub fn closable(&self, kind: &str) -> bool {
        self.editors
            .get(kind)
            .is_none_or(|editor| editor.closable())
    }

    /// The preview `App` a document of `kind` hosts; a kind with no editor has none.
    pub fn preview(&self, kind: &str) -> Option<PreviewSpec> {
        self.editors.get(kind).and_then(|editor| editor.preview())
    }

    /// Whether a document of `kind` gets a `left` host; a kind with no editor does.
    pub fn left_host(&self, kind: &str) -> bool {
        self.editors
            .get(kind)
            .is_none_or(|editor| editor.left_host())
    }

    /// Whether a document of `kind` gets a `bottom` host; a kind with no editor does not.
    pub fn bottom_host(&self, kind: &str) -> bool {
        self.editors
            .get(kind)
            .is_some_and(|editor| editor.bottom_host())
    }

    /// Whether a document of `kind` shows its inspected values in place of the centre.
    ///
    /// True when its editor says [`AssetEditor::form`] and hosts no preview.
    pub fn form(&self, kind: &str) -> bool {
        self.editors
            .get(kind)
            .is_some_and(|editor| editor.form() && editor.preview().is_none())
    }
}

/// Application convenience API for asset editor registration.
pub trait AssetEditorAppExt {
    /// Registers `E` as the editor of `T` in the app's [`AssetEditorRegistry`].
    ///
    /// # Errors
    ///
    /// Returns an error when [`AssetEditorRegistry`] is not installed, when `T` already has an
    /// editor, or when a tool is registered as `T`'s kind.
    fn register_asset_editor<T: Asset, E: AssetEditor + Default>(&mut self) -> Result<&mut Self>;
    /// Registers `E` for `T`, and lets the content browser create a new `T` with `T::new_asset`.
    ///
    /// # Errors
    ///
    /// Returns an error when [`AssetEditorRegistry`] is not installed, when `T` already has an
    /// editor, when a tool is registered as `T`'s kind, or when the name of a new `T` is not a
    /// valid asset name.
    fn register_creatable_asset_editor<T: CreatableAsset, E: AssetEditor + Default>(
        &mut self,
    ) -> Result<&mut Self>;
}
impl AssetEditorAppExt for App {
    fn register_asset_editor<T: Asset, E: AssetEditor + Default>(&mut self) -> Result<&mut Self> {
        if let Some(tools) = self.get_resource::<ToolEditorRegistry>() {
            tools.refuse_asset_kind(T::name())?;
        }
        self.get_resource_mut::<AssetEditorRegistry>()
            .ok_or_else(|| anyhow::anyhow!("AssetEditorRegistry is not installed"))?
            .register::<T, E>()?;
        Ok(self)
    }

    fn register_creatable_asset_editor<T: CreatableAsset, E: AssetEditor + Default>(
        &mut self,
    ) -> Result<&mut Self> {
        if let Some(tools) = self.get_resource::<ToolEditorRegistry>() {
            tools.refuse_asset_kind(T::name())?;
        }
        self.get_resource_mut::<AssetEditorRegistry>()
            .ok_or_else(|| anyhow::anyhow!("AssetEditorRegistry is not installed"))?
            .register_creatable::<T, E>()?;
        Ok(self)
    }
}

/// An open document: one tab, the asset it shows, and the request to show another.
#[derive(Component, Clone)]
pub struct EditorDocument {
    /// The asset kind, which names the editor that owns the document.
    pub asset_type: &'static str,
    /// Tab title retained even if the initial load fails.
    pub title: String,
    /// The asset the document shows, `None` until its first load succeeds.
    pub current: Option<AssetEntry>,
    /// The asset the document was asked to show and is still loading.
    pub pending: Option<AssetEntry>,
    /// When the document was opened, relative to the others; tabs are ordered by it.
    pub order: u64,
    /// The status text the document shows, such as the outcome of its last load or save.
    pub status: String,
    /// The last request that failed to load, until a request replaces it.
    pub failed: Option<AssetEntry>,
}

impl EditorDocument {
    /// Applies the result of work started for `asset`, if the document still asks for it.
    pub fn finish_request(&mut self, asset: &AssetEntry, result: Result<()>) -> bool {
        if !self.is_request_current(asset) {
            return false;
        }
        match result {
            Ok(()) => {
                self.current = self.pending.take();
                self.failed = None;
                if let Some(asset) = &self.current {
                    self.title = qualified_name(asset).into_owned();
                }
                self.status.clear();
            }
            Err(error) => {
                self.status = format!("{error:#}");
                self.failed = self.pending.take();
            }
        }
        true
    }

    /// Whether work started for `asset` still matches the document's request.
    pub fn is_request_current(&self, asset: &AssetEntry) -> bool {
        self.pending.as_ref() == Some(asset)
    }
}

/// On a document whose content differs from what is on disk.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct Unsaved;

/// On a document while one of its workers runs, so MCP `status` reads busy and frames keep running.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct BackgroundWork;

/// Asks the editor owning this document to write it to disk; that editor removes the marker.
#[derive(Component)]
pub struct SaveRequested;

pub(crate) fn request_save(
    mut fired: EventReader<ActionFired>,
    active: Res<ActiveEditor>,
    documents: Query<&EditorDocument>,
    unsaved: Query<&Unsaved>,
    mut commands: CommandQueue,
) {
    let save = fired
        .read()
        .fold(false, |save, action| save | action.is(crate::actions::Save));
    let Some(entity) = active.0.filter(|_| save) else {
        return;
    };
    if unsaved.get_entity(entity).is_some()
        && documents
            .get_entity(entity)
            .is_some_and(|document| document.pending.is_none())
    {
        commands.insert(SaveRequested, entity);
    }
}

/// What a save wrote: `asset` is what the document now shows, and `written` every file written.
pub struct SavedFiles {
    /// The asset the document shows after the save.
    pub asset: AssetEntry,
    /// Every asset the save wrote, `asset` among them.
    pub written: Vec<AssetEntry>,
}

impl From<AssetEntry> for SavedFiles {
    fn from(asset: AssetEntry) -> Self {
        Self {
            written: vec![asset.clone()],
            asset,
        }
    }
}

/// Ends a requested save of `entity`: removes `SaveRequested`, sets the status, writes `SceneSaved` or `SaveFailed`, and on success removes `Unsaved`.
pub fn report_save(
    entity: Entity,
    document: &mut EditorDocument,
    outcome: Result<SavedFiles>,
    saved: &mut EventWriter<SceneSaved>,
    failed: &mut EventWriter<SaveFailed>,
    cmd: &mut CommandQueue,
) {
    cmd.remove::<SaveRequested>(entity);
    match outcome {
        Ok(files) => {
            let addresses: Vec<&str> = files
                .written
                .iter()
                .map(|asset| asset.address.as_str())
                .collect();
            document.status = format!("Saved {}", addresses.join(", "));
            saved.write(SceneSaved {
                document: entity,
                asset: files.asset,
                written: files.written,
            });
            cmd.remove::<Unsaved>(entity);
        }
        Err(error) => {
            let message = format!("Save failed: {error:#}");
            document.status = message.clone();
            failed.write(SaveFailed {
                document: entity,
                message,
            });
        }
    }
}

pub(crate) fn report_saves_as_written(
    mut saved: EventReader<SceneSaved>,
    mut written: EventWriter<AssetsWritten>,
) {
    for saved in saved.read() {
        if !saved.written.is_empty() {
            written.write(AssetsWritten {
                ids: saved.written.iter().map(|asset| asset.id).collect(),
            });
        }
    }
}

/// The active document, the front tab, or `None` when no document is open.
#[derive(Resource, Default, Deref)]
pub struct ActiveEditor(pub Option<Entity>);

/// Marks a UI entity that belongs to a document, such as a host of its widgets, so it is despawned
/// when the document closes.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorOwned(pub Entity);

/// The UI parents a document's editor builds its widgets under, one per panel region, shown while
/// the document is active.
#[derive(Component, Default, Clone, Copy)]
pub struct EditorHosts {
    /// In the viewport's region, or `None` for an editor with a preview or a form.
    pub canvas: Option<Entity>,
    /// In the left panel's region, or `None` for a form editor and for one whose [`AssetEditor::left_host`] is `false`.
    pub left: Option<Entity>,
    /// In the inspector's region.
    pub inspector: Option<Entity>,
    /// In the bottom strip, beside the Asset Browser, for an editor whose
    /// [`AssetEditor::bottom_host`] is `true`.
    pub bottom: Option<Entity>,
}

/// A request to open, activate or close documents, queued on [`AssetEditorCommands`].
pub enum AssetEditorCommand {
    /// Opens an asset of the current project; one that is not in it is ignored.
    Open(AssetEntry),
    /// Opens the tool registered as this kind, or brings its open tab to the front; an unknown
    /// kind is ignored.
    OpenTool(&'static str),
    /// Makes the document the active one.
    Activate(Entity),
    /// Closes the document, once the unsaved-changes prompt allows it; a game playing on it stops.
    Close(Entity),
    /// Closes every document, without asking about unsaved changes.
    CloseAll,
}
/// The queue of [`AssetEditorCommand`]s, run in order each update.
#[derive(Resource, Default)]
pub struct AssetEditorCommands(pub VecDeque<AssetEditorCommand>);

/// Applies the queued [`AssetEditorCommands`]: opens, activates and closes documents.
pub fn process_editor_commands(
    mut requests: ResMut<AssetEditorCommands>,
    (registry, tools): (Res<AssetEditorRegistry>, Option<Res<ToolEditorRegistry>>),
    assets: Res<AssetRegistry>,
    mut active: ResMut<ActiveEditor>,
    mut guard: ResMut<crate::guard::UnsavedGuard>,
    documents: Query<(Entity, &EditorDocument)>,
    unsaved: Query<&Unsaved>,
    owned: Query<(Entity, &EditorOwned)>,
    states: Query<&crate::hosted::PlayState>,
    mut commands: CommandQueue,
) {
    if requests.0.is_empty() {
        return;
    }
    let stop_game = |entity: Entity, commands: &mut CommandQueue| {
        if states.get_entity(entity).is_some_and(|state| state.is_on()) {
            commands.trigger(crate::hosted::StopPlay(entity));
        }
    };
    let mut next_active = active.0;
    let mut staged: Vec<_> = documents.iter().map(|(e, d)| (e, d.clone())).collect();
    let mut created = HashSet::new();
    let mut created_tools = HashSet::new();
    let mut changed = HashSet::new();
    let mut closed = HashSet::new();
    for request in requests.0.drain(..) {
        match request {
            AssetEditorCommand::Open(asset) => {
                if assets.get(asset.id).is_none() {
                    continue;
                }
                let Some(asset_type) = registry.editor_kind(&asset.kind) else {
                    continue;
                };
                if let Some((entity, doc)) =
                    staged.iter_mut().find(|(_, d)| d.asset_type == asset_type)
                {
                    let is_unsaved =
                        !created.contains(entity) && unsaved.get_entity(*entity).is_some();
                    if is_unsaved && doc.current.as_ref().is_none_or(|a| a.id != asset.id) {
                        stop_game(*entity, &mut commands);
                        guard.hold(
                            crate::guard::GuardedIntent::Editor(AssetEditorCommand::Open(asset)),
                            vec![*entity],
                        );
                        continue;
                    }
                    if doc.pending.as_ref().is_none_or(|a| a.id != asset.id) {
                        if doc.current.as_ref().is_some_and(|a| a.id == asset.id) {
                            doc.pending = None;
                            doc.status.clear();
                        } else {
                            doc.status = format!("Opening {}…", asset.address);
                            doc.failed = None;
                            doc.pending = Some(asset);
                        }
                        changed.insert(*entity);
                    }
                    next_active = Some(*entity);
                } else {
                    let order = staged.iter().map(|(_, d)| d.order).max().unwrap_or(0) + 1;
                    let entity = commands.spawn(()).entity();
                    staged.push((
                        entity,
                        EditorDocument {
                            asset_type,
                            title: qualified_name(&asset).into_owned(),
                            status: format!("Opening {}…", asset.address),
                            failed: None,
                            current: None,
                            pending: Some(asset),
                            order,
                        },
                    ));
                    created.insert(entity);
                    changed.insert(entity);
                    next_active = Some(entity);
                }
            }
            AssetEditorCommand::OpenTool(kind) => {
                let Some(tab) = tools.as_deref().and_then(|tools| tools.tab(kind)) else {
                    continue;
                };
                if let Some((entity, _)) = staged.iter().find(|(_, d)| d.asset_type == tab.kind) {
                    next_active = Some(*entity);
                    continue;
                }
                let order = staged.iter().map(|(_, d)| d.order).max().unwrap_or(0) + 1;
                let entity = commands.spawn(ToolDocument).entity();
                staged.push((
                    entity,
                    EditorDocument {
                        asset_type: tab.kind,
                        title: tab.title.clone(),
                        current: None,
                        pending: None,
                        order,
                        status: String::new(),
                        failed: None,
                    },
                ));
                created_tools.insert(entity);
                changed.insert(entity);
                next_active = Some(entity);
            }
            AssetEditorCommand::Activate(entity) => {
                if staged.iter().any(|(e, _)| *e == entity) {
                    next_active = Some(entity);
                }
            }
            AssetEditorCommand::Close(entity) => {
                if let Some(index) = staged.iter().position(|(e, _)| *e == entity) {
                    if !created.contains(&entity) && unsaved.get_entity(entity).is_some() {
                        stop_game(entity, &mut commands);
                        guard.hold(
                            crate::guard::GuardedIntent::Editor(AssetEditorCommand::Close(entity)),
                            vec![entity],
                        );
                        continue;
                    }
                    let (_, doc) = staged.remove(index);
                    closed.insert(entity);
                    if next_active == Some(entity) {
                        next_active = staged
                            .iter()
                            .filter(|(_, d)| d.order < doc.order)
                            .max_by_key(|(_, d)| d.order)
                            .or_else(|| staged.iter().min_by_key(|(_, d)| d.order))
                            .map(|(e, _)| *e);
                    }
                }
            }
            AssetEditorCommand::CloseAll => {
                closed.extend(staged.drain(..).map(|(e, _)| e));
                next_active = None;
            }
        }
    }
    if active.0 != next_active {
        active.0 = next_active;
        commands.trigger(crate::hosted::SetEditTarget(next_active));
    }
    for (entity, doc) in staged {
        if created.contains(&entity)
            && let Some(editor) = registry.editors.get(doc.asset_type)
        {
            editor.build(&mut commands.entity(entity));
        }
        if created_tools.contains(&entity)
            && let Some(tools) = &tools
        {
            tools.build(doc.asset_type, &mut commands.entity(entity));
        }
        if changed.contains(&entity) {
            commands.insert(doc, entity);
        }
    }
    for (entity, owner) in owned.iter() {
        if closed.contains(&owner.0) {
            commands.despawn(entity);
        }
    }
    for entity in closed {
        stop_game(entity, &mut commands);
        commands.despawn(entity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use concerto_ecs::{
        IntoSystem, System, World,
        events::{event_channel::EventChannel, event_cursor::EventCursor},
    };
    use concerto_foundation::assets::AssetId;

    #[derive(serde::Serialize, serde::Deserialize)]
    struct TestAsset;
    impl Asset for TestAsset {
        fn name() -> &'static str {
            "TestAsset"
        }
    }
    #[derive(Default)]
    struct Fake;
    impl AssetEditor for Fake {}

    fn asset(path: &str) -> AssetEntry {
        AssetEntry {
            embedded_in: None,
            id: AssetId::from_path(path),
            address: path.into(),
            kind: "TestAsset".into(),
            provenance: Some(concerto_foundation::assets::content::ImportProvenance {
                source: path.into(),
                sub_asset: String::new(),
            }),
        }
    }

    fn world() -> World {
        let mut w = World::new();
        w.insert_resource(AssetEditorCommands::default());
        w.insert_resource(ActiveEditor::default());
        w.insert_resource(crate::guard::UnsavedGuard::default());
        let mut registry = AssetRegistry::default();
        for path in ["a", "b", "c"] {
            registry.insert(asset(path));
        }
        w.insert_resource(registry);
        let mut r = AssetEditorRegistry::default();
        r.register::<TestAsset, Fake>().unwrap();
        w.insert_resource(r);
        w
    }

    fn push(w: &mut World, command: AssetEditorCommand) {
        w.get_resource_mut::<AssetEditorCommands>()
            .unwrap()
            .0
            .push_back(command);
        let mut system = process_editor_commands.into_system();
        system.initialize(w);
        system.run_and_apply((), w);
    }

    fn open(w: &mut World, path: &str) -> Entity {
        push(w, AssetEditorCommand::Open(asset(path)));
        w.get_resource::<ActiveEditor>().unwrap().0.unwrap()
    }

    fn finish(w: &mut World, editor: Entity, asset: &AssetEntry, result: Result<()>) -> bool {
        w.get_component_for_entity_mut::<EditorDocument>(editor)
            .is_some_and(|doc| doc.finish_request(asset, result))
    }

    fn current(w: &World, editor: Entity) -> Option<AssetId> {
        w.get_component_for_entity::<EditorDocument>(editor)
            .unwrap()
            .current
            .as_ref()
            .map(|asset| asset.id)
    }

    #[test]
    fn a_document_shows_the_asset_last_opened_and_keeps_it_through_a_stale_or_failed_result() {
        let mut w = world();
        let e = open(&mut w, "a");
        assert!(finish(&mut w, e, &asset("a"), Ok(())));
        assert_eq!(current(&w, e), Some(asset("a").id));

        push(&mut w, AssetEditorCommand::Open(asset("b")));
        push(&mut w, AssetEditorCommand::Open(asset("c")));
        assert!(!finish(&mut w, e, &asset("b"), Ok(())));
        assert_eq!(current(&w, e), Some(asset("a").id));

        assert!(finish(&mut w, e, &asset("c"), Err(anyhow::anyhow!("bad"))));
        assert_eq!(current(&w, e), Some(asset("a").id));

        push(&mut w, AssetEditorCommand::Open(asset("b")));
        assert!(finish(&mut w, e, &asset("b"), Ok(())));
        assert_eq!(current(&w, e), Some(asset("b").id));
        assert_eq!(w.get_resource::<ActiveEditor>().unwrap().0, Some(e));
    }

    #[test]
    fn replacing_or_closing_a_dirty_document_is_held_for_the_guard() {
        let asking_about = |w: &World| {
            w.get_resource::<crate::guard::UnsavedGuard>()
                .unwrap()
                .documents()
                .to_vec()
        };
        let mut w = world();
        let e = open(&mut w, "a");
        assert!(finish(&mut w, e, &asset("a"), Ok(())));
        w.insert(Unsaved, e);

        open(&mut w, "b");
        let doc = w.get_component_for_entity::<EditorDocument>(e).unwrap();
        assert!(doc.pending.is_none());
        assert_eq!(asking_about(&w), [e]);

        w.insert_resource(crate::guard::UnsavedGuard::default());
        push(&mut w, AssetEditorCommand::Close(e));
        assert!(w.entity_is_valid(e));
        assert_eq!(asking_about(&w), [e]);

        w.insert_resource(crate::guard::UnsavedGuard::default());
        w.remove_component::<Unsaved>(e);
        push(&mut w, AssetEditorCommand::Close(e));
        assert!(!w.entity_is_valid(e));
        assert!(asking_about(&w).is_empty());
    }

    #[test]
    fn the_save_action_asks_an_unsaved_document_to_save() {
        let mut w = world();
        let e = open(&mut w, "a");
        assert!(finish(&mut w, e, &asset("a"), Ok(())));
        w.insert_resource(EventChannel::<ActionFired>::default());
        let fire_save = |w: &mut World| {
            let channel = w.get_resource_mut::<EventChannel<ActionFired>>().unwrap();
            channel.update();
            channel.update();
            channel.push_event(ActionFired::new(crate::actions::Save));
            let mut system = request_save.into_system();
            system.initialize(w);
            system.run_and_apply((), w);
            w.get_component_for_entity::<SaveRequested>(e).is_some()
        };

        assert!(!fire_save(&mut w));
        w.insert(Unsaved, e);
        assert!(fire_save(&mut w));
    }

    #[test]
    fn a_save_sends_the_files_it_wrote_as_written() {
        let mut w = World::new();
        w.insert_resource(EventChannel::<SceneSaved>::new());
        w.insert_resource(EventChannel::<AssetsWritten>::new());
        let mut system = report_saves_as_written.into_system();
        system.initialize(&mut w);
        let saved = asset("b");
        let document = w.spawn((Unsaved,));
        w.get_resource_mut::<EventChannel<SceneSaved>>()
            .unwrap()
            .push_event(SceneSaved {
                document,
                asset: asset("a"),
                written: vec![saved.clone()],
            });

        system.run_and_apply((), &mut w);

        let written: Vec<AssetsWritten> = w
            .get_resource::<EventChannel<AssetsWritten>>()
            .unwrap()
            .read_from(&mut EventCursor::default())
            .cloned()
            .collect();
        assert_eq!(
            written,
            [AssetsWritten {
                ids: vec![saved.id]
            }]
        );
    }

    #[test]
    fn asset_names_follow_the_name_rules_on_every_platform() {
        let longest = "a".repeat(64);
        for name in ["New Scene 1", "Forest_Path-2", longest.as_str(), "COM10"] {
            assert_eq!(valid_asset_name(name), Ok(()), "{name:?}");
        }
        let too_long = "a".repeat(65);
        for name in [
            "",
            too_long.as_str(),
            " scene",
            "scene ",
            "CON",
            "nul",
            "Com1",
            "lpt9",
            "a/b",
            "a\\b",
            "a.b",
            "a*b",
            "\u{c9}COLE",
        ] {
            assert!(valid_asset_name(name).is_err(), "{name:?}");
        }
    }
}
