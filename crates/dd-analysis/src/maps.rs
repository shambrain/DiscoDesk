//! Deterministic visual maps derived from a decoded image.
//!
//! # What these maps are, and are not
//!
//! Every map here is a **deterministic function of the pixels**. None of it is
//! machine learning, and none of it is presented as such:
//!
//! * `depth` is a *luminance-and-blur heuristic* — brighter, smoother regions
//!   read as "nearer". It is a soft displacement guide, not recovered geometry.
//!   It is labelled [`DepthSource::Heuristic`] in the result and carries a low
//!   confidence so the renderer keeps parallax gentle.
//! * `saliency` is a centre-plus-contrast heuristic, not semantic understanding.
//! * `particle_safe` is darkness and low local detail, not sky detection.
//!
//! A verified local depth model can be added behind [`crate::DepthEstimator`]
//! later; the cache key already includes a model identity so adding one
//! invalidates old entries rather than mixing results.

use serde::{Deserialize, Serialize};

/// Which analysis produced the depth map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DepthSource {
    /// Deterministic luminance/blur heuristic. Not AI.
    Heuristic,
    /// A local model. Not used at Gate 2.
    Model,
    /// No depth map was produced.
    None,
}

/// Depth identity, recorded in the result and in the cache key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepthInfo {
    /// Which kind of depth this is.
    pub source: DepthSource,
    /// A stable identifier, e.g. `heuristic-luminance-v1`. Empty when none.
    pub model_id: String,
    /// Model version or checkpoint hash, when a model was used.
    pub model_version: String,
    /// 0..=100. Low means "do not move much".
    pub confidence: u8,
}

impl DepthInfo {
    /// The heuristic used at Gate 2.
    #[must_use]
    pub fn heuristic(confidence: u8) -> Self {
        Self {
            source: DepthSource::Heuristic,
            model_id: "heuristic-luminance-v1".to_owned(),
            model_version: String::new(),
            confidence,
        }
    }
}

/// One analysis map, at analysis resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapPlane {
    /// Width in samples.
    pub width: u32,
    /// Height in samples.
    pub height: u32,
    /// Row-major 8-bit samples.
    pub data: Vec<u8>,
}

impl MapPlane {
    /// Samples the plane with nearest-neighbour addressing in `0..=1` UV space.
    #[must_use]
    pub fn sample(&self, u: f32, v: f32) -> u8 {
        if self.width == 0 || self.height == 0 {
            return 0;
        }
        let x = (u.clamp(0.0, 1.0) * (self.width - 1) as f32).round() as u32;
        let y = (v.clamp(0.0, 1.0) * (self.height - 1) as f32).round() as u32;
        self.data[(y * self.width + x) as usize]
    }

    /// Mean value, 0..=255.
    #[must_use]
    pub fn mean(&self) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        let sum: u64 = self.data.iter().map(|&value| u64::from(value)).sum();
        sum as f32 / self.data.len() as f32
    }

    fn new(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data,
        }
    }
}

/// The set of maps produced for one image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualMaps {
    /// Relative luminance, 0 = black.
    pub luminance: MapPlane,
    /// Edge strength (Sobel magnitude), 0 = flat.
    pub edge: MapPlane,
    /// Candidate highlights: bright and locally contrasty.
    pub highlight: MapPlane,
    /// Deterministic attention proxy, higher = more "important".
    pub saliency: MapPlane,
    /// Relative depth heuristic: brighter and smoother reads as nearer.
    pub depth: MapPlane,
    /// Where particles are acceptable: dark, low-detail, low-saliency.
    pub particle_safe: MapPlane,
    /// Where motion should be restrained: edges, high saliency, faces are not
    /// detected, so this errs toward protecting detail.
    pub protect: MapPlane,
}

impl VisualMaps {
    /// A map set of the requested size with every plane zeroed.
    ///
    /// Used when a caller supplies a buffer too short for the declared
    /// dimensions, so a bad call degrades to "no information" rather than a panic.
    #[must_use]
    pub fn empty(width: u32, height: u32) -> Self {
        let plane = || MapPlane::new(width, height, vec![0_u8; (width * height) as usize]);
        Self {
            luminance: plane(),
            edge: plane(),
            highlight: plane(),
            saliency: plane(),
            depth: plane(),
            particle_safe: plane(),
            protect: plane(),
        }
    }

