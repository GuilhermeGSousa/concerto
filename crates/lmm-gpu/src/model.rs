use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use concerto_app::extractor::Extracted;
use concerto_ecs::{system::input::SystemInputData, Res, ResMut};
use concerto_foundation::assets::{asset_store::AssetStore, AssetId};
use concerto_lmm::{LearnedMotionModel, StartState};
use concerto_mesh::Skeleton;
use concerto_motion_matching::ChannelSource;
use concerto_neural::{Activation, DenseLayer, DenseNetwork, Network};
use concerto_render::{
    device::RenderDevice,
    render_asset::{AssetPreparationError, RenderAsset},
};
use wgpu::util::DeviceExt;

use crate::{crowd::GpuCrowds, passes::GpuSkeletonPipelines};

const POSE_VALUES_PER_BONE: usize = 15;
const ROOT_VALUES: usize = 6;
const NO_SCALING: u32 = u32::MAX;
const RELU: u32 = 1;
const POSE_FEATURE: f32 = 0.0;
const TRAJECTORY_FEATURE: f32 = 1.0;
const PADDED_FEATURE: f32 = 2.0;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Model {
    features: u32,
    features4: u32,
    state4: u32,
    bones: u32,
    start_at: u32,
    mask_at: u32,
    scratch4: u32,
    padding: u32,
}

const _: () = assert!(size_of::<Model>() == 32);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Layer {
    rows_at: u32,
    bias_at: u32,
    inputs4: u32,
    outputs: u32,
    outputs4: u32,
    activation: u32,
    scaling_at: u32,
    source_stride: u32,
    sink_stride: u32,
    padding: [u32; 3],
}

const _: () = assert!(size_of::<Layer>() == 48);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Bone {
    inverse_bind: [f32; 16],
    rest_scale: [f32; 3],
    parent: i32,
}

const _: () = assert!(size_of::<Bone>() == 80);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scratch {
    A,
    B,
}

#[derive(Clone, Copy)]
pub(crate) enum LayerSource {
    State,
    Queries,
    Scratch(Scratch),
}

#[derive(Clone, Copy)]
pub(crate) enum Role {
    Decompressor,
    Stepper,
    Projector,
}

impl Role {
    const ALL: [Self; 3] = [Self::Decompressor, Self::Stepper, Self::Projector];

    fn source(self) -> LayerSource {
        match self {
            Self::Decompressor | Self::Stepper => LayerSource::State,
            Self::Projector => LayerSource::Queries,
        }
    }
}

#[derive(Clone, Copy)]
struct Widths {
    features4: u32,
    state4: u32,
    scratch4: u32,
}

impl Widths {
    fn stride(self, source: LayerSource) -> u32 {
        match source {
            LayerSource::State => self.state4,
            LayerSource::Queries => self.features4,
            LayerSource::Scratch(_) => self.scratch4,
        }
    }
}

#[derive(Default)]
struct Net {
    values: Vec<f32>,
}

impl Net {
    fn padded(width: usize) -> usize {
        width.div_ceil(4) * 4
    }

    fn is_unscaled(network: &DenseNetwork) -> bool {
        network.input_offset.iter().all(|offset| *offset == 0.0)
            && network.input_scale.iter().all(|scale| *scale == 1.0)
    }

    fn floats(dense: &[&DenseNetwork; 3], state: usize, features: usize) -> u64 {
        let networks: u64 = dense
            .iter()
            .map(|network| {
                let scaling = if Self::is_unscaled(network) {
                    0
                } else {
                    2 * Self::padded(network.input_offset.len()) as u64
                };
                let layers: u64 = network
                    .layers
                    .iter()
                    .map(|layer| {
                        layer.outputs as u64 * Self::padded(layer.inputs) as u64
                            + Self::padded(layer.outputs) as u64
                    })
                    .sum();
                scaling + layers
            })
            .sum();
        networks + Self::padded(state) as u64 + Self::padded(features) as u64
    }

    fn row(&mut self, values: &[f32], padding: f32) -> u32 {
        let at = (self.values.len() / 4) as u32;
        self.values.extend_from_slice(values);
        self.values.resize(Self::padded(self.values.len()), padding);
        at
    }

    fn scaling(&mut self, network: &DenseNetwork) -> u32 {
        if Self::is_unscaled(network) {
            return NO_SCALING;
        }
        let at = self.row(&network.input_offset, 0.0);
        self.row(&network.input_scale, 0.0);
        at
    }

