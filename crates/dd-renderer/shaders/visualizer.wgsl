// DiscoDesk visualizer shader.
//
// Sixteen styles, one full-screen triangle, one audio storage buffer. Every style has
// its own geometry: bars, a dot matrix, a polyline, an orb, an oscilloscope, a ring, a
// ribbon, a mountain, a waterfall, mirrored bars, a scope, a VU meter, a phase scope,
// particles, aurora curtains and an LED matrix.
//
// Audio buffer layout (floats):
//   0..128    log spectrum, 0..1
//   128..192  waveform, -1..1
//   192..320  smoothed bars, 0..1
//   320..448  peak markers, 0..1
//
// Everything here is procedural. The spectrum is normalised FFT energy, not a stem or
// a calibrated loudness measurement.

struct Uniforms {
    resolution: vec4<f32>, // w, h, time, dt
    config: vec4<f32>,     // bars, bar width, spacing, corner radius
    colour_a: vec4<f32>,   // primary rgb, glow
    colour_b: vec4<f32>,   // secondary rgb, background alpha
    flags: vec4<f32>,      // mirror, stereo, logarithmic, silent
    levels: vec4<f32>,     // rms, peak, bass, mid
    levels_b: vec4<f32>,   // treble, onset, spectrum norm, bars norm
    placement: vec4<f32>,     // horizontal, position, offset x, offset y
    shape: vec4<f32>,      // scale, edge softness, motion, hide
    style: vec4<f32>,      // style index, peak hold, sensitivity, bins
    freq: vec4<f32>,       // display start hz, display end hz, spectrum min, max
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<storage, read> audio: array<f32>;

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

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const TAU: f32 = 6.2831853;

fn bars() -> u32 {
    return u32(clamp(u.config.x, 1.0, 128.0));
}

fn bar_value(index: i32) -> f32 {
    return audio[192u + u32(clamp(index, 0, 127))];
}

fn peak_value(index: i32) -> f32 {
    return audio[320u + u32(clamp(index, 0, 127))];
}

fn wave_at(x: f32) -> f32 {
    let t = clamp(x, 0.0, 0.9999) * 63.0;
    let index = i32(floor(t));
    let fraction = fract(t);
    let a = audio[128u + u32(index)];
    let b = audio[128u + u32(min(index + 1, 63))];
    return mix(a, b, fraction);
}

// The spectrum covers 30 Hz..16 kHz on a log axis. A logarithmic display reads it
// directly; a linear display inverts the log spacing so the low end is stretched
// instead of crushed into the first bar.
fn spectrum_at(x: f32) -> f32 {
    let count = max(i32(u.style.w), 1);
    let clamped = clamp(x, 0.0, 0.9999);
    var position = clamped;
    if (u.flags.z < 0.5) {
        let start = max(u.freq.x, 1.0);
        let end = max(u.freq.y, start + 1.0);
        let hz = start + (end - start) * clamped;
        let lo = max(u.freq.z, 1.0);
        let hi = max(u.freq.w, lo * 1.01);
        position = log(max(hz, lo) / lo) / log(hi / lo);
    }
    let index = clamp(i32(position * f32(count)), 0, count - 1);
    return audio[u32(index)];
}

fn palette(t: f32) -> vec3<f32> {
    return mix(u.colour_a.rgb, u.colour_b.rgb, clamp(t, 0.0, 1.0));
}

fn softness() -> f32 {
    return 0.002 + u.shape.y * 0.012;
}

fn coverage(distance: f32) -> f32 {
    let width = max(fwidth(distance), 0.0008);
    return clamp(0.5 - distance / width, 0.0, 1.0);
}

fn band_cover(distance: f32) -> f32 {
    return clamp(1.0 - smoothstep(0.0, softness(), abs(distance)), 0.0, 1.0);
}

fn rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 = p3 + vec3<f32>(dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33));
    return fract((p3.x + p3.y) * p3.z);
}

fn screen_aspect() -> f32 {
    return u.resolution.x / max(u.resolution.y, 1.0);
}

