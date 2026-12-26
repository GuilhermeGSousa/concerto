const MAX_LIGHT_COUNT: i32 = 128;
const MAX_BONE_COUNT: i32 = 128;
const MAX_SHADOW_CASTERS: i32 = 128;

const HAS_BASE_COLOR_TEXTURE = 1u << 0u;
const HAS_NORMAL_TEXTURE = 1u << 1u;
const HAS_METALLIC_ROUGHNESS_TEXTURE = 1u << 2u;
const HAS_EMISSIVE_TEXTURE = 1u << 3u;
const HAS_OCCLUSION_TEXTURE = 1u << 4u;
const ALPHA_CUTOUT = 1u << 5u;

const POINT_LIGHT = 0u;
const SPOT_LIGHT = 1u;
const DIRECTIONAL_LIGHT = 2u;

const POINT_SHADOW_NEAR = 0.1;

const PI = 3.14159265359;
// Roughness below this produces a near-singular specular lobe.
const MIN_ROUGHNESS = 0.045;
const SKY_RADIANCE_MAX_LEVEL = 6.0;

struct MaterialUniform {
    base_color_factor: vec4<f32>,
    emissive_factor: vec3<f32>,
    metallic_factor: f32,
    roughness_factor: f32,
    occlusion_strength: f32,
    flags: u32,
    alpha_cutoff: f32,
    uv_scale: vec2<f32>,
    _padding: vec2<u32>,
}

struct Light {
    position: vec3<f32>,
    intensity: f32,
    color: vec4<f32>,
    direction: vec3<f32>,
    light_type: u32,
    cos_cone_angle: f32,
    shadow_layer: i32,
    range: f32,
    shadow_far: f32,
    shadow_cascades: u32,
};

struct Lights {
    lights: array<Light, MAX_LIGHT_COUNT>,
    light_count: i32,
};

struct Skeleton {
    bones: array<mat4x4<f32>, MAX_BONE_COUNT>,
};

// Spot/directional shadow view-proj matrices, indexed by `Light::shadow_layer`.
// Point lights aren't covered here (see `shadow_visibility`) — their
// `shadow_layer` indexes a different pool that this array doesn't track.
struct ShadowViewProjs {
    matrices: array<mat4x4<f32>, MAX_SHADOW_CASTERS>,
};

struct CameraUniform {
    view_pos: vec3<f32>,
    view_proj: mat4x4<f32>,
    fog_color: vec4<f32>,
    fog_params: vec4<f32>,
    ambient: vec4<f32>,
    inverse_view_proj: mat4x4<f32>,
    sky_irradiance: array<vec4<f32>, 9>,
    night_color: vec4<f32>,
    night_ambient: vec4<f32>,
    sky_lit: u32,
    exposure: f32,
    tonemapping: u32,
    shadow_view: u32,
    unlit: u32,
};

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) tex_coords: vec2<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) bitangent: vec3<f32>,
    @location(5) bone_indices: vec4<u32>,
    @location(6) bone_weights: vec4<f32>,
};

struct TransformInput {
    // Full transform
    @location(7) model_matrix_0: vec4<f32>,
    @location(8) model_matrix_1: vec4<f32>,
    @location(9) model_matrix_2: vec4<f32>,
    @location(10) model_matrix_3: vec4<f32>,
};

#ifdef PALETTE_SKINNED
struct PaletteInput {
    @location(7) palette: u32,
};
#endif

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(perspective) world_position: vec3<f32>,
    @location(1) @interpolate(perspective) world_normal: vec3<f32>,
    @location(2) @interpolate(perspective) world_tangent: vec3<f32>,
    @location(3) @interpolate(perspective) world_bitangent: vec3<f32>,
    @location(4) tex_coords: vec2<f32>,
}

