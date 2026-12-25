use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

use bytemuck::{Pod, Zeroable};
use concerto_ecs::{
    component::{Component, ComponentLifecycleCallback},
    query::Query,
    resource::{Res, ResMut, Resource},
};
use concerto_foundation::{
    assets::AssetId,
    transform::{GlobalTransform, GlobalTransformRaw},
};
use glam::Mat4;

use crate::{
    assets::vertex::VertexBufferLayout,
    batching::{RenderDrawStats, ViewInstanceBuffer},
    capabilities::RenderCapabilities,
    components::{skeleton::SkinUniforms, visibility::RenderLayers},
    depth_pass::{
        depth_pass_vertex_module, DepthPassKind, DepthPassLayout, DepthPassPipeline, DepthPassViews,
    },
    device::RenderDevice,
    layouts::SkeletonLayout,
    material_plugin::{MaterialBinKey, RenderMaterial},
    queue::RenderQueue,
    render_asset::{render_mesh::RenderMesh, RenderAssets},
    shader::PALETTE_SKINNED,
    view_phase::{PhaseBindings, PhaseInstances, PhaseItem, PhaseMesh},
    Material,
};

const MATRIX_SIZE: u64 = size_of::<Mat4>() as u64;
const INITIAL_CAPACITY: u32 = 1024;

/// Bind-group layout of the bone palettes a vertex shader reads from storage: binding 0, a
/// read-only storage buffer of `mat4x4<f32>`.
///
/// Exposed publicly so that a pipeline skinning from [`SkinPalettes`] is built with *the same
/// object* that [`SkinPalettes::bind_group`] is created from, guaranteeing wgpu bind-group
/// compatibility. It exists only where
/// [`RenderCapabilities::gpu_skinning`](crate::capabilities::RenderCapabilities::gpu_skinning)
/// is true.
#[derive(Resource)]
pub struct SkinPaletteLayout {
    /// The layout of the palette bind group.
    pub palette_layout: wgpu::BindGroupLayout,
}

impl SkinPaletteLayout {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let palette_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin_palette_bind_group_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        Self { palette_layout }
    }
}

/// The bone palettes skinned on the GPU: one storage buffer of `mat4x4<f32>` and the allocator of
/// its ranges.
///
/// A palette is a contiguous range of the buffer, counted in matrices from its start, with one
/// matrix per bone that takes a vertex from the mesh's bind pose to world space, as a skeleton's
/// uniform palette does. Whoever [`allocate`](Self::allocate)s a range writes its matrices,
/// through the queue or in a compute pass of its own over [`buffer`](Self::buffer), and
/// [`free`](Self::free)s it once nothing draws with it.
///
/// A range that does not fit grows the buffer, which replaces the buffer and its bind group.
/// Another system learns of it through change detection on the resource: every `allocate` or
/// `free` through [`ResMut`] marks it changed, so a system that
/// keeps a bind group of its own over the buffer builds it again when
/// [`is_changed`](concerto_ecs::query::change_detection::DetectChanges::is_changed) is true.
///
/// It exists only where
/// [`RenderCapabilities::gpu_skinning`](crate::capabilities::RenderCapabilities::gpu_skinning)
/// is true, so a system takes it as an `Option`.
#[derive(Resource)]
pub struct SkinPalettes {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    layout: wgpu::BindGroupLayout,
    freed: HashMap<u32, Vec<u32>>,
    next: u32,
}

impl SkinPalettes {
    pub(crate) fn new(device: &wgpu::Device, layout: &SkinPaletteLayout) -> Self {
        let layout = layout.palette_layout.clone();
        let buffer = Self::create_buffer(device, INITIAL_CAPACITY);
        let bind_group = Self::create_bind_group(device, &layout, &buffer);

        Self {
            buffer,
            bind_group,
            layout,
            freed: HashMap::new(),
            next: 0,
        }
    }

