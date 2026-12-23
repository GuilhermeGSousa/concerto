use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use concerto_animation::inertialization::PoseVelocity;
use concerto_asset_format::Tagged;
use concerto_foundation::assets::handle::AssetHandle;
use concerto_mesh::{JointPose, Skeleton};
use concerto_motion_matching::{FeatureChannelData, TrajectorySettings};
use concerto_neural::Network;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use super::settings::TrainingSettings;
use crate::model::Networks;

const TRAINING_VERSION: u32 = 1;

pub(crate) const MARKER: &str = ".concerto-training";
const SETTINGS: &str = "settings.toml";
const MANIFEST: &str = "manifest.json";
const DATASET: &str = "dataset.bin";
const SOURCE: &str = "source.bin";
const LATENT: &str = "latent.bin";
const DECOMPRESSOR: &str = "decompressor.onnx";
const STEPPER: &str = "stepper.onnx";
const PROJECTOR: &str = "projector.onnx";

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Tagged)]
pub(crate) struct TrainedSource {
    pub(crate) skeleton: AssetHandle<Skeleton>,
    pub(crate) channels: Vec<FeatureChannelData>,
    pub(crate) trajectory: TrajectorySettings,
    pub(crate) rate: f32,
    pub(crate) offset: Vec<f32>,
    pub(crate) divisors: Vec<f32>,
}

pub(crate) struct TrainedNetworks {
    pub(crate) decompressor: Network,
    pub(crate) stepper: Network,
    pub(crate) projector: Network,
}