@vertex
fn vs_main(
    model: VertexInput,
#ifdef PALETTE_SKINNED
    instance: PaletteInput,
#else
    instance: TransformInput,
#endif
) -> VertexOutput {
    var out: VertexOutput;
    out.tex_coords = model.tex_coords;

    let total_weight = model.bone_weights.x + model.bone_weights.y + model.bone_weights.z + model.bone_weights.w;
#ifdef PALETTE_SKINNED
    var pose_transform = palette[instance.palette];
    if total_weight > 0 {
        pose_transform = mat4x4<f32>();
        for (var i: i32 = 0; i < 4; i = i + 1) {
            if model.bone_weights[i] > 0 {
                pose_transform += palette[instance.palette + model.bone_indices[i]] * model.bone_weights[i];
            }
        }
    }
    let world_position = pose_transform * vec4<f32>(model.position, 1.0);
    let normal_matrix = mat3x3<f32>(
        normalize(pose_transform[0].xyz),
        normalize(pose_transform[1].xyz),
        normalize(pose_transform[2].xyz),
    );
#else
    let model_matrix = mat4x4<f32>(
        instance.model_matrix_0,
        instance.model_matrix_1,
        instance.model_matrix_2,
        instance.model_matrix_3,
    );

    var world_position = model_matrix * vec4<f32>(model.position, 1.0);

    // Normalizing each column strips non-uniform scale, leaving the pure rotation.
    // A pure rotation matrix is its own inverse-transpose, making this correct for normals.
    var normal_matrix = mat3x3<f32>(
        normalize(instance.model_matrix_0.xyz),
        normalize(instance.model_matrix_1.xyz),
        normalize(instance.model_matrix_2.xyz),
    );

    if total_weight > 0 {
        var pose_transform = mat4x4<f32>();
        for (var i: i32 = 0; i < 4; i = i + 1) {
            pose_transform += bones.bones[model.bone_indices[i]] * model.bone_weights[i];
        }
        world_position = pose_transform * world_position;

        // Skinned meshes carry their world transform in the bone palette, so
        // normals must be rotated by the same blended pose used for position
        // above. It applies after the instance matrix, which is identity for
        // them and places a mesh that is drawn with an identity palette.
        normal_matrix = mat3x3<f32>(
            normalize(pose_transform[0].xyz),
            normalize(pose_transform[1].xyz),
            normalize(pose_transform[2].xyz),
        ) * normal_matrix;
    }
#endif

    out.clip_position = camera.view_proj * world_position;
    out.world_position = world_position.xyz;

    let world_normal = normalize(normal_matrix * model.normal);
    out.world_normal = world_normal;

    // Meshes without tangent data leave model.tangent as the zero vector.
    // normalize(zero) is undefined in WGSL and produces NaN on many GPUs, which
    // then propagates through the TBN into mapped_normal → NdotL = 0 → no lighting.
    // When the tangent is degenerate, derive an orthonormal basis from the normal.
    if dot(model.tangent, model.tangent) > 1e-6 {
        out.world_tangent = normalize(normal_matrix * model.tangent);
        out.world_bitangent = normalize(normal_matrix * model.bitangent);
    } else {
        let up = vec3<f32>(0.0, 1.0, 0.0);
        let right = vec3<f32>(1.0, 0.0, 0.0);
        let n = model.normal;
        // select(f, t, cond) returns `t` when `cond` is true. `n` near `up` is
        // exactly when cross(up, n) degenerates to zero, so that branch must
        // use `right` instead — a plain "up-facing ground plane" normal hits
        // this every time.
        let t = select(normalize(cross(right, n)), normalize(cross(up, n)), abs(dot(n, up)) < 0.999);
        out.world_tangent = normalize(normal_matrix * t);
        // normal_matrix is a pure rotation; M*(a×b) = (M*a)×(M*b) for orthogonal M.
        out.world_bitangent = normalize(cross(world_normal, out.world_tangent));
    }
    return out;
}

