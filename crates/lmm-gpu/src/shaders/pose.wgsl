const LN_2: f32 = 0.69314718056;
const DAMPING_EPSILON: f32 = 1.0e-5;
const MIN_HALFLIFE: f32 = 1.0e-5;
const SMALL_ANGLE: f32 = 1.0e-8;
const PARALLEL: f32 = 1.0e-6;
const IDENTITY: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);

struct BoneOffsets {
    position: vec4<f32>,
    velocity: vec4<f32>,
    rotation: vec4<f32>,
    angular_velocity: vec4<f32>,
}

struct Decayed {
    value: vec3<f32>,
    velocity: vec3<f32>,
}

@group(0) @binding(0)
var<uniform> model: Model;

@group(0) @binding(1)
var<storage, read> inputs: array<CharacterInput>;

@group(0) @binding(2)
var<storage, read> characters: array<Character>;

@group(0) @binding(3)
var<storage, read> decompressed: array<f32>;

@group(0) @binding(4)
var<storage, read_write> poses: array<BonePose>;

@group(0) @binding(5)
var<storage, read_write> offsets: array<BoneOffsets>;

fn read_vector(at: u32) -> vec3<f32> {
    return vec3<f32>(decompressed[at], decompressed[at + 1u], decompressed[at + 2u]);
}

fn quat_mul(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    );
}

fn quat_conjugate(q: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(-q.xyz, q.w);
}

fn quat_abs(q: vec4<f32>) -> vec4<f32> {
    if q.w < 0.0 {
        return -q;
    }
    return q;
}

fn quat_from_axes(x_axis: vec3<f32>, y_axis: vec3<f32>, z_axis: vec3<f32>) -> vec4<f32> {
    if z_axis.z <= 0.0 {
        let difference = y_axis.y - x_axis.x;
        let one_minus = 1.0 - z_axis.z;
        if difference <= 0.0 {
            let four_x = one_minus - difference;
            let inverse = 0.5 / sqrt(four_x);
            return vec4<f32>(
                four_x * inverse,
                (x_axis.y + y_axis.x) * inverse,
                (x_axis.z + z_axis.x) * inverse,
                (y_axis.z - z_axis.y) * inverse,
            );
        }
        let four_y = one_minus + difference;
        let inverse = 0.5 / sqrt(four_y);
        return vec4<f32>(
            (x_axis.y + y_axis.x) * inverse,
            four_y * inverse,
            (y_axis.z + z_axis.y) * inverse,
            (z_axis.x - x_axis.z) * inverse,
        );
    }
    let sum = y_axis.y + x_axis.x;
    let one_plus = 1.0 + z_axis.z;
    if sum <= 0.0 {
        let four_z = one_plus - sum;
        let inverse = 0.5 / sqrt(four_z);
        return vec4<f32>(
            (x_axis.z + z_axis.x) * inverse,
            (y_axis.z + z_axis.y) * inverse,
            four_z * inverse,
            (x_axis.y - y_axis.x) * inverse,
        );
    }
    let four_w = one_plus + sum;
    let inverse = 0.5 / sqrt(four_w);
    return vec4<f32>(
        (y_axis.z - z_axis.y) * inverse,
        (z_axis.x - x_axis.z) * inverse,
        (x_axis.y - y_axis.x) * inverse,
        four_w * inverse,
    );
}

fn has_direction(length: f32) -> bool {
    return length > 0.0 && (bitcast<u32>(length) & EXPONENT) != EXPONENT;
}

fn rotation_from_columns(first: vec3<f32>, second: vec3<f32>) -> vec4<f32> {
    let first_length = length(first);
    let second_length = length(second);
    if !has_direction(first_length) || !has_direction(second_length) {
        return IDENTITY;
    }
    let x_axis = first / first_length;
    let towards_y = second / second_length;
    let across = cross(x_axis, towards_y);
    let across_length = length(across);
    if !(across_length >= PARALLEL) {
        return IDENTITY;
    }
    let z_axis = across / across_length;
    return normalize(quat_from_axes(x_axis, cross(z_axis, x_axis), z_axis));
}

fn to_scaled_angle_axis(q: vec4<f32>) -> vec3<f32> {
    let sine = length(q.xyz);
    if sine < SMALL_ANGLE {
        return q.xyz * 2.0;
    }
    return 2.0 * atan2(sine, q.w) * q.xyz / sine;
}

