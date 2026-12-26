use bytemuck::{Pod, Zeroable};
use concerto_color::{Color, LinearRgba};
use concerto_foundation::assets::{
    asset_server::{AssetLoadContext, AssetServer},
    handle::AssetHandle,
    Asset, AssetId, LoadableAsset,
};
use concerto_render_macros::AsBindGroup;
use glam::Vec3;

use crate::{
    assets::texture::Texture,
    render_asset::{
        render_texture::{DummyRenderTexture, RenderTexture},
        AssetPreparationError, RenderAssets,
    },
    shader::ShaderDefs,
};

use bitflags::bitflags;

/// A reference to a WGSL shader source.
///
/// Pass [`ShaderRef::Default`] to use the engine's built-in PBR shader, or
/// [`ShaderRef::Source`] to supply your own WGSL source string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderRef {
    /// Use the engine's built-in shader.
    Default,
    /// Use the provided WGSL source string.
    Source(&'static str),
}

/// Describes a type that can produce a wgpu bind-group layout and a bind-group
/// populated from its own data.
///
/// Implement this trait manually, or use `#[derive(AsBindGroup)]` from the
/// `render-macros` crate to generate the implementation automatically.
///
/// # Example (manual implementation)
///
/// ```text
/// use concerto_render::assets::material::{AsBindGroup, ShaderRef};
///
/// pub struct MyMaterial {
///     pub tint: [f32; 4],
/// }
///
/// impl AsBindGroup for MyMaterial {
///     fn vertex_shader() -> ShaderRef { ShaderRef::Default }
///     fn fragment_shader() -> ShaderRef { ShaderRef::Source(include_str!("my.wgsl")) }
///
///     fn bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout { … }
///     fn create_bind_group(&self, …) -> Result<wgpu::BindGroup, …> { … }
/// }
/// ```
pub trait AsBindGroup {
    /// The vertex shader to use when rendering with this material.
    fn vertex_shader() -> ShaderRef
    where
        Self: Sized,
    {
        ShaderRef::Default
    }

    /// The fragment shader to use when rendering with this material.
    fn fragment_shader() -> ShaderRef
    where
        Self: Sized,
    {
        ShaderRef::Default
    }

    /// Build the `BindGroupLayout` that describes the shader bindings for this material.
    fn bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout
    where
        Self: Sized;

    /// Create a `BindGroup` populated with the material's actual GPU resources.
    ///
    /// # Errors
    ///
    /// Returns [`AssetPreparationError::NotReady`] when a texture the material
    /// binds is not prepared yet.
    fn create_bind_group(
        &self,
        device: &wgpu::Device,
        render_textures: &RenderAssets<RenderTexture>,
        dummy_texture: &DummyRenderTexture,
        layout: &wgpu::BindGroupLayout,
    ) -> Result<wgpu::BindGroup, AssetPreparationError>;
}

/// How a material's alpha combines with what is behind it.
#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum AlphaMode {
    /// Alpha is ignored; the surface hides what is behind it.
    #[default]
    Opaque,
    /// Fragments whose alpha is below `cutoff` are discarded; the rest are opaque.
    Mask {
        /// The alpha below which a fragment is discarded, from 0 to 1.
        cutoff: f32,
    },
    /// The surface is blended over what is behind it by its alpha.
    Blend,
}

impl From<&AlphaMode> for AlphaMode {
    fn from(mode: &AlphaMode) -> Self {
        *mode
    }
}

/// The engine's built-in physically based (metallic/roughness) material.
///
/// Follows the glTF PBR conventions: the metallic-roughness texture stores
/// roughness in the green channel and metalness in the blue channel, and the
/// occlusion texture stores ambient occlusion in the red channel.  Texture
/// samples are multiplied by the corresponding scalar factors, so untextured
/// materials are fully described by the factors alone.
///
/// Use this as a starting point, or define your own material by implementing
/// [`AsBindGroup`] (manually or via `#[derive(AsBindGroup)]`).
#[derive(AsBindGroup, Default, concerto_asset_format::Tagged)]
#[material(
    vertex_shader = include_str!("../shaders/shader.wgsl"),
    fragment_shader = include_str!("../shaders/shader.wgsl"),
    cutout_shader = include_str!("../shaders/standard_cutout.wgsl"),
    alpha_to_coverage = true,
    cull_mode = StandardMaterial::cull_mode,
    lighting = true,
    skeleton = true,
)]
pub struct StandardMaterial {
    #[texture(0)]
    #[sampler(1)]
    base_color_texture: Option<AssetHandle<Texture>>,