// Fragment shader
@group(0) @binding(0)
var t_base_color: texture_2d<f32>;
@group(0) @binding(1)
var s_base_color: sampler;
@group(0) @binding(2)
var t_normal: texture_2d<f32>;
@group(0) @binding(3)
var s_normal: sampler;
@group(0) @binding(4)
var t_metallic_roughness: texture_2d<f32>;
@group(0) @binding(5)
var s_metallic_roughness: sampler;
@group(0) @binding(6)
var t_emissive: texture_2d<f32>;
@group(0) @binding(7)
var s_emissive: sampler;
@group(0) @binding(8)
var t_occlusion: texture_2d<f32>;
@group(0) @binding(9)
var s_occlusion: sampler;
@group(0) @binding(10)
var<uniform> material: MaterialUniform;

@group(1) @binding(0)
var<uniform> camera: CameraUniform;

@group(1) @binding(1)
var t_sky_radiance: texture_2d<f32>;

@group(1) @binding(2)
var s_sky_radiance: sampler;

@group(1) @binding(3)
var t_ambient_occlusion: texture_2d<f32>;

@group(2) @binding(0)
var<uniform> lights: Lights;

@group(2) @binding(1)
var t_shadow_spot_directional: texture_depth_2d_array;

@group(2) @binding(2)
var sampler_shadow_spot_directional: sampler_comparison;

#ifdef NO_CUBE_ARRAY_TEXTURES_SUPPORT
@group(2) @binding(3)
var t_shadow_point: texture_depth_cube;
#else
@group(2) @binding(3)
var t_shadow_point: texture_depth_cube_array;
#endif

@group(2) @binding(4)
var sampler_shadow_point: sampler_comparison;

@group(2) @binding(5)
var<uniform> shadow_view_projs: ShadowViewProjs;

#ifdef PALETTE_SKINNED
@group(3) @binding(0)
var<storage, read> palette: array<mat4x4<f32>>;
#else
@group(3) @binding(0)
var<uniform> bones: Skeleton;
#endif

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return pbr_fs(in);
}