// Local drawing coordinates: 0..1 inside the configured box.
fn box_uv(uv: vec2<f32>) -> vec2<f32> {
    let scale = clamp(u.shape.x, 0.2, 1.0);
    var centre = vec2<f32>(0.5, 0.5);
    let position = u.placement.y;
    if (position > 0.5 && position < 1.5) {
        centre = vec2<f32>(0.5, 1.0 - scale * 0.5);
    } else if (position >= 1.5 && position < 2.5) {
        centre = vec2<f32>(0.5, scale * 0.5);
    } else if (position >= 2.5 && position < 3.5) {
        centre = vec2<f32>(scale * 0.5, 0.5);
    } else if (position >= 3.5) {
        centre = vec2<f32>(1.0 - scale * 0.5, 0.5);
    }
    centre = centre + vec2<f32>(u.placement.z, u.placement.w);
    return (uv - centre) / scale + vec2<f32>(0.5, 0.5);
}

fn inside_box(p: vec2<f32>) -> f32 {
    let edge = min(min(p.x, 1.0 - p.x), min(p.y, 1.0 - p.y));
    return clamp(edge / 0.004, 0.0, 1.0);
}

// Aspect-corrected, centre-origin coordinates for the radial styles.
fn centred(p: vec2<f32>) -> vec2<f32> {
    return (p - vec2<f32>(0.5, 0.5)) * vec2<f32>(screen_aspect(), 1.0);
}

fn slot_width() -> f32 {
    return clamp(u.config.y, 0.1, 1.0) * (1.0 - u.config.z * 0.5);
}

// ---------------------------------------------------------------------------
// Styles
// ---------------------------------------------------------------------------

fn classic_bars(p: vec2<f32>) -> vec4<f32> {
    var q = p;
    if (u.placement.x > 0.5) {
        q = vec2<f32>(p.y, p.x);
    }
    let count = bars();
    let slot = q.x * f32(count);
    let index = i32(floor(slot));
    let local = fract(slot) - 0.5;
    let width = slot_width();
    let level = bar_value(index);
    let peak = peak_value(index);
    let radius = u.config.w * width * 0.5;
    let count_f = f32(max(count, 1u) - 1u);
    var colour = palette(f32(max(index, 0)) / max(count_f, 1.0));
    var distance = 0.0;

    if (u.flags.x > 0.5) {
        distance = rounded_box(
            vec2<f32>(local, q.y - 0.5),
            vec2<f32>(width * 0.5, level * 0.5),
            radius,
        );
        let peak_line = rounded_box(
            vec2<f32>(local, abs(q.y - 0.5) - peak * 0.5),
            vec2<f32>(width * 0.5, 0.004),
            0.002,
        );
        colour = mix(colour, vec3<f32>(1.0), coverage(peak_line) * 0.85);
    } else {
        distance = rounded_box(
            vec2<f32>(local, q.y - (1.0 - level * 0.5)),
            vec2<f32>(width * 0.5, level * 0.5),
            radius,
        );
        let peak_line = rounded_box(
            vec2<f32>(local, q.y - (1.0 - peak)),
            vec2<f32>(width * 0.5, 0.004),
            0.002,
        );
        colour = mix(colour, vec3<f32>(1.0), coverage(peak_line) * 0.85);
    }
    return vec4<f32>(colour, coverage(distance));
}

fn peak_matrix(p: vec2<f32>) -> vec4<f32> {
    let cols = f32(bars());
    let rows = 14.0;
    let cell = floor(p * vec2<f32>(cols, rows));
    let local = fract(p * vec2<f32>(cols, rows)) - 0.5;
    let index = i32(cell.x);
    let level = bar_value(index);
    let peak = peak_value(index);
    let height = (rows - cell.y) / rows;
    let lit = select(0.0, 1.0, height <= level + 0.001);
    let near_peak = select(0.0, 1.0, abs(height - peak) < 0.5 / rows);
    let alpha = coverage(length(local) - 0.34) * max(lit, near_peak);
    let tint = mix(palette(cell.y / rows), vec3<f32>(1.0), near_peak * 0.8);
    return vec4<f32>(tint, alpha);
}

