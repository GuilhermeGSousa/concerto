use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use bytemuck::{Pod, Zeroable};
use concerto_ecs::{
    component::{Component, ComponentLifecycleCallback},
    ResMut, Resource,
};
use concerto_foundation::assets::AssetId;
use concerto_render::skin_palette::SkinPalettes;
use log::warn;

use crate::{
    model::{GpuModel, LayerSource, Role, Scratch},
    passes::{GpuSkeletonPipelines, Pass, Stage},
};

pub(crate) const ACTIVE: u32 = 1;
pub(crate) const FRESH: u32 = 2;

const INITIAL_CAPACITY: u32 = 64;
const VEC4_BYTES: u64 = 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct CharacterInput {
    pub(crate) world: [f32; 16],
    pub(crate) dt: f32,
    pub(crate) substeps: u32,
    pub(crate) substep_seconds: f32,
    pub(crate) play_rate: f32,
    pub(crate) blend_halflife: f32,
    pub(crate) same_state_tolerance: f32,
    pub(crate) flags: u32,
    pub(crate) palette: u32,
    pub(crate) padding: [u32; 4],
}

const _: () = assert!(size_of::<CharacterInput>() == 112);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Character {
    flags: u32,
    remaining: u32,
    padding: [u32; 2],
}

const _: () = assert!(size_of::<Character>() == 16);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BonePose {
    translation: [f32; 4],
    rotation: [f32; 4],
    linear_velocity: [f32; 4],
    angular_velocity: [f32; 4],
}

const _: () = assert!(size_of::<BonePose>() == 64);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BoneOffsets {
    position: [f32; 4],
    velocity: [f32; 4],
    rotation: [f32; 4],
    angular_velocity: [f32; 4],
}

const _: () = assert!(size_of::<BoneOffsets>() == 64);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Search {
    slot: u32,
    has_trajectory: u32,
    padding: [u32; 2],
}

const _: () = assert!(size_of::<Search>() == 16);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    slots: u32,
    searches: u32,
    padding: [u32; 2],
}

const _: () = assert!(size_of::<Frame>() == 16);

#[derive(Clone, Copy)]
pub(crate) struct GpuCharacter {
    pub(crate) model: AssetId,
    pub(crate) slot: u32,
}

impl Component for GpuCharacter {
    fn on_remove() -> Option<ComponentLifecycleCallback> {
        Some(|mut world, context| {
            let character = world
                .get_component_for_entity::<GpuCharacter>(context.entity)
                .copied();

            if let (Some(character), Some(crowds)) =
                (character, world.get_resource_mut::<GpuCrowds>())
            {
                crowds.free(character);
            }
        })
    }
}

#[derive(Clone, Copy)]
struct SlotBytes {
    state: u64,
    pose: u64,
    offsets: u64,
    scratch: u64,
    query: u64,
}

impl SlotBytes {
    fn of(model: &GpuModel) -> Self {
        Self {
            state: u64::from(model.state4) * VEC4_BYTES,
            pose: u64::from(model.bones) * size_of::<BonePose>() as u64,
            offsets: u64::from(model.bones) * size_of::<BoneOffsets>() as u64,
            scratch: u64::from(model.scratch4) * VEC4_BYTES,
            query: (u64::from(model.features4) * VEC4_BYTES).max(VEC4_BYTES),
        }
    }

    fn most_slots(self, device: &wgpu::Device) -> u32 {
        let limits = device.limits();
        let widest = self
            .state
            .max(self.pose)
            .max(self.offsets)
            .max(self.scratch)
            .max(self.query)
            .max(size_of::<CharacterInput>() as u64);
        let largest = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        (largest / widest).min(u64::from(limits.max_compute_workgroups_per_dimension)) as u32
    }
}

struct Buffers {
    state: wgpu::Buffer,
    characters: wgpu::Buffer,
    poses: wgpu::Buffer,
    offsets: wgpu::Buffer,
    scratch_a: wgpu::Buffer,
    scratch_b: wgpu::Buffer,
    inputs: wgpu::Buffer,
    searches: wgpu::Buffer,
    queries: wgpu::Buffer,
}