    /// Hands out a range of `bones` matrices that no other range in use shares, or `None` when
    /// the largest buffer the device allows has no room for it.
    ///
    /// A freed range of that length is handed out again first. Otherwise the range is new, and
    /// the buffer grows when it does not fit: the capacity doubles until it does, up to what the
    /// device's `max_storage_buffer_binding_size` and `max_buffer_size` allow, and the matrices
    /// are copied by commands submitted to `queue` at once. A pass recorded earlier in the frame
    /// that writes the buffer runs after that copy and is lost to the new buffer, so allocate
    /// before recording one, as an extract system does.
    ///
    /// The range holds what was last written there, so write every matrix before drawing with
    /// it. No bones is the empty range at 0, which takes nothing.
    pub fn allocate(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bones: u32,
    ) -> Option<Range<u32>> {
        if bones == 0 {
            return Some(0..0);
        }
        if let Some(start) = self.freed.get_mut(&bones).and_then(Vec::pop) {
            return Some(start..start + bones);
        }

        let end = self.next.checked_add(bones)?;
        if end > self.capacity() {
            let capacity = self.capacity_for(device, end)?;
            self.grow(device, queue, capacity);
        }
        let start = self.next;
        self.next = end;
        Some(start..end)
    }

    /// Returns `range` to the allocator, which hands it out again to an
    /// [`allocate`](Self::allocate) of the same length.
    ///
    /// `range` must be one that `allocate` handed out and that has not been freed since. An
    /// empty range frees nothing.
    pub fn free(&mut self, range: Range<u32>) {
        if range.is_empty() {
            return;
        }
        self.freed
            .entry(range.end - range.start)
            .or_default()
            .push(range.start);
    }

    /// The storage buffer of every palette, which a compute pass binds to write its ranges. A
    /// growth replaces it.
    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// The bind group of the whole buffer, read-only, under [`SkinPaletteLayout`], which a
    /// vertex shader takes. A growth replaces it.
    pub fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }

    /// The number of matrices the buffer holds.
    pub fn capacity(&self) -> u32 {
        (self.buffer.size() / MATRIX_SIZE) as u32
    }

    fn capacity_for(&self, device: &wgpu::Device, matrices: u32) -> Option<u32> {
        let limits = device.limits();
        let most = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size)
            / MATRIX_SIZE;
        let most = u32::try_from(most).unwrap_or(u32::MAX);
        if matrices > most {
            return None;
        }
        let mut capacity = self.capacity();
        while capacity < matrices {
            capacity = capacity.saturating_mul(2);
        }
        Some(capacity.min(most))
    }

    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, capacity: u32) {
        let buffer = Self::create_buffer(device, capacity);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Skin Palettes Grow Encoder"),
        });
        encoder.copy_buffer_to_buffer(&self.buffer, 0, &buffer, 0, self.buffer.size());
        queue.submit([encoder.finish()]);
        self.bind_group = Self::create_bind_group(device, &self.layout, &buffer);
        self.buffer = buffer;
    }

    fn create_buffer(device: &wgpu::Device, capacity: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Skin Palettes Buffer"),
            size: u64::from(capacity) * MATRIX_SIZE,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Skin Palettes Bind Group"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        })
    }
}

/// One skinned mesh a [`PaletteSkinnedInstances`] character wears, and the material it is drawn
/// with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteSkinnedPart {
    /// The mesh. Its vertices name their bones by index into the character's palette, and a
    /// vertex with no bone weight follows the palette's first bone. An influence whose weight
    /// is 0 reads no matrix, so the bone it names need not be in the palette.
    pub mesh: AssetId,
    /// The material, an asset of a type whose
    /// [`supports_palette_skinning`](crate::Material::supports_palette_skinning) is true. No
    /// camera draws a part whose material is of another type, though it still casts its shadow.
    pub material: AssetId,
    /// Whether the part is drawn into the shadow maps and the depth prepasses.
    pub casts_shadows: bool,
}