    /// Every plane, in the fixed order the cache payload and the GPU upload use.
    ///
    /// The order is part of the cache container contract: changing it requires a
    /// `PIPELINE_VERSION` bump.
    pub fn planes(&self) -> impl Iterator<Item = &MapPlane> {
        [
            &self.luminance,
            &self.edge,
            &self.highlight,
            &self.saliency,
            &self.depth,
            &self.particle_safe,
            &self.protect,
        ]
        .into_iter()
    }
}

/// Downsamples a decoded image to analysis resolution by box averaging, and
/// reports the resulting dimensions.
///
/// Box averaging rather than point sampling: a 4K wallpaper reduced to 320 wide
/// by point sampling aliases badly, and aliasing in the depth and edge maps turns
/// into visible shimmer in the renderer.
///
/// The source aspect ratio is preserved (each axis scales by the same factor) and
/// the result is at least 1 pixel high, so an extreme panorama still produces a
/// usable plane.
#[must_use]
pub fn downsample_to(
    rgb: &[u8],
    width: u32,
    height: u32,
    target_width: u32,
) -> (Vec<u8>, u32, u32) {
    if width == 0 || height == 0 || rgb.is_empty() {
        return (Vec::new(), 0, 0);
    }
    let target_width = target_width.clamp(1, width.max(1));
    let scale = (width as f32 / target_width as f32).max(1.0);
    let target_height = ((height as f32 / scale).round() as u32).max(1);

    let mut out = vec![0_u8; (target_width * target_height * 3) as usize];
    for ty in 0..target_height {
        for tx in 0..target_width {
            let x0 = (tx as f32 * scale) as u32;
            let x1 = (((tx + 1) as f32 * scale) as u32).clamp(x0 + 1, width);
            let y0 = (ty as f32 * scale) as u32;
            let y1 = (((ty + 1) as f32 * scale) as u32).clamp(y0 + 1, height);

            let mut sum = [0_u32; 3];
            let mut count = 0_u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let index = ((y * width + x) * 3) as usize;
                    sum[0] += u32::from(rgb[index]);
                    sum[1] += u32::from(rgb[index + 1]);
                    sum[2] += u32::from(rgb[index + 2]);
                    count += 1;
                }
            }
            let count = count.max(1);
            let out_index = ((ty * target_width + tx) * 3) as usize;
            out[out_index] = (sum[0] / count) as u8;
            out[out_index + 1] = (sum[1] / count) as u8;
            out[out_index + 2] = (sum[2] / count) as u8;
        }
    }

    (out, target_width, target_height)
}

/// Downsamples and returns only the buffer, for callers that recompute the size.
#[must_use]
pub fn downsample(rgb: &[u8], width: u32, height: u32, target_width: u32) -> Vec<u8> {
    downsample_to(rgb, width, height, target_width).0
}

/// Rec. 709 luminance, 0..=255.
#[must_use]
pub(crate) fn luminance(r: u8, g: u8, b: u8) -> u8 {
    let value = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    value.round().clamp(0.0, 255.0) as u8
}

/// Builds every map from an RGB8 buffer of `width * height`.
///
/// The depth plane comes from [`crate::heuristic::LuminanceHeuristic`]; use
/// [`build_maps_with_depth`] to supply a model's plane instead.
#[must_use]
pub fn build_maps(rgb: &[u8], width: u32, height: u32) -> VisualMaps {
    build_maps_with_depth(rgb, width, height, None)
}