    #[texture(2)]
    #[sampler(3)]
    normal_texture: Option<AssetHandle<Texture>>,

    #[texture(4)]
    #[sampler(5)]
    metallic_roughness_texture: Option<AssetHandle<Texture>>,

    #[texture(6)]
    #[sampler(7)]
    emissive_texture: Option<AssetHandle<Texture>>,

    #[texture(8)]
    #[sampler(9)]
    occlusion_texture: Option<AssetHandle<Texture>>,

    #[uniform(10)]
    #[alpha_mode]
    uniform: MaterialUniform,
}

impl StandardMaterial {
    /// Creates the default material with the given base colour and normal textures.
    pub fn new(
        base_color_texture: Option<AssetHandle<Texture>>,
        normal_texture: Option<AssetHandle<Texture>>,
    ) -> Self {
        let mut material = Self::default();
        if let Some(texture) = base_color_texture {
            material.set_base_color_texture(texture);
        }
        if let Some(texture) = normal_texture {
            material.set_normal_texture(texture);
        }
        material
    }

    /// Returns the material with its base colour factor set; see
    /// [`Self::set_base_color_factor`].
    pub fn with_base_color_factor(mut self, factor: Color) -> Self {
        self.set_base_color_factor(factor);
        self
    }

    /// Returns the material with its metallic-roughness texture set.
    pub fn with_metallic_roughness_texture(mut self, texture: AssetHandle<Texture>) -> Self {
        self.set_metallic_roughness_texture(texture);
        self
    }

    /// Returns the material with its emissive texture set.
    pub fn with_emissive_texture(mut self, texture: AssetHandle<Texture>) -> Self {
        self.set_emissive_texture(texture);
        self
    }

    /// Returns the material with its occlusion texture set.
    pub fn with_occlusion_texture(mut self, texture: AssetHandle<Texture>) -> Self {
        self.set_occlusion_texture(texture);
        self
    }

    /// Sets the base colour texture, sampled as colour and multiplied by the base colour factor.
    pub fn set_base_color_texture(&mut self, texture: AssetHandle<Texture>) {
        self.base_color_texture = Some(texture);
        self.uniform.flags |= MaterialFlags::HAS_BASE_COLOR_TEXTURE;
    }

    /// Returns the base colour texture, if any.
    pub fn base_color_texture(&self) -> Option<&AssetHandle<Texture>> {
        self.base_color_texture.as_ref()
    }

    /// Sets the base colour texture; renamed to [`Self::set_base_color_texture`].
    #[deprecated(note = "renamed to `set_base_color_texture`")]
    pub fn set_diffuse_texture(&mut self, texture: AssetHandle<Texture>) {
        self.set_base_color_texture(texture);
    }

    /// Returns the base colour texture; renamed to [`Self::base_color_texture`].
    #[deprecated(note = "renamed to `base_color_texture`")]
    pub fn diffuse_texture(&self) -> Option<&AssetHandle<Texture>> {
        self.base_color_texture()
    }

    /// Sets the tangent-space normal map.
    pub fn set_normal_texture(&mut self, texture: AssetHandle<Texture>) {
        self.normal_texture = Some(texture);
        self.uniform.flags |= MaterialFlags::HAS_NORMAL_TEXTURE;
    }

    /// Returns the normal map, if any.
    pub fn normal_texture(&self) -> Option<&AssetHandle<Texture>> {
        self.normal_texture.as_ref()
    }