/// A character whose skinned meshes are drawn instanced from one bone palette in
/// [`SkinPalettes`].
///
/// It is a render-world component: the extract system of the crate that animates the character
/// puts it on a render entity. The parts of every character that share a mesh and a material are
/// one instanced draw in the opaque phase of each camera that draws layer 0, whatever the
/// material's alpha mode. Those that cast shadows are one draw for each mesh in every shadow map
/// and in the depth prepass of those cameras. No part is culled.
///
/// With a `palette`, a vertex is placed by the palette's matrices alone, and `transform` is not
/// read. Without one, and on an adapter without
/// [`gpu_skinning`](crate::capabilities::RenderCapabilities::gpu_skinning), each part is drawn at
/// `transform` as an ordinary instance, in its mesh's bind pose.
///
/// Removing the component, or despawning its entity, [`free`](SkinPalettes::free)s `palette`.
/// Inserting the component over one the entity already has frees nothing: change a character by
/// writing its component in place, and free a range that no component names any more.
#[derive(Debug)]
pub struct PaletteSkinnedInstances {
    /// The character's range of [`SkinPalettes`], one matrix for each bone, which whoever
    /// allocated it writes. `None` draws the parts at `transform`.
    pub palette: Option<Range<u32>>,
    /// The character's world matrix, which places its parts while it has no palette.
    pub transform: Mat4,
    /// The meshes the character wears, all skinned from `palette`.
    pub parts: Vec<PaletteSkinnedPart>,
}

impl Component for PaletteSkinnedInstances {
    fn on_remove() -> Option<ComponentLifecycleCallback> {
        Some(|mut world, context| {
            let palette = world
                .get_component_for_entity::<PaletteSkinnedInstances>(context.entity)
                .and_then(|character| character.palette.clone());

            if let (Some(palette), Some(palettes)) =
                (palette, world.get_resource_mut::<SkinPalettes>())
            {
                palettes.free(palette);
            }
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct PaletteInstance {
    palette: u32,
}

impl VertexBufferLayout for PaletteInstance {
    fn describe() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[wgpu::VertexAttribute {
                offset: 0,
                shader_location: 7,
                format: wgpu::VertexFormat::Uint32,
            }],
        }
    }
}

struct PartGroup<K> {
    key: K,
    instances: Range<u32>,
}

pub(crate) struct PartBins<K, V> {
    members: BTreeMap<K, Vec<V>>,
    values: Vec<V>,
    groups: Vec<PartGroup<K>>,
    instances: ViewInstanceBuffer,
}

impl<K: Ord + Copy, V: Pod> PartBins<K, V> {
    fn new(device: &wgpu::Device, label: &'static str) -> Self {
        Self {
            members: BTreeMap::new(),
            values: Vec::new(),
            groups: Vec::new(),
            instances: ViewInstanceBuffer::new(device, label),
        }
    }

    fn clear(&mut self) {
        for members in self.members.values_mut() {
            members.clear();
        }
    }

    fn push(&mut self, key: K, value: V) {
        self.members.entry(key).or_default().push(value);
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.members.retain(|_, members| !members.is_empty());
        self.values.clear();
        self.groups.clear();
        for (key, members) in &self.members {
            let start = self.values.len() as u32;
            self.values.extend_from_slice(members);
            self.groups.push(PartGroup {
                key: *key,
                instances: start..self.values.len() as u32,
            });
        }
        self.instances.write_buffer(device, queue, &self.values);
    }
}

impl<V> PartBins<MaterialBinKey, V> {
    pub(crate) fn phase_items<'a, M: Material>(
        &'a self,
        render_meshes: &'a RenderAssets<RenderMesh>,
        render_materials: &'a RenderAssets<RenderMaterial<M>>,
        bindings: PhaseBindings,
        pipeline: impl Fn(&RenderMaterial<M>) -> &'a wgpu::RenderPipeline + 'a,
    ) -> impl Iterator<Item = PhaseItem> + 'a {
        self.groups.iter().filter_map(move |group| {
            let mesh = render_meshes.get(&group.key.mesh)?;
            let material = render_materials.get(&group.key.material)?;
            Some(PhaseItem {
                pipeline: pipeline(material).clone(),
                bind_group: material.bind_group.clone(),
                bindings,
                mesh: PhaseMesh {
                    vertices: mesh.vertices.clone(),
                    indices: mesh.indices.clone(),
                    index_count: mesh.index_count,
                },
                instances: PhaseInstances {
                    buffer: self.instances.buffer().clone(),
                    range: group.instances.clone(),
                },
                view_distance: 0.0,
            })
        })
    }
}

