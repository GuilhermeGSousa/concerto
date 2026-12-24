use std::{collections::HashSet, fs, ops::Range, path::Path};

use anyhow::{ensure, Context};
use concerto_animation::{clip::AnimationClip, inertialization::PoseVelocity, pose::Pose};
use concerto_foundation::assets::{
    asset_server::AssetServer,
    content::decode_content_asset,
    derived::{DerivedData, DerivedDataCache, DerivedInputs},
    handle::AssetHandle,
};
use concerto_mesh::Skeleton;
use concerto_motion_matching::MotionDatabase;
use concerto_reflect::TypeRegistry;

use super::{
    files::{Dataset, FrameRow, FrameSpan, Manifest, TrainedSource, TrainingDirectory, MARKER},
    output::OutputFiles,
    settings::TrainingSettings,
    Content, ExportedTraining,
};

const SCALE_TOLERANCE: f32 = 1.0e-4;
const SHORTEST_TRAINED_SPAN: usize = 20;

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

/// Writes the training data that the settings file `settings` asks for into `out`.
///
/// `server` gives the project: its content root, which must be a directory, its registry and its
/// derived cache. It loads nothing through `server`: the database is decoded from its file, its
/// channels are made live against `types`, and it is derived as a load would derive it.
///
/// `out` must be missing, empty or a directory an earlier export wrote, which holds a
/// `.concerto-training` file, and is emptied first. It then gets that file; the training script
/// `train.py` with its `requirements.txt`, both as this crate was built with them, so the script
/// always reads the files this export writes; `manifest.json`, `dataset.bin` and `source.bin`;
/// and a copy of the settings as `settings.toml`, which [`import_training`](super::import_training)
/// reads.
///
/// # Errors
///
/// Returns an error when the settings cannot be [read](TrainingSettings::read), when their
/// database is not one of the registry, cannot be derived or has no span of 20 frames, when a file the import would write
/// holds another kind of asset, or when the content root is not a directory; `out` is then as it
/// was. Returns one too when `out` holds anything but an earlier export, or cannot be written.
///
/// # Panics
///
/// Panics if a thread panicked while holding one of `server`'s locks.
pub fn export_training(
    server: &AssetServer,
    types: &TypeRegistry,
    settings: &Path,
    out: &Path,
) -> anyhow::Result<ExportedTraining> {
    let content = Content::of(server)?;
    let text = TrainingSettings::text(settings)?;
    let read =
        TrainingSettings::parse(&text).with_context(|| TrainingSettings::of_file(settings))?;
    let exporter = Exporter {
        content: &content,
        types,
        cache: server.derived_cache(),
        settings: &read,
    };
    let export = exporter
        .export()
        .with_context(|| TrainingSettings::of_file(settings))?;
    empty(out)?;
    export.write(&TrainingDirectory::at(out), &text)?;
    Ok(export.summary(read.model))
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

struct Source {
    database: MotionDatabase,
    inputs: DerivedInputs,
}

struct Exporter<'a> {
    content: &'a Content,
    types: &'a TypeRegistry,
    cache: DerivedDataCache,
    settings: &'a TrainingSettings,
}

impl Exporter<'_> {
    fn source(&self) -> anyhow::Result<Source> {
        let content = self.content;
        let address = &self.settings.database;
        let entry = content
            .registry
            .id_for_location(address)
            .and_then(|id| content.registry.get(id))
            .with_context(|| format!("no asset is at {address}"))?;
        ensure!(
            entry.is::<MotionDatabase>(),
            "{address} is a {}, not a MotionDatabase",
            entry.kind
        );
        let unreadable = || format!("the database {address} cannot be read");
        let record = entry
            .read_record_without_uncooked(&content.dir)
            .with_context(unreadable)?;
        let (_, database) =
            decode_content_asset::<MotionDatabase>(&record).with_context(unreadable)?;
        let inputs = pollster::block_on(DerivedInputs::read(
            &content.root,
            &content.registry,
            &database.derived_inputs(),
        ))
        .with_context(|| format!("the skeleton or a clip of {address} cannot be read"))?;
        Ok(Source { database, inputs })
    }

    fn export(&self) -> anyhow::Result<TrainingExport> {
        OutputFiles::of(self.settings).check(&self.content.dir)?;
        let address = &self.settings.database;
        let Source {
            mut database,
            inputs,
        } = self.source()?;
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
        let spans: Vec<Range<usize>> = database.spans().ok_or_else(unbaked)?.collect();
        ensure!(
            spans.iter().any(|span| span.len() >= SHORTEST_TRAINED_SPAN),
            "the database {address} has no clip range of {SHORTEST_TRAINED_SPAN} frames, which a training needs"
        );
        let mut rows = Rows {
            database: &database,
            skeleton: &skeleton,
            clips: clips.iter().collect(),
            dataset: Dataset::new(skeleton.bone_count(), features),
            animated_scale: false,
        };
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
        Ok(TrainingExport {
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
                self.settings,
            ),
            source: TrainedSource {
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

struct TrainingExport {
    manifest: Manifest,
    dataset: Dataset,
    source: TrainedSource,
    events: usize,
    animated_scale: bool,
}

impl TrainingExport {
    fn write(&self, directory: &TrainingDirectory, settings: &str) -> anyhow::Result<()> {
        directory.write_settings(settings)?;
        directory.write_manifest(&self.manifest)?;
        directory.write_dataset(&self.dataset)?;
        directory.write_source(&self.source)
    }

    fn summary(&self, model: String) -> ExportedTraining {
        ExportedTraining {
            model,
            frames: self.manifest.frames,
            bones: self.manifest.bones,
            features: self.manifest.features,
            events: self.events,
            animated_scale: self.animated_scale,
        }
    }
}