/// Builds every map, taking the depth plane from a model when one is supplied.
///
/// The supplied plane may be any size (a depth model works at its own input
/// resolution); it is resampled to the map grid with nearest-neighbour addressing,
/// which keeps the ordering the model produced without inventing intermediate
/// depths. When `depth` is `None`, the deterministic heuristic is used, so the
/// AI path is additive rather than mandatory.
#[must_use]
pub fn build_maps_with_depth(
    rgb: &[u8],
    width: u32,
    height: u32,
    depth: Option<MapPlane>,
) -> VisualMaps {
    let count = (width * height) as usize;
    if rgb.len() < count * 3 {
        // A caller passing a short buffer gets an empty map set rather than an
        // out-of-bounds panic; the pipeline always validates its own buffer.
        return VisualMaps::empty(width, height);
    }
    let mut lum = vec![0_u8; count];
    for (index, sample) in lum.iter_mut().enumerate() {
        let base = index * 3;
        *sample = luminance(rgb[base], rgb[base + 1], rgb[base + 2]);
    }

    // Sobel edge magnitude on luminance.
    let mut edge = vec![0_u8; count];
    for y in 1..height.saturating_sub(1) {
        for x in 1..width.saturating_sub(1) {
            let at = |dx: i32, dy: i32| {
                let px = (x as i32 + dx) as u32;
                let py = (y as i32 + dy) as u32;
                f32::from(lum[(py * width + px) as usize])
            };
            let gx =
                -at(-1, -1) - 2.0 * at(-1, 0) - at(-1, 1) + at(1, -1) + 2.0 * at(1, 0) + at(1, 1);
            let gy =
                -at(-1, -1) - 2.0 * at(0, -1) - at(1, -1) + at(-1, 1) + 2.0 * at(0, 1) + at(1, 1);
            let magnitude = (gx * gx + gy * gy).sqrt() / 8.0;
            edge[(y * width + x) as usize] = magnitude.clamp(0.0, 255.0) as u8;
        }
    }

    // Highlight: bright and locally contrasty.
    let mut highlight = vec![0_u8; count];
    for index in 0..count {
        let brightness = f32::from(lum[index]) / 255.0;
        let detail = f32::from(edge[index]) / 255.0;
        let score = (brightness - 0.55).max(0.0) / 0.45 * (0.45 + 0.55 * detail);
        highlight[index] = (score.clamp(0.0, 1.0) * 255.0) as u8;
    }

    // Saliency: centre weight against contrast. A heuristic, not segmentation.
    let mut saliency = vec![0_u8; count];
    let cx = width as f32 / 2.0;
    let cy = height as f32 / 2.0;
    let max_distance = (cx * cx + cy * cy).sqrt().max(1.0);
    for y in 0..height {
        for x in 0..width {
            let index = (y * width + x) as usize;
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let centre = 1.0 - ((dx * dx + dy * dy).sqrt() / max_distance).clamp(0.0, 1.0);
            let contrast = f32::from(edge[index]) / 255.0;
            let brightness = f32::from(lum[index]) / 255.0;
            let score = 0.45 * centre + 0.40 * contrast + 0.15 * brightness;
            saliency[index] = (score.clamp(0.0, 1.0) * 255.0) as u8;
        }
    }

    // Depth: a model's plane wins; otherwise the deterministic fallback. The plane
    // is resampled to the map grid, so a model that works at 518x518 lands on the
    // 320-wide cache without changing the renderer's contract.
    let depth = match depth {
        Some(plane) => resample_plane(&plane, width, height).data,
        None => crate::heuristic::LuminanceHeuristic::from_luminance(&lum, width, height).data,
    };

    // Detail is measured **relative to this image**: the reference is the 90th
    // percentile of its own edge magnitude, so a soft painting and a crisp photo
    // both produce a usable protection signal. An absolute threshold (edge/255)
    // made protection effectively zero on the first real wallpaper: soft artwork
    // never reaches 0.35 of full scale, so nothing was protected.
    // A floor of 24 keeps a truly flat image (where the 90th percentile is only a
    // few levels of dither) from being treated as maximally detailed. The knee at 6
    // removes sensor/gradient noise from the numerator.
    let detail_reference = percentile(&edge, 0.90).max(24) as f32;
    let detail_of = |value: u8| {
        ((f32::from(value) - EDGE_KNEE).max(0.0) / (detail_reference - EDGE_KNEE)).clamp(0.0, 1.0)
    };

    // Particle-safe: dark, low detail, low attention. Darkness dominates, because a
    // bright flower bed is a bad place for a bright dot whatever its detail.
    let mut particle_safe = vec![0_u8; count];
    for index in 0..count {
        let darkness = 1.0 - f32::from(lum[index]) / 255.0;
        let flat = 1.0 - detail_of(edge[index]);
        let attention = f32::from(saliency[index]) / 255.0;
        let score = darkness * (0.55 + 0.45 * flat) * (1.0 - 0.4 * attention);
        particle_safe[index] = (score.clamp(0.0, 1.0) * 255.0) as u8;
    }

    // Protect: detail and specular brightness are what look wrong when displaced.
    // Saliency is deliberately **not** used here: its centre-weighting term makes
    // almost every photograph "important" everywhere, which would stop all motion.
    // With no face or text detection, this errs toward protection: an unprotected
    // face is a worse outcome than a still background.
    let mut protect = vec![0_u8; count];
    for index in 0..count {
        let detail = detail_of(edge[index]);
        let bright = (f32::from(highlight[index]) / 255.0).clamp(0.0, 1.0);
        let score = detail.mul_add(0.70, bright * 0.30);
        protect[index] = (score * 1.15).clamp(0.0, 1.0).mul_add(255.0, 0.0) as u8;
    }

    VisualMaps {
        luminance: MapPlane::new(width, height, lum),
        edge: MapPlane::new(width, height, edge),
        highlight: MapPlane::new(width, height, highlight),
        saliency: MapPlane::new(width, height, saliency),
        depth: MapPlane::new(width, height, depth),
        particle_safe: MapPlane::new(width, height, particle_safe),
        protect: MapPlane::new(width, height, protect),
    }
}