impl<V> PartBins<AssetId, V> {
    fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        render_meshes: &RenderAssets<RenderMesh>,
    ) -> u32 {
        pass.set_vertex_buffer(1, self.instances.buffer().slice(..));
        let mut draws = 0;
        for group in &self.groups {
            let Some(mesh) = render_meshes.get(&group.key) else {
                continue;
            };
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, group.instances.clone());
            draws += 1;
        }
        draws
    }
}

pub(crate) struct PartBatches<V> {
    pub(crate) scene: PartBins<MaterialBinKey, V>,
    casters: PartBins<AssetId, V>,
}

impl<V: Pod> PartBatches<V> {
    fn new(device: &wgpu::Device, scene: &'static str, casters: &'static str) -> Self {
        Self {
            scene: PartBins::new(device, scene),
            casters: PartBins::new(device, casters),
        }
    }

    fn clear(&mut self) {
        self.scene.clear();
        self.casters.clear();
    }

    fn push(&mut self, part: &PaletteSkinnedPart, instance: V) {
        self.scene.push(
            MaterialBinKey {
                material: part.material,
                mesh: part.mesh,
            },
            instance,
        );
        if part.casts_shadows {
            self.casters.push(part.mesh, instance);
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.scene.upload(device, queue);
        self.casters.upload(device, queue);
    }
}

#[derive(Resource)]
pub(crate) struct PaletteSkinnedBins {
    pub(crate) palette: PartBatches<PaletteInstance>,
    pub(crate) fallback: PartBatches<GlobalTransformRaw>,
}

impl PaletteSkinnedBins {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            palette: PartBatches::new(
                device,
                "Palette Skinned Instances Buffer",
                "Palette Skinned Caster Instances Buffer",
            ),
            fallback: PartBatches::new(
                device,
                "Palette Skinned Fallback Instances Buffer",
                "Palette Skinned Fallback Caster Instances Buffer",
            ),
        }
    }
}

pub(crate) fn bin_palette_skinned_instances(
    characters: Query<&PaletteSkinnedInstances>,
    palettes: Option<Res<SkinPalettes>>,
    mut bins: ResMut<PaletteSkinnedBins>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let bins = &mut *bins;
    bins.palette.clear();
    bins.fallback.clear();
    for character in characters.iter() {
        match character.palette.as_ref().filter(|_| palettes.is_some()) {
            Some(palette) => {
                let instance = PaletteInstance {
                    palette: palette.start,
                };
                for part in &character.parts {
                    bins.palette.push(part, instance);
                }
            }
            None => {
                let instance = GlobalTransform::new(character.transform).to_raw();
                for part in &character.parts {
                    bins.fallback.push(part, instance);
                }
            }
        }
    }
    bins.palette.upload(&device, &queue);
    bins.fallback.upload(&device, &queue);
}

struct CasterPipelines {
    shadow: wgpu::RenderPipeline,
    prepass: wgpu::RenderPipeline,
}

