use std::{path::Path, thread::JoinHandle};

use anyhow::Context;
use concerto_ecs::{Component, Entity, Query, Res, command::CommandQueue};
use concerto_editor::project::ProjectState;
use concerto_foundation::assets::{
    Asset, AssetId, ContentAssetRoot,
    content::decode_content_asset,
    registry::{AssetEntry, AssetRegistry},
};
use concerto_lmm::LearnedMotionModel;
use concerto_mcp::{PendingCall, ToolCalls, ToolError};
use schemars::JsonSchema;
use serde::Deserialize;

/// Reads a LearnedMotionModel's training status from its file, whether or not a tab has it open: its address and kind, then the lines of the tab's Training block. `Source:` names the database it is trained from, the next line is Fresh, Stale, Not trained or Source missing with the reason, a `Run:` line gives the command that trains it when it is untrained or stale, and a trained model ends with its pose error, step drift and projection error.
#[derive(Deserialize, JsonSchema)]
pub struct LearnedModelStatus {
    /// The LearnedMotionModel, by address or id, as list_assets shows it.
    pub asset: String,
}

/// The lines of a [`LearnedMotionModel`]'s Training block, read from the model's file under
/// `project_root`.
///
/// In order: `Source: <address>` of the database the model is trained from, or `Source: none`;
/// the model's [freshness](concerto_lmm::Freshness::line); `Run: cargo
/// concerto train <project_root>` when it
/// [needs training](concerto_lmm::Freshness::needs_training); then the
/// [report's lines](concerto_lmm::TrainingReport::lines) once it is trained.
///
/// It reads and hashes the files of the database, its skeleton and its clips, so call it off the
/// frame where it can be.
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
    let location = model.location();
    let bytes = model
        .read_record(project_root)
        .with_context(|| format!("Cannot read {location}"))?;
    let (_, value) = decode_content_asset::<LearnedMotionModel>(&bytes)
        .with_context(|| format!("Cannot decode {location}"))?;
    let database = value.database.id();
    let source = if database.is_nil() {
        "none".to_owned()
    } else {
        registry
            .get(database)
            .map_or_else(|| database.simple_hex(), AssetEntry::location)
    };
    let freshness = value.freshness(
        &ContentAssetRoot::Directory(project_root.to_path_buf()),
        registry,
    );
    let mut lines = vec![format!("Source: {source}"), freshness.line()];
    if freshness.needs_training() {
        lines.push(format!(
            "Run: cargo concerto train {}",
            project_root.display()
        ));
    }
    lines.extend(
        value
            .report()
            .map(|report| report.lines())
            .unwrap_or_default(),
    );
    Ok(lines)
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

fn status_text(
    project_root: &Path,
    registry: &AssetRegistry,
    entry: &AssetEntry,
) -> Result<String, ToolError> {
    let lines = training_lines(project_root, registry, entry)
        .map_err(|error| ToolError::new("refused", format!("{error:#}")))?;
    let mut text = format!("{} · {}", entry.location(), entry.kind);
    for line in lines {
        text.push('\n');
        text.push_str(&line);
    }
    Ok(text)
}

#[derive(Component)]
pub(crate) struct ReadingStatus {
    worker: Option<JoinHandle<Result<String, ToolError>>>,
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
        let worker = std::thread::spawn(move || status_text(&root, &registry, &entry));
        cmd.spawn((
            PendingCall::new(reply, "the training status to be read"),
            ReadingStatus {
                worker: Some(worker),
            },
        ));
    }
}

pub(crate) fn answer_learned_model_status(
    mut waiting: Query<(Entity, &PendingCall, &mut ReadingStatus)>,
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
            Ok(Ok(text)) => pending.reply.ok(text),
            Ok(Err(error)) => pending.reply.err(error),
            Err(_) => pending.reply.err(ToolError::new(
                "internal",
                "The training status worker panicked.",
            )),
        }
        cmd.despawn(entity);
    }
}