/// Edge magnitude below this is treated as no detail at all.
///
/// A one-level ramp or dither produces a small non-zero Sobel response; without a
/// knee, a flat gradient would look as detailed as a sharp photograph once
/// normalised against its own tiny 90th percentile.
const EDGE_KNEE: f32 = 6.0;

/// Resamples a plane to a new grid with nearest-neighbour addressing.
///
/// Used for a depth plane produced at the model's input resolution. Nearest
/// neighbour is deliberate: interpolating depth invents intermediate distances
/// across an occlusion boundary, which is exactly where a wrong value is most
/// visible when the layer moves.
pub(crate) fn resample_plane(plane: &MapPlane, width: u32, height: u32) -> MapPlane {
    if plane.width == width && plane.height == height {
        return plane.clone();
    }
    if plane.width == 0 || plane.height == 0 || width == 0 || height == 0 {
        return MapPlane::new(width, height, vec![0; (width * height) as usize]);
    }
    let mut data = vec![0_u8; (width * height) as usize];
    for y in 0..height {
        let source_y = ((u64::from(y) * u64::from(plane.height)) / u64::from(height))
            .min(u64::from(plane.height - 1)) as u32;
        for x in 0..width {
            let source_x = ((u64::from(x) * u64::from(plane.width)) / u64::from(width))
                .min(u64::from(plane.width - 1)) as u32;
            data[(y * width + x) as usize] =
                plane.data[(source_y * plane.width + source_x) as usize];
        }
    }
    MapPlane::new(width, height, data)
}

/// The value at `fraction` of the distribution, using a 256-bin histogram.
///
/// Deterministic and allocation-bounded: a 4K image reduces to the same 256 bins
/// as a thumbnail. Used to make "detailed" relative to the image rather than to
/// an absolute edge magnitude.
fn percentile(data: &[u8], fraction: f32) -> u8 {
    if data.is_empty() {
        return 0;
    }
    let mut histogram = [0_u32; 256];
    for &value in data {
        histogram[usize::from(value)] += 1;
    }
    let target = (data.len() as f32 * fraction.clamp(0.0, 1.0)) as u32;
    let mut running = 0_u32;
    for (value, count) in histogram.iter().enumerate() {
        running += count;
        if running >= target {
            return value as u8;
        }
    }
    255
}

/// Separable box blur with the given radius.
pub(crate) fn box_blur(source: &[u8], width: u32, height: u32, radius: u32) -> Vec<u8> {
    let mut horizontal = vec![0_u8; source.len()];
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0_u32;
            let mut count = 0_u32;
            let start = x.saturating_sub(radius);
            let end = (x + radius).min(width - 1);
            for sx in start..=end {
                sum += u32::from(source[(y * width + sx) as usize]);
                count += 1;
            }
            horizontal[(y * width + x) as usize] = (sum / count.max(1)) as u8;
        }
    }

    let mut vertical = vec![0_u8; source.len()];
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0_u32;
            let mut count = 0_u32;
            let start = y.saturating_sub(radius);
            let end = (y + radius).min(height - 1);
            for sy in start..=end {
                sum += u32::from(horizontal[(sy * width + x) as usize]);
                count += 1;
            }
            vertical[(y * width + x) as usize] = (sum / count.max(1)) as u8;
        }
    }

    vertical
}