fn pbr_fs(in: VertexOutput) -> vec4<f32> {
    let base_color = sample_base_color(in.tex_coords) * material.base_color_factor;

#ifdef ALPHA_TO_COVERAGE
    var coverage = base_color.a;
    if (material.flags & ALPHA_CUTOUT) != 0u {
        let edge = max(fwidth(base_color.a), 0.0001);
        coverage = clamp((base_color.a - material.alpha_cutoff) / edge + 0.5, 0.0, 1.0);
    }
#else
    let coverage = base_color.a;
    // Alpha cutout: discard transparent fragments for mask-mode materials.
    if (material.flags & ALPHA_CUTOUT) != 0u && base_color.a < material.alpha_cutoff {
        discard;
    }
#endif

    let metallic_roughness = sample_metallic_roughness(in.tex_coords);
    let metallic = metallic_roughness.b * material.metallic_factor;
    let roughness = clamp(metallic_roughness.g * material.roughness_factor, MIN_ROUGHNESS, 1.0);
    let occlusion = mix(1.0, sample_occlusion(in.tex_coords).r, material.occlusion_strength);
    let emissive = sample_emissive(in.tex_coords).rgb * material.emissive_factor;
    if camera.unlit != 0u {
        return vec4<f32>(base_color.rgb + emissive, coverage);
    }

    // Normal mapping calculations
    let object_normal = sample_normal(in.tex_coords);
    let normal_xy = object_normal.xy * 2.0 - 1.0;
    let normal_z = sqrt(max(0.0, 1.0 - dot(normal_xy, normal_xy)));
    let TBN = mat3x3<f32>(in.world_tangent, in.world_bitangent, in.world_normal);
    let mapped_normal = normalize(TBN * vec3<f32>(normal_xy, normal_z));

    let view_dir = normalize(camera.view_pos - in.world_position);
    let NdotV = max(dot(mapped_normal, view_dir), 1e-4);

    // Dielectrics reflect ~4% at normal incidence; metals reflect base color.
    let f0 = mix(vec3<f32>(0.04), base_color.rgb, metallic);
    let diffuse_color = base_color.rgb * (1.0 - metallic);

    var total_light = vec3<f32>(0.0);

    for (var i: i32 = 0; i < min(lights.light_count, MAX_LIGHT_COUNT); i = i + 1) {

        let light = lights.lights[i];

        let light_delta = light.position.xyz - in.world_position;

        var light_dir = -light.direction;

        let light_type = light.light_type;

        if light_type != DIRECTIONAL_LIGHT {
            light_dir = normalize(light_delta);
        }

        // Mirrored on the CPU by `Light::attenuation_at`.
        var attenuation = 1.0;
        if light_type != DIRECTIONAL_LIGHT {
            let light_distance_sq = dot(light_delta, light_delta);
            attenuation = 1.0 / max(light_distance_sq, 1e-4);
            if light.range > 0.0 {
                let ratio = light_distance_sq / (light.range * light.range);
                let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
                attenuation *= window * window;
            }
        }
        if light_type == SPOT_LIGHT {
            let cone_dir = normalize(light.direction.xyz);
            let angle_cos = dot(light_dir, -cone_dir);
            let cone_edge_softness = mix(light.cos_cone_angle, 1.0, 0.2);
            attenuation *= smoothstep(light.cos_cone_angle, cone_edge_softness, angle_cos);
        }

        let geometric_normal = normalize(in.world_normal);
        var reach = 10.0;
        if light_type != DIRECTIONAL_LIGHT {
            reach = length(light_delta);
        }
        let grazing = 1.5 - clamp(dot(geometric_normal, light_dir), 0.0, 1.0);
        let offset = geometric_normal * (0.01 + 0.004 * reach) * grazing;
        var shadow = 1.0;
        if light_type == POINT_LIGHT {
            shadow = point_shadow_visibility(light, in.world_position + offset);
        } else if light_type == DIRECTIONAL_LIGHT {
            shadow = cascaded_shadow_visibility(light, in.world_position, geometric_normal * grazing);
        } else {
            shadow = shadow_visibility(light.shadow_layer, in.world_position + offset);
        }

        let radiance = light.color.rgb * light.intensity * attenuation * shadow;

        let NdotL = max(dot(mapped_normal, light_dir), 0.0);
        let halfway_dir = normalize(light_dir + view_dir);
        let NdotH = max(dot(mapped_normal, halfway_dir), 0.0);
        let HdotV = max(dot(halfway_dir, view_dir), 0.0);

        // Cook-Torrance specular BRDF
        let D = distribution_ggx(NdotH, roughness);
        let G = geometry_smith(NdotV, NdotL, roughness);
        let F = fresnel_schlick(HdotV, f0);
        let specular = (D * G * F) / max(4.0 * NdotV * NdotL, 1e-4);

        // Energy not reflected as specular diffuses (none for metals)
        let kd = (vec3<f32>(1.0) - F) * (1.0 - metallic);

        total_light += (kd * diffuse_color / PI + specular) * radiance * NdotL;
    }

    var ambient_light = camera.ambient.rgb;
    if camera.sky_lit != 0u {
        ambient_light = sky_irradiance(mapped_normal) / PI + camera.night_ambient.rgb;
    }
    let reflected = specular_environment(reflect(-view_dir, mapped_normal), roughness)
        * environment_brdf(f0, roughness, NdotV);
    let ambient = (ambient_light * diffuse_color + reflected)
        * occlusion * screen_occlusion(in.clip_position.xy);
    var color = ambient + total_light + emissive;

    if camera.fog_color.a > 0.0 {
        let fog_distance = max(length(camera.view_pos - in.world_position) - camera.fog_params.y, 0.0);
        let fog_depth = fog_distance * camera.fog_params.x;
        let fog_amount = 1.0 - exp(-(fog_depth * fog_depth));
        var fog_color = camera.fog_color.rgb;
        if camera.sky_lit != 0u {
            fog_color = sky_fog_color(in.world_position - camera.view_pos);
        }
        color = mix(color, fog_color, fog_amount);
    }

    return vec4<f32>(color, coverage);
}