    /// Sets the texture holding roughness in green and metalness in blue.
    pub fn set_metallic_roughness_texture(&mut self, texture: AssetHandle<Texture>) {
        self.metallic_roughness_texture = Some(texture);
        self.uniform.flags |= MaterialFlags::HAS_METALLIC_ROUGHNESS_TEXTURE;
    }

    /// Returns the metallic-roughness texture, if any.
    pub fn metallic_roughness_texture(&self) -> Option<&AssetHandle<Texture>> {
        self.metallic_roughness_texture.as_ref()
    }

    /// Sets the emissive texture, multiplied by the emissive factor.
    pub fn set_emissive_texture(&mut self, texture: AssetHandle<Texture>) {
        self.emissive_texture = Some(texture);
        self.uniform.flags |= MaterialFlags::HAS_EMISSIVE_TEXTURE;
    }

    /// Returns the emissive texture, if any.
    pub fn emissive_texture(&self) -> Option<&AssetHandle<Texture>> {
        self.emissive_texture.as_ref()
    }

    /// Sets the texture holding ambient occlusion in red.
    pub fn set_occlusion_texture(&mut self, texture: AssetHandle<Texture>) {
        self.occlusion_texture = Some(texture);
        self.uniform.flags |= MaterialFlags::HAS_OCCLUSION_TEXTURE;
    }

    /// Returns the occlusion texture, if any.
    pub fn occlusion_texture(&self) -> Option<&AssetHandle<Texture>> {
        self.occlusion_texture.as_ref()
    }

    /// Multiplied with the base color texture (or used directly when no
    /// texture is set).  Linear RGBA; defaults to white.
    pub fn set_base_color_factor(&mut self, factor: Color) {
        self.uniform.base_color_factor = factor.to_linear();
    }

    /// Returns the base colour factor.
    pub fn base_color_factor(&self) -> Color {
        Color::from(self.uniform.base_color_factor)
    }

    /// Multiplied with the blue channel of the metallic-roughness texture.
    /// Defaults to `0.0`.
    pub fn set_metallic_factor(&mut self, factor: f32) {
        self.uniform.metallic_factor = factor;
    }

    /// Returns the metalness factor, from 0 to 1.
    pub fn metallic_factor(&self) -> f32 {
        self.uniform.metallic_factor
    }

    /// Multiplied with the green channel of the metallic-roughness texture.
    /// Defaults to `0.5`.
    pub fn set_roughness_factor(&mut self, factor: f32) {
        self.uniform.roughness_factor = factor;
    }

    /// Returns the roughness factor, from 0 to 1.
    pub fn roughness_factor(&self) -> f32 {
        self.uniform.roughness_factor
    }

    /// Multiplied with the emissive texture (or used directly when no texture
    /// is set).  Linear RGB; defaults to black (no emission).
    pub fn set_emissive_factor(&mut self, factor: Vec3) {
        self.uniform.emissive_factor = factor.to_array();
    }

    /// Returns the linear RGB emissive factor.
    pub fn emissive_factor(&self) -> Vec3 {
        Vec3::from_array(self.uniform.emissive_factor)
    }

    /// Blends the occlusion texture's effect from none (`0.0`) to full
    /// (`1.0`, the default).
    pub fn set_occlusion_strength(&mut self, strength: f32) {
        self.uniform.occlusion_strength = strength;
    }

    /// Returns how strongly the occlusion texture darkens, from 0 to 1.
    pub fn occlusion_strength(&self) -> f32 {
        self.uniform.occlusion_strength
    }

    /// Sets how the base color's alpha is treated. Defaults to [`AlphaMode::Opaque`].
    pub fn set_alpha_mode(&mut self, mode: AlphaMode) {
        self.uniform
            .flags
            .remove(MaterialFlags::ALPHA_CUTOUT | MaterialFlags::ALPHA_BLEND);
        match mode {
            AlphaMode::Opaque => {}
            AlphaMode::Mask { cutoff } => {
                self.uniform.alpha_cutoff = cutoff;
                self.uniform.flags |= MaterialFlags::ALPHA_CUTOUT;
            }
            AlphaMode::Blend => self.uniform.flags |= MaterialFlags::ALPHA_BLEND,
        }
    }