impl Buffers {
    fn new(device: &wgpu::Device, bytes: SlotBytes, capacity: u32) -> Self {
        let storage = |label: &'static str, element: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(capacity.max(1)) * element,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        };
        Self {
            state: storage("GPU Crowd State", bytes.state),
            characters: storage("GPU Crowd Characters", size_of::<Character>() as u64),
            poses: storage("GPU Crowd Poses", bytes.pose),
            offsets: storage("GPU Crowd Offsets", bytes.offsets),
            scratch_a: storage("GPU Crowd Scratch A", bytes.scratch),
            scratch_b: storage("GPU Crowd Scratch B", bytes.scratch),
            inputs: storage("GPU Crowd Inputs", size_of::<CharacterInput>() as u64),
            searches: storage("GPU Crowd Searches", size_of::<Search>() as u64),
            queries: storage("GPU Crowd Queries", bytes.query),
        }
    }

    fn grown(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bytes: SlotBytes,
        capacity: u32,
    ) -> Self {
        let grown = Self::new(device, bytes, capacity);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("GPU Crowd Grow Encoder"),
        });
        let mut keep = |old: &wgpu::Buffer, new: &wgpu::Buffer| {
            encoder.copy_buffer_to_buffer(old, 0, new, 0, old.size());
        };
        keep(&self.state, &grown.state);
        keep(&self.characters, &grown.characters);
        keep(&self.poses, &grown.poses);
        keep(&self.offsets, &grown.offsets);
        queue.submit([encoder.finish()]);
        grown
    }

    fn scratch(&self, scratch: Scratch) -> &wgpu::Buffer {
        match scratch {
            Scratch::A => &self.scratch_a,
            Scratch::B => &self.scratch_b,
        }
    }

    fn source(&self, source: LayerSource) -> &wgpu::Buffer {
        match source {
            LayerSource::State => &self.state,
            LayerSource::Queries => &self.queries,
            LayerSource::Scratch(scratch) => self.scratch(scratch),
        }
    }
}

struct BindGroups {
    stepped: wgpu::BindGroup,
    projected: wgpu::BindGroup,
    dense: Vec<wgpu::BindGroup>,
    pose: wgpu::BindGroup,
    palette: wgpu::BindGroup,
}

impl BindGroups {
    fn run(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        pipelines: &GpuSkeletonPipelines,
        model: &GpuModel,
        role: Role,
        rows: u32,
    ) {
        for index in model.layers_of(role) {
            let width = model.layers[index].width;
            pipelines.dispatch(pass, Pass::Dense, &self.dense[index], width, rows);
        }
    }
}

pub(crate) struct Crowd {
    model: AssetId,
    bytes: SlotBytes,
    capacity: u32,
    free: Vec<u32>,
    inputs: Vec<CharacterInput>,
    searches: Vec<Search>,
    queries: Vec<f32>,
    query_width: usize,
    most_substeps: u32,
    active: u32,
    buffers: Buffers,
    frame: wgpu::Buffer,
    bind_groups: Option<BindGroups>,
}

impl Crowd {
    fn new(device: &wgpu::Device, id: AssetId, model: &GpuModel) -> Self {
        let bytes = SlotBytes::of(model);
        let capacity = INITIAL_CAPACITY.min(bytes.most_slots(device));
        Self {
            model: id,
            bytes,
            capacity,
            free: Vec::new(),
            inputs: Vec::new(),
            searches: Vec::new(),
            queries: Vec::new(),
            query_width: model.features4 as usize * 4,
            most_substeps: 0,
            active: 0,
            buffers: Buffers::new(device, bytes, capacity),
            frame: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("GPU Crowd Frame"),
                size: size_of::<Frame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            bind_groups: None,
        }
    }

    pub(crate) fn model(&self) -> AssetId {
        self.model
    }