// Visibility factor (0 = fully shadowed, 1 = fully lit) for a spot/directional
// caster. `shadow_layer < 0` means the light doesn't cast shadows at all.
fn shadow_visibility(shadow_layer: i32, world_position: vec3<f32>) -> f32 {
    if shadow_layer < 0 {
        return 1.0;
    }

    let light_clip = shadow_view_projs.matrices[shadow_layer] * vec4<f32>(world_position, 1.0);
    if light_clip.w <= 0.0 {
        return 1.0;
    }

    let light_ndc = light_clip.xyz / light_clip.w;

    // wgpu's NDC depth range is already [0, 1] (see the `_rh` — not `_rh_gl`
    // — projections in shadows.rs), so only x/y need remapping from clip
    // space [-1, 1] to texture space [0, 1]; y is flipped since NDC +y is up
    // but texture +v is down.
    let shadow_uv = light_ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);

    let outside = shadow_uv.x < 0.0 || shadow_uv.x > 1.0
        || shadow_uv.y < 0.0 || shadow_uv.y > 1.0
        || light_ndc.z > 1.0;
    if outside {
        return 1.0; // Outside the light's shadow frustum: treat as unshadowed.
    }

    return shadow_map_visibility(shadow_layer, shadow_uv, light_ndc.z);
}

fn shadow_map_visibility(shadow_layer: i32, shadow_uv: vec2<f32>, depth: f32) -> f32 {
    let texel = 1.0 / vec2<f32>(textureDimensions(t_shadow_spot_directional));
    var lit = 0.0;
    for (var y: i32 = -1; y <= 1; y = y + 1) {
        for (var x: i32 = -1; x <= 1; x = x + 1) {
            lit += textureSampleCompareLevel(
                t_shadow_spot_directional,
                sampler_shadow_spot_directional,
                shadow_uv + vec2<f32>(f32(x), f32(y)) * texel,
                shadow_layer,
                depth,
            );
        }
    }
    return lit / 9.0;
}

const CASCADE_BLEND_START: f32 = 0.8;
const CASCADE_NORMAL_OFFSET_TEXELS: f32 = 1.5;

fn cascaded_shadow_visibility(light: Light, world_position: vec3<f32>, normal: vec3<f32>) -> f32 {
    if light.shadow_layer < 0 || light.shadow_cascades == 0u {
        return 1.0;
    }

    let count = i32(light.shadow_cascades);
    let first = light.shadow_layer + i32(camera.shadow_view) * count;
    let map_size = f32(textureDimensions(t_shadow_spot_directional).x);
    var visibility = 0.0;
    var remaining = 1.0;
    var last = 1.0;
    var last_cascade = count;
    for (var cascade: i32 = 0; cascade < count; cascade = cascade + 1) {
        let layer = first + cascade;
        let clip_from_world = shadow_view_projs.matrices[layer];
        let texel = 2.0 / (length(clip_from_world[0].xyz) * map_size);
        let position = world_position + normal * texel * CASCADE_NORMAL_OFFSET_TEXELS;
        let ndc = (clip_from_world * vec4<f32>(position, 1.0)).xyz;
        let edge = max(abs(ndc.x), abs(ndc.y));
        if edge >= 1.0 || ndc.z < 0.0 || ndc.z > 1.0 {
            continue;
        }
        let shadow_uv = ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
        let weight = 1.0 - smoothstep(CASCADE_BLEND_START, 1.0, edge);
        last = shadow_map_visibility(layer, shadow_uv, ndc.z);
        last_cascade = cascade;
        visibility += remaining * weight * last;
        remaining *= 1.0 - weight;
        if remaining <= 0.001 {
            break;
        }
    }
    if last_cascade >= count - 1 {
        last = 1.0;
    }
    return visibility + remaining * last;
}

