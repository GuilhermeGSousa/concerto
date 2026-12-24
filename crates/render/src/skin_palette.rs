use std::{collections::HashMap, ops::Range};

use concerto_ecs::resource::Resource;
use glam::Mat4;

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
/// `free` through [`ResMut`](concerto_ecs::resource::ResMut) marks it changed, so a system that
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