    fn slots(&self) -> u32 {
        self.inputs.len() as u32
    }

    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        let most = self.bytes.most_slots(device);
        if self.capacity >= most {
            return false;
        }
        let capacity = self.capacity.saturating_mul(2).min(most);
        self.buffers = self.buffers.grown(device, queue, self.bytes, capacity);
        self.bind_groups = None;
        self.capacity = capacity;
        true
    }

    fn allocate(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<u32> {
        if let Some(slot) = self.free.pop() {
            return Some(slot);
        }
        if self.slots() == self.capacity && !self.grow(device, queue) {
            return None;
        }
        let slot = self.slots();
        self.inputs.push(CharacterInput::zeroed());
        Some(slot)
    }

    fn begin_frame(&mut self) {
        self.active = 0;
        self.most_substeps = 0;
        self.searches.clear();
        self.queries.clear();
        for input in &mut self.inputs {
            input.flags = 0;
        }
    }

    fn write(&mut self, slot: u32, input: CharacterInput) {
        if let Some(staged) = self.inputs.get_mut(slot as usize) {
            *staged = input;
            self.active += 1;
            if input.flags & FRESH == 0 {
                self.most_substeps = self.most_substeps.max(input.substeps);
            }
        }
    }

    fn search(&mut self, slot: u32, trajectory: Option<&[f32]>) {
        self.searches.push(Search {
            slot,
            has_trajectory: u32::from(trajectory.is_some()),
            padding: [0; 2],
        });
        let row = self.queries.len();
        self.queries.resize(row + self.query_width, 0.0);
        let uploaded = trajectory.unwrap_or_default();
        for (lane, value) in self.queries[row..].iter_mut().zip(uploaded) {
            *lane = *value;
        }
    }

    fn upload(&self, queue: &wgpu::Queue) {
        if self.active == 0 {
            return;
        }
        queue.write_buffer(&self.buffers.inputs, 0, bytemuck::cast_slice(&self.inputs));
        if !self.searches.is_empty() {
            queue.write_buffer(
                &self.buffers.searches,
                0,
                bytemuck::cast_slice(&self.searches),
            );
        }
        if !self.queries.is_empty() {
            queue.write_buffer(
                &self.buffers.queries,
                0,
                bytemuck::cast_slice(&self.queries),
            );
        }
    }

    pub(crate) fn bind(
        &mut self,
        device: &wgpu::Device,
        pipelines: &GpuSkeletonPipelines,
        model: &GpuModel,
        palette: &wgpu::Buffer,
    ) {
        if self.bind_groups.is_some() {
            return;
        }
        let buffers = &self.buffers;
        let character = |values: Scratch| {
            pipelines.bind(
                device,
                Stage::Character,
                &[
                    &model.uniform,
                    &self.frame,
                    &model.net,
                    &buffers.inputs,
                    &buffers.characters,
                    &buffers.state,
                    buffers.scratch(values),
                    &buffers.searches,
                    &buffers.queries,
                ],
            )
        };
        self.bind_groups = Some(BindGroups {
            stepped: character(model.result(Role::Stepper)),
            projected: character(model.result(Role::Projector)),
            dense: model
                .layers
                .iter()
                .map(|layer| {
                    pipelines.bind(
                        device,
                        Stage::Dense,
                        &[
                            &layer.uniform,
                            &model.net,
                            buffers.source(layer.source),
                            buffers.scratch(layer.sink),
                        ],
                    )
                })
                .collect(),
            pose: pipelines.bind(
                device,
                Stage::Pose,
                &[
                    &model.uniform,
                    &buffers.inputs,
                    &buffers.characters,
                    buffers.scratch(model.result(Role::Decompressor)),
                    &buffers.poses,
                    &buffers.offsets,
                ],
            ),
            palette: pipelines.bind(
                device,
                Stage::Palette,
                &[
                    &model.uniform,
                    &self.frame,
                    &buffers.inputs,
                    &buffers.characters,
                    &buffers.poses,
                    &model.skeleton,
                    palette,
                ],
            ),
        });
    }

    pub(crate) fn write_frame(&self, queue: &wgpu::Queue) {
        let frame = Frame {
            slots: self.slots(),
            searches: self.searches.len() as u32,
            padding: [0; 2],
        };
        queue.write_buffer(&self.frame, 0, bytemuck::bytes_of(&frame));
    }

    pub(crate) fn record(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        pipelines: &GpuSkeletonPipelines,
        model: &GpuModel,
    ) {
        let Some(bound) = &self.bind_groups else {
            return;
        };
        let slots = self.slots();
        let searches = self.searches.len() as u32;

        pipelines.dispatch(pass, Pass::Start, &bound.stepped, slots, 1);
        for _ in 0..self.most_substeps {
            bound.run(pass, pipelines, model, Role::Stepper, slots);
            pipelines.dispatch(pass, Pass::Integrate, &bound.stepped, slots, 1);
        }
        if searches > 0 {
            pipelines.dispatch(pass, Pass::Query, &bound.stepped, searches, 1);
            bound.run(pass, pipelines, model, Role::Projector, searches);
            pipelines.dispatch(pass, Pass::Jump, &bound.projected, searches, 1);
        }
        bound.run(pass, pipelines, model, Role::Decompressor, slots);
        pipelines.dispatch(pass, Pass::Pose, &bound.pose, model.bones, slots);
        pipelines.dispatch(pass, Pass::PaletteWalk, &bound.palette, slots, 1);
        pipelines.dispatch(pass, Pass::PaletteBind, &bound.palette, model.bones, slots);
    }
}

