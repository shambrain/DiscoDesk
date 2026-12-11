// DiscoDock chrome: a rounded dark card with an accent edge.
//
// The window's rounded region clips the corners; this shader paints the panel, its
// border and a soft top wash. The visualizer is composited by a separate pipeline.

struct Chrome {
    resolution: vec4<f32>, // w, h, time, dt
    accent: vec4<f32>,     // rgb, opacity
    shape: vec4<f32>,      // corner radius px, border px, glow, reserved
};

@group(0) @binding(0) var<uniform> chrome: Chrome;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0),
    );
    var out: VertexOut;
    out.position = vec4<f32>(positions[index], 0.0, 1.0);
    out.uv = uvs[index];
    return out;
}

fn rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment
fn fs_chrome(in: VertexOut) -> @location(0) vec4<f32> {
    let resolution = chrome.resolution.xy;
    let point = in.uv * resolution;
    let centre = resolution * 0.5;
    // One pixel inset so the region and the panel agree on the boundary.
    let distance = rounded_box(point - centre, centre - vec2<f32>(1.0), chrome.shape.x);
    let width = max(fwidth(distance), 0.0008);
    let inside = clamp(0.5 - distance / width, 0.0, 1.0);

    // A dark card, slightly lighter at the top, like the icon's near-black ground. The
    // values are linear: an sRGB target encodes them once more, so 0.006 displays as
    // roughly #121219 rather than mid-grey.
    let top = vec3<f32>(0.0055, 0.0058, 0.0080);
    let bottom = vec3<f32>(0.0030, 0.0031, 0.0042);
    var rgb = mix(top, bottom, clamp(in.uv.y, 0.0, 1.0));

    // Accent edge just inside the border.
    let border = max(chrome.shape.y, 0.5);
    let inward = -distance;
    let edge = smoothstep(0.0, border + 1.0, inward)
        * (1.0 - smoothstep(border + 1.0, border * 2.0 + 2.0, inward));
    rgb = mix(rgb, chrome.accent.rgb, edge * 0.55);

    // Soft accent wash at the top edge.
    rgb = rgb + chrome.accent.rgb * exp(-in.uv.y * 22.0) * 0.05;

    // With an opaque swap chain, alpha cannot reveal the desktop; `opacity` therefore
    // darkens the card rather than being multiplied into the alpha.
    rgb = mix(vec3<f32>(0.0), rgb, clamp(chrome.accent.w, 0.0, 1.0));
    return vec4<f32>(rgb, inside);
}
