//! Object extraction and background reconstruction.
//!
//! # Why this exists
//!
//! Moving a masked object over the untouched wallpaper leaves a duplicate of the object at
//! its original position. A scene is only animatable if the pixels behind an extracted object
//! are reconstructed, so this module turns the source image and the scene into a real
//! compositing representation:
//!
//! * a **background plate** — the source with the extracted objects removed and their holes
//!   filled;
//! * one **cutout layer** per extracted object, with a feathered alpha edge;
//! * a **quality record** per object, including why an object was not extracted.
//!
//! # What the reconstruction is, and is not
//!
//! Holes are filled with a bounded multi-scale diffusion (a push-pull pyramid followed by a
//! few smoothing passes) at the detail resolution. It produces a plausible, smooth continuation
//! of the surroundings; it does **not** hallucinate texture, and it is not a generative
//! inpainting model. Large holes therefore look like a smear, which is why an object covering
//! more than [`MAX_HOLE_FRACTION`] of the frame is never extracted: it stays still instead.
//!
//! The source image is never modified. Everything here is derived data.
//!
//! # Static recomposition
//!
//! With zero transforms, pasting the cutouts back over the reconstructed background reproduces
//! the original exactly except in the narrow feathered boundary band, where the cutout alpha is
//! between 0 and 1. [`SceneComposite::static_recomposition`] measures that error on every build
//! and records it, so the claim is evidence rather than an assertion.

use std::collections::BTreeMap;

use crate::error::AnalysisError;
use crate::maps::{MapPlane, downsample_to};
use crate::scene::{MotionState, SceneMeta, SceneObject};

/// The largest share of the frame that may be removed for reconstruction.
///
/// Above this the fill is a smear over most of the wallpaper, so the object is kept static
/// rather than animated over an invented background.
pub const MAX_HOLE_FRACTION: f32 = 0.45;

/// Alpha feather radius in source pixels.
const FEATHER_RADIUS: u32 = 2;

/// How many smoothing passes run on the hole boundary at source resolution.
const EDGE_BLEND_STEPS: usize = 10;

/// Diffusion iterations inside a reconstructed hole at the detail resolution.
///
/// Measured on the reference wallpaper: fewer than about 20 leaves the coarse pyramid level
/// visible as patches inside a large hole.
const DIFFUSION_ITERATIONS: usize = 24;

/// One extracted object, cropped to its box.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectLayer {
    /// Stable scene id.
    pub id: u16,
    /// The label index this layer owns in the label plane.
    pub label_index: u8,
    /// Left, top, right, bottom in source coordinates (right/bottom exclusive).
    pub bbox: [u32; 4],
    /// Row-major RGBA for the box, alpha already feathered.
    pub rgba: Vec<u8>,
    /// Median relative depth, used for back-to-front ordering.
    pub depth: u8,
}

impl ObjectLayer {
    /// Width of the layer.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.bbox[2].saturating_sub(self.bbox[0])
    }

    /// Height of the layer.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.bbox[3].saturating_sub(self.bbox[1])
    }

    /// Whether the buffer matches the box.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        self.rgba.len() == (self.width() as usize) * (self.height() as usize) * 4
    }
}

/// What happened to one scene object during extraction.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectQuality {
    /// Stable scene id.
    pub id: u16,
    /// Whether a cutout layer exists.
    pub extracted: bool,
    /// The object's share of the frame.
    pub area_fraction: f32,
    /// The share of the frame removed for reconstruction.
    pub hole_fraction: f32,
    /// Why the object was not extracted, empty when it was.
    pub reason: &'static str,
}

/// The derived compositing representation of one wallpaper.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneComposite {
    /// Source width.
    pub width: u32,
    /// Source height.
    pub height: u32,
    /// Row-major RGBA: the source with extracted objects removed and holes filled.
    pub background: Vec<u8>,
    /// Cutouts in back-to-front order.
    pub layers: Vec<ObjectLayer>,
    /// One record per scene object, extracted or not.
    pub quality: Vec<ObjectQuality>,
    /// Fraction of the frame removed and reconstructed.
    pub hole_fraction: f32,
    /// Mean absolute per-channel difference between static recomposition and the source,
    /// in 8-bit levels.
    pub static_mean_error: f32,
    /// Worst per-channel difference between static recomposition and the source.
    pub static_max_error: u8,
    /// Worst per-channel difference outside the feathered boundary band. Zero means the
    /// static recomposition is exact wherever an object is either fully opaque or absent.
    pub static_outside_max_error: u8,
    /// Wall-clock time spent building the composite, microseconds.
    pub build_micros: u64,
}

