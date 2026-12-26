const ACTIVE: u32 = 1u;
const FRESH: u32 = 2u;

const STARTED: u32 = 1u;
const JUMPED: u32 = 2u;
const RESTARTED: u32 = 4u;

const EXPONENT: u32 = 0x7f800000u;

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

struct Frame {
    slots: u32,
    searches: u32,
    padding: vec2<u32>,
}

struct CharacterInput {
    world: mat4x4<f32>,
    dt: f32,
    substeps: u32,
    substep_seconds: f32,
    play_rate: f32,
    blend_halflife: f32,
    same_state_tolerance: f32,
    flags: u32,
    palette: u32,
    padding0: u32,
    padding1: u32,
    padding2: u32,
    padding3: u32,
}

struct Character {
    flags: u32,
    remaining: u32,
    padding: vec2<u32>,
}

struct BonePose {
    translation: vec4<f32>,
    rotation: vec4<f32>,
    linear_velocity: vec4<f32>,
    angular_velocity: vec4<f32>,
}

fn is_finite(values: vec4<f32>) -> bool {
    return all((bitcast<vec4<u32>>(values) & vec4<u32>(EXPONENT)) != vec4<u32>(EXPONENT));
}