    fn layer(&mut self, layer: &DenseLayer) -> Layer {
        let rows_at = (self.values.len() / 4) as u32;
        for row in 0..layer.outputs {
            self.row(
                &layer.weights[row * layer.inputs..(row + 1) * layer.inputs],
                0.0,
            );
        }
        Layer {
            rows_at,
            bias_at: self.row(&layer.bias, 0.0),
            inputs4: layer.inputs.div_ceil(4) as u32,
            outputs: layer.outputs as u32,
            outputs4: layer.outputs.div_ceil(4) as u32,
            activation: if layer.activation == Activation::Relu {
                RELU
            } else {
                0
            },
            scaling_at: NO_SCALING,
            source_stride: 0,
            sink_stride: 0,
            padding: [0; 3],
        }
    }
}

pub(crate) struct GpuLayer {
    pub(crate) uniform: wgpu::Buffer,
    pub(crate) source: LayerSource,
    pub(crate) sink: Scratch,
    pub(crate) width: u32,
}

#[derive(PartialEq, Eq)]
struct Named {
    skeleton: AssetId,
    networks: [AssetId; 3],
}

impl Named {
    fn by(model: &LearnedMotionModel) -> Self {
        Self {
            skeleton: model.skeleton.id(),
            networks: [
                model.networks.decompressor.id(),
                model.networks.stepper.id(),
                model.networks.projector.id(),
            ],
        }
    }
}

pub(crate) struct GpuModel {
    start: StartState,
    named: Named,
    pub(crate) features4: u32,
    pub(crate) state4: u32,
    pub(crate) scratch4: u32,
    pub(crate) bones: u32,
    pub(crate) rate: f32,
    pub(crate) uniform: wgpu::Buffer,
    pub(crate) net: wgpu::Buffer,
    pub(crate) skeleton: wgpu::Buffer,
    pub(crate) layers: Vec<GpuLayer>,
    ends: [usize; 3],
}

impl GpuModel {
    pub(crate) fn matches(&self, model: &LearnedMotionModel) -> bool {
        self.start == model.start
            && self.start.features.len() == model.feature_dims()
            && self.named == Named::by(model)
    }

    pub(crate) fn layers_of(&self, role: Role) -> Range<usize> {
        let index = role as usize;
        let start = index.checked_sub(1).map_or(0, |before| self.ends[before]);
        start..self.ends[index]
    }

    pub(crate) fn result(&self, role: Role) -> Scratch {
        self.layers[self.layers_of(role)]
            .last()
            .map_or(Scratch::A, |layer| layer.sink)
    }
}

struct Sources<'a> {
    skeleton: &'a Skeleton,
    dense: [&'a DenseNetwork; 3],
    kinds: Vec<f32>,
    bones: usize,
    features: usize,
    state: usize,
    widths: Widths,
}

impl<'a> Sources<'a> {
    fn is_chain(network: &DenseNetwork, input: usize, output: usize) -> bool {
        let mut width = input;
        network.input_offset.len() == input
            && network.input_scale.len() == input
            && !network.layers.is_empty()
            && network.layers.iter().all(|layer| {
                let fits = layer.inputs == width
                    && layer.weights.len() == layer.inputs * layer.outputs
                    && layer.bias.len() == layer.outputs;
                width = layer.outputs;
                fits
            })
            && width == output
    }

    fn feature_kinds(model: &LearnedMotionModel) -> Option<Vec<f32>> {
        let mut kinds = Vec::with_capacity(model.feature_dims());
        for channel in model.live_channels().ok()? {
            let kind = if channel.source() == ChannelSource::Trajectory {
                TRAJECTORY_FEATURE
            } else {
                POSE_FEATURE
            };
            kinds.extend(std::iter::repeat_n(kind, channel.dims()));
        }
        (kinds.len() == model.feature_dims()).then_some(kinds)
    }

    fn bones(skeleton: &Skeleton) -> Vec<Bone> {
        skeleton
            .inverse_bindposes
            .iter()
            .zip(&skeleton.parents)
            .zip(&skeleton.rest_pose)
            .map(|((inverse_bind, parent), rest)| Bone {
                inverse_bind: inverse_bind.to_cols_array(),
                rest_scale: rest.scale.to_array(),
                parent: parent.map_or(-1, i32::from),
            })
            .collect()
    }