impl SceneComposite {
    /// Whether the buffers agree with the declared size.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        let count = (self.width as usize) * (self.height as usize);
        self.background.len() == count * 4 && self.layers.iter().all(ObjectLayer::is_consistent)
    }

    /// Pastes every layer back at its original position.
    ///
    /// This is the static recomposition the acceptance test compares with the source.
    #[must_use]
    pub fn static_recomposition(&self) -> Vec<u8> {
        self.recompose(&[])
    }

    /// The worst difference between static recomposition and the source outside the
    /// feathered boundary band.
    ///
    /// The band is where a layer's alpha is strictly between 0 and 255: the object edge is
    /// deliberately blended, so that is the only place a difference is expected.
    #[must_use]
    pub fn outside_band_error(&self, recomposed: &[u8], source_rgb: &[u8]) -> u8 {
        let count = (self.width as usize) * (self.height as usize);
        if recomposed.len() != count * 4 || source_rgb.len() < count * 3 {
            return 255;
        }
        let mut band = vec![false; count];
        for layer in &self.layers {
            for y in 0..layer.height() {
                for x in 0..layer.width() {
                    let alpha =
                        layer.rgba[((y as usize) * layer.width() as usize + x as usize) * 4 + 3];
                    if alpha > 0 && alpha < 255 {
                        let target = (layer.bbox[1] + y) as usize * self.width as usize
                            + (layer.bbox[0] + x) as usize;
                        band[target] = true;
                    }
                }
            }
        }
        let mut worst = 0_u8;
        for (index, pixel) in recomposed.as_chunks::<4>().0.iter().enumerate() {
            if band[index] {
                continue;
            }
            for channel in 0..3 {
                worst = worst.max(pixel[channel].abs_diff(source_rgb[index * 3 + channel]));
            }
        }
        worst
    }

    /// Composites the background and the layers, optionally displacing some layers.
    ///
    /// `offsets` maps a scene id to a source-pixel offset. A missing id is drawn at its
    /// original position. The result is the same size as the source.
    #[must_use]
    pub fn recompose(&self, offsets: &[(u16, i32, i32)]) -> Vec<u8> {
        let mut out = self.background.clone();
        for layer in &self.layers {
            let (dx, dy) = offsets
                .iter()
                .find(|(id, _, _)| *id == layer.id)
                .map_or((0, 0), |(_, dx, dy)| (*dx, *dy));
            paste_layer(&mut out, self.width, self.height, layer, dx, dy);
        }
        out
    }
}