fn plasma_thread(p: vec2<f32>) -> vec4<f32> {
    var colour = vec3<f32>(0.0);
    var alpha = 0.0;
    // Three smooth curves, no segment joints: a capsule union would bead at every
    // vertex, which is exactly the artefact this style must not have.
    for (var layer = 0; layer < 3; layer = layer + 1) {
        let depth = f32(layer);
        let y = 1.0 - spectrum_at(p.x) * (0.85 - depth * 0.18) - depth * 0.07;
        let distance = abs(p.y - y);
        let thickness = 0.010 - depth * 0.0022;
        let hit = band_cover(distance - thickness);
        let glow = exp(-distance * 26.0) * 0.22 * u.colour_a.w;
        let tint = palette(0.5 + 0.5 * sin(p.x * 5.0 + u.resolution.z * 0.6 + depth));
        colour = colour + tint * (hit + glow);
        alpha = max(alpha, max(hit, glow));
    }
    return vec4<f32>(colour, alpha);
}

fn pulse_orb(p: vec2<f32>) -> vec4<f32> {
    let q = centred(p);
    let radius = 0.16 + 0.10 * u.levels.z + 0.05 * u.levels_b.y;
    let distance = length(q);
    let ring = band_cover(abs(distance - radius) - 0.012);
    let halo = exp(-abs(distance - radius) * 9.0) * (0.25 + 0.75 * u.levels.z);
    var colour = palette(0.5 + 0.5 * sin(u.resolution.z * 0.3));
    var alpha = max(ring, halo * 0.5);

    let angle = atan2(q.y, q.x) / TAU + 0.5;
    let count = bars();
    let slot = angle * f32(count);
    let index = i32(floor(slot));
    let spike = fract(slot) - 0.5;
    let length = 0.03 + 0.30 * bar_value(index);
    let radial = distance - radius;
    let spike_mask = coverage(abs(spike) / f32(count) - 0.002) *
        select(0.0, 1.0, radial > 0.0 && radial < length);
    colour = mix(colour, palette(f32(max(index, 0)) / f32(max(count, 1u))), spike_mask);
    alpha = max(alpha, spike_mask);

    let core = coverage(distance - radius * 0.35);
    colour = mix(colour, u.colour_a.rgb * 1.4, core * 0.6);
    alpha = max(alpha, core * 0.5);
    return vec4<f32>(colour, alpha);
}

fn waveform_style(p: vec2<f32>) -> vec4<f32> {
    let y = 0.5 - wave_at(p.x) * 0.42;
    let distance = abs(p.y - y);
    let line = band_cover(distance - 0.006);
    let glow = exp(-distance * 42.0) * 0.35 * u.colour_a.w;
    let centre = band_cover(abs(p.y - 0.5) - 0.0015) * 0.25;
    var alpha = max(line, glow + centre);
    var colour = palette(p.x);
    if (u.flags.y > 0.5) {
        // Two channels: the second half of the waveform array is the other channel.
        let other = 0.5 - audio[128u + 32u + u32(clamp(i32(p.x * 31.0), 0, 31))] * 0.42;
        let second = band_cover(abs(p.y - other) - 0.006);
        colour = mix(colour, u.colour_b.rgb, second);
        alpha = max(alpha, second * 0.8);
    }
    return vec4<f32>(colour, alpha);
}

fn circular_spectrum(p: vec2<f32>) -> vec4<f32> {
    let q = centred(p);
    let distance = length(q);
    let angle = atan2(q.y, q.x) / TAU + 0.5;
    let count = bars();
    let slot = angle * f32(count);
    let index = i32(floor(slot));
    let level = bar_value(index);
    let inner = 0.18;
    let outer = inner + 0.02 + level * 0.30;
    let radial = select(0.0, 1.0, distance >= inner && distance <= outer);
    let tick = coverage(abs(fract(slot) - 0.5) * (0.9 / f32(count)) - 0.0015);
    let ring = band_cover(distance - inner) * 0.6;
    let tint = palette(f32(max(index, 0)) / f32(max(count, 1u)));
    return vec4<f32>(mix(tint, u.colour_a.rgb, ring), max(radial * tick, ring));
}

