use std::{collections::HashSet, fs, ops::Range, path::Path};

use anyhow::{bail, ensure, Context};
use concerto_animation::{clip::AnimationClip, inertialization::PoseVelocity, pose::Pose};
use concerto_foundation::assets::{
    asset_server::AssetServer, derived::DerivedDataCache, handle::AssetHandle,
    registry::AssetEntry, AssetId,
};
use concerto_mesh::Skeleton;
use concerto_motion_matching::MotionDatabase;
use concerto_reflect::TypeRegistry;

use super::{
    files::{Dataset, FrameRow, FrameSpan, Manifest, ModelDirectory, TrainedSource, MARKER},
    Content, ExportOptions, ExportOutcome, ExportReport, ExportedDataset, ExportedModel,
};
use crate::{
    definition::TrainingSettings,
    key::{Freshness, TrainingSource},
    model::LearnedMotionModel,
};

const SCALE_TOLERANCE: f32 = 1.0e-4;

struct SharedFile {
    name: &'static str,
    text: &'static str,
}

const SHARED_FILES: [SharedFile; 3] = [
    SharedFile {
        name: MARKER,
        text: "",
    },
    SharedFile {
        name: "train.py",
        text: include_str!("../../training/train.py"),
    },
    SharedFile {
        name: "requirements.txt",
        text: include_str!("../../training/requirements.txt"),
    },
];

/// Writes the training data of the project's [`LearnedMotionModel`]s into `out`.
///
/// `server` gives the project: its content root, which must be a directory, its registry and its
/// derived cache. It loads nothing through `server`: each database is decoded from its file, its
/// channels are made live against `types`, and it is derived as a load would derive it.
///
/// `out` is emptied first, and must be missing, empty or a directory an earlier export wrote,
/// which holds a `.concerto-training` file. It then gets that file, and the training script
/// `train.py` with its `requirements.txt`, both as this crate was built with them, so the script
/// always reads the files this export writes. Each model of the registry, in address order, or
/// only the one [`ExportOptions::model`] names, then gets one entry in the report:
///
/// - a model that is [`Fresh`](crate::Freshness::Fresh) is left out, unless
///   [`ExportOptions::force`] is set;
/// - a model that cannot be trained is skipped with the reason;
/// - any other gets the directory `<out>/<model id>` with `manifest.json`, `dataset.bin` and
///   `source.bin`.
///
/// So the directories in `out` afterwards are exactly the models this call exported.
///
/// # Errors
///
/// Returns an error when the content root is not a directory, when [`ExportOptions::model`]
/// names no [`LearnedMotionModel`] of the registry, when `out` holds anything but an earlier
/// export, or when `out` or a file in it cannot be written. A model that cannot be trained is no
/// error; its entry says why.
///
/// # Panics
///
/// Panics if a thread panicked while holding one of `server`'s locks.
pub fn export_training(
    server: &AssetServer,
    types: &TypeRegistry,
    out: &Path,
    options: &ExportOptions,
) -> anyhow::Result<ExportReport> {
    let content = Content::of(server)?;
    let entries = content.models(options.model.as_deref())?;
    empty(out)?;
    let exporter = Exporter {
        content: &content,
        types,
        cache: server.derived_cache(),
        out,
        force: options.force,
    };
    let mut report = ExportReport::default();
    for entry in entries {
        report.models.push(ExportedModel {
            address: entry.location(),
            outcome: exporter.export(entry)?,
        });
    }
    Ok(report)
}

fn empty(out: &Path) -> anyhow::Result<()> {
    if out.exists() {
        let empty = fs::read_dir(out)
            .with_context(|| format!("failed to read '{}'", out.display()))?
            .next()
            .is_none();
        ensure!(
            empty || out.join(MARKER).is_file(),
            "'{}' is not empty and is not a previous training export, which holds a `{MARKER}` file",
            out.display()
        );
        fs::remove_dir_all(out).with_context(|| format!("failed to remove '{}'", out.display()))?;
    }
    fs::create_dir_all(out).with_context(|| format!("failed to create '{}'", out.display()))?;
    for file in &SHARED_FILES {
        let path = out.join(file.name);
        fs::write(&path, file.text)
            .with_context(|| format!("failed to write '{}'", path.display()))?;
    }
    Ok(())
}