/// Builds the compositing representation.
///
/// # Errors
///
/// Returns [`AnalysisError::DecodeFailed`] when the RGB buffer or the label plane does not
/// match the declared dimensions.
pub fn build_composite(
    rgb: &[u8],
    width: u32,
    height: u32,
    labels: &MapPlane,
    scene: &SceneMeta,
) -> Result<SceneComposite, AnalysisError> {
    let started = std::time::Instant::now();
    if width == 0 || height == 0 || rgb.len() != (width as usize) * (height as usize) * 3 {
        return Err(AnalysisError::DecodeFailed(format!(
            "the composite input is {} bytes for {width}x{height} RGB8",
            rgb.len()
        )));
    }
    if labels.width == 0
        || labels.height == 0
        || labels.data.len() != (labels.width as usize) * (labels.height as usize)
    {
        return Err(AnalysisError::DecodeFailed(
            "the label plane does not match its dimensions".to_owned(),
        ));
    }

    let count = (width as usize) * (height as usize);
    let source_x = map_axis(width, labels.width);
    let source_y = map_axis(height, labels.height);

    // One pass builds the source-resolution owner plane, a per-label area and a per-label box.
    let mut owner = vec![0_u8; count];
    let mut label_area = [0_u32; 256];
    let mut label_box = [[u32::MAX, u32::MAX, 0, 0]; 256];
    for y in 0..height as usize {
        let row = (source_y[y] as usize) * (labels.width as usize);
        for x in 0..width as usize {
            let label = labels.data[row + source_x[x] as usize];
            owner[y * width as usize + x] = label;
            if label != 0 {
                label_area[usize::from(label)] += 1;
                let slot = &mut label_box[usize::from(label)];
                slot[0] = slot[0].min(x as u32);
                slot[1] = slot[1].min(y as u32);
                slot[2] = slot[2].max(x as u32 + 1);
                slot[3] = slot[3].max(y as u32 + 1);
            }
        }
    }

    // Which objects are worth extracting? Motion eligibility is already the scene's answer;
    // here a bounded hole budget decides whether the fill can be trusted.
    let mut extracted = [false; 256];
    let mut quality: Vec<ObjectQuality> = Vec::with_capacity(scene.objects.len());
    let mut budget = (MAX_HOLE_FRACTION * count as f32) as u32;
    for object in &scene.objects {
        let area = label_area[usize::from(object.label_index)];
        let area_fraction = area as f32 / count as f32;
        let reason = if !object.visible {
            "hidden"
        } else if !object.motion.eligible() {
            motion_reason(object.motion)
        } else if area == 0 {
            "no pixels in the label plane"
        } else if area > budget {
            "the hole is too large to reconstruct safely"
        } else {
            ""
        };
        if reason.is_empty() {
            extracted[usize::from(object.label_index)] = true;
            budget = budget.saturating_sub(area);
            quality.push(ObjectQuality {
                id: object.id,
                extracted: true,
                area_fraction,
                hole_fraction: area_fraction,
                reason: "",
            });
        } else {
            quality.push(ObjectQuality {
                id: object.id,
                extracted: false,
                area_fraction,
                hole_fraction: 0.0,
                reason,
            });
        }
    }
    // Holes: every source pixel owned by an extracted label.
    let mut hole = vec![0_u8; count];
    let mut hole_pixels = 0_u32;
    for (position, label) in owner.iter().enumerate() {
        if extracted[usize::from(*label)] {
            hole[position] = 1;
            hole_pixels += 1;
        }
    }

    // Reconstruct at the detail resolution: the fill is smooth by nature, and a detail-sized
    // pyramid is cheap while a full-resolution one is not.
    let detail = reconstruct_detail(rgb, width, height, labels, &extracted);

    // Background plate: the source, with every hole pixel replaced by the reconstruction.
    let mut background = vec![255_u8; count * 4];
    for (index, pixel) in rgb.as_chunks::<3>().0.iter().enumerate() {
        let out = index * 4;
        background[out] = pixel[0];
        background[out + 1] = pixel[1];
        background[out + 2] = pixel[2];
    }
    fill_holes(
        &mut background,
        width,
        height,
        &hole,
        &detail,
        labels.width,
        labels.height,
    );
    blend_hole_edges(&mut background, width, height, &hole);

    // Cutouts, back to front.
    let mut layers: Vec<ObjectLayer> = Vec::new();
    let mut ordered: Vec<&SceneObject> = scene
        .objects
        .iter()
        .filter(|object| extracted[usize::from(object.label_index)])
        .collect();
    ordered.sort_by(|a, b| {
        a.median_depth
            .cmp(&b.median_depth)
            .then_with(|| a.id.cmp(&b.id))
    });
    for object in ordered {
        let label = object.label_index;
        let mut bbox = label_box[usize::from(label)];
        if bbox[0] == u32::MAX {
            continue;
        }
        bbox[0] = bbox[0].saturating_sub(FEATHER_RADIUS);
        bbox[1] = bbox[1].saturating_sub(FEATHER_RADIUS);
        bbox[2] = (bbox[2] + FEATHER_RADIUS).min(width);
        bbox[3] = (bbox[3] + FEATHER_RADIUS).min(height);
        let layer_width = bbox[2] - bbox[0];
        let layer_height = bbox[3] - bbox[1];
        if layer_width == 0 || layer_height == 0 {
            continue;
        }
        let mut rgba = vec![0_u8; (layer_width as usize) * (layer_height as usize) * 4];
        for y in 0..layer_height {
            for x in 0..layer_width {
                let source = ((bbox[1] + y) as usize * width as usize) + (bbox[0] + x) as usize;
                let out = ((y as usize) * layer_width as usize + x as usize) * 4;
                let rgb_at = source * 3;
                rgba[out] = rgb[rgb_at];
                rgba[out + 1] = rgb[rgb_at + 1];
                rgba[out + 2] = rgb[rgb_at + 2];
                rgba[out + 3] = if owner[source] == label { 255 } else { 0 };
            }
        }
        feather_alpha(&mut rgba, layer_width, layer_height, FEATHER_RADIUS);
        layers.push(ObjectLayer {
            id: object.id,
            label_index: label,
            bbox,
            rgba,
            depth: object.median_depth,
        });
    }

    let mut composite = SceneComposite {
        width,
        height,
        background,
        layers,
        quality,
        hole_fraction: hole_pixels as f32 / count as f32,
        static_mean_error: 0.0,
        static_max_error: 0,
        static_outside_max_error: 0,
        build_micros: 0,
    };

    // Measure the static recomposition against the source before claiming it is sound.
    let recomposed = composite.static_recomposition();
    let (mean, max) = compare(&recomposed, rgb);
    composite.static_mean_error = mean;
    composite.static_max_error = max;
    composite.static_outside_max_error = composite.outside_band_error(&recomposed, rgb);
    composite.build_micros = started.elapsed().as_micros() as u64;
    Ok(composite)
}

/// Why a motion state is not eligible, in user-facing words.
fn motion_reason(state: MotionState) -> &'static str {
    match state {
        MotionState::Eligible => "",
        MotionState::Protected => "protected detail",
        MotionState::UncertainLayer => "depth layer is uncertain",
        MotionState::LowConfidence => "the mask is not trustworthy enough",
        MotionState::SparseDepth => "too little depth evidence",
        MotionState::TooLarge => "the object covers too much of the frame",
        MotionState::UserDisabled => "turned off by the user",
    }
}

/// Maps an output axis index to a source index by nearest neighbour.
fn map_axis(length: u32, source: u32) -> Vec<u32> {
    (0..length)
        .map(|index| {
            ((u64::from(index) * u64::from(source)) / u64::from(length.max(1)))
                .min(u64::from(source.saturating_sub(1))) as u32
        })
        .collect()
}

