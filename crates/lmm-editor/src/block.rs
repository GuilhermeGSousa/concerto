use std::{
    path::{Path, PathBuf},
    thread::JoinHandle,
};

use concerto_ecs::{
    Added, Changed, Component, Entity, Or, Query, Res, ResMut, With,
    command::CommandQueue,
    events::{event_reader::EventReader, event_writer::EventWriter},
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
};
use concerto_editor::{
    asset_editor::{BackgroundWork, EditorDocument, EditorHosts},
    project::{AssetsWritten, ProjectState},
};
use concerto_foundation::assets::{
    AssetId,
    content::decode_content_asset,
    handle::AssetHandle,
    registry::{AssetEntry, AssetRegistry},
};
use concerto_lmm::{ModelTraining, PlayedFiles};
use concerto_motion_matching::MotionDatabase;
use concerto_ui::{
    elements::prelude::*, interaction::UIClick, node::UINode, text::UIText, theme::UITheme,
    transform::UIValue,
};

use crate::status::{ReadModels, training_lines};

const LINES: usize = 6;

struct StatusRead {
    lines: Vec<String>,
    watched: Vec<AssetId>,
    played: Option<PlayedFiles>,
}

impl StatusRead {
    fn of(project_root: &Path, registry: &AssetRegistry, model: &AssetEntry) -> Self {
        let lines = training_lines(project_root, registry, model)
            .unwrap_or_else(|error| vec![format!("{error:#}")]);
        let played = PlayedFiles::read(project_root, registry, model).ok();
        let mut watched = watched_inputs(project_root, registry, model);
        watched.extend(
            played
                .iter()
                .flat_map(|played| &played.networks)
                .map(|network| network.id),
        );
        Self {
            lines,
            watched,
            played,
        }
    }
}

fn watched_inputs(
    project_root: &Path,
    registry: &AssetRegistry,
    model: &AssetEntry,
) -> Vec<AssetId> {
    let mut watched = Vec::new();
    let read = |entry: &AssetEntry| entry.read_record(project_root).ok();
    let Some(database) = ModelTraining::read(project_root, model)
        .ok()
        .map(|training| training.database.id())
        .filter(|id| !id.is_nil())
    else {
        return watched;
    };
    watched.push(database);
    if let Some((_, definition)) = registry
        .get(database)
        .and_then(read)
        .and_then(|bytes| decode_content_asset::<MotionDatabase>(&bytes).ok())
    {
        watched.push(definition.skeleton.id());
        watched.extend(definition.clips().map(AssetHandle::id));
    }
    watched
}

struct StatusJob {
    handle: JoinHandle<StatusRead>,
    asset: AssetEntry,
}

#[derive(Component, Default)]
pub(crate) struct TrainingStatus {
    wanted: bool,
    shown: Option<AssetId>,
    watched: Vec<AssetId>,
    job: Option<StatusJob>,
    lines: Vec<String>,
}

#[derive(Component)]
pub(crate) struct TrainingBlock {
    rows: Vec<Entity>,
}

pub(crate) fn follow_training_inputs(
    mut written: EventReader<AssetsWritten>,
    mut documents: Query<(&EditorDocument, &mut TrainingStatus)>,
) {
    let ids: Vec<AssetId> = written
        .read()
        .flat_map(|written| written.ids.iter().copied())
        .collect();
    for (editor, mut status) in documents.iter_mut() {
        let current = editor.current.as_ref().map(|entry| entry.id);
        if editor.pending.is_none() && current != status.shown {
            status.shown = current;
            status.wanted = true;
        }
        let named = status
            .shown
            .iter()
            .chain(&status.watched)
            .any(|id| ids.contains(id));
        if !status.wanted && named {
            status.wanted = true;
        }
    }
}

