const POSE_FEATURE: f32 = 0.0;
const TRAJECTORY_FEATURE: f32 = 1.0;

struct Search {
    slot: u32,
    has_trajectory: u32,
    padding: vec2<u32>,
}

@group(0) @binding(0)
var<uniform> model: Model;

@group(0) @binding(1)
var<uniform> frame: Frame;

@group(0) @binding(2)
var<storage, read> net: array<vec4<f32>>;

@group(0) @binding(3)
var<storage, read> inputs: array<CharacterInput>;

@group(0) @binding(4)
var<storage, read_write> characters: array<Character>;

@group(0) @binding(5)
var<storage, read_write> state: array<vec4<f32>>;

@group(0) @binding(6)
var<storage, read> values: array<vec4<f32>>;

@group(0) @binding(7)
var<storage, read> searches: array<Search>;

@group(0) @binding(8)
var<storage, read_write> queries: array<vec4<f32>>;

fn take_start(slot: u32) {
    let row = slot * model.state4;
    for (var i = 0u; i < model.state4; i = i + 1u) {
        state[row + i] = net[model.start_at + i];
    }
}

@compute @workgroup_size(64)
fn start(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= frame.slots {
        return;
    }
    let input = inputs[slot];
    var character = characters[slot];
    character.flags &= ~(JUMPED | RESTARTED);
    character.remaining = 0u;
    if (input.flags & ACTIVE) != 0u {
        if (input.flags & FRESH) != 0u || (character.flags & STARTED) == 0u {
            character.flags = 0u;
            take_start(slot);
        } else {
            character.remaining = input.substeps;
        }
    }
    characters[slot] = character;
}

@compute @workgroup_size(64)
fn integrate(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= frame.slots {
        return;
    }
    var character = characters[slot];
    if character.remaining == 0u {
        return;
    }
    let seconds = inputs[slot].substep_seconds;
    let row = slot * model.state4;
    let rates = slot * model.scratch4;
    var finite = true;
    for (var i = 0u; i < model.state4; i = i + 1u) {
        let next = state[row + i] + values[rates + i] * seconds;
        state[row + i] = next;
        finite = finite && is_finite(next);
    }
    character.remaining -= 1u;
    if character.remaining == 0u && !finite {
        take_start(slot);
        character.flags |= JUMPED | RESTARTED;
    }
    characters[slot] = character;
}

@compute @workgroup_size(64)
fn query(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if index >= frame.searches {
        return;
    }
    let search = searches[index];
    let row = index * model.features4;
    let held = search.slot * model.state4;
    for (var i = 0u; i < model.features4; i = i + 1u) {
        let kind = net[model.mask_at + i];
        var uploaded = kind > vec4<f32>(TRAJECTORY_FEATURE + 0.5);
        if search.has_trajectory != 0u {
            uploaded = kind > vec4<f32>(POSE_FEATURE + 0.5);
        }
        queries[row + i] = select(state[held + i], queries[row + i], uploaded);
    }
}

@compute @workgroup_size(64)
fn jump(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if index >= frame.searches {
        return;
    }
    let search = searches[index];
    let slot = search.slot;
    let input = inputs[slot];
    var character = characters[slot];
    if (input.flags & ACTIVE) == 0u || (character.flags & STARTED) == 0u || (character.flags & RESTARTED) != 0u {
        return;
    }
    let candidate = index * model.scratch4;
    let row = slot * model.state4;
    let asked = index * model.features4;

    var finite = true;
    for (var i = 0u; i < model.state4; i = i + 1u) {
        finite = finite && is_finite(values[candidate + i]);
    }
    if !finite {
        take_start(slot);
        character.flags |= JUMPED | RESTARTED;
        characters[slot] = character;
        return;
    }

    var from_query = 0.0;
    var held_from_query = 0.0;
    var moved = 0.0;
    for (var feature = 0u; feature < model.features; feature = feature + 1u) {
        let lane = feature % 4u;
        let found = values[candidate + feature / 4u][lane];
        let held = state[row + feature / 4u][lane];
        let wanted = queries[asked + feature / 4u][lane];
        from_query += (found - wanted) * (found - wanted);
        held_from_query += (held - wanted) * (held - wanted);
        moved += (found - held) * (found - held);
    }
    let nearer = search.has_trajectory == 0u || from_query < held_from_query;
    if nearer && moved > input.same_state_tolerance {
        for (var i = 0u; i < model.state4; i = i + 1u) {
            state[row + i] = values[candidate + i];
        }
        character.flags |= JUMPED;
        characters[slot] = character;
    }
}