/// Extracts up to `colours` dominant colours by coarse quantisation.
///
/// Coarse bins (4 bits per channel) then ranked by population. Deterministic:
/// ties break by bin index, never by hash-map iteration order.
#[must_use]
pub fn palette(rgb: &[u8], colours: usize) -> Vec<[u8; 3]> {
    let mut bins = vec![0_u32; 16 * 16 * 16];
    for [red, green, blue] in rgb.as_chunks::<3>().0 {
        let r = usize::from(red >> 4);
        let g = usize::from(green >> 4);
        let b = usize::from(blue >> 4);
        bins[(r << 8) | (g << 4) | b] += 1;
    }

    let mut ranked: Vec<(usize, u32)> = bins.into_iter().enumerate().collect();
    // Population first, then bin index for a stable order.
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    ranked
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .take(colours.max(1))
        .map(|(bin, _)| {
            let r = ((bin >> 8) & 0xF) as u8;
            let g = ((bin >> 4) & 0xF) as u8;
            let b = (bin & 0xF) as u8;
            // Centre of the bin.
            [(r << 4) | 0x8, (g << 4) | 0x8, (b << 4) | 0x8]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, value: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::with_capacity((width * height * 3) as usize);
        for _ in 0..width * height {
            out.extend_from_slice(&value);
        }
        out
    }

    #[test]
    fn a_uniform_image_has_no_detail_and_constant_luminance() {
        let rgb = solid(32, 32, [128, 128, 128]);
        let maps = build_maps(&rgb, 32, 32);
        assert!((maps.luminance.mean() - 128.0).abs() < 1.0);
        assert!(maps.edge.mean() < 1.0, "flat image must have no edges");
        assert!(maps.saliency.mean() < 200.0);
    }

    #[test]
    fn depth_is_finite_and_full_range_for_a_gradient() {
        let width = 64;
        let height = 16;
        let mut rgb = Vec::new();
        for _y in 0..height {
            for x in 0..width {
                let value = ((x * 255) / (width - 1)) as u8;
                rgb.extend_from_slice(&[value, value, value]);
            }
        }
        let maps = build_maps(&rgb, width, height);
        assert_eq!(maps.depth.data.len(), (width * height) as usize);
        let min = *maps.depth.data.iter().min().expect("non-empty");
        let max = *maps.depth.data.iter().max().expect("non-empty");
        assert!(max > 200, "bright end should be near 1.0, got {max}");
        assert!(min < 55, "dark end should be near 0.0, got {min}");
    }

    #[test]
    fn a_bright_edge_raises_edge_and_protect() {
        let width = 16;
        let height = 8;
        let mut rgb = Vec::new();
        for _y in 0..height {
            for x in 0..width {
                let value = if x < width / 2 { 0 } else { 255 };
                rgb.extend_from_slice(&[value, value, value]);
            }
        }
        let maps = build_maps(&rgb, width, height);
        assert!(maps.edge.mean() > 5.0, "edge map should respond");
        let middle = maps.protect.sample(0.5, 0.5);
        assert!(
            middle > 128,
            "a hard boundary must be strongly protected, got {middle}"
        );
    }

    #[test]
    fn protection_is_relative_to_the_image_and_covers_detail() {
        // A busy checkerboard: the sharp cells must be protected.
        let width = 64;
        let height = 64;
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let value = if (x / 2 + y / 2) % 2 == 0 { 20 } else { 235 };
                rgb.extend_from_slice(&[value, value, value]);
            }
        }
        let maps = build_maps(&rgb, width, height);
        let protected = maps.protect.data.iter().filter(|&&v| v > 128).count();
        let fraction = protected as f32 / maps.protect.data.len() as f32;
        assert!(
            fraction > 0.10,
            "a checkerboard must be substantially protected, got {fraction}"
        );

        // A soft gradient has no fine detail, so it must not be.
        let mut smooth = Vec::new();
        for _ in 0..height {
            for x in 0..width {
                let value = (x * 255 / (width - 1)) as u8;
                smooth.extend_from_slice(&[value, value, value]);
            }
        }
        let maps = build_maps(&smooth, width, height);
        let protected = maps.protect.data.iter().filter(|&&v| v > 128).count();
        let fraction = protected as f32 / maps.protect.data.len() as f32;
        assert!(
            fraction < 0.10,
            "a smooth gradient should stay mostly free, got {fraction}"
        );
    }

    #[test]
    fn particles_are_excluded_from_bright_busy_regions() {
        let width = 32;
        let height = 16;
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                // Left: dark and flat. Right: bright checkerboard.
                if x < width / 2 {
                    rgb.extend_from_slice(&[6, 6, 10]);
                } else {
                    let value = if (x + y) % 2 == 0 { 250 } else { 210 };
                    rgb.extend_from_slice(&[value, value, value]);
                }
            }
        }
        let maps = build_maps(&rgb, width, height);
        let dark = maps.particle_safe.sample(0.2, 0.5);
        let bright = maps.particle_safe.sample(0.8, 0.5);
        assert!(
            dark > 140,
            "dark flat area should allow particles, got {dark}"
        );
        assert!(
            bright < 100,
            "bright busy area must not allow particles, got {bright}"
        );
    }

    #[test]
    fn particle_safe_prefers_dark_flat_areas() {
        let width = 32;
        let height = 8;
        let mut rgb = Vec::new();
        for _y in 0..height {
            for x in 0..width {
                // Left half dark, right half bright noise.
                if x < width / 2 {
                    rgb.extend_from_slice(&[4, 4, 8]);
                } else {
                    let v = if (x + _y) % 2 == 0 { 240 } else { 20 };
                    rgb.extend_from_slice(&[v, v, v]);
                }
            }
        }
        let maps = build_maps(&rgb, width, height);
        let dark = maps.particle_safe.sample(0.2, 0.5);
        let busy = maps.particle_safe.sample(0.8, 0.5);
        assert!(dark > busy, "dark flat {dark} should exceed busy {busy}");
    }

    #[test]
    fn maps_are_the_requested_size() {
        let maps = build_maps(&solid(12, 5, [1, 2, 3]), 12, 5);
        for plane in [
            &maps.luminance,
            &maps.edge,
            &maps.highlight,
            &maps.saliency,
            &maps.depth,
            &maps.particle_safe,
            &maps.protect,
        ] {
            assert_eq!(plane.width, 12);
            assert_eq!(plane.height, 5);
            assert_eq!(plane.data.len(), 60);
        }
    }

    #[test]
    fn sampling_outside_the_plane_clamps() {
        let maps = build_maps(&solid(4, 4, [9, 9, 9]), 4, 4);
        let _ = maps.depth.sample(-1.0, -1.0);
        let _ = maps.depth.sample(2.0, 2.0);
        assert_eq!(maps.luminance.sample(0.5, 0.5), 9);
    }

    #[test]
    fn palette_ranks_by_population_and_is_deterministic() {
        let mut rgb = Vec::new();
        for _ in 0..100 {
            rgb.extend_from_slice(&[250, 10, 10]);
        }
        for _ in 0..10 {
            rgb.extend_from_slice(&[10, 10, 250]);
        }
        let first = palette(&rgb, 2);
        let second = palette(&rgb, 2);
        assert_eq!(first, second, "palette must be deterministic");
        assert_eq!(first.len(), 2);
        // The dominant red bin comes first.
        assert!(first[0][0] > first[0][2], "got {:?}", first[0]);
    }

    #[test]
    fn palette_of_an_empty_buffer_is_empty() {
        assert!(palette(&[], 4).is_empty());
    }

    #[test]
    fn downsample_preserves_aspect_and_averages() {
        let width = 40;
        let height = 20;
        let rgb = solid(width, height, [100, 100, 100]);
        let small = downsample(&rgb, width, height, 10);
        // 40 -> 10 is a factor of 4, so the height becomes 5.
        assert_eq!(small.len(), 10 * 5 * 3);
        assert!(small.iter().all(|&v| v == 100));
    }

    #[test]
    fn depth_info_is_labelled_as_a_heuristic() {
        let info = DepthInfo::heuristic(35);
        assert_eq!(info.source, DepthSource::Heuristic);
        assert!(info.model_id.contains("heuristic"));
        assert!(info.model_version.is_empty(), "no model was used");
    }
}
