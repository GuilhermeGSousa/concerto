use concerto_ecs::{query::change_detection::DetectChanges, Res, ResMut, Resource};
use concerto_render::{
    device::RenderDevice,
    queue::RenderQueue,
    render_asset::RenderAssets,
    shader::{create_shader_module, ShaderDefs},
    skin_palette::SkinPalettes,
};

use crate::{crowd::GpuCrowds, model::GpuModel};

const COMMON: &str = include_str!("shaders/common.wgsl");
const TILE: u32 = 64;
const DENSE_OUTPUTS: u32 = 32;
const DENSE_ROWS: u32 = 64;

struct Workgroup {
    across: u32,
    rows: u32,
}

#[derive(Clone, Copy)]
enum Binding {
    Uniform,
    Read,
    Write,
}

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Dense,
    Character,
    Pose,
    Palette,
}

impl Stage {
    const ALL: [Self; 4] = [Self::Dense, Self::Character, Self::Pose, Self::Palette];

    fn label(self) -> &'static str {
        match self {
            Self::Dense => "GPU Skeleton Dense",
            Self::Character => "GPU Skeleton Character",
            Self::Pose => "GPU Skeleton Pose",
            Self::Palette => "GPU Skeleton Palette",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Dense => include_str!("shaders/dense.wgsl"),
            Self::Character => include_str!("shaders/character.wgsl"),
            Self::Pose => include_str!("shaders/pose.wgsl"),
            Self::Palette => include_str!("shaders/palette.wgsl"),
        }
    }

    fn bindings(self) -> &'static [Binding] {
        use Binding::{Read, Uniform, Write};
        match self {
            Self::Dense => &[Uniform, Read, Read, Write],
            Self::Character => &[
                Uniform, Uniform, Read, Read, Write, Write, Read, Read, Write,
            ],
            Self::Pose => &[Uniform, Read, Read, Read, Write, Write],
            Self::Palette => &[Uniform, Uniform, Read, Write, Read, Read, Write],
        }
    }

    fn layout(self, device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let entries: Vec<wgpu::BindGroupLayoutEntry> = self
            .bindings()
            .iter()
            .enumerate()
            .map(|(binding, kind)| wgpu::BindGroupLayoutEntry {
                binding: binding as u32,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: match kind {
                        Binding::Uniform => wgpu::BufferBindingType::Uniform,
                        Binding::Read => wgpu::BufferBindingType::Storage { read_only: true },
                        Binding::Write => wgpu::BufferBindingType::Storage { read_only: false },
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(self.label()),
            entries: &entries,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Pass {
    Start,
    Integrate,
    Query,
    Jump,
    Dense,
    Pose,
    PaletteWalk,
    PaletteBind,
}

impl Pass {
    const ALL: [Self; 8] = [
        Self::Start,
        Self::Integrate,
        Self::Query,
        Self::Jump,
        Self::Dense,
        Self::Pose,
        Self::PaletteWalk,
        Self::PaletteBind,
    ];

    fn stage(self) -> Stage {
        match self {
            Self::Start | Self::Integrate | Self::Query | Self::Jump => Stage::Character,
            Self::Dense => Stage::Dense,
            Self::Pose => Stage::Pose,
            Self::PaletteWalk | Self::PaletteBind => Stage::Palette,
        }
    }

    fn workgroup(self) -> Workgroup {
        match self {
            Self::Dense => Workgroup {
                across: DENSE_OUTPUTS,
                rows: DENSE_ROWS,
            },
            _ => Workgroup {
                across: TILE,
                rows: 1,
            },
        }
    }

    fn entry_point(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Integrate => "integrate",
            Self::Query => "query",
            Self::Jump => "jump",
            Self::Dense => "dense",
            Self::Pose => "pose",
            Self::PaletteWalk => "palette_walk",
            Self::PaletteBind => "palette_bind",
        }
    }
}

#[derive(Resource)]
pub(crate) struct GpuSkeletonPipelines {
    layouts: [wgpu::BindGroupLayout; 4],
    pipelines: [wgpu::ComputePipeline; 8],
}

impl GpuSkeletonPipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layouts = Stage::ALL.map(|stage| stage.layout(device));
        let modules = Stage::ALL.map(|stage| {
            create_shader_module(
                device,
                stage.label(),
                &format!("{COMMON}\n{}", stage.source()),
                &ShaderDefs::default(),
            )
        });
        let pipeline_layouts = Stage::ALL.map(|stage| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(stage.label()),
                bind_group_layouts: &[Some(&layouts[stage as usize])],
                immediate_size: 0,
            })
        });
        let pipelines = Pass::ALL.map(|pass| {
            let stage = pass.stage() as usize;
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(pass.entry_point()),
                layout: Some(&pipeline_layouts[stage]),
                module: &modules[stage],
                entry_point: Some(pass.entry_point()),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        });
        Self { layouts, pipelines }
    }

    pub(crate) fn bind(
        &self,
        device: &wgpu::Device,
        stage: Stage,
        buffers: &[&wgpu::Buffer],
    ) -> wgpu::BindGroup {
        let entries: Vec<wgpu::BindGroupEntry> = buffers
            .iter()
            .enumerate()
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(stage.label()),
            layout: &self.layouts[stage as usize],
            entries: &entries,
        })
    }

    pub(crate) fn dispatch(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        which: Pass,
        bound: &wgpu::BindGroup,
        across: u32,
        rows: u32,
    ) {
        pass.set_pipeline(&self.pipelines[which as usize]);
        pass.set_bind_group(0, bound, &[]);
        let workgroup = which.workgroup();
        pass.dispatch_workgroups(
            across.div_ceil(workgroup.across),
            rows.div_ceil(workgroup.rows),
            1,
        );
    }
}

pub(crate) fn animate_gpu_skeletons(
    pipelines: Option<Res<GpuSkeletonPipelines>>,
    palettes: Option<Res<SkinPalettes>>,
    models: Res<RenderAssets<GpuModel>>,
    mut crowds: ResMut<GpuCrowds>,
    mut device: ResMut<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let (Some(pipelines), Some(palettes)) = (pipelines, palettes) else {
        return;
    };
    if palettes.is_changed() {
        crowds.unbind();
    }
    for crowd in crowds.active_mut() {
        let Some(model) = models.get(&crowd.model()) else {
            continue;
        };
        crowd.bind(&device, &pipelines, model, palettes.buffer());
        crowd.write_frame(&queue);
        let mut pass = device
            .command_encoder()
            .begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("GPU Skeletons"),
                timestamp_writes: None,
            });
        crowd.record(&mut pass, &pipelines, model);
    }
}