    /// Returns the material with its alpha mode set.
    pub fn with_alpha_mode(mut self, mode: AlphaMode) -> Self {
        self.set_alpha_mode(mode);
        self
    }

    /// Returns how the base colour's alpha is treated.
    pub fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::from(&self.uniform)
    }

    /// Sets which side of the surface is neither drawn nor casts a shadow. Defaults to
    /// `Some(Face::Back)`, which draws only the side whose triangles wind counter-clockwise.
    ///
    /// `None` draws both sides, for thin sheets such as leaves, cloth and paper; set
    /// [`Self::set_double_sided`] with it to light the back too. A closed mesh does not need it
    /// and is cheaper without.
    pub fn set_cull_mode(&mut self, cull_mode: Option<wgpu::Face>) {
        let flags = &mut self.uniform.flags;
        flags.set(MaterialFlags::CULL_NONE, cull_mode.is_none());
        flags.set(
            MaterialFlags::CULL_FRONT,
            cull_mode == Some(wgpu::Face::Front),
        );
    }

    /// Returns the material with its cull mode set; see [`Self::set_cull_mode`].
    pub fn with_cull_mode(mut self, cull_mode: Option<wgpu::Face>) -> Self {
        self.set_cull_mode(cull_mode);
        self
    }

    /// Returns which side of the surface is culled, if any.
    pub fn cull_mode(&self) -> Option<wgpu::Face> {
        if self.uniform.flags.contains(MaterialFlags::CULL_NONE) {
            None
        } else if self.uniform.flags.contains(MaterialFlags::CULL_FRONT) {
            Some(wgpu::Face::Front)
        } else {
            Some(wgpu::Face::Back)
        }
    }

    /// Sets whether the back of the surface is lit with its normal turned around. Defaults to
    /// `false`, which lights it as the front.
    ///
    /// This does not change what is culled: a back shows only when [`Self::set_cull_mode`] lets
    /// it.
    pub fn set_double_sided(&mut self, double_sided: bool) {
        self.uniform
            .flags
            .set(MaterialFlags::DOUBLE_SIDED, double_sided);
    }

    /// Returns the material lit from both sides or not; see [`Self::set_double_sided`].
    pub fn with_double_sided(mut self, double_sided: bool) -> Self {
        self.set_double_sided(double_sided);
        self
    }

    /// Returns whether the back of the surface is lit with its normal turned around.
    pub fn double_sided(&self) -> bool {
        self.uniform.flags.contains(MaterialFlags::DOUBLE_SIDED)
    }

    /// Scale UV coordinates for all texture samples.  Defaults to `[1.0, 1.0]`
    /// (no scaling).  Values greater than 1 tile the texture more densely.
    pub fn set_uv_scale(&mut self, scale: [f32; 2]) {
        self.uniform.uv_scale = scale;
    }

    /// Returns the material with its UV scale set; see [`Self::set_uv_scale`].
    pub fn with_uv_scale(mut self, scale: [f32; 2]) -> Self {
        self.set_uv_scale(scale);
        self
    }

    /// Returns the scale applied to UV coordinates.
    pub fn uv_scale(&self) -> [f32; 2] {
        self.uniform.uv_scale
    }
}

impl Asset for StandardMaterial {
    fn name() -> &'static str {
        "StandardMaterial"
    }

    fn referenced_sub_assets(&self) -> Vec<AssetId> {
        [
            &self.base_color_texture,
            &self.normal_texture,
            &self.metallic_roughness_texture,
            &self.emissive_texture,
            &self.occlusion_texture,
        ]
        .into_iter()
        .filter_map(|field| field.as_ref().map(|handle| handle.id()))
        .collect()
    }
}

impl StandardMaterial {
    /// Upgrades every `Weak` texture handle to a live `Strong` one via the
    /// given `AssetServer`. Defined in this module so it can reach the private
    /// texture fields directly.
    pub(crate) fn resolve_asset_handles(&mut self, asset_server: &AssetServer) {
        for handle in [
            &mut self.base_color_texture,
            &mut self.normal_texture,
            &mut self.metallic_roughness_texture,
            &mut self.emissive_texture,
            &mut self.occlusion_texture,
        ]
        .into_iter()
        .flatten()
        {
            *handle = asset_server.load(handle.id());
        }
    }
}