impl Content {
    pub(super) fn models(&self, only: Option<&str>) -> anyhow::Result<Vec<&AssetEntry>> {
        let mut entries: Vec<&AssetEntry> = self.registry.of_type::<LearnedMotionModel>().collect();
        entries.sort_by_key(|entry| entry.location());
        let Some(only) = only else {
            return Ok(entries);
        };
        let Some(entry) = entries.iter().find(|entry| entry.location() == only) else {
            let known: Vec<String> = entries.iter().map(|entry| entry.location()).collect();
            bail!(
                "no LearnedMotionModel is at '{only}'; the registry holds [{}]",
                known.join(", ")
            );
        };
        Ok(vec![entry])
    }
}

struct Exporter<'a> {
    content: &'a Content,
    types: &'a TypeRegistry,
    cache: DerivedDataCache,
    out: &'a Path,
    force: bool,
}

impl Exporter<'_> {
    fn export(&self, entry: &AssetEntry) -> anyhow::Result<ExportOutcome> {
        let export = match self.prepare(entry) {
            Ok(Some(export)) => export,
            Ok(None) => return Ok(ExportOutcome::Fresh),
            Err(error) => {
                return Ok(ExportOutcome::Skipped {
                    reason: format!("{error:#}"),
                })
            }
        };
        export.write(&ModelDirectory::at(self.out.join(entry.id.simple_hex())))?;
        Ok(ExportOutcome::Exported(export.summary()))
    }

    fn prepare(&self, entry: &AssetEntry) -> anyhow::Result<Option<ModelExport>> {
        let content = self.content;
        let file = content.model(entry)?;
        let settings = file.training.settings;
        let source = TrainingSource::read(&file.training, &content.dir, &content.registry)?;
        let key = source.key(&settings)?;
        let freshness = file.freshness_for(key, &content.dir, &content.registry);
        if freshness == Freshness::Fresh && !self.force {
            return Ok(None);
        }
        self.derive(entry.id, settings, source, key).map(Some)
    }

    fn derive(
        &self,
        id: AssetId,
        settings: TrainingSettings,
        source: TrainingSource,
        key: u64,
    ) -> anyhow::Result<ModelExport> {
        let TrainingSource {
            mut database,
            inputs,
            address,
            ..
        } = source;
        let underived = || format!("the database {address} cannot be derived");
        let channels = database.channels.clone();
        database.load_channels(self.types).with_context(underived)?;
        database.check_weights().with_context(underived)?;
        let database = database
            .derived_with(&inputs, Some(&self.cache), &mut |_, _| {})
            .with_context(underived)?;
        let skeleton: Skeleton = inputs
            .decode(database.skeleton.id())
            .with_context(underived)?;
        let clips = database
            .clips()
            .map(|clip| inputs.decode::<AnimationClip>(clip.id()))
            .collect::<anyhow::Result<Vec<_>>>()
            .with_context(underived)?;
        let unbaked = || anyhow::anyhow!("the database {address} holds no baked frames");
        let features = database.feature_dims().ok_or_else(unbaked)?;
        let mut rows = Rows {
            database: &database,
            skeleton: &skeleton,
            clips: clips.iter().collect(),
            dataset: Dataset::new(skeleton.bone_count(), features),
            animated_scale: false,
        };
        let spans: Vec<Range<usize>> = database.spans().ok_or_else(unbaked)?.collect();
        for span in &spans {
            rows.add_span(span.clone()).with_context(|| {
                format!("the frames of the database {address} cannot be made into training rows")
            })?;
        }
        let mut seen = HashSet::new();
        let events = database
            .clips()
            .zip(&clips)
            .filter(|(handle, _)| seen.insert(handle.id()))
            .map(|(_, clip)| clip.events().len())
            .sum();
        Ok(ModelExport {
            manifest: Manifest::new(
                &skeleton,
                features,
                database.rate,
                spans
                    .iter()
                    .map(|span| FrameSpan {
                        start: span.start,
                        end: span.end,
                    })
                    .collect(),
                settings,
            ),
            source: TrainedSource {
                model: id,
                key,
                skeleton: AssetHandle::weak(database.skeleton.id()),
                channels,
                trajectory: database.trajectory,
                rate: database.rate,
                offset: database.offset().ok_or_else(unbaked)?.to_vec(),
                divisors: database.divisors().ok_or_else(unbaked)?,
            },
            events,
            animated_scale: rows.animated_scale,
            dataset: rows.dataset,
        })
    }
}