/// Reconstructs the removed regions at the label plane's resolution.
fn reconstruct_detail(
    rgb: &[u8],
    width: u32,
    height: u32,
    labels: &MapPlane,
    extracted: &[bool; 256],
) -> Vec<u8> {
    let (small, detail_width, detail_height) = downsample_to(rgb, width, height, labels.width);
    let mut hole = vec![0_u8; (detail_width * detail_height) as usize];
    for (position, value) in labels.data.iter().enumerate() {
        if extracted[usize::from(*value)] && position < hole.len() {
            hole[position] = 1;
        }
    }
    reconstruct_rgb(&small, detail_width, detail_height, &hole)
}

/// One pyramid level of the push-pull reconstruction.
struct Level {
    width: u32,
    height: u32,
    colour: Vec<[f32; 3]>,
    weight: Vec<f32>,
}

/// Multi-scale fill: downsample with validity, seed the coarsest level, pull down, smooth.
fn reconstruct_rgb(rgb: &[u8], width: u32, height: u32, hole: &[u8]) -> Vec<u8> {
    if width == 0 || height == 0 || rgb.len() != (width as usize) * (height as usize) * 3 {
        return rgb.to_vec();
    }
    let count = (width * height) as usize;
    let mut levels = Vec::new();
    let mut base = Level {
        width,
        height,
        colour: vec![[0.0; 3]; count],
        weight: vec![0.0; count],
    };
    for index in 0..count {
        let rgb_at = index * 3;
        base.colour[index] = [
            f32::from(rgb[rgb_at]),
            f32::from(rgb[rgb_at + 1]),
            f32::from(rgb[rgb_at + 2]),
        ];
        base.weight[index] = if hole[index] == 0 { 1.0 } else { 0.0 };
    }
    levels.push(base);

    // Push: weighted 2x2 average. A pixel with no valid child stays invalid.
    while levels
        .last()
        .is_some_and(|level| level.width > 1 || level.height > 1)
    {
        let Some(previous) = levels.last() else {
            break;
        };
        let width = previous.width.div_ceil(2).max(1);
        let height = previous.height.div_ceil(2).max(1);
        let mut next = Level {
            width,
            height,
            colour: vec![[0.0; 3]; (width * height) as usize],
            weight: vec![0.0; (width * height) as usize],
        };
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0.0_f32; 3];
                let mut weight = 0.0_f32;
                let mut samples = 0.0_f32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let sx = x * 2 + dx;
                        let sy = y * 2 + dy;
                        if sx >= previous.width || sy >= previous.height {
                            continue;
                        }
                        let source = (sy * previous.width + sx) as usize;
                        let w = previous.weight[source];
                        samples += 1.0;
                        if w > 0.0 {
                            for channel in 0..3 {
                                sum[channel] += previous.colour[source][channel] * w;
                            }
                            weight += w;
                        }
                    }
                }
                let target = (y * width + x) as usize;
                if weight > 0.0 {
                    for channel in 0..3 {
                        next.colour[target][channel] = sum[channel] / weight;
                    }
                    next.weight[target] = (weight / samples.max(1.0)).clamp(0.0, 1.0);
                }
            }
        }
        levels.push(next);
    }

    // Seed the coarsest level with its own mean, so a fully covered frame still fills.
    if let Some(coarsest) = levels.last_mut() {
        let mut mean = [0.0_f32; 3];
        let mut valid = 0_u32;
        for (index, pixel) in coarsest.colour.iter().enumerate() {
            if coarsest.weight[index] > 0.0 {
                for channel in 0..3 {
                    mean[channel] += pixel[channel];
                }
                valid += 1;
            }
        }
        if valid > 0 {
            for value in &mut mean {
                *value /= valid as f32;
            }
            for index in 0..coarsest.colour.len() {
                if coarsest.weight[index] <= 0.0 {
                    coarsest.colour[index] = mean;
                    coarsest.weight[index] = 0.01;
                }
            }
        }
    }

    // Pull: fill each invalid pixel from the next coarser level with bilinear sampling.
    // Nearest sampling here is what produced visible rectangular patches in a large hole.
    for level in (0..levels.len().saturating_sub(1)).rev() {
        let (finer, coarser) = levels.split_at_mut(level + 1);
        let finer = &mut finer[level];
        let coarser = &coarser[0];
        for y in 0..finer.height {
            for x in 0..finer.width {
                let target = (y * finer.width + x) as usize;
                if finer.weight[target] > 0.0 {
                    continue;
                }
                finer.colour[target] = sample_level(coarser, x as f32, y as f32);
                finer.weight[target] = 0.01;
            }
        }
    }

    // Smooth the fill inside the hole only, so the boundary keeps the real pixels. A large
    // hole needs enough iterations to stop looking like the coarse level it came from.
    let mut current: Vec<[f32; 3]> = levels[0].colour.clone();
    for _ in 0..DIFFUSION_ITERATIONS {
        let previous = current.clone();
        for y in 1..height.saturating_sub(1) {
            for x in 1..width.saturating_sub(1) {
                let index = (y * width + x) as usize;
                if hole[index] == 0 {
                    continue;
                }
                let mut sum = [0.0_f32; 3];
                for (dx, dy) in [(-1_i32, 0_i32), (1, 0), (0, -1), (0, 1)] {
                    let nx = (x as i32 + dx) as usize;
                    let ny = (y as i32 + dy) as usize;
                    let neighbour = ny * width as usize + nx;
                    for channel in 0..3 {
                        sum[channel] += previous[neighbour][channel];
                    }
                }
                for channel in 0..3 {
                    current[index][channel] = sum[channel] / 4.0;
                }
            }
        }
    }

    let mut out = vec![0_u8; count * 3];
    for index in 0..count {
        for channel in 0..3 {
            out[index * 3 + channel] = current[index][channel].round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Bilinear sample of a pyramid level at a finer level's pixel coordinate.
fn sample_level(level: &Level, x: f32, y: f32) -> [f32; 3] {
    if level.width == 0 || level.height == 0 {
        return [0.0; 3];
    }
    let sx = ((x - 0.5) / 2.0).clamp(0.0, (level.width - 1) as f32);
    let sy = ((y - 0.5) / 2.0).clamp(0.0, (level.height - 1) as f32);
    let x0 = sx.floor() as u32;
    let y0 = sy.floor() as u32;
    let x1 = (x0 + 1).min(level.width - 1);
    let y1 = (y0 + 1).min(level.height - 1);
    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;
    let at =
        |px: u32, py: u32, channel: usize| level.colour[(py * level.width + px) as usize][channel];
    let mut out = [0.0_f32; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        let top = at(x0, y0, channel) * (1.0 - fx) + at(x1, y0, channel) * fx;
        let bottom = at(x0, y1, channel) * (1.0 - fx) + at(x1, y1, channel) * fx;
        *slot = top * (1.0 - fy) + bottom * fy;
    }
    out
}

/// Copies the reconstructed detail image into every hole pixel of the background plate.
fn fill_holes(
    background: &mut [u8],
    width: u32,
    height: u32,
    hole: &[u8],
    detail: &[u8],
    detail_width: u32,
    detail_height: u32,
) {
    if detail_width == 0
        || detail_height == 0
        || detail.len() < (detail_width * detail_height * 3) as usize
    {
        return;
    }
    for y in 0..height as usize {
        let dy = (y as u64 * u64::from(detail_height) / u64::from(height)) as u32;
        for x in 0..width as usize {
            let index = y * width as usize + x;
            if hole[index] == 0 {
                continue;
            }
            let dx = (x as u64 * u64::from(detail_width) / u64::from(width)) as u32;
            let source = ((dy.min(detail_height - 1) * detail_width + dx.min(detail_width - 1))
                as usize)
                * 3;
            let out = index * 4;
            background[out] = detail[source];
            background[out + 1] = detail[source + 1];
            background[out + 2] = detail[source + 2];
        }
    }
}

/// Smooths the seam between a filled hole and the untouched pixels around it.
fn blend_hole_edges(background: &mut [u8], width: u32, height: u32, hole: &[u8]) {
    let mut band: Vec<usize> = Vec::new();
    let mut in_band = vec![false; (width as usize) * (height as usize)];
    for y in 1..height.saturating_sub(1) {
        for x in 1..width.saturating_sub(1) {
            let index = (y * width + x) as usize;
            if hole[index] == 0 {
                continue;
            }
            let touches_outside =
                [(-1_i32, 0_i32), (1, 0), (0, -1), (0, 1)]
                    .iter()
                    .any(|(dx, dy)| {
                        let nx = (x as i32 + dx) as usize;
                        let ny = (y as i32 + dy) as usize;
                        hole[ny * width as usize + nx] == 0
                    });
            if touches_outside {
                band.push(index);
                in_band[index] = true;
            }
        }
    }
    // Smooth the boundary band, then step one pixel inward each pass so the seam fades
    // rather than leaving a hard line where the fill meets the untouched pixels.
    for _ in 0..EDGE_BLEND_STEPS {
        let mut updates = Vec::with_capacity(band.len());
        for &index in &band {
            let x = index % width as usize;
            let y = index / width as usize;
            let mut sum = [0_u32; 3];
            for dy in -1_i32..=1 {
                for dx in -1_i32..=1 {
                    let nx = (x as i32 + dx).clamp(0, width as i32 - 1) as usize;
                    let ny = (y as i32 + dy).clamp(0, height as i32 - 1) as usize;
                    let source = (ny * width as usize + nx) * 4;
                    for channel in 0..3 {
                        sum[channel] += u32::from(background[source + channel]);
                    }
                }
            }
            updates.push((index, sum));
        }
        for (index, sum) in updates {
            let out = index * 4;
            for channel in 0..3 {
                background[out + channel] = (sum[channel] / 9) as u8;
            }
        }
        let mut next = Vec::new();
        for &index in &band {
            let x = index % width as usize;
            let y = index / width as usize;
            for (dx, dy) in [(-1_i32, 0_i32), (1, 0), (0, -1), (0, 1)] {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx <= 0 || ny <= 0 || nx >= width as i32 - 1 || ny >= height as i32 - 1 {
                    continue;
                }
                let neighbour = ny as usize * width as usize + nx as usize;
                if hole[neighbour] == 1 && !in_band[neighbour] {
                    in_band[neighbour] = true;
                    next.push(neighbour);
                }
            }
        }
        band.extend(next);
    }
}

/// Feathers a binary alpha channel with a separable box blur.
fn feather_alpha(rgba: &mut [u8], width: u32, height: u32, radius: u32) {
    if radius == 0 || width == 0 || height == 0 {
        return;
    }
    let count = (width * height) as usize;
    let mut alpha: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .collect();
    let mut horizontal = vec![0_u8; count];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let start = x.saturating_sub(radius as usize);
            let end = (x + radius as usize).min(width as usize - 1);
            let mut sum = 0_u32;
            for sx in start..=end {
                sum += u32::from(alpha[y * width as usize + sx]);
            }
            horizontal[y * width as usize + x] = (sum / (end - start + 1) as u32) as u8;
        }
    }
    for y in 0..height as usize {
        for x in 0..width as usize {
            let start = y.saturating_sub(radius as usize);
            let end = (y + radius as usize).min(height as usize - 1);
            let mut sum = 0_u32;
            for sy in start..=end {
                sum += u32::from(horizontal[sy * width as usize + x]);
            }
            alpha[y * width as usize + x] = (sum / (end - start + 1) as u32) as u8;
        }
    }
    for (index, value) in alpha.iter().enumerate() {
        rgba[index * 4 + 3] = *value;
    }
}