impl CasterPipelines {
    fn new<V: VertexBufferLayout>(
        device: &wgpu::Device,
        capabilities: &RenderCapabilities,
        depth_pass_layout: &DepthPassLayout,
        bones: &wgpu::BindGroupLayout,
        def: Option<&str>,
    ) -> Self {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Palette Skinned Depth Pipeline Layout"),
            bind_group_layouts: &[Some(&depth_pass_layout.0), Some(bones)],
            immediate_size: 0,
        });
        let vertex = depth_pass_vertex_module(device, capabilities, def);
        let build = |label: &'static str, kind: DepthPassKind| {
            DepthPassPipeline {
                label,
                kind,
                layout: &layout,
                vertex: &vertex,
                instances: V::describe(),
                fragment: None,
                cull_mode: Some(wgpu::Face::Back),
            }
            .build(device, capabilities)
        };
        Self {
            shadow: build("Palette Skinned Shadow Pipeline", DepthPassKind::Shadow),
            prepass: build("Palette Skinned Prepass Pipeline", DepthPassKind::Prepass),
        }
    }

    fn get(&self, kind: DepthPassKind) -> &wgpu::RenderPipeline {
        match kind {
            DepthPassKind::Shadow => &self.shadow,
            DepthPassKind::Prepass => &self.prepass,
        }
    }
}

#[derive(Resource)]
pub(crate) struct PaletteSkinnedDepthPipelines {
    palette: Option<CasterPipelines>,
    fallback: CasterPipelines,
}

impl PaletteSkinnedDepthPipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        capabilities: &RenderCapabilities,
        depth_pass_layout: &DepthPassLayout,
        skeleton_layout: &SkeletonLayout,
        palette_layout: Option<&SkinPaletteLayout>,
    ) -> Self {
        Self {
            palette: palette_layout.map(|palette_layout| {
                CasterPipelines::new::<PaletteInstance>(
                    device,
                    capabilities,
                    depth_pass_layout,
                    &palette_layout.palette_layout,
                    Some(PALETTE_SKINNED),
                )
            }),
            fallback: CasterPipelines::new::<GlobalTransformRaw>(
                device,
                capabilities,
                depth_pass_layout,
                skeleton_layout,
                None,
            ),
        }
    }
}

pub(crate) fn render_palette_skinned_depth(
    pipelines: Res<PaletteSkinnedDepthPipelines>,
    views: Res<DepthPassViews>,
    bins: Res<PaletteSkinnedBins>,
    render_meshes: Res<RenderAssets<RenderMesh>>,
    palettes: Option<Res<SkinPalettes>>,
    skins: Res<SkinUniforms>,
    mut draw_stats: ResMut<RenderDrawStats>,
    mut device: ResMut<RenderDevice>,
) {
    let palette = pipelines
        .palette
        .as_ref()
        .zip(palettes.as_deref())
        .filter(|_| !bins.palette.casters.groups.is_empty());
    let fallback = !bins.fallback.casters.groups.is_empty();
    if palette.is_none() && !fallback {
        return;
    }

    let encoder = device.command_encoder();
    for view in &views.0 {
        if view
            .layers
            .is_some_and(|layers| !layers.intersects(RenderLayers::DEFAULT))
        {
            continue;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            multiview_mask: None,
            label: Some("Palette Skinned Depth Pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view.target,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        if let Some(rect) = view.rect {
            rect.apply(&mut pass);
        }
        pass.set_bind_group(0, &view.view_proj, &[]);

        let mut draws = 0;
        if let Some((palette_pipelines, skin_palettes)) = palette {
            pass.set_pipeline(palette_pipelines.get(view.kind));
            pass.set_bind_group(1, skin_palettes.bind_group(), &[]);
            draws += bins.palette.casters.draw(&mut pass, &render_meshes);
        }
        if fallback {
            pass.set_pipeline(pipelines.fallback.get(view.kind));
            pass.set_bind_group(1, skins.bind_group(), &[0]);
            draws += bins.fallback.casters.draw(&mut pass, &render_meshes);
        }
        if let Some(total) = view
            .shadow_layer
            .and_then(|layer| draw_stats.shadow_layers.get_mut(layer))
        {
            total.draws += draws;
        }
    }
}