fn spectrum_ribbon(p: vec2<f32>) -> vec4<f32> {
    let level = spectrum_at(p.x);
    let top = 0.5 - level * 0.34;
    let bottom = 0.5 + level * 0.34;
    let inside = select(0.0, 1.0, p.y >= top && p.y <= bottom);
    let edge = min(abs(p.y - top), abs(p.y - bottom));
    let line = band_cover(edge - 0.004);
    let flow = 0.5 + 0.5 * sin(p.x * 9.0 - u.resolution.z * 1.2);
    let tint = palette(flow);
    return vec4<f32>(mix(tint, vec3<f32>(1.0), line * 0.5), max(inside * 0.55, line));
}

fn mountain_area(p: vec2<f32>) -> vec4<f32> {
    let level = spectrum_at(p.x);
    let horizon = 1.0 - level * 0.55;
    let depth = select(0.0, 1.0, p.y >= horizon);
    let edge = band_cover(abs(p.y - horizon) - 0.003);
    let ridge = clamp((p.y - horizon) / max(1.0 - horizon, 0.01), 0.0, 1.0);
    let tint = mix(palette(0.15), palette(0.85), ridge);
    let cell = floor(p * vec2<f32>(90.0, 45.0));
    let star = step(0.996, hash21(cell)) * select(0.0, 1.0, p.y < horizon);
    return vec4<f32>(mix(tint, vec3<f32>(1.0), star), max(depth * (0.45 + 0.35 * ridge), edge));
}

fn waterfall(p: vec2<f32>) -> vec4<f32> {
    let cols = bars();
    let slot = p.x * f32(cols);
    let index = i32(floor(slot));
    let level = bar_value(index);
    let local = fract(slot) - 0.5;
    let column = coverage(abs(local) - 0.40);
    // Each column has its own falling head; the trail is the water already fallen
    // above it. A per-bin phase (not a shared scroll) is what makes it a waterfall
    // rather than a moving gradient.
    let seed = hash21(vec2<f32>(f32(index), 1.0));
    let head = fract(seed + u.resolution.z * 0.35);
    let head_b = fract(seed * 3.7 + u.resolution.z * 0.28);
    let behind = max(head - p.y, 0.0);
    let behind_b = max(head_b - p.y, 0.0);
    // Short streaks: a full-height trail reads as a curtain of paint, not water.
    let trail = max(exp(-behind * 42.0), exp(-behind_b * 42.0) * 0.7);
    let head_dot = max(band_cover(p.y - head), band_cover(p.y - head_b) * 0.8) * 1.4;
    // Only some columns fall at once: every column falling together is a texture.
    let falling = select(0.0, 1.0, seed > 0.35 && level > 0.12);
    let tint = mix(palette(0.9), palette(0.1), clamp(behind * 6.0, 0.0, 1.0));
    let fade = smoothstep(0.0, 0.06, p.y);
    let alpha = column * max(trail * level, head_dot * level) * fade * falling;
    return vec4<f32>(tint, alpha);
}

fn mirror_bars(p: vec2<f32>) -> vec4<f32> {
    let count = bars();
    let slot = p.x * f32(count);
    let index = i32(floor(slot));
    let local = fract(slot) - 0.5;
    let width = slot_width();
    let level = bar_value(index);
    let peak = peak_value(index);
    let radius = u.config.w * width * 0.5;
    let distance = rounded_box(
        vec2<f32>(local, abs(p.y - 0.5)),
        vec2<f32>(width * 0.5, level * 0.5),
        radius,
    );
    let peak_line = rounded_box(
        vec2<f32>(local, abs(p.y - 0.5) - peak * 0.5),
        vec2<f32>(width * 0.5, 0.004),
        0.002,
    );
    let tint = mix(
        palette(f32(max(index, 0)) / f32(max(count, 1u))),
        vec3<f32>(1.0),
        coverage(peak_line) * 0.8,
    );
    return vec4<f32>(tint, coverage(distance));
}