struct Rows<'a> {
    database: &'a MotionDatabase,
    skeleton: &'a Skeleton,
    clips: Vec<&'a AnimationClip>,
    dataset: Dataset,
    animated_scale: bool,
}

impl Rows<'_> {
    fn add_span(&mut self, span: Range<usize>) -> anyhow::Result<()> {
        ensure!(
            span.start == self.dataset.frames() && span.len() >= 2,
            "the span of frames {} to {} does not follow the one before it with at least 2 frames",
            span.start,
            span.end
        );
        let poses = span
            .clone()
            .map(|frame| self.pose(frame))
            .collect::<anyhow::Result<Vec<Pose>>>()?;
        for frame in span.clone() {
            let first = if frame + 1 < span.end {
                frame
            } else {
                frame - 1
            } - span.start;
            let velocity =
                PoseVelocity::between(&poses[first], &poses[first + 1], 1.0 / self.database.rate);
            self.add_frame(frame, &poses[frame - span.start], &velocity)?;
        }
        Ok(())
    }

    fn pose(&mut self, frame: usize) -> anyhow::Result<Pose> {
        let joints = self.database.pose(frame, self.skeleton, &self.clips)?;
        self.animated_scale |= joints
            .iter()
            .zip(self.skeleton.rest_pose.iter())
            .any(|(joint, rest)| !joint.scale.abs_diff_eq(rest.scale, SCALE_TOLERANCE));
        Ok(Pose::from_joints(joints))
    }

    fn add_frame(
        &mut self,
        frame: usize,
        pose: &Pose,
        velocity: &PoseVelocity,
    ) -> anyhow::Result<()> {
        let database = self.database;
        let left = || format!("frame {frame} is not in the baked database");
        let features = database.normalised_features(frame).with_context(left)?;
        let motion = database.body_motion(frame).with_context(left)?;
        let simulation = database.simulation_bone(frame).with_context(left)?;
        let turn_back = simulation.rotation.inverse();
        self.dataset.push(&FrameRow {
            features: &features,
            joints: pose.joints(),
            velocity,
            root_velocity: turn_back * motion.velocity,
            root_angular_velocity: turn_back * motion.angular_velocity,
        });
        Ok(())
    }
}

struct ModelExport {
    manifest: Manifest,
    dataset: Dataset,
    source: TrainedSource,
    events: usize,
    animated_scale: bool,
}

impl ModelExport {
    fn write(&self, directory: &ModelDirectory) -> anyhow::Result<()> {
        directory.create()?;
        directory.write_manifest(&self.manifest)?;
        directory.write_dataset(&self.dataset)?;
        directory.write_source(&self.source)
    }

    fn summary(&self) -> ExportedDataset {
        ExportedDataset {
            frames: self.manifest.frames,
            bones: self.manifest.bones,
            features: self.manifest.features,
            events: self.events,
            animated_scale: self.animated_scale,
        }
    }
}
