use concerto_ecs::resource::Resource;

use crate::{
    shader::{ShaderDefValue, ShaderDefs, NO_CUBE_ARRAY_TEXTURES_SUPPORT, SKY_RADIANCE_SQRT},
    sky_light::SKY_RADIANCE_SCALE,
};

/// GPU features the renderer adapts to, read from the adapter.
///
/// [`RenderPlugin`](crate::plugin::RenderPlugin) reads them from the adapter as it finishes,
/// unless the render world already holds a `RenderCapabilities`: it keeps that one and builds the
/// renderer for it. A host or a test inserts one before the plugins finish to turn a capability
/// off, so that any adapter renders as one without it would. Never turn on a capability the
/// adapter lacks: the renderer would create what the device refuses.
///
/// # Examples
///
/// Before its plugins finish, a host makes an `App` render as an adapter without GPU skinning
/// would, such as a WebGL2 one:
///
/// ```no_run
/// use concerto_app::App;
/// use concerto_render::{capabilities::RenderCapabilities, gpu::Gpu};
///
/// fn render_without_gpu_skinning(app: &mut App, gpu: &Gpu) {
///     app.render_mut().insert_resource(RenderCapabilities {
///         gpu_skinning: false,
///         ..RenderCapabilities::from_adapter(&gpu.adapter)
///     });
/// }
/// ```
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderCapabilities {
    /// Cube-map array textures can be sampled. `false` on WebGL2.
    pub cube_array_textures: bool,
    /// Depth bias can be clamped. `false` on WebGL2.
    pub depth_bias_clamp: bool,
    /// A single-layer texture can be viewed as an array. `false` on GL.
    pub single_layer_texture_arrays: bool,
    /// BC1 to BC7 textures can be sampled. `false` where the adapter lacks `TEXTURE_COMPRESSION_BC`.
    pub bc_textures: bool,
    /// `Rgba16Float` can be rendered to. `false` on WebGL2 without `EXT_color_buffer_float`.
    pub float_render_targets: bool,
    /// Compute shaders can write bone palettes into a storage buffer that vertex shaders read. `false` on WebGL2.
    pub gpu_skinning: bool,
}

impl RenderCapabilities {
    /// Reads the capabilities from `adapter`.
    pub fn from_adapter(adapter: &wgpu::Adapter) -> Self {
        let is_gl = adapter.get_info().backend == wgpu::Backend::Gl;
        let is_webgl2 = is_gl && cfg!(target_arch = "wasm32");
        let downlevel = adapter.get_downlevel_capabilities().flags;

        Self {
            cube_array_textures: downlevel.contains(wgpu::DownlevelFlags::CUBE_ARRAY_TEXTURES)
                && !is_webgl2,
            depth_bias_clamp: downlevel.contains(wgpu::DownlevelFlags::DEPTH_BIAS_CLAMP),
            single_layer_texture_arrays: !is_gl,
            bc_textures: adapter
                .features()
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            float_render_targets: adapter
                .get_texture_format_features(wgpu::TextureFormat::Rgba16Float)
                .allowed_usages
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT),
            gpu_skinning: downlevel.contains(
                wgpu::DownlevelFlags::COMPUTE_SHADERS | wgpu::DownlevelFlags::VERTEX_STORAGE,
            ),
        }
    }

    /// The format cameras draw their scene in: `Rgba16Float`, or `Rgba8UnormSrgb`, which clamps scene light at 1, where a float target can't be rendered to.
    pub fn view_target_format(&self) -> wgpu::TextureFormat {
        if self.float_render_targets {
            wgpu::TextureFormat::Rgba16Float
        } else {
            wgpu::TextureFormat::Rgba8UnormSrgb
        }
    }

    /// Whether a multisampled depth texture can be read in a shader. `false` on GL.
    pub fn multisampled_depth_sampling(&self) -> bool {
        self.single_layer_texture_arrays
    }

    /// The platform shader defs for these capabilities.
    pub fn shader_defs(&self) -> ShaderDefs {
        let mut defs = ShaderDefs::default();
        if !self.cube_array_textures {
            defs.define(NO_CUBE_ARRAY_TEXTURES_SUPPORT);
        }
        if !self.float_render_targets {
            defs.insert(SKY_RADIANCE_SQRT, ShaderDefValue::UInt(SKY_RADIANCE_SCALE));
        }
        defs
    }
}