fn from_scaled_angle_axis(v: vec3<f32>) -> vec4<f32> {
    let half = v / 2.0;
    let half_angle = length(half);
    if half_angle < SMALL_ANGLE {
        return normalize(vec4<f32>(half, 1.0));
    }
    return vec4<f32>(half * (sin(half_angle) / half_angle), cos(half_angle));
}

fn decay(value: vec3<f32>, velocity: vec3<f32>, halflife: f32, dt: f32) -> Decayed {
    let y = 4.0 * LN_2 / (halflife + DAMPING_EPSILON) / 2.0;
    let j1 = velocity + value * y;
    let fade = exp(-y * dt);
    return Decayed((value + j1 * dt) * fade, (velocity - j1 * (y * dt)) * fade);
}

@compute @workgroup_size(64, 1, 1)
fn pose(@builtin(global_invocation_id) id: vec3<u32>) {
    let bone = id.x;
    let slot = id.y;
    if bone >= model.bones {
        return;
    }
    let input = inputs[slot];
    if (input.flags & ACTIVE) == 0u {
        return;
    }
    let flags = characters[slot].flags;
    let bones = model.bones;
    let row = slot * model.scratch4 * 4u;
    let translation = read_vector(row + 3u * bone);
    let rotation = rotation_from_columns(
        read_vector(row + 3u * bones + 6u * bone),
        read_vector(row + 3u * bones + 6u * bone + 3u),
    );
    let linear = read_vector(row + 9u * bones + 3u * bone);
    let angular = read_vector(row + 12u * bones + 3u * bone);

    let at = slot * bones + bone;
    var shown = poses[at];
    var offset = offsets[at];
    if (flags & STARTED) == 0u {
        shown.translation = vec4<f32>(translation, 0.0);
        shown.rotation = rotation;
        shown.linear_velocity = vec4<f32>(linear, 0.0);
        shown.angular_velocity = vec4<f32>(angular, 0.0);
        offset.position = vec4<f32>(0.0);
        offset.velocity = vec4<f32>(0.0);
        offset.rotation = IDENTITY;
        offset.angular_velocity = vec4<f32>(0.0);
    }
    var measured = shown.translation.w;

    if (flags & JUMPED) != 0u {
        var source_linear = shown.linear_velocity.xyz;
        var source_angular = shown.angular_velocity.xyz;
        if measured < 0.5 {
            source_linear *= input.play_rate;
            source_angular *= input.play_rate;
        }
        offset.position = vec4<f32>(shown.translation.xyz - translation, 0.0);
        offset.velocity = vec4<f32>(source_linear - linear * input.play_rate, 0.0);
        offset.rotation = quat_abs(quat_mul(shown.rotation, quat_conjugate(rotation)));
        offset.angular_velocity = vec4<f32>(source_angular - angular * input.play_rate, 0.0);
    }

    if input.dt > 0.0 {
        let halflife = max(input.blend_halflife, MIN_HALFLIFE);
        let moved = decay(offset.position.xyz, offset.velocity.xyz, halflife, input.dt);
        offset.position = vec4<f32>(moved.value, 0.0);
        offset.velocity = vec4<f32>(moved.velocity, 0.0);
        let turned = decay(
            to_scaled_angle_axis(quat_abs(offset.rotation)),
            offset.angular_velocity.xyz,
            halflife,
            input.dt,
        );
        offset.rotation = from_scaled_angle_axis(turned.value);
        offset.angular_velocity = vec4<f32>(turned.velocity, 0.0);
    }

    let blended_translation = translation + offset.position.xyz;
    let blended_rotation = quat_mul(offset.rotation, rotation);
    if input.dt > 0.0 {
        shown.linear_velocity = vec4<f32>((blended_translation - shown.translation.xyz) / input.dt, 0.0);
        shown.angular_velocity = vec4<f32>(
            to_scaled_angle_axis(quat_abs(quat_mul(blended_rotation, quat_conjugate(shown.rotation)))) / input.dt,
            0.0,
        );
        measured = 1.0;
    } else if measured < 0.5 {
        shown.linear_velocity = vec4<f32>(linear, 0.0);
        shown.angular_velocity = vec4<f32>(angular, 0.0);
    }
    shown.translation = vec4<f32>(blended_translation, measured);
    shown.rotation = blended_rotation;
    poses[at] = shown;
    offsets[at] = offset;
}