pub(crate) struct Room<'a, 'w> {
    pub(crate) palettes: &'a mut Option<ResMut<'w, SkinPalettes>>,
    pub(crate) device: &'a wgpu::Device,
    pub(crate) queue: &'a wgpu::Queue,
}

impl Room<'_, '_> {
    pub(crate) fn free(&mut self, palette: Range<u32>) {
        if let Some(palettes) = self.palettes.as_mut() {
            palettes.free(palette);
        }
    }
}

pub(crate) struct Seat {
    pub(crate) crowd: usize,
    pub(crate) slot: u32,
    pub(crate) palette: Range<u32>,
}

#[derive(Resource, Default)]
pub(crate) struct GpuCrowds {
    crowds: Vec<Crowd>,
    by_model: HashMap<AssetId, usize>,
    changed: HashSet<AssetId>,
    too_large: HashSet<AssetId>,
    unsupported: Option<String>,
    warned_full: bool,
}

impl GpuCrowds {
    pub(crate) fn unsupported_on(adapter: String) -> Self {
        Self {
            unsupported: Some(adapter),
            ..Default::default()
        }
    }

    pub(crate) fn warn_unsupported(&mut self) {
        if let Some(adapter) = self.unsupported.take() {
            warn!(
                "GPU skeletons are drawn in their bind pose: the adapter {adapter} has no compute shaders or no storage buffers in vertex shaders"
            );
        }
    }

    pub(crate) fn warn_changed(&mut self, model: AssetId) {
        if self.changed.insert(model) {
            warn!(
                "the learned motion model {model:?} changed after its GPU skeletons started, so they are drawn in their bind pose: restart the App to play it"
            );
        }
    }

    pub(crate) fn warn_too_large(&mut self, model: AssetId, bytes: u64, limit: u64) {
        if self.too_large.insert(model) {
            warn!(
                "the networks of the learned motion model {model:?} take {bytes} bytes on the GPU, and this device binds at most {limit} in one buffer, so its GPU skeletons are drawn in their bind pose"
            );
        }
    }

    pub(crate) fn index_of(&self, model: AssetId) -> Option<usize> {
        self.by_model.get(&model).copied()
    }

    pub(crate) fn begin_frame(&mut self) {
        for crowd in &mut self.crowds {
            crowd.begin_frame();
        }
    }

    pub(crate) fn admit(&mut self, id: AssetId, model: &GpuModel, room: &mut Room) -> Option<Seat> {
        let palettes = room.palettes.as_mut()?;
        let index = match self.by_model.get(&id) {
            Some(index) => *index,
            None => {
                self.crowds.push(Crowd::new(room.device, id, model));
                self.by_model.insert(id, self.crowds.len() - 1);
                self.crowds.len() - 1
            }
        };
        let crowd = &mut self.crowds[index];
        let seat = crowd.allocate(room.device, room.queue).and_then(|slot| {
            match palettes.allocate(room.device, room.queue, model.bones) {
                Some(palette) => Some(Seat {
                    crowd: index,
                    slot,
                    palette,
                }),
                None => {
                    crowd.free.push(slot);
                    None
                }
            }
        });
        if seat.is_none() && !std::mem::replace(&mut self.warned_full, true) {
            warn!(
                "the GPU has no room for another GPU skeleton, so the characters past its limits are drawn in their bind pose"
            );
        }
        seat
    }

    pub(crate) fn free(&mut self, character: GpuCharacter) {
        if let Some(crowd) = self
            .index_of(character.model)
            .and_then(|index| self.crowds.get_mut(index))
        {
            crowd.free.push(character.slot);
        }
    }

    pub(crate) fn write(&mut self, crowd: usize, slot: u32, input: CharacterInput) {
        if let Some(crowd) = self.crowds.get_mut(crowd) {
            crowd.write(slot, input);
        }
    }

    pub(crate) fn search(&mut self, crowd: usize, slot: u32, trajectory: Option<&[f32]>) {
        if let Some(crowd) = self.crowds.get_mut(crowd) {
            crowd.search(slot, trajectory);
        }
    }

    pub(crate) fn unbind(&mut self) {
        for crowd in &mut self.crowds {
            crowd.bind_groups = None;
        }
    }

    pub(crate) fn upload(&self, queue: &wgpu::Queue) {
        for crowd in &self.crowds {
            crowd.upload(queue);
        }
    }

    pub(crate) fn active_mut(&mut self) -> impl Iterator<Item = &mut Crowd> {
        self.crowds.iter_mut().filter(|crowd| crowd.active > 0)
    }
}