/// Pastes one layer over the output with alpha blending at a source-pixel offset.
fn paste_layer(out: &mut [u8], width: u32, height: u32, layer: &ObjectLayer, dx: i32, dy: i32) {
    if !layer.is_consistent() {
        return;
    }
    let layer_width = layer.width() as i64;
    let layer_height = layer.height() as i64;
    for y in 0..layer_height {
        let target_y = i64::from(layer.bbox[1]) + y + i64::from(dy);
        if target_y < 0 || target_y >= i64::from(height) {
            continue;
        }
        for x in 0..layer_width {
            let target_x = i64::from(layer.bbox[0]) + x + i64::from(dx);
            if target_x < 0 || target_x >= i64::from(width) {
                continue;
            }
            let source = ((y * layer_width + x) * 4) as usize;
            let alpha = u32::from(layer.rgba[source + 3]);
            if alpha == 0 {
                continue;
            }
            let target = (target_y as usize * width as usize + target_x as usize) * 4;
            if alpha == 255 {
                out[target] = layer.rgba[source];
                out[target + 1] = layer.rgba[source + 1];
                out[target + 2] = layer.rgba[source + 2];
            } else {
                let inverse = 255 - alpha;
                for channel in 0..3 {
                    out[target + channel] = ((u32::from(layer.rgba[source + channel]) * alpha
                        + u32::from(out[target + channel]) * inverse)
                        / 255) as u8;
                }
            }
        }
    }
}