fn point_shadow_visibility(light: Light, world_position: vec3<f32>) -> f32 {
    if light.shadow_layer < 0 {
        return 1.0;
    }

    let from_light = world_position - light.position;
    let extent = abs(from_light);
    let distance = max(extent.x, max(extent.y, extent.z));
    if distance >= light.shadow_far || distance <= POINT_SHADOW_NEAR {
        return 1.0;
    }

    let far = light.shadow_far;
    let depth = far * (distance - POINT_SHADOW_NEAR) / ((far - POINT_SHADOW_NEAR) * distance);
    let direction = from_light * vec3<f32>(1.0, 1.0, -1.0) / distance;
    let reference = select(
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(1.0, 0.0, 0.0),
        abs(direction.y) > abs(direction.x),
    );
    let tangent = normalize(cross(direction, reference));
    let bitangent = normalize(cross(direction, tangent));
    let texel = 2.0 * length(direction) / f32(textureDimensions(t_shadow_point).x);
    var lit = 0.0;
    for (var y: i32 = -1; y <= 1; y = y + 1) {
        for (var x: i32 = -1; x <= 1; x = x + 1) {
            let tap = direction + (tangent * f32(x) + bitangent * f32(y)) * texel;
            lit += sample_point_shadow(tap, light.shadow_layer, depth);
        }
    }
    return lit / 9.0;
}

fn sample_point_shadow(direction: vec3<f32>, shadow_layer: i32, depth: f32) -> f32 {
#ifdef NO_CUBE_ARRAY_TEXTURES_SUPPORT
    return textureSampleCompareLevel(t_shadow_point, sampler_shadow_point, direction, depth);
#else
    return textureSampleCompareLevel(
        t_shadow_point,
        sampler_shadow_point,
        direction,
        shadow_layer,
        depth,
    );
#endif
}

fn screen_occlusion(position: vec2<f32>) -> f32 {
    let last = vec2<i32>(textureDimensions(t_ambient_occlusion)) - vec2<i32>(1);
    return textureLoad(t_ambient_occlusion, min(vec2<i32>(position), last), 0).r;
}

fn sky_irradiance(normal: vec3<f32>) -> vec3<f32> {
    let x = normal.x;
    let y = normal.y;
    let z = normal.z;
    let sh = camera.sky_irradiance;
    let irradiance = sh[0].rgb * 0.2820948
        + sh[1].rgb * (0.4886025 * y)
        + sh[2].rgb * (0.4886025 * z)
        + sh[3].rgb * (0.4886025 * x)
        + sh[4].rgb * (1.0925484 * x * y)
        + sh[5].rgb * (1.0925484 * y * z)
        + sh[6].rgb * (0.3153916 * (3.0 * z * z - 1.0))
        + sh[7].rgb * (1.0925484 * x * z)
        + sh[8].rgb * (0.5462742 * (x * x - y * y));
    return max(irradiance, vec3<f32>(0.0));
}

