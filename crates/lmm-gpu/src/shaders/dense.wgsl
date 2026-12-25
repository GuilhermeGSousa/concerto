const RELU: u32 = 1u;
const NO_SCALING: u32 = 0xffffffffu;
const NEGATIVE_ZERO: u32 = 0x80000000u;
const NEGATIVE_INFINITY: u32 = 0xff800000u;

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
var<storage, read_write> sink: array<f32>;

@compute @workgroup_size(64, 1, 1)
fn dense(@builtin(global_invocation_id) id: vec3<u32>) {
    let output = id.x;
    let row = id.y;
    if output >= layer.outputs4 * 4u {
        return;
    }
    let at = row * layer.sink_stride * 4u + output;
    if output >= layer.outputs {
        sink[at] = 0.0;
        return;
    }

    let weights = layer.rows_at + output * layer.inputs4;
    let first = row * layer.source_stride;
    var sum = 0.0;
    if layer.scaling_at == NO_SCALING {
        for (var i = 0u; i < layer.inputs4; i = i + 1u) {
            sum += dot(net[weights + i], source[first + i]);
        }
    } else {
        let scale_at = layer.scaling_at + layer.inputs4;
        for (var i = 0u; i < layer.inputs4; i = i + 1u) {
            let value = (source[first + i] - net[layer.scaling_at + i]) * net[scale_at + i];
            sum += dot(net[weights + i], value);
        }
    }
    sum += net[layer.bias_at + output / 4u][output % 4u];
    let bits = bitcast<u32>(sum);
    if layer.activation == RELU && bits > NEGATIVE_ZERO && bits <= NEGATIVE_INFINITY {
        sum = 0.0;
    }
    sink[at] = sum;
}
