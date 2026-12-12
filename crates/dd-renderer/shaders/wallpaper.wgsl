// DiscoDesk wallpaper shader.
//
// One full-screen triangle. The rules this file must never break:
//
//   * the original image stays recognisable: no warping beyond a 2% parallax
//     offset and a 1% breathing scale, both supplied already clamped;
//   * no brightness pumping: the light term is capped at +/-8%;
//   * no motion over protected pixels;
//   * still means still: with zero intensity every term is zero and the output
//     is the source image at its cover crop.
//
// Two paths share this file:
//
//   * **whole-image** (no scene): the wallpaper is sampled once, with a depth-driven
//     parallax and breathing, exactly as before object segmentation existed;
//   * **object scene**: a reconstructed background plate is the base, and each extracted
//     object is sampled from the original image at its own bounded offset and composited
//     back-to-front. Object labels are discrete indices and are always sampled with a
//     nearest-neighbour sampler; interpolating them would invent objects.

struct ObjectParams {
    // xy: this object's displacement in UV units.
    offset: vec4<f32>,
    // x: the label index this object owns.
    info: vec4<f32>,
};

struct Uniforms {
    // x, y: viewport size in pixels. z: seconds. w: frame delta seconds.
    resolution: vec4<f32>,
    // x, y: parallax offset in UV units. z: breathing scale. w: audio intensity.
    motion: vec4<f32>,
    // x: bass, y: mid, z: treble, w: overall energy. All 0..1.
    audio_low: vec4<f32>,
    // x: onset pulse, y: particle amount, z: protect gain, w: image aspect.
    audio_high: vec4<f32>,
    // x: screen aspect, y: protect threshold, z, w: reserved (zero).
    viewport: vec4<f32>,
    // x: object count, y: label width, z: label height, w: has background plate (1/0).
    scene: vec4<f32>,
    // x, y: background drift in UV units.
    background: vec4<f32>,
    objects: array<ObjectParams, 8>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var wallpaper_sampler: sampler;
@group(0) @binding(2) var wallpaper: texture_2d<f32>;
// R: luminance, G: depth, B: saliency, A: protect.
@group(0) @binding(3) var maps_a: texture_2d<f32>;
// R: particle-safe, G: highlight, B: edge, A: unused.
@group(0) @binding(4) var maps_b: texture_2d<f32>;
// The reconstructed background plate, at source resolution.
@group(0) @binding(5) var background_plate: texture_2d<f32>;
// Discrete object label indices, at detail resolution. Never filtered linearly.
@group(0) @binding(6) var labels: texture_2d<f32>;
@group(0) @binding(7) var label_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// A single triangle covering the viewport. Cheaper than a quad and has no seam.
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

fn hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 = p3 + vec3<f32>(dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33));
    return fract((p3.x + p3.y) * p3.z);
}

// Cover crop: fill the viewport, crop the overflowing axis, never stretch.
fn cover_uv(uv: vec2<f32>, image_aspect: f32, screen_aspect: f32) -> vec2<f32> {
    var crop = vec2<f32>(1.0, 1.0);
    if (image_aspect > screen_aspect) {
        crop.x = screen_aspect / image_aspect;
    } else {
        crop.y = image_aspect / screen_aspect;
    }
    return (uv - vec2<f32>(0.5, 0.5)) * crop + vec2<f32>(0.5, 0.5);
}

