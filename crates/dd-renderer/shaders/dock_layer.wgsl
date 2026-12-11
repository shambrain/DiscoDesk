// DiscoDock layer: the visualizer's offscreen texture composited into an inset rect.
//
// The visualizer renders at exactly the inset size, so this is a straight sample. The
// rect and its corner radius live in the uniform, which lets the dock move or resize the
// band without rebuilding the pipeline. Outside the rect the fragment is discarded so
// the chrome behind it stays untouched.

struct Layer {
    rect: vec4<f32>,  // x, y, width, height in physical pixels
    shape: vec4<f32>, // corner radius px, reserved
};

@group(0) @binding(0) var layer: texture_2d<f32>;
@group(0) @binding(1) var layer_sampler: sampler;
@group(0) @binding(2) var<uniform> layer_info: Layer;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VertexOut;
    out.position = vec4<f32>(positions[index], 0.0, 1.0);
    return out;
}

fn rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment
fn fs_layer(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = position.xy;
    let rect = layer_info.rect;
    let local = (p - rect.xy) / rect.zw;
    if (any(local < vec2<f32>(0.0)) || any(local >= vec2<f32>(1.0))) {
        discard;
    }

    // Rounded mask in pixels so the corners have a constant radius at any size.
    let radius = min(layer_info.shape.x, min(rect.z, rect.w) * 0.5);
    let centred = p - (rect.xy + rect.zw * 0.5);
    let distance = rounded_box(centred, rect.zw * 0.5 - vec2<f32>(0.5), radius);
    let width = max(fwidth(distance), 0.0008);
    let coverage = clamp(0.5 - distance / width, 0.0, 1.0);

    let sampled = textureSample(layer, layer_sampler, clamp(local, vec2<f32>(0.0), vec2<f32>(1.0)));
    return vec4<f32>(sampled.rgb, sampled.a * coverage);
}