fn stereo_scope(p: vec2<f32>) -> vec4<f32> {
    let y = 0.5 - wave_at(p.x) * 0.40;
    let line = band_cover(abs(p.y - y) - 0.005);
    let centre = band_cover(abs(p.y - 0.5) - 0.001) * 0.2;
    var alpha = max(line, centre);
    var colour = palette(p.x);
    if (u.flags.y > 0.5) {
        let other = 0.5 - audio[128u + 32u + u32(clamp(i32(p.x * 31.0), 0, 31))] * 0.40;
        let second = band_cover(abs(p.y - other) - 0.005);
        colour = mix(colour, u.colour_b.rgb, second);
        alpha = max(alpha, second * 0.9);
    }
    return vec4<f32>(colour, alpha);
}

fn vu_meter(p: vec2<f32>) -> vec4<f32> {
    let level = u.levels.x;
    let peak = u.levels.y;
    let count = f32(bars());
    let slot = floor(p.x * count);
    let local = fract(p.x * count) - 0.5;
    let threshold = (slot + 1.0) / count;
    let lit = select(0.0, 1.0, threshold <= level);
    let body = coverage(rounded_box(vec2<f32>(local, 0.0), vec2<f32>(0.38, 0.16), 0.04)) * lit;
    let danger = smoothstep(0.55, 0.95, threshold);
    let tint = mix(vec3<f32>(0.15, 0.9, 0.35), vec3<f32>(0.95, 0.15, 0.12), danger);
    let peak_line = coverage(abs(p.x - peak) - 0.004) *
        select(0.0, 1.0, abs(p.y - 0.5) < 0.22);
    var alpha = max(body, peak_line);
    if (u.flags.x > 0.5) {
        let mirror = rounded_box(
            vec2<f32>(local, abs(p.y - 0.5) - 0.22),
            vec2<f32>(0.38, 0.16),
            0.04,
        );
        alpha = max(alpha, coverage(mirror) * lit);
    }
    return vec4<f32>(mix(tint, vec3<f32>(1.0), peak_line), alpha);
}

fn phase_scope(p: vec2<f32>) -> vec4<f32> {
    let q = centred(p);
    var alpha = band_cover(abs(q.x) - 0.0015) * 0.15;
    alpha = max(alpha, band_cover(abs(q.y) - 0.0015) * 0.15);
    // The capture path analyses the mono mix, so the honest Lissajous is the
    // diagonal: one channel against itself. No second trace is fabricated.
    let diagonal = band_cover(abs(q.y - q.x) - 0.006);
    let colour = mix(
        u.colour_a.rgb,
        u.colour_b.rgb,
        clamp(q.x + 0.5, 0.0, 1.0),
    );
    return vec4<f32>(colour, max(alpha, diagonal));
}

fn particle_spectrum(p: vec2<f32>) -> vec4<f32> {
    let cols = bars();
    let slot = p.x * f32(cols);
    let index = i32(floor(slot));
    let level = bar_value(index);
    let column_local = fract(slot);
    var colour = vec3<f32>(0.0);
    var alpha = 0.0;
    for (var particle = 0; particle < 6; particle = particle + 1) {
        let seed = hash21(vec2<f32>(f32(index), f32(particle)));
        let speed = 0.15 + seed * 0.35;
        let rise = fract(seed * 7.0 - u.resolution.z * speed);
        let x = column_local + (hash21(vec2<f32>(seed, 3.0)) - 0.5) * 0.5;
        let y = 1.0 - rise * (0.25 + level * 0.75);
        let radius = 0.006 + 0.010 * seed;
        let dot = coverage(length(vec2<f32>(x - 0.5, p.y - y)) - radius);
        let fade = smoothstep(0.0, 0.15, rise) * (1.0 - smoothstep(0.75, 1.0, rise));
        let brightness = dot * fade * (0.35 + 0.65 * level);
        colour = mix(colour, palette(seed), brightness);
        alpha = max(alpha, brightness);
    }
    return vec4<f32>(colour, alpha);
}