impl LoadableAsset for StandardMaterial {
    fn on_load(&mut self, context: &AssetLoadContext) -> anyhow::Result<()> {
        self.resolve_asset_handles(context.asset_server());
        Ok(())
    }
}

/// The bits of [`StandardMaterial`]'s uniform that say which textures it has, how it treats
/// alpha, and which sides it draws and lights. The culling goes into the pipeline, not the shader.
#[repr(transparent)]
#[derive(Copy, Clone, Debug, Pod, Zeroable, serde::Serialize, serde::Deserialize)]
pub struct MaterialFlags(u32);

bitflags! {
    impl MaterialFlags: u32 {
        /// A base colour texture is bound.
        const HAS_BASE_COLOR_TEXTURE = 1 << 0;
        /// A normal map is bound.
        const HAS_NORMAL_TEXTURE = 1 << 1;
        /// A metallic-roughness texture is bound.
        const HAS_METALLIC_ROUGHNESS_TEXTURE = 1 << 2;
        /// An emissive texture is bound.
        const HAS_EMISSIVE_TEXTURE = 1 << 3;
        /// An occlusion texture is bound.
        const HAS_OCCLUSION_TEXTURE = 1 << 4;
        /// The alpha mode is [`AlphaMode::Mask`].
        const ALPHA_CUTOUT = 1 << 5;
        /// The alpha mode is [`AlphaMode::Blend`].
        const ALPHA_BLEND = 1 << 6;
        /// The back is lit with the normal turned around.
        const DOUBLE_SIDED = 1 << 7;
        /// Neither side is culled.
        const CULL_NONE = 1 << 8;
        /// The front is culled. Without this and [`Self::CULL_NONE`], the back is.
        const CULL_FRONT = 1 << 9;
    }
}

/// GPU-side material parameters.  The field order and padding must match the
/// `MaterialUniform` struct in `shaders/shader.wgsl`.
///
/// Layout (64 bytes, 16-byte aligned):
/// ```text
///  0..16  base_color_factor  vec4<f32>
/// 16..28  emissive_factor    vec3<f32>
/// 28..32  metallic_factor    f32
/// 32..36  roughness_factor   f32
/// 36..40  occlusion_strength f32
/// 40..44  flags              u32
/// 44..48  alpha_cutoff       f32
/// 48..56  uv_scale           vec2<f32>
/// 56..64  _padding           vec2<u32>
/// ```
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, concerto_asset_format::Tagged)]
pub(crate) struct MaterialUniform {
    base_color_factor: LinearRgba,
    emissive_factor: [f32; 3],
    metallic_factor: f32,
    roughness_factor: f32,
    occlusion_strength: f32,
    flags: MaterialFlags,
    alpha_cutoff: f32,
    uv_scale: [f32; 2],
    #[tagged(skip)]
    _padding: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<MaterialUniform>() == 64);

impl From<&MaterialUniform> for AlphaMode {
    fn from(uniform: &MaterialUniform) -> Self {
        if uniform.flags.contains(MaterialFlags::ALPHA_BLEND) {
            AlphaMode::Blend
        } else if uniform.flags.contains(MaterialFlags::ALPHA_CUTOUT) {
            AlphaMode::Mask {
                cutoff: uniform.alpha_cutoff,
            }
        } else {
            AlphaMode::Opaque
        }
    }
}

impl Default for MaterialUniform {
    fn default() -> Self {
        Self {
            base_color_factor: LinearRgba::WHITE,
            emissive_factor: [0.0; 3],
            metallic_factor: 0.0,
            roughness_factor: 0.5,
            occlusion_strength: 1.0,
            flags: MaterialFlags::empty(),
            alpha_cutoff: 0.5,
            uv_scale: [1.0, 1.0],
            _padding: [0; 2],
        }
    }
}