// The discrete object index at a UV position. Nearest sampling only.
fn label_at(uv: vec2<f32>) -> u32 {
    // `textureSampleLevel` is the form allowed in non-uniform control flow, which the
    // object loop is: a label lookup depends on a sampled value.
    let value = textureSampleLevel(
        labels,
        label_sampler,
        clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)),
        0.0,
    ).r;
    return u32(value * 255.0 + 0.5);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let time = uniforms.resolution.z;
    let image_aspect = uniforms.audio_high.w;
    let screen_aspect = uniforms.viewport.x;
    let protect_threshold = uniforms.viewport.y;

    // Masks are sampled at the un-displaced position so they do not slide with
    // the image; a moving protect mask would let a face drift.
    let base_uv = cover_uv(in.uv, image_aspect, screen_aspect);
    let map_a = textureSample(maps_a, wallpaper_sampler, base_uv);
    let protect = map_a.a;
    let depth = map_a.g;

    // 1.0 where motion is allowed, falling to 0 on strongly protected detail.
    let protect_gain = uniforms.audio_high.z;
    let freedom = clamp(1.0 - smoothstep(protect_threshold, 1.0, protect) * protect_gain, 0.0, 1.0);

    let bass = uniforms.audio_low.x;
    let mid = uniforms.audio_low.y;
    let onset = uniforms.audio_high.x;
    let intensity = uniforms.motion.w;

    let has_background = uniforms.scene.w > 0.5;
    let object_count = u32(uniforms.scene.x + 0.5);
    let bg = uniforms.background.xy;

    var colour: vec3<f32>;
    if (has_background && object_count > 0u) {
        // Object path: the background plate already has the extracted objects removed, so a
        // moved object cannot leave a duplicate. Objects are composited back-to-front; the
        // nearer object is drawn later and therefore wins where they overlap.
        colour = textureSampleLevel(
            background_plate,
            wallpaper_sampler,
            clamp(base_uv + bg, vec2<f32>(0.0), vec2<f32>(1.0)),
            0.0,
        ).rgb;
        for (var index = 0u; index < object_count; index = index + 1u) {
            let params = uniforms.objects[index];
            let label_index = u32(params.info.x + 0.5);
            let object_uv = clamp(base_uv + bg - params.offset.xy, vec2<f32>(0.0), vec2<f32>(1.0));
            if (label_at(object_uv) == label_index) {
                // Binary ownership. A blended edge mixes the reconstructed fill into the
                // object boundary and leaves a visible dotted outline at rest, which is
                // worse than the mask's own discrete edge. The mask is already at the
                // detail resolution and the object pixels are the original ones.
                let object_colour = textureSampleLevel(
                    wallpaper,
                    wallpaper_sampler,
                    object_uv,
                    0.0,
                ).rgb;
                colour = object_colour;
            }
        }
    } else {
        // Whole-image path: unchanged from before segmentation existed.
        let depth_bias = (depth - 0.5) * 2.0;
        let parallax = uniforms.motion.xy * depth_bias * freedom;
        let audio_push = vec2<f32>(bass - mid * 0.6) * uniforms.motion.x * 0.8 * freedom;
        var uv = base_uv + parallax + audio_push;

        // Breathing: a 1% scale about the centre.
        let breath = uniforms.motion.z;
        if (breath > 0.0) {
            let wave = sin(time * 0.23);
            uv = (uv - vec2<f32>(0.5, 0.5)) * (1.0 - breath * wave) + vec2<f32>(0.5, 0.5);
        }
        colour = textureSample(wallpaper, wallpaper_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    }

    // Light: a capped rise on bass and transients, scaled down over protected
    // detail so a face never flashes.
    let highlight = textureSample(maps_b, wallpaper_sampler, base_uv).g;
    let energy = uniforms.audio_low.w;
    let lift = (energy * 0.045 + bass * 0.020 + onset * 0.030) * intensity * freedom;
    colour = colour * (1.0 + clamp(lift, 0.0, 0.08));

    // A restrained local glow, only where the image is already bright.
    let glow = highlight * (bass * 0.05 + onset * 0.06) * intensity;
    colour = colour + vec3<f32>(1.0, 0.94, 0.86) * clamp(glow, 0.0, 0.05);

    // Particles: one per cell, drifting upward, only in quiet dark areas.
    let particle_amount = uniforms.audio_high.y;
    if (particle_amount > 0.001) {
        let safe = textureSample(maps_b, wallpaper_sampler, base_uv).r;
        let quiet = clamp(1.0 - smoothstep(0.25, 0.55, protect), 0.0, 1.0);
        let allowed = smoothstep(0.45, 0.75, safe) * quiet;

        let cells = vec2<f32>(30.0, 17.0);
        let cell_uv = in.uv * cells;
        let cell = floor(cell_uv);
        let local = fract(cell_uv);

        let seed = hash21(cell);
        let speed = 0.020 + 0.045 * seed;
        let drift = fract(seed * 7.13 - time * speed);
        let across = 0.15 + 0.70 * hash21(cell + vec2<f32>(17.0, 3.0));

        let centre = vec2<f32>(across, drift);
        let distance = length(local - centre);
        let radius = 0.045 + 0.035 * seed;
        let core = smoothstep(radius, 0.0, distance);

        // Fade at cell edges so a wrapping particle does not pop.
        let edge_fade = smoothstep(0.0, 0.10, drift) * (1.0 - smoothstep(0.90, 1.0, drift));

        let twinkle = 0.55 + 0.45 * sin(time * (0.9 + seed) + seed * 6.283);
        let alpha = core * edge_fade * twinkle * allowed * particle_amount;
        colour = colour + vec3<f32>(1.0, 0.97, 0.92) * alpha * 0.28;
    }

    return vec4<f32>(clamp(colour, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