fn aurora_spectrum(p: vec2<f32>) -> vec4<f32> {
    var colour = vec3<f32>(0.0);
    var alpha = 0.0;
    for (var layer = 0; layer < 3; layer = layer + 1) {
        let depth = f32(layer);
        let x = p.x + depth * 0.04;
        let level = spectrum_at(clamp(x, 0.0, 1.0));
        let sway = sin(x * 4.0 + u.resolution.z * 0.25 + depth * 1.3) * 0.04;
        // The curtain hangs from a wavy top edge and reaches down by the spectrum;
        // the rays are vertical, which is what separates aurora from a mountain.
        let top = 0.08 + sway + depth * 0.06;
        let reach = 0.30 + level * 0.45;
        let below = select(0.0, 1.0, p.y > top);
        let down = max(p.y - top, 0.0);
        let body = below * exp(-down * 2.2) * smoothstep(reach, reach * 0.6, down);
        let ray = 0.55 + 0.45 * sin(x * 46.0 + u.resolution.z * 0.6 + depth * 2.0);
        let ripple = 0.7 + 0.3 * sin(x * 9.0 - u.resolution.z * 0.3);
        let amount = body * ray * ripple * (0.65 - depth * 0.14);
        let glow = exp(-abs(p.y - top) * 5.0) * level * 0.25;
        let tint = palette(down * 1.8 + depth * 0.15);
        colour = colour + tint * (amount + glow);
        alpha = max(alpha, max(amount, glow * 0.6));
    }
    return vec4<f32>(colour * 1.8, alpha);
}

fn led_matrix(p: vec2<f32>) -> vec4<f32> {
    let cols = f32(bars());
    let rows = 10.0;
    let cell = floor(p * vec2<f32>(cols, rows));
    let local = fract(p * vec2<f32>(cols, rows)) - 0.5;
    let index = i32(cell.x);
    let level = bar_value(index);
    let peak = peak_value(index);
    let height = (rows - cell.y) / rows;
    let lit = select(0.0, 1.0, height <= level + 0.001);
    let peak_cell = select(0.0, 1.0, abs(height - peak) < 0.5 / rows);
    let cell_alpha = coverage(rounded_box(local, vec2<f32>(0.36, 0.36), 0.05));
    let scan = 0.75 + 0.25 * sin(p.y * u.resolution.y * 1.4);
    let tint = mix(palette(cell.y / rows), vec3<f32>(1.0), peak_cell);
    return vec4<f32>(tint, cell_alpha * max(lit, peak_cell) * scan);
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    if (u.shape.w > 0.5) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let box = box_uv(in.uv);
    let feather = inside_box(box);
    let p = clamp(box, vec2<f32>(0.0), vec2<f32>(1.0));
    let style = u32(u.style.x + 0.5);

    var drawn = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    if (style == 0u) {
        drawn = classic_bars(p);
    } else if (style == 1u) {
        drawn = peak_matrix(p);
    } else if (style == 2u) {
        drawn = plasma_thread(p);
    } else if (style == 3u) {
        drawn = pulse_orb(p);
    } else if (style == 4u) {
        drawn = waveform_style(p);
    } else if (style == 5u) {
        drawn = circular_spectrum(p);
    } else if (style == 6u) {
        drawn = spectrum_ribbon(p);
    } else if (style == 7u) {
        drawn = mountain_area(p);
    } else if (style == 8u) {
        drawn = waterfall(p);
    } else if (style == 9u) {
        drawn = mirror_bars(p);
    } else if (style == 10u) {
        drawn = stereo_scope(p);
    } else if (style == 11u) {
        drawn = vu_meter(p);
    } else if (style == 12u) {
        drawn = phase_scope(p);
    } else if (style == 13u) {
        drawn = particle_spectrum(p);
    } else if (style == 14u) {
        drawn = aurora_spectrum(p);
    } else {
        drawn = led_matrix(p);
    }

    let over = drawn.a * feather;
    let backdrop = vec3<f32>(0.02, 0.02, 0.03);
    let background = u.colour_b.a;
    let rgb = mix(backdrop, drawn.rgb, over) + drawn.rgb * u.colour_a.w * over * 0.25;
    return vec4<f32>(rgb, clamp(max(over, background), 0.0, 1.0));
}