/// High-level material trait.
///
/// Every renderable material type implements `Material`.  The trait extends
/// [`AsBindGroup`] with a set of optional *engine bind-group* flags that tell
/// [`crate::material_plugin::MaterialPlugin`] which built-in uniform groups
/// (`@group(1)` camera, `@group(2)` lighting, `@group(3)` skeleton) to include
/// in the pipeline layout and bind before each draw call.
///
/// Shaders only need to declare the `@group(N)` bindings that their material
/// actually uses.  Any group not requested via these flags is absent from the
/// pipeline layout entirely, so the WGSL source never has to reference it.
///
/// # Default flag values
///
/// | Flag              | Default  | Standard material |
/// |-------------------|----------|--------------------|
/// | `needs_camera()`  | `true`   | `true`             |
/// | `needs_lighting()`| `false`  | `true`             |
/// | `needs_skeleton()`| `false`  | `true`             |
///
/// The built-in group indices follow this fixed assignment:
///
/// | Group       | Contents                                                         |
/// |-------------|------------------------------------------------------------------|
/// | `@group(0)` | always the material's own bind group                             |
/// | `@group(1)` | camera uniform (present when `needs_camera()` is `true`)         |
/// | `@group(2)` | lighting uniform *and* both shadow-map arrays (present when `needs_lighting()` is `true`) |
/// | `@group(3)` | skeleton/bone uniform (present when `needs_skeleton()` is `true`)|
///
/// Lighting and shadow sampling share one bind group rather than being split
/// across several — wgpu only guarantees 4 bind groups (`max_bind_groups`),
/// and splitting them would push a material needing lighting+skeleton+shadows
/// past that limit. A material that only wants the lights uniform (and
/// ignores the shadow bindings) can still enable `needs_lighting()` alone and
/// simply not declare the shadow bindings in its own WGSL.
///
/// The flags are *independent* — each can be toggled on or off without implying
/// the others.  However, skipping an intermediate group creates a gap in the
/// bind-group slot numbering, which is not supported by wgpu.  To avoid this,
/// only declare a higher-numbered group active if all lower-numbered engine
/// groups are also active (e.g. `needs_skeleton = true` implies
/// `needs_lighting = true` and `needs_camera = true`).
pub trait Material: AsBindGroup + LoadableAsset + Send + Sync + 'static {
    /// Whether this material's vertex shader reads the built-in camera uniform
    /// at `@group(1) @binding(0)`.
    ///
    /// Almost all 3-D materials need this for the view-projection matrix.
    /// Defaults to `true`.
    fn needs_camera() -> bool
    where
        Self: Sized,
    {
        true
    }

    /// Whether this material's shaders use the built-in lighting uniform and
    /// shadow-map arrays at `@group(2)`.
    ///
    /// Defaults to `false`.  Enable for Phong / PBR materials. A material can
    /// read just the lights uniform and ignore the shadow-map bindings if it
    /// doesn't want shadows — this flag controls the whole group's presence
    /// in the pipeline layout, not each binding independently.
    fn needs_lighting() -> bool
    where
        Self: Sized,
    {
        false
    }

    /// Whether this material's vertex shader reads the built-in skeleton
    /// (bone) uniform at `@group(3) @binding(0)`.
    ///
    /// Defaults to `false`.  Enable only for skinned-mesh materials.
    fn needs_skeleton() -> bool
    where
        Self: Sized,
    {
        false
    }

    /// The side of this asset's surface that is neither drawn nor casts a shadow.
    ///
    /// Defaults to `Some(wgpu::Face::Back)` (back-face culling, suitable for
    /// all standard outward-facing meshes).  Override with
    /// `Some(wgpu::Face::Front)` for materials that must cull front faces
    /// (e.g. skybox cube interiors), or `None` to draw both sides. The
    /// material's own fragment shader has to light the back.
    fn cull_mode(&self) -> Option<wgpu::Face> {
        Some(wgpu::Face::Back)
    }

    /// The vertex buffer layouts used by this material's render pipeline.
    ///
    /// Defaults to the standard mesh layout (`Vertex` + `GlobalTransformRaw`
    /// instance data).  Override for materials that use a different vertex
    /// format – for example, the skybox uses `SkyboxVertex` and the UI uses
    /// `UIVertex`.
    fn vertex_layouts() -> Vec<wgpu::VertexBufferLayout<'static>>
    where
        Self: Sized,
    {
        use crate::assets::vertex::{Vertex, VertexBufferLayout};
        use concerto_foundation::transform::GlobalTransformRaw;
        vec![Vertex::describe(), GlobalTransformRaw::describe()]
    }

    /// The depth/stencil state to use when rendering this material.
    ///
    /// Defaults to depth testing and writing with `Depth32Float`.  Override
    /// with `None` for materials that must not interact with the depth buffer
    /// (e.g. skybox and UI render passes).
    fn depth_stencil() -> Option<wgpu::DepthStencilState>
    where
        Self: Sized,
    {
        Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        })
    }

    /// The primitive topology of the material's meshes; defaults to triangle lists.
    fn topology() -> wgpu::PrimitiveTopology
    where
        Self: Sized,
    {
        wgpu::PrimitiveTopology::TriangleList
    }

    /// The blend state of the material's opaque and masked pipelines; defaults to replacing what
    /// is behind.
    fn blend_state() -> Option<wgpu::BlendState>
    where
        Self: Sized,
    {
        Some(wgpu::BlendState::REPLACE)
    }

    /// The fragment shader that discards what an [`AlphaMode::Mask`] asset cuts away, for shadow maps and depth prepasses.
    ///
    /// Defaults to `None`, which draws the whole mesh there.
    fn cutout_shader() -> Option<ShaderRef>
    where
        Self: Sized,
    {
        None
    }

    /// Whether the fragment shader, compiled with `ALPHA_TO_COVERAGE` defined, returns in its alpha how much of the pixel an [`AlphaMode::Mask`] asset covers.
    ///
    /// A multisampled camera then smooths the cutout's edge. Defaults to
    /// `false`, where the shader discards.
    fn alpha_to_coverage() -> bool
    where
        Self: Sized,
    {
        false
    }

    /// How this asset's alpha is treated. `Blend` draws it in the transparent pass. Defaults to `Opaque`.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Opaque
    }

    /// Adds shader defs on top of the platform defs. Defaults to none.
    fn shader_defs(defs: &mut ShaderDefs)
    where
        Self: Sized,
    {
        let _ = defs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use concerto_ecs::world::World;
    use concerto_foundation::assets::{
        asset_server::handle_asset_load_events, asset_store::AssetStore,
    };

    #[test]
    fn a_material_added_with_added_textures_keeps_them_and_requests_no_load() {
        let mut server = AssetServer::new();
        let textures = AssetStore::<Texture>::new();
        let materials = AssetStore::<StandardMaterial>::new();
        server.register_asset(&textures);
        server.register_asset(&materials);
        let mut world = World::new();
        world.insert_resource(textures);
        world.insert_resource(materials);
        world.insert_resource(server.clone());

        let base_color = server.add(Texture::render_target(1, 1));
        let normal = server.add(Texture::render_target(1, 1));
        let (base_color_id, normal_id) = (base_color.id(), normal.id());
        let material = server.add(StandardMaterial::new(Some(base_color), Some(normal)));
        server.cancel_pending();
        handle_asset_load_events(&mut world);

        assert!(!server.is_loading());
        let materials = world
            .get_resource::<AssetStore<StandardMaterial>>()
            .unwrap();
        let material = materials.get(&material).expect("material loaded");
        assert_eq!(
            material.base_color_texture().map(|handle| handle.id()),
            Some(base_color_id)
        );
        assert_eq!(
            material.normal_texture().map(|handle| handle.id()),
            Some(normal_id)
        );
        let textures = world.get_resource::<AssetStore<Texture>>().unwrap();
        assert!(textures.get(&AssetHandle::weak(base_color_id)).is_some());
        assert!(textures.get(&AssetHandle::weak(normal_id)).is_some());
    }
}