    fn of(
        model: &LearnedMotionModel,
        networks: &'a AssetStore<Network>,
        skeletons: &'a AssetStore<Skeleton>,
    ) -> Option<Self> {
        let skeleton = skeletons.get(&model.skeleton)?;
        let dense = [
            networks.get(&model.networks.decompressor)?.dense().ok()?,
            networks.get(&model.networks.stepper)?.dense().ok()?,
            networks.get(&model.networks.projector)?.dense().ok()?,
        ];
        let bones = model.bone_count(networks)?.ok()?;
        let features = model.feature_dims();
        let state = features + model.latent_dims();
        let pose = POSE_VALUES_PER_BONE * bones + ROOT_VALUES;
        let fits = bones > 0
            && state > 0
            && bones == skeleton.bone_count()
            && model.start.features.len() == features
            && Self::is_chain(dense[0], state, pose)
            && Self::is_chain(dense[1], state, state)
            && Self::is_chain(dense[2], features, state);
        if !fits {
            return None;
        }
        let widths = Widths {
            features4: features.div_ceil(4) as u32,
            state4: state.div_ceil(4) as u32,
            scratch4: dense
                .iter()
                .flat_map(|network| &network.layers)
                .map(|layer| layer.outputs.div_ceil(4))
                .max()? as u32,
        };
        Some(Self {
            skeleton,
            dense,
            kinds: Self::feature_kinds(model)?,
            bones,
            features,
            state,
            widths,
        })
    }

    fn packed_bytes(&self) -> u64 {
        Net::floats(&self.dense, self.state, self.features) * size_of::<f32>() as u64
    }

    fn build(self, device: &wgpu::Device, model: &LearnedMotionModel) -> GpuModel {
        let Self {
            skeleton,
            dense,
            kinds,
            bones,
            features,
            widths,
            ..
        } = self;
        let mut net = Net::default();
        let mut layers = Vec::new();
        let mut ends = [0; 3];
        for role in Role::ALL {
            let network = dense[role as usize];
            let mut scaling_at = net.scaling(network);
            let mut source = role.source();
            for (index, layer) in network.layers.iter().enumerate() {
                let sink = if index % 2 == 0 {
                    Scratch::A
                } else {
                    Scratch::B
                };
                let uniform = Layer {
                    scaling_at,
                    source_stride: widths.stride(source),
                    sink_stride: widths.scratch4,
                    ..net.layer(layer)
                };
                layers.push(GpuLayer {
                    uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("GPU Model Layer"),
                        contents: bytemuck::bytes_of(&uniform),
                        usage: wgpu::BufferUsages::UNIFORM,
                    }),
                    source,
                    sink,
                    width: uniform.outputs4 * 4,
                });
                scaling_at = NO_SCALING;
                source = LayerSource::Scratch(sink);
            }
            ends[role as usize] = layers.len();
        }
        let start_at = net.row(
            &[model.start.features.as_slice(), &model.start.latent].concat(),
            0.0,
        );
        let mask_at = net.row(&kinds, PADDED_FEATURE);

        let uniform = Model {
            features: features as u32,
            features4: widths.features4,
            state4: widths.state4,
            bones: bones as u32,
            start_at,
            mask_at,
            scratch4: widths.scratch4,
            padding: 0,
        };
        GpuModel {
            start: model.start.clone(),
            named: Named::by(model),
            features4: widths.features4,
            state4: widths.state4,
            scratch4: widths.scratch4,
            bones: bones as u32,
            rate: model.rate,
            uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("GPU Model"),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
            net: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("GPU Model Networks"),
                contents: bytemuck::cast_slice(&net.values),
                usage: wgpu::BufferUsages::STORAGE,
            }),
            skeleton: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("GPU Model Bones"),
                contents: bytemuck::cast_slice(&Self::bones(skeleton)),
                usage: wgpu::BufferUsages::STORAGE,
            }),
            layers,
            ends,
        }
    }
}

impl RenderAsset for GpuModel {
    type SourceAsset = LearnedMotionModel;
    type PreparationParams = (
        Extracted<'static, 'static, Res<'static, AssetStore<Network>>>,
        Extracted<'static, 'static, Res<'static, AssetStore<Skeleton>>>,
        Option<Res<'static, RenderDevice>>,
        Option<Res<'static, GpuSkeletonPipelines>>,
        Option<ResMut<'static, GpuCrowds>>,
    );

    fn prepare_asset(
        id: AssetId,
        source_asset: &Self::SourceAsset,
        params: &mut SystemInputData<Self::PreparationParams>,
    ) -> Result<Self, AssetPreparationError> {
        let (networks, skeletons, device, pipelines, crowds) = params;
        let (Some(device), Some(_)) = (device.as_deref(), pipelines.as_deref()) else {
            return Err(AssetPreparationError::NotReady);
        };
        let sources = Sources::of(source_asset, networks, skeletons)
            .ok_or(AssetPreparationError::NotReady)?;
        let limits = device.limits();
        let limit = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let bytes = sources.packed_bytes();
        if bytes > limit {
            if let Some(crowds) = crowds.as_mut() {
                crowds.warn_too_large(id, bytes, limit);
            }
            return Err(AssetPreparationError::NotReady);
        }
        Ok(sources.build(device, source_asset))
    }
}