impl TrainedNetworks {
    pub(crate) fn as_networks(&self) -> Networks<'_> {
        Networks {
            decompressor: &self.decompressor,
            stepper: &self.stepper,
            projector: &self.projector,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct FrameSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ManifestSettings {
    pub(crate) latent_dims: usize,
    iterations: usize,
    seed: u64,
}

impl From<&TrainingSettings> for ManifestSettings {
    fn from(settings: &TrainingSettings) -> Self {
        Self {
            latent_dims: settings.latent_dims,
            iterations: settings.iterations,
            seed: settings.seed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ArrayShape {
    name: String,
    width: usize,
}

#[derive(Clone, Copy)]
enum Array {
    Features,
    Translations,
    Rotations,
    LinearVelocities,
    AngularVelocities,
    RootVelocity,
    RootAngularVelocity,
}

impl Array {
    const ALL: [Self; 7] = [
        Self::Features,
        Self::Translations,
        Self::Rotations,
        Self::LinearVelocities,
        Self::AngularVelocities,
        Self::RootVelocity,
        Self::RootAngularVelocity,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Features => "features",
            Self::Translations => "translations",
            Self::Rotations => "rotations",
            Self::LinearVelocities => "linear_velocities",
            Self::AngularVelocities => "angular_velocities",
            Self::RootVelocity => "root_velocity",
            Self::RootAngularVelocity => "root_angular_velocity",
        }
    }

    fn width(self, bones: usize, features: usize) -> usize {
        match self {
            Self::Features => features,
            Self::Rotations => 4 * bones,
            Self::Translations | Self::LinearVelocities | Self::AngularVelocities => 3 * bones,
            Self::RootVelocity | Self::RootAngularVelocity => 3,
        }
    }

    fn shape(self, bones: usize, features: usize) -> ArrayShape {
        ArrayShape {
            name: self.name().to_owned(),
            width: self.width(bones, features),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Manifest {
    version: u32,
    pub(crate) frames: usize,
    pub(crate) bones: usize,
    pub(crate) features: usize,
    pub(crate) rate: f32,
    parents: Vec<i32>,
    bone_names: Vec<String>,
    pub(crate) spans: Vec<FrameSpan>,
    pub(crate) settings: ManifestSettings,
    arrays: Vec<ArrayShape>,
}

impl Manifest {
    pub(crate) fn new(
        skeleton: &Skeleton,
        features: usize,
        rate: f32,
        spans: Vec<FrameSpan>,
        settings: &TrainingSettings,
    ) -> Self {
        let bones = skeleton.bone_count();
        Self {
            version: TRAINING_VERSION,
            frames: spans.last().map_or(0, |span| span.end),
            bones,
            features,
            rate,
            parents: skeleton
                .parents
                .iter()
                .map(|parent| parent.map_or(-1, i32::from))
                .collect(),
            bone_names: skeleton
                .names
                .iter()
                .map(|name| name.as_str().to_owned())
                .collect(),
            spans,
            settings: settings.into(),
            arrays: Array::ALL
                .iter()
                .map(|array| array.shape(bones, features))
                .collect(),
        }
    }

    fn check(&self) -> anyhow::Result<()> {
        ensure!(
            self.version == TRAINING_VERSION,
            "it was exported as training version {} where this engine imports version {TRAINING_VERSION}",
            self.version
        );
        ensure!(
            self.frames > 0 && self.bones > 0,
            "it holds {} frames of {} bones",
            self.frames,
            self.bones
        );
        ensure!(
            self.rate.is_finite() && self.rate > 0.0,
            "its rate {} is not positive",
            self.rate
        );
        let expected: Vec<ArrayShape> = Array::ALL
            .iter()
            .map(|array| array.shape(self.bones, self.features))
            .collect();
        ensure!(
            self.arrays == expected,
            "its arrays are not the ones this engine exports for {} bones and {} features",
            self.bones,
            self.features
        );
        ensure!(
            self.spans
                .iter()
                .all(|span| span.start < span.end && span.end <= self.frames),
            "a span is outside its {} frames",
            self.frames
        );
        Ok(())
    }

    fn row_width(&self) -> usize {
        self.arrays.iter().map(|array| array.width).sum()
    }
}

pub(crate) struct FrameRow<'a> {
    pub(crate) features: &'a [f32],
    pub(crate) joints: &'a [JointPose],
    pub(crate) velocity: &'a PoseVelocity,
    pub(crate) root_velocity: Vec3,
    pub(crate) root_angular_velocity: Vec3,
}

pub(crate) struct Dataset {
    bones: usize,
    features: usize,
    arrays: [Vec<f32>; 7],
}

impl Dataset {
    pub(crate) fn new(bones: usize, features: usize) -> Self {
        Self {
            bones,
            features,
            arrays: Default::default(),
        }
    }

    fn split(manifest: &Manifest, values: &[f32]) -> Self {
        let mut dataset = Self::new(manifest.bones, manifest.features);
        let mut start = 0;
        for array in Array::ALL {
            let len = manifest.frames * array.width(manifest.bones, manifest.features);
            dataset.arrays[array as usize] = values[start..start + len].to_vec();
            start += len;
        }
        dataset
    }

    pub(crate) fn frames(&self) -> usize {
        self.arrays[Array::RootVelocity as usize].len() / 3
    }

    fn extend(&mut self, array: Array, vectors: impl IntoIterator<Item = Vec3>) {
        self.arrays[array as usize]
            .extend(vectors.into_iter().flat_map(|vector| vector.to_array()));
    }

    pub(crate) fn push(&mut self, row: &FrameRow) {
        let joints = row.joints;
        self.arrays[Array::Features as usize].extend_from_slice(row.features);
        self.extend(
            Array::Translations,
            joints.iter().map(|joint| joint.translation),
        );
        self.arrays[Array::Rotations as usize]
            .extend(joints.iter().flat_map(|joint| joint.rotation.to_array()));
        self.extend(Array::LinearVelocities, row.velocity.linear.iter().copied());
        self.extend(
            Array::AngularVelocities,
            row.velocity.angular.iter().copied(),
        );
        self.extend(Array::RootVelocity, [row.root_velocity]);
        self.extend(Array::RootAngularVelocity, [row.root_angular_velocity]);
    }

    fn row(&self, array: Array, frame: usize) -> &[f32] {
        let width = array.width(self.bones, self.features);
        &self.arrays[array as usize][frame * width..(frame + 1) * width]
    }

    pub(crate) fn features(&self, frame: usize) -> &[f32] {
        self.row(Array::Features, frame)
    }

    pub(crate) fn joints(&self, frame: usize, rest: &[JointPose]) -> Vec<JointPose> {
        let translations = self.row(Array::Translations, frame);
        let rotations = self.row(Array::Rotations, frame);
        rest.iter()
            .enumerate()
            .map(|(bone, rest)| JointPose {
                translation: Vec3::from_slice(&translations[3 * bone..3 * bone + 3]),
                rotation: Quat::from_slice(&rotations[4 * bone..4 * bone + 4]),
                scale: rest.scale,
            })
            .collect()
    }
}

pub(crate) struct Latent {
    dims: usize,
    values: Vec<f32>,
}

impl Latent {
    pub(crate) fn row(&self, frame: usize) -> &[f32] {
        &self.values[frame * self.dims..(frame + 1) * self.dims]
    }
}

pub(crate) struct TrainingDirectory {
    path: PathBuf,
}

impl TrainingDirectory {
    pub(crate) fn at(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
        }
    }

    fn read(&self, name: &str) -> anyhow::Result<Vec<u8>> {
        let path = self.path.join(name);
        fs::read(&path).with_context(|| format!("failed to read '{}'", path.display()))
    }

    fn write(&self, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
        let path = self.path.join(name);
        fs::write(&path, bytes).with_context(|| format!("failed to write '{}'", path.display()))
    }

    pub(crate) fn settings(&self) -> anyhow::Result<TrainingSettings> {
        TrainingSettings::read(&self.path.join(SETTINGS))
    }

    pub(crate) fn write_settings(&self, settings: &Path) -> anyhow::Result<()> {
        let bytes = fs::read(settings).with_context(|| TrainingSettings::of_file(settings))?;
        self.write(SETTINGS, &bytes)
    }

    pub(crate) fn manifest(&self) -> anyhow::Result<Manifest> {
        let malformed = || format!("'{}' is malformed", self.path.join(MANIFEST).display());
        let manifest: Manifest =
            serde_json::from_slice(&self.read(MANIFEST)?).with_context(malformed)?;
        manifest.check().with_context(malformed)?;
        Ok(manifest)
    }

    pub(crate) fn write_manifest(&self, manifest: &Manifest) -> anyhow::Result<()> {
        let text = serde_json::to_string_pretty(manifest)
            .context("the training manifest cannot be encoded")?;
        self.write(MANIFEST, text.as_bytes())
    }

    pub(crate) fn dataset(&self, manifest: &Manifest) -> anyhow::Result<Dataset> {
        let values = floats(&self.read(DATASET)?);
        let expected = manifest.frames * manifest.row_width();
        ensure!(
            values.len() == expected,
            "'{}' holds {} values where its manifest lists {expected}",
            self.path.join(DATASET).display(),
            values.len()
        );
        Ok(Dataset::split(manifest, &values))
    }

    pub(crate) fn write_dataset(&self, dataset: &Dataset) -> anyhow::Result<()> {
        let path = self.path.join(DATASET);
        let failed = || format!("failed to write '{}'", path.display());
        let mut file = BufWriter::new(fs::File::create(&path).with_context(failed)?);
        for value in dataset.arrays.iter().flatten() {
            file.write_all(&value.to_le_bytes()).with_context(failed)?;
        }
        file.flush().with_context(failed)
    }

    pub(crate) fn source(&self) -> anyhow::Result<TrainedSource> {
        bincode::deserialize(&self.read(SOURCE)?)
            .with_context(|| format!("'{}' is malformed", self.path.join(SOURCE).display()))
    }

    pub(crate) fn write_source(&self, source: &TrainedSource) -> anyhow::Result<()> {
        let bytes =
            bincode::serialize(source).context("the source of a training cannot be encoded")?;
        self.write(SOURCE, &bytes)
    }

    pub(crate) fn networks(&self) -> anyhow::Result<TrainedNetworks> {
        Ok(TrainedNetworks {
            decompressor: self.network(DECOMPRESSOR)?,
            stepper: self.network(STEPPER)?,
            projector: self.network(PROJECTOR)?,
        })
    }

    fn network(&self, name: &str) -> anyhow::Result<Network> {
        Network::from_onnx(self.read(name)?)
            .with_context(|| format!("'{}' cannot be built", self.path.join(name).display()))
    }

    pub(crate) fn latent(&self, manifest: &Manifest) -> anyhow::Result<Latent> {
        let dims = manifest.settings.latent_dims;
        let values = floats(&self.read(LATENT)?);
        ensure!(
            values.len() == manifest.frames * dims,
            "'{}' holds {} values where {} frames of {dims} are expected",
            self.path.join(LATENT).display(),
            values.len(),
            manifest.frames
        );
        Ok(Latent { dims, values })
    }
}