#ifdef SKY_RADIANCE_SQRT
const SKY_RADIANCE_SCALE: f32 = f32(#{SKY_RADIANCE_SQRT});
#endif

fn sky_radiance_uv(direction: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(
        atan2(direction.x, -direction.z) / (2.0 * PI) + 0.5,
        0.5 - asin(clamp(direction.y, -1.0, 1.0)) / PI,
    );
}

fn sky_radiance(direction: vec3<f32>) -> vec3<f32> {
    return sky_radiance_level(direction, 0.0);
}

fn sky_radiance_level(direction: vec3<f32>, level: f32) -> vec3<f32> {
    let texel = textureSampleLevel(t_sky_radiance, s_sky_radiance, sky_radiance_uv(direction), level).rgb;
#ifdef SKY_RADIANCE_SQRT
    return texel * texel * SKY_RADIANCE_SCALE;
#else
    return texel;
#endif
}

fn specular_environment(direction: vec3<f32>, roughness: f32) -> vec3<f32> {
    if camera.sky_lit == 0u {
        return camera.ambient.rgb;
    }
    let mirrored = sky_radiance_level(direction, roughness * SKY_RADIANCE_MAX_LEVEL)
        + camera.night_color.rgb;
    let scattered = sky_irradiance(direction) / PI + camera.night_ambient.rgb;
    return mix(mirrored, scattered, roughness * roughness);
}

fn environment_brdf(f0: vec3<f32>, roughness: f32, NdotV: f32) -> vec3<f32> {
    let r = roughness * vec4<f32>(-1.0, -0.0275, -0.572, 0.022) + vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * NdotV)) * r.x + r.y;
    let scale_bias = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * scale_bias.x + vec3<f32>(scale_bias.y);
}

fn sky_fog_color(to_fragment: vec3<f32>) -> vec3<f32> {
    var level = vec3<f32>(to_fragment.x, max(to_fragment.y, 0.0), to_fragment.z);
    if length(level.xz) < 1e-6 {
        level = vec3<f32>(0.0, level.y, -1e-6);
    }
    let direction = normalize(level);
    return sky_radiance(direction) + camera.night_color.rgb;
}

// Trowbridge-Reitz GGX normal distribution
fn distribution_ggx(NdotH: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let f = NdotH * NdotH * (a2 - 1.0) + 1.0;
    return a2 / (PI * f * f);
}

// Smith geometry term with Schlick-GGX, k remapped for analytic lights
fn geometry_smith(NdotV: f32, NdotL: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    let ggx_v = NdotV / (NdotV * (1.0 - k) + k);
    let ggx_l = NdotL / (NdotL * (1.0 - k) + k);
    return ggx_v * ggx_l;
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
}

fn sample_base_color(tex_coords: vec2<f32>) -> vec4<f32> {
    let scaled = tex_coords * material.uv_scale;
    if (material.flags & HAS_BASE_COLOR_TEXTURE) != 0u {
        return textureSample(t_base_color, s_base_color, scaled);
    } else {
        return vec4<f32>(1.0);
    }
}

fn sample_normal(tex_coords: vec2<f32>) -> vec4<f32> {
    let scaled = tex_coords * material.uv_scale;
    if (material.flags & HAS_NORMAL_TEXTURE) != 0u {
        return textureSample(t_normal, s_normal, scaled);
    } else {
        return vec4<f32>(0.5, 0.5, 1.0, 1.0); // Default flat normal
    }
}

fn sample_metallic_roughness(tex_coords: vec2<f32>) -> vec4<f32> {
    let scaled = tex_coords * material.uv_scale;
    if (material.flags & HAS_METALLIC_ROUGHNESS_TEXTURE) != 0u {
        return textureSample(t_metallic_roughness, s_metallic_roughness, scaled);
    } else {
        return vec4<f32>(1.0); // Factors apply unmodified
    }
}

fn sample_emissive(tex_coords: vec2<f32>) -> vec4<f32> {
    let scaled = tex_coords * material.uv_scale;
    if (material.flags & HAS_EMISSIVE_TEXTURE) != 0u {
        return textureSample(t_emissive, s_emissive, scaled);
    } else {
        return vec4<f32>(1.0); // Factor applies unmodified
    }
}

fn sample_occlusion(tex_coords: vec2<f32>) -> vec4<f32> {
    let scaled = tex_coords * material.uv_scale;
    if (material.flags & HAS_OCCLUSION_TEXTURE) != 0u {
        return textureSample(t_occlusion, s_occlusion, scaled);
    } else {
        return vec4<f32>(1.0); // Unoccluded
    }
}