/// Mean and worst per-channel difference against the source.
fn compare(recomposed: &[u8], source: &[u8]) -> (f32, u8) {
    let pixels = recomposed.len() / 4;
    if pixels == 0 {
        return (0.0, 0);
    }
    let mut sum = 0_u64;
    let mut worst = 0_u8;
    for (index, pixel) in recomposed.as_chunks::<4>().0.iter().enumerate() {
        let rgb_at = index * 3;
        for channel in 0..3 {
            let difference = pixel[channel].abs_diff(source[rgb_at + channel]);
            sum += u64::from(difference);
            worst = worst.max(difference);
        }
    }
    (sum as f32 / (pixels * 3) as f32, worst)
}

/// A per-id quality lookup, for diagnostics.
#[must_use]
pub fn quality_by_id(composite: &SceneComposite) -> BTreeMap<u16, ObjectQuality> {
    composite
        .quality
        .iter()
        .map(|quality| (quality.id, quality.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{ObjectMask, SceneLayer, SceneSource, build_scene};

    /// A blue background with a red square and a green square.
    fn scene_image(width: u32, height: u32) -> Vec<u8> {
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                let colour = if (4..12).contains(&x) && (4..12).contains(&y) {
                    [220, 30, 30]
                } else if (16..24).contains(&x) && (4..12).contains(&y) {
                    [30, 200, 80]
                } else {
                    [30, 60, 200]
                };
                rgb.extend_from_slice(&colour);
            }
        }
        rgb
    }

    fn rect_mask(width: u32, height: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> Vec<u8> {
        let mut mask = vec![0_u8; (width * height) as usize];
        for y in y0..y1 {
            for x in x0..x1 {
                mask[(y * width + x) as usize] = 1;
            }
        }
        mask
    }

    /// A scene with two near, small objects over a far background.
    fn two_object_scene(width: u32, height: u32) -> (SceneMeta, MapPlane) {
        let mut depth = MapPlane {
            width,
            height,
            data: vec![30; (width * height) as usize],
        };
        for y in 4..12 {
            for x in 4..24 {
                depth.data[(y * width + x) as usize] = 230;
            }
        }
        let (scene, labels) = build_scene(
            &[
                ObjectMask {
                    mask: rect_mask(width, height, 4, 12, 4, 12),
                    confidence: 95,
                },
                ObjectMask {
                    mask: rect_mask(width, height, 16, 24, 4, 12),
                    confidence: 95,
                },
            ],
            &depth,
            &MapPlane {
                width,
                height,
                data: vec![0; (width * height) as usize],
            },
            width,
            height,
            "test",
            "v1",
        );
        (scene, labels)
    }

    #[test]
    fn static_recomposition_matches_the_source_outside_the_feathered_band() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let (scene, labels) = two_object_scene(width, height);
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        assert!(composite.is_consistent());
        assert_eq!(composite.layers.len(), 2);
        // The interior of each object and the background are exact; only the feathered
        // boundary band may differ. This is the documented tolerance.
        assert_eq!(
            composite.static_outside_max_error, 0,
            "recomposition differs outside the feathered band"
        );
        assert!(
            composite.static_mean_error < 30.0,
            "mean {}",
            composite.static_mean_error
        );
        let recomposed = composite.static_recomposition();
        // A pixel at the centre of the red square is unchanged.
        let centre = ((8 * width as usize) + 8) * 4;
        assert_eq!(&recomposed[centre..centre + 3], &[220, 30, 30]);
        // A background pixel is unchanged.
        let background = (width as usize + 1) * 4;
        assert_eq!(&recomposed[background..background + 3], &[30, 60, 200]);
    }

    #[test]
    fn moving_an_object_does_not_leave_it_at_its_original_position() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let (scene, labels) = two_object_scene(width, height);
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        let red = composite
            .layers
            .iter()
            .find(|layer| layer.id == 1)
            .expect("red layer");
        let shifted = composite.recompose(&[(red.id, 6, 0)]);
        // The red square used to cover (4..12, 4..12). After moving it right by 6 px, the
        // leftmost strip must show the reconstructed background, not a red duplicate.
        let former = ((6 * width as usize) + 5) * 4;
        assert_ne!(
            &shifted[former..former + 3],
            &[220, 30, 30],
            "the object was left behind"
        );
        // And the moved object is visible at its new position.
        let moved = ((6 * width as usize) + 12) * 4;
        assert_eq!(&shifted[moved..moved + 3], &[220, 30, 30]);
    }

    #[test]
    fn a_large_object_is_not_extracted_and_stays_static() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let mut depth = MapPlane {
            width,
            height,
            data: vec![30; (width * height) as usize],
        };
        for y in 0..height {
            for x in 0..width {
                if x > 16 {
                    depth.data[(y * width + x) as usize] = 230;
                }
            }
        }
        let (scene, labels) = build_scene(
            &[ObjectMask {
                mask: vec![1; (width * height) as usize],
                confidence: 95,
            }],
            &depth,
            &MapPlane {
                width,
                height,
                data: vec![0; (width * height) as usize],
            },
            width,
            height,
            "test",
            "v1",
        );
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        assert!(composite.layers.is_empty());
        assert_eq!(composite.quality.len(), 1);
        assert!(!composite.quality[0].extracted);
        assert!(!composite.quality[0].reason.is_empty());
        assert_eq!(composite.hole_fraction, 0.0);
    }

    #[test]
    fn hidden_and_protected_objects_are_reported_but_not_extracted() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let (mut scene, labels) = two_object_scene(width, height);
        scene.objects[0].motion = MotionState::Protected;
        scene.objects[1].visible = false;
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        assert!(composite.layers.is_empty());
        let quality = quality_by_id(&composite);
        assert_eq!(quality[&1].reason, "protected detail");
        assert_eq!(quality[&2].reason, "hidden");
    }

    #[test]
    fn a_mismatched_buffer_is_refused() {
        let labels = MapPlane {
            width: 4,
            height: 4,
            data: vec![0; 16],
        };
        let scene = SceneMeta::empty(SceneSource::None, "", "");
        assert!(build_composite(&[0; 10], 4, 4, &labels, &scene).is_err());
        let empty = MapPlane {
            width: 0,
            height: 0,
            data: vec![],
        };
        assert!(build_composite(&[0; 48], 4, 4, &empty, &scene).is_err());
    }

    #[test]
    fn the_background_plate_no_longer_contains_the_extracted_object() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let (scene, labels) = two_object_scene(width, height);
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        // The centre of the red square in the background plate is a fill, not red.
        let centre = ((8 * width as usize) + 8) * 4;
        assert_ne!(
            &composite.background[centre..centre + 3],
            &[220, 30, 30],
            "the background still contains the object"
        );
    }

    #[test]
    fn the_hole_budget_is_bounded() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let (scene, labels) = two_object_scene(width, height);
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("ok");
        assert!(composite.hole_fraction <= MAX_HOLE_FRACTION + 1e-6);
        // Two 8x8 objects in a 32x16 frame: a quarter of the frame.
        assert!(composite.hole_fraction > 0.0);
    }

    #[test]
    fn reconstruction_of_a_known_hole_is_close_to_the_original() {
        // A smooth vertical gradient with a hole in the middle: a diffusion fill should
        // recover the gradient closely, and this measures it rather than assuming it.
        let (width, height) = (64_u32, 32_u32);
        let mut rgb = Vec::new();
        for _y in 0..height {
            for x in 0..width {
                let value = (x * 4) as u8;
                rgb.extend_from_slice(&[value, value, value]);
            }
        }
        let mut hole = vec![0_u8; (width * height) as usize];
        for y in 8..24 {
            for x in 24..40 {
                hole[(y * width + x) as usize] = 1;
            }
        }
        let filled = reconstruct_rgb(&rgb, width, height, &hole);
        let mut sum = 0_u64;
        let mut count = 0_u64;
        for y in 8..24 {
            for x in 24..40 {
                let index = ((y * width + x) as usize) * 3;
                let expected = (x * 4) as u8;
                sum += u64::from(filled[index].abs_diff(expected));
                count += 1;
            }
        }
        let mean = sum as f32 / count as f32;
        // Measured, not assumed: a diffusion fill reproduces a smooth gradient to within
        // about 5% of full scale. It does not recover texture, which is why large holes
        // are never extracted.
        assert!(
            mean < 20.0,
            "a gradient hole should fill closely, got {mean}"
        );
    }

    #[test]
    fn layer_geometry_is_consistent() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let (scene, labels) = two_object_scene(width, height);
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        for layer in &composite.layers {
            assert!(layer.is_consistent());
            assert_eq!(
                layer.rgba.len(),
                (layer.width() * layer.height() * 4) as usize
            );
            // The feathered box is a little larger than the 8x8 object.
            assert!(layer.width() >= 8 && layer.width() <= 8 + 2 * FEATHER_RADIUS);
        }
        // Layers are ordered far to near.
        assert!(composite.layers[0].depth <= composite.layers[1].depth);
    }

    #[test]
    fn a_scene_with_no_objects_produces_the_source_as_background() {
        let (width, height) = (16_u32, 8_u32);
        let rgb = scene_image(width, height);
        let scene = SceneMeta {
            objects: Vec::new(),
            occlusion: Vec::new(),
            source: SceneSource::None,
            model_id: String::new(),
            model_version: String::new(),
            version: crate::scene::SCENE_VERSION,
        };
        let labels = MapPlane {
            width,
            height,
            data: vec![0; (width * height) as usize],
        };
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        assert!(composite.layers.is_empty());
        assert_eq!(composite.hole_fraction, 0.0);
        assert_eq!(composite.static_max_error, 0);
        let background = &composite.background;
        for (index, pixel) in background.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(pixel[3], 255);
            assert_eq!(&pixel[..3], &rgb[index * 3..index * 3 + 3]);
        }
    }

    #[test]
    fn layers_are_painted_with_their_own_label_not_a_neighbour() {
        let (width, height) = (32_u32, 16_u32);
        let rgb = scene_image(width, height);
        let (scene, labels) = two_object_scene(width, height);
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        let red = composite
            .layers
            .iter()
            .find(|layer| layer.id == 1)
            .expect("red");
        // The red layer's opaque pixels must be red, never the green square.
        let opaque_red = red
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[3] == 255)
            .all(|pixel| pixel[0] > 180 && pixel[1] < 80);
        assert!(opaque_red, "the red layer contains another object");
    }

    #[test]
    fn the_scene_layer_enum_is_used_not_area_alone() {
        // Guard against a future edit that extracts purely by area.
        let (width, height) = (32_u32, 16_u32);
        let (mut scene, _) = two_object_scene(width, height);
        scene.objects[0].layer = SceneLayer::Uncertain;
        scene.objects[0].motion = MotionState::UncertainLayer;
        let rgb = scene_image(width, height);
        let (_, labels) = two_object_scene(width, height);
        let composite = build_composite(&rgb, width, height, &labels, &scene).expect("composite");
        assert!(
            composite
                .quality
                .iter()
                .any(|quality| quality.id == 1 && !quality.extracted)
        );
    }
}
