struct Bone {
    inverse_bind: mat4x4<f32>,
    rest_scale: vec3<f32>,
    parent: i32,
}

@group(0) @binding(0)
var<uniform> model: Model;

@group(0) @binding(1)
var<uniform> frame: Frame;

@group(0) @binding(2)
var<storage, read> inputs: array<CharacterInput>;

@group(0) @binding(3)
var<storage, read_write> characters: array<Character>;

@group(0) @binding(4)
var<storage, read> poses: array<BonePose>;

@group(0) @binding(5)
var<storage, read> bones: array<Bone>;

@group(0) @binding(6)
var<storage, read_write> palette: array<mat4x4<f32>>;

fn local_matrix(translation: vec3<f32>, rotation: vec4<f32>, scale: vec3<f32>) -> mat4x4<f32> {
    let x2 = rotation.x + rotation.x;
    let y2 = rotation.y + rotation.y;
    let z2 = rotation.z + rotation.z;
    let xx = rotation.x * x2;
    let xy = rotation.x * y2;
    let xz = rotation.x * z2;
    let yy = rotation.y * y2;
    let yz = rotation.y * z2;
    let zz = rotation.z * z2;
    let wx = rotation.w * x2;
    let wy = rotation.w * y2;
    let wz = rotation.w * z2;
    return mat4x4<f32>(
        vec4<f32>(1.0 - (yy + zz), xy + wz, xz - wy, 0.0) * scale.x,
        vec4<f32>(xy - wz, 1.0 - (xx + zz), yz + wx, 0.0) * scale.y,
        vec4<f32>(xz + wy, yz - wx, 1.0 - (xx + yy), 0.0) * scale.z,
        vec4<f32>(translation, 1.0),
    );
}

@compute @workgroup_size(64)
fn palette_walk(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= frame.slots {
        return;
    }
    let input = inputs[slot];
    if (input.flags & ACTIVE) == 0u {
        return;
    }
    let first = slot * model.bones;
    for (var bone = 0u; bone < model.bones; bone = bone + 1u) {
        let shown = poses[first + bone];
        let parent = bones[bone].parent;
        let local = local_matrix(shown.translation.xyz, shown.rotation, bones[bone].rest_scale);
        if parent < 0 {
            palette[input.palette + bone] = input.world * local;
        } else {
            palette[input.palette + bone] = palette[input.palette + u32(parent)] * local;
        }
    }
    characters[slot].flags |= STARTED;
}

@compute @workgroup_size(64, 1, 1)
fn palette_bind(@builtin(global_invocation_id) id: vec3<u32>) {
    let bone = id.x;
    let slot = id.y;
    if bone >= model.bones {
        return;
    }
    let input = inputs[slot];
    if (input.flags & ACTIVE) == 0u {
        return;
    }
    let at = input.palette + bone;
    palette[at] = palette[at] * bones[bone].inverse_bind;
}