impl TrainingStatus {
    fn finish(&mut self, editor: &EditorDocument) -> Option<PlayedFiles> {
        let job = self.job.take()?;
        let read = job.handle.join();
        if editor.current.as_ref() != Some(&job.asset) || editor.pending.is_some() {
            return None;
        }
        match read {
            Ok(read) => {
                self.lines = read.lines;
                self.watched = read.watched;
                read.played
            }
            Err(_) => {
                self.lines = vec!["The status worker panicked.".to_owned()];
                None
            }
        }
    }

    fn start(&mut self, editor: &EditorDocument, root: &Path, registry: &AssetRegistry) {
        self.wanted = false;
        let Some(asset) = editor.current.clone() else {
            return;
        };
        let root: PathBuf = root.to_path_buf();
        let registry = registry.clone();
        let read = asset.clone();
        self.job = Some(StatusJob {
            handle: std::thread::spawn(move || StatusRead::of(&root, &registry, &read)),
            asset,
        });
    }
}

pub(crate) fn refresh_training_status(
    mut documents: Query<(&EditorDocument, &mut TrainingStatus)>,
    project: Res<ProjectState>,
    mut assets: ResMut<AssetRegistry>,
    mut models: ResMut<ReadModels>,
    mut written: EventWriter<AssetsWritten>,
) {
    let Some(project) = project.project.as_ref() else {
        return;
    };
    for (editor, mut status) in documents.iter_mut() {
        if status
            .job
            .as_ref()
            .is_some_and(|job| job.handle.is_finished())
        {
            let model = editor.current.as_ref().map(|entry| entry.id);
            if let Some((model, played)) = model.zip(status.finish(editor)) {
                models.report(model, played, &mut assets, &mut written);
            }
        }
        if status.wanted && status.job.is_none() && editor.pending.is_none() {
            status.start(editor, &project.root, &assets);
        }
    }
}

pub(crate) fn mark_training_work(
    documents: Query<(Entity, &TrainingStatus, Option<&BackgroundWork>)>,
    mut cmd: CommandQueue,
) {
    for (document, status, marked) in documents.iter() {
        match (status.job.is_some(), marked.is_some()) {
            (true, false) => cmd.insert(BackgroundWork, document),
            (false, true) => cmd.remove::<BackgroundWork>(document),
            _ => {}
        }
    }
}

fn refresh(document: Entity) -> Listener<UIClick> {
    (move |_: On<UIClick>, mut documents: Query<&mut TrainingStatus>| {
        if let Some(mut status) = documents.get_entity_mut(document) {
            status.wanted = true;
        }
    })
    .into_listener()
}

pub(crate) fn build_training_block(
    documents: Query<(Entity, &EditorHosts), (With<TrainingStatus>, Added<EditorHosts>)>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (document, hosts) in documents.iter() {
        let Some(inspector) = hosts.inspector else {
            continue;
        };
        let mut host = cmd.entity(inspector);
        let mut block = host.spawn_child(theme.column().gap(theme.spacing_sm).fixed());
        block.add_child(
            theme
                .label("TRAINING")
                .small()
                .muted()
                .height(UIValue::Px(24.0))
                .fixed(),
        );
        let rows = (0..LINES)
            .map(|_| {
                block
                    .spawn_child(theme.label("").small().hidden().fixed())
                    .entity()
            })
            .collect();
        block.add_child(theme.button("Refresh").on_click(refresh(document)));
        cmd.insert(TrainingBlock { rows }, document);
    }
}

pub(crate) fn sync_training_block(
    documents: Query<
        (&TrainingStatus, &TrainingBlock),
        Or<(Changed<TrainingStatus>, Added<TrainingBlock>)>,
    >,
    mut texts: Query<&mut UIText>,
    mut nodes: Query<&mut UINode>,
) {
    for (status, block) in documents.iter() {
        for (index, row) in block.rows.iter().enumerate() {
            let line = status.lines.get(index).map_or("", String::as_str);
            if let Some(mut text) = texts.get_entity_mut(*row)
                && text.text != line
            {
                text.text = line.to_owned();
            }
            if let Some(mut node) = nodes.get_entity_mut(*row)
                && node.visible == line.is_empty()
            {
                node.visible = !line.is_empty();
            }
        }
    }
}
