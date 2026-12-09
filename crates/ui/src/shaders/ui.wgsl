struct VertexInput {
    @location(0) position: vec2<f32>,
    /// Normalised coords: (0,0) = top-left, (1,1) = bottom-right.
    @location(1) uv: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

/// Background fill colour.
@group(0) @binding(0) var<uniform> color: vec4<f32>;

/// Border outline colour.
@group(0) @binding(1) var<uniform> border_color: vec4<f32>;

/// Shape parameters: [border_width_px, node_width_px, node_height_px, corner_radius_px].
/// Filled by the engine each frame; users set border_width and corner_radius only.
@group(0) @binding(2) var<uniform> border_params: vec4<f32>;

/// Shape flags: [has_texture, rotation_radians, gradient_kind, shape_kind].
@group(0) @binding(3) var<uniform> flags: vec4<f32>;

@group(0) @binding(4) var node_texture: texture_2d<f32>;
@group(0) @binding(5) var node_sampler: sampler;

@group(0) @binding(6) var<uniform> gradient_params: vec4<f32>;
@group(0) @binding(7) var<uniform> gradient_color: vec4<f32>;

@group(0) @binding(8) var<uniform> shape_a: vec4<f32>;
@group(0) @binding(9) var<uniform> shape_b: vec4<f32>;
@group(0) @binding(10) var<uniform> shape_c: vec4<f32>;

const CURVE_STEPS: i32 = 24;

@vertex
fn vs_main(model: VertexInput) -> VertexOutput {
    // Vertices are pre-transformed to NDC by extract_ui_nodes.
    var out: VertexOutput;
    out.position = vec4<f32>(model.position, 0.0, 1.0);
    out.uv = model.uv;
    return out;
}

/// Signed distance to a rounded rectangle centred on the origin. Negative
/// inside, positive outside, and the magnitude is in pixels — which is what
/// lets one smoothstep give a pixel-wide antialiased edge at any size.
fn rounded_box(point: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
    let q = abs(point) - half + vec2<f32>(radius, radius);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn hsv_to_srgb(hue: f32, saturation: f32, value: f32) -> vec3<f32> {
    let n = vec3<f32>(5.0, 3.0, 1.0) + hue / 60.0;
    let k = n - 6.0 * floor(n / 6.0);
    let t = clamp(min(k, 4.0 - k), vec3<f32>(0.0), vec3<f32>(1.0));
    return value - value * saturation * t;
}

fn gradient_fill(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let kind = flags.z;
    if kind < 1.5 {
        return srgb_to_linear(hsv_to_srgb(gradient_params.x, uv.x, 1.0 - uv.y));
    }
    if kind < 2.5 {
        return srgb_to_linear(hsv_to_srgb(uv.x * 360.0, 1.0, 1.0));
    }
    let cell = floor(uv * size / max(gradient_params.y, 1.0));
    let dark = (i32(cell.x) + i32(cell.y)) % 2 != 0;
    let grey = vec3<f32>(select(0.8, 0.6, dark));
    return srgb_to_linear(mix(grey, gradient_color.rgb, uv.x));
}

fn segment_distance(point: vec2<f32>, start: vec2<f32>, end: vec2<f32>) -> f32 {
    let run = end - start;
    let along = clamp(dot(point - start, run) / max(dot(run, run), 1e-6), 0.0, 1.0);
    return length(point - start - run * along);
}

fn cubic_point(t: f32) -> vec2<f32> {
    let rest = 1.0 - t;
    return shape_a.xy * (rest * rest * rest)
        + shape_a.zw * (3.0 * rest * rest * t)
        + shape_b.xy * (3.0 * rest * t * t)
        + shape_b.zw * (t * t * t);
}

fn end_direction() -> vec2<f32> {
    let to = shape_b.zw;
    var run = to - shape_b.xy;
    if dot(run, run) < 1e-6 {
        run = to - shape_a.zw;
    }
    if dot(run, run) < 1e-6 {
        run = to - shape_a.xy;
    }
    if dot(run, run) < 1e-6 {
        return vec2<f32>(1.0, 0.0);
    }
    return normalize(run);
}

fn triangle(point: vec2<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
    let edge = min(min(segment_distance(point, a, b), segment_distance(point, b, c)), segment_distance(point, c, a));
    let ab = (b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x);
    let bc = (c.x - b.x) * (point.y - b.y) - (c.y - b.y) * (point.x - b.x);
    let ca = (a.x - c.x) * (point.y - c.y) - (a.y - c.y) * (point.x - c.x);
    let inside = (ab >= 0.0 && bc >= 0.0 && ca >= 0.0) || (ab <= 0.0 && bc <= 0.0 && ca <= 0.0);
    return select(edge, -edge, inside);
}

fn curve_coverage(point: vec2<f32>) -> f32 {
    var nearest = 1e9;
    var previous = shape_a.xy;
    for (var step = 1; step <= CURVE_STEPS; step++) {
        let next = cubic_point(f32(step) / f32(CURVE_STEPS));
        nearest = min(nearest, segment_distance(point, previous, next));
        previous = next;
    }
    var coverage = 1.0 - smoothstep(-0.5, 0.5, nearest - shape_c.x * 0.5);
    let arrow = shape_c.y;
    if arrow > 0.0 {
        let tip = shape_b.zw;
        let direction = end_direction();
        let base = tip - direction * arrow;
        if dot(point - base, direction) > 0.0 {
            coverage = 0.0;
        }
        let side = vec2<f32>(-direction.y, direction.x) * (arrow * 0.5);
        let head = triangle(point, tip, base + side, base - side);
        coverage = max(coverage, 1.0 - smoothstep(-0.5, 0.5, head));
    }
    return coverage;
}

fn grid_lines(point: vec2<f32>, spacing: f32, width: f32) -> f32 {
    let away = abs(point - spacing * round(point / spacing));
    return 1.0 - smoothstep(-0.5, 0.5, min(away.x, away.y) - width * 0.5);
}

fn grid_color(point: vec2<f32>) -> vec4<f32> {
    let spacing = max(shape_a.x, 1e-3);
    let local = point - shape_a.yz;
    let width = shape_b.x;
    let detail = smoothstep(6.0, 12.0, spacing);
    let major_color = mix(color, shape_c, detail);
    let major = major_color.a * grid_lines(local, spacing * shape_a.w, width);
    let minor = color.a * grid_lines(local, spacing, width) * detail;
    let alpha = major + minor * (1.0 - major);
    if alpha <= 0.0 {
        return vec4<f32>(0.0);
    }
    let rgb = (major_color.rgb * major + color.rgb * minor * (1.0 - major)) / alpha;
    return vec4<f32>(rgb, alpha);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let border_w = border_params.x;
    let node_w = border_params.y;
    let node_h = border_params.z;

    if flags.w > 1.5 {
        if node_w <= 0.0 || node_h <= 0.0 {
            return vec4<f32>(0.0);
        }
        return grid_color(in.uv * vec2<f32>(node_w, node_h));
    }
    if flags.w > 0.5 {
        if node_w <= 0.0 || node_h <= 0.0 {
            return vec4<f32>(0.0);
        }
        let coverage = curve_coverage(in.uv * vec2<f32>(node_w, node_h));
        return vec4<f32>(color.rgb, color.a * coverage);
    }

    var fill = color;
    if flags.z > 0.5 {
        fill = vec4<f32>(gradient_fill(in.uv, vec2<f32>(node_w, node_h)), color.a);
    }
    if flags.x > 0.5 {
        fill = fill * textureSample(node_texture, node_sampler, in.uv);
    }

    // Before the layout pass has measured the node there is no shape to cut.
    if node_w <= 0.0 || node_h <= 0.0 {
        return fill;
    }

    let size = vec2<f32>(node_w, node_h);
    // `uv` spans the node's own box even when the quad is clipped, so pixel
    // coordinates stay relative to the whole node and the corners round where
    // the node's corners are rather than where it was cut.
    var point = in.uv * size - size * 0.5;
    // Rotating the sample point rotates the shape inside a node that has not
    // moved. The shape also has to shrink to stay inside that node: a box of
    // half-extent h spans h * (|cos| + |sin|) once turned.
    let angle = flags.y;
    let spread = abs(cos(angle)) + abs(sin(angle));
    let half = size * 0.5 / spread;
    if angle != 0.0 {
        let c = cos(angle);
        let s = sin(angle);
        point = vec2<f32>(point.x * c + point.y * s, -point.x * s + point.y * c);
    }
    let radius = clamp(border_params.w, 0.0, min(half.x, half.y));

    var out = fill;
    if border_w > 0.0 {
        let inner_half = max(half - vec2<f32>(border_w, border_w), vec2<f32>(0.0, 0.0));
        let inner = rounded_box(point, inner_half, max(radius - border_w, 0.0));
        out = mix(border_color, fill, 1.0 - smoothstep(-0.5, 0.5, inner));
    }

    let outer = rounded_box(point, half, radius);
    let coverage = 1.0 - smoothstep(-0.5, 0.5, outer);
    return vec4<f32>(out.rgb, out.a * coverage);
}
