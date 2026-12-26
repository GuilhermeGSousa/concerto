const RELU: u32 = 1u;
const NO_SCALING: u32 = 0xffffffffu;
const NEGATIVE_ZERO: u32 = 0x80000000u;
const NEGATIVE_INFINITY: u32 = 0xff800000u;
const TILE_ROWS: u32 = 16u;
const LANES: vec4<u32> = vec4<u32>(0u, 1u, 2u, 3u);

struct Layer {
    rows_at: u32,
    bias_at: u32,
    inputs4: u32,
    outputs: u32,
    outputs4: u32,
    activation: u32,
    scaling_at: u32,
    source_stride: u32,
    sink_stride: u32,
    padding0: u32,
    padding1: u32,
    padding2: u32,
}

@group(0) @binding(0)
var<uniform> layer: Layer;

@group(0) @binding(1)
var<storage, read> net: array<vec4<f32>>;

@group(0) @binding(2)
var<storage, read> source: array<vec4<f32>>;

@group(0) @binding(3)
var<storage, read_write> sink: array<vec4<f32>>;

fn inputs(rows: vec4<u32>, at: u32) -> mat4x4<f32> {
    let first = rows * layer.source_stride + at;
    return mat4x4<f32>(source[first.x], source[first.y], source[first.z], source[first.w]);
}

fn scaled(values: mat4x4<f32>, offset: vec4<f32>, scale: vec4<f32>) -> mat4x4<f32> {
    return mat4x4<f32>(
        (values[0] - offset) * scale,
        (values[1] - offset) * scale,
        (values[2] - offset) * scale,
        (values[3] - offset) * scale,
    );
}

fn write(rows: vec4<u32>, quad: u32, sums: mat4x4<f32>) {
    let bias = net[layer.bias_at + quad];
    let written = quad * 4u + LANES < vec4<u32>(layer.outputs);
    for (var row = 0u; row < 4u; row = row + 1u) {
        var sum = sums[row] + bias;
        let bits = bitcast<vec4<u32>>(sum);
        let negative = (bits > vec4<u32>(NEGATIVE_ZERO)) & (bits <= vec4<u32>(NEGATIVE_INFINITY));
        if layer.activation == RELU {
            sum = select(sum, vec4<f32>(0.0), negative);
        }
        sink[rows[row] * layer.sink_stride + quad] = select(vec4<f32>(0.0), sum, written);
    }
}

@compute @workgroup_size(8, 4, 1)
fn dense(@builtin(global_invocation_id) id: vec3<u32>) {
    let quad = id.x;
    let capacity = arrayLength(&sink) / layer.sink_stride;
    let first = id.y * TILE_ROWS;
    if quad >= layer.outputs4 || first >= capacity {
        return;
    }
    let last = vec4<u32>(capacity - 1u);
    let rows0 = min(first + LANES, last);
    let rows1 = min(first + 4u + LANES, last);
    let rows2 = min(first + 8u + LANES, last);
    let rows3 = min(first + 12u + LANES, last);
    let outputs = min(quad * 4u + LANES, vec4<u32>(layer.outputs - 1u));
    let weights = layer.rows_at + outputs * layer.inputs4;
    var sums0 = mat4x4<f32>();
    var sums1 = mat4x4<f32>();
    var sums2 = mat4x4<f32>();
    var sums3 = mat4x4<f32>();
    if layer.scaling_at == NO_SCALING {
        for (var i = 0u; i < layer.inputs4; i = i + 1u) {
            let across = transpose(mat4x4<f32>(
                net[weights.x + i],
                net[weights.y + i],
                net[weights.z + i],
                net[weights.w + i],
            ));
            sums0 += across * inputs(rows0, i);
            sums1 += across * inputs(rows1, i);
            sums2 += across * inputs(rows2, i);
            sums3 += across * inputs(rows3, i);
        }
    } else {
        let scale_at = layer.scaling_at + layer.inputs4;
        for (var i = 0u; i < layer.inputs4; i = i + 1u) {
            let across = transpose(mat4x4<f32>(
                net[weights.x + i],
                net[weights.y + i],
                net[weights.z + i],
                net[weights.w + i],
            ));
            let offset = net[layer.scaling_at + i];
            let scale = net[scale_at + i];
            sums0 += across * scaled(inputs(rows0, i), offset, scale);
            sums1 += across * scaled(inputs(rows1, i), offset, scale);
            sums2 += across * scaled(inputs(rows2, i), offset, scale);
            sums3 += across * scaled(inputs(rows3, i), offset, scale);
        }
    }
    write(rows0, quad, sums0);
    write(rows1, quad, sums1);
    write(rows2, quad, sums2);
    write(rows3, quad, sums3);
}
