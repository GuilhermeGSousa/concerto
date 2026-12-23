use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    thread::JoinHandle,
};

use anyhow::Context;
use concerto_ecs::{
    Component, Entity, Query, Res, ResMut, Resource, command::CommandQueue,
    events::event_writer::EventWriter,
};
use concerto_editor::project::{AssetsWritten, ProjectState};
use concerto_foundation::assets::{
    Asset, AssetId,
    registry::{AssetEntry, AssetRegistry},
};
use concerto_lmm::{Freshness, LearnedMotionModel, ModelTraining, PlayedFiles};
use concerto_mcp::{PendingCall, ToolCalls, ToolError};
use schemars::JsonSchema;
use serde::Deserialize;

/// Reads a LearnedMotionModel's training status from its file, whether or not a tab has it open: its address and kind, then the lines of the tab's Training block. `Source:` names the database it is trained from, the next line is Fresh, Stale, Not trained, or Source missing or Networks changed with the reason, a `Run:` line gives the command that trains it when a training would change it, and a trained model ends with its pose error, step drift and projection error.
#[derive(Deserialize, JsonSchema)]
pub struct LearnedModelStatus {
    /// The LearnedMotionModel, by address or id, as list_assets shows it.
    pub asset: String,
}

/// The lines of a [`LearnedMotionModel`]'s Training block, read from the model's file under
/// `project_root`.
///
/// In order: `Source: <address>` of the database the model is trained from, or `Source: none`;
/// the model's [freshness](Freshness::line); `Run: cargo concerto train <project_root>` when it
/// [needs training](Freshness::needs_training); then the
/// [report's lines](concerto_lmm::TrainingReport::lines) once it is trained.
///
/// It reads and hashes the files of the database, its skeleton, its clips and the model's
/// networks, so call it off the frame where it can be.
///
/// # Errors
///
/// Returns an error when the model's file cannot be read or does not decode as a
/// [`LearnedMotionModel`].
pub fn training_lines(
    project_root: &Path,
    registry: &AssetRegistry,
    model: &AssetEntry,
) -> anyhow::Result<Vec<String>> {
    let unreadable = || format!("Cannot read {}", model.location());
    let training = ModelTraining::read(project_root, model).with_context(unreadable)?;
    let freshness = Freshness::of(project_root, registry, model).with_context(unreadable)?;
    let database = training.database.id();
    let source = if database.is_nil() {
        "none".to_owned()
    } else {
        registry
            .get(database)
            .map_or_else(|| database.simple_hex(), AssetEntry::location)
    };
    let mut lines = vec![format!("Source: {source}"), freshness.line()];
    if freshness.needs_training() {
        lines.push(format!(
            "Run: cargo concerto train {}",
            project_root.display()
        ));
    }
    if let Some(result) = training
        .result()
        .filter(|_| freshness != Freshness::Untrained)
    {
        lines.extend(result.report().lines());
    }
    Ok(lines)
}

#[derive(Resource, Default)]
pub(crate) struct ReadModels(HashMap<AssetId, PlayedFiles>);

impl ReadModels {
    pub(crate) fn report(
        &mut self,
        model: AssetId,
        played: PlayedFiles,
        registry: &mut ResMut<AssetRegistry>,
        written: &mut EventWriter<AssetsWritten>,
    ) {
        let mut news = self.0.get(&model) != Some(&played);
        for network in &played.networks {
            if registry.get(network.id) != Some(network) {
                registry.insert(network.clone());
                news = true;
            }
        }
        if news && !played.networks.is_empty() {
            let networks = played.networks.iter().map(|network| network.id);
            written.write(AssetsWritten {
                ids: networks.chain([model]).collect(),
            });
        }
        self.0.insert(model, played);
    }
}

fn model_entry<'a>(registry: &'a AssetRegistry, asked: &str) -> Result<&'a AssetEntry, ToolError> {
    let entry = registry
        .id_for_location(asked)
        .or_else(|| AssetId::from_simple_hex(asked).ok())
        .and_then(|id| registry.get(id))
        .ok_or_else(|| {
            ToolError::new(
                "unknown_asset",
                format!(
                    "No asset `{asked}` in the project; list_assets kind=LearnedMotionModel shows the models."
                ),
            )
        })?;
    if entry.kind != LearnedMotionModel::name() {
        return Err(ToolError::new(
            "wrong_kind",
            format!(
                "{} is a {}, not a LearnedMotionModel; list_assets kind=LearnedMotionModel shows the models.",
                entry.location(),
                entry.kind
            ),
        ));
    }
    Ok(entry)
}

struct StatusAnswer {
    text: String,
    played: PlayedFiles,
}

impl StatusAnswer {
    fn read(
        project_root: &Path,
        registry: &AssetRegistry,
        entry: &AssetEntry,
    ) -> anyhow::Result<Self> {
        let played = PlayedFiles::read(project_root, registry, entry)
            .with_context(|| format!("Cannot read {}", entry.location()))?;
        let mut text = format!("{} · {}", entry.location(), entry.kind);
        for line in training_lines(project_root, registry, entry)? {
            text.push('\n');
            text.push_str(&line);
        }
        Ok(Self { text, played })
    }
}

#[derive(Component)]
pub(crate) struct ReadingStatus {
    root: PathBuf,
    model: AssetId,
    worker: Option<JoinHandle<anyhow::Result<StatusAnswer>>>,
}

pub(crate) fn learned_model_status(
    mut calls: ToolCalls<LearnedModelStatus>,
    project: Res<ProjectState>,
    registry: Res<AssetRegistry>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let Some(root) = project.project.as_ref().map(|open| open.root.clone()) else {
            continue;
        };
        let entry = match model_entry(&registry, &arguments.asset) {
            Ok(entry) => entry.clone(),
            Err(error) => {
                reply.err(error);
                continue;
            }
        };
        let registry = registry.clone();
        let model = entry.id;
        let read_root = root.clone();
        let worker = std::thread::spawn(move || StatusAnswer::read(&read_root, &registry, &entry));
        cmd.spawn((
            PendingCall::new(reply, "the training status to be read"),
            ReadingStatus {
                root,
                model,
                worker: Some(worker),
            },
        ));
    }
}

pub(crate) fn answer_learned_model_status(
    mut waiting: Query<(Entity, &PendingCall, &mut ReadingStatus)>,
    project: Res<ProjectState>,
    mut models: ResMut<ReadModels>,
    mut registry: ResMut<AssetRegistry>,
    mut written: EventWriter<AssetsWritten>,
    mut cmd: CommandQueue,
) {
    for (entity, pending, mut reading) in waiting.iter_mut() {
        if !reading.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            continue;
        }
        let Some(worker) = reading.worker.take() else {
            continue;
        };
        match worker.join() {
            Ok(Ok(answer)) => {
                let open = project.project.as_ref().map(|open| &open.root);
                if open == Some(&reading.root) {
                    models.report(reading.model, answer.played, &mut registry, &mut written);
                }
                pending.reply.ok(answer.text);
            }
            Ok(Err(error)) => pending
                .reply
                .err(ToolError::new("refused", format!("{error:#}"))),
            Err(_) => pending.reply.err(ToolError::new(
                "internal",
                "The training status worker panicked.",
            )),
        }
        cmd.despawn(entity);
    }
}
