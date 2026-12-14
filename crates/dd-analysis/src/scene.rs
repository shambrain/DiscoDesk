//! The scene representation: object proposals turned into a versioned, cacheable scene.
//!
//! # What a scene is, and is not
//!
//! A scene is the analysis layer's answer to "what could move, and what must not". It holds a
//! small, stable list of objects plus one label plane (object index per map pixel). A mask is
//! a **class-agnostic proposal**: it has confidence, area, a box, robust relative-depth
//! statistics and a protection flag, but no semantic class. `label` is `"object"` until a
//! classifier exists; inventing "car" from a shape would be a claim the model cannot support.
//!
//! # Depth convention
//!
//! One convention is used everywhere:
//!
//! * `0` means **no depth evidence** for that sample. It is not "far".
//! * `1..=255` is relative inverse depth: larger is nearer. It is never metric distance and
//!   never comparable between unrelated images.
//! * Depth confidence is reported separately from the value, in [`crate::DepthInfo`].
//!
//! Every statistic in this module is computed over valid samples only, and reports how many
//! samples were valid, so a plane full of zeros produces `Uncertain` layers instead of a
//! confident wrong order.
//!
//! # Label plane contract
//!
//! * `0` is background.
//! * `1..=255` is a **label index**, which is not the same thing as a stable object id.
//!   [`SceneObject::label_index`] maps the painted value back to [`SceneObject::id`].
//! * The plane is discrete: consumers must sample it with nearest-neighbour filtering.
//! * Contested pixels are owned deterministically, in this order: higher mask confidence,
//!   then nearer median depth, then smaller area, then lower id. First writer wins after that
//!   ordering, so the result does not depend on proposal-array order.
//!
//! # Versioning and user edits
//!
//! [`SCENE_VERSION`] is part of the analysis pipeline version, so a change in semantics
//! invalidates cached scenes. A record's `source` distinguishes a model proposal from a later
//! user correction; user data is never written into the model-derived result.

use serde::{Deserialize, Serialize};

use crate::error::AnalysisError;
use crate::maps::MapPlane;

/// The scene schema version. Part of the cache identity through `PIPELINE_VERSION`.
pub const SCENE_VERSION: u32 = 2;

/// The largest number of objects a scene may hold (label indices are `u8`, 0 means background).
pub const MAX_SCENE_OBJECTS: usize = 255;

/// The largest object count the occlusion pass evaluates. Above this the pairwise pass is
/// skipped rather than made quadratic in a number the segmenter never produces.
pub const MAX_OCCLUSION_OBJECTS: usize = 16;

/// A depth sample with this value carries no evidence. `1..=255` is far..near.
pub const DEPTH_INVALID: u8 = 0;

/// The minimum global depth spread (p95 - p05) that supports any layer ordering.
///
/// Below this the plane describes a nearly uniform distance: the honest answer is
/// "uncertain", not a confident foreground/background split.
pub const MIN_DEPTH_SPREAD: f32 = 24.0;

/// Where an object came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneSource {
    /// A segmentation model proposed it.
    Model,
    /// A person corrected or added it.
    User,
    /// No scene was produced.
    None,
}

/// The compositing layer an object is assigned to.
///
/// These are motion/compositing layers derived from measured relative depth, not semantic
/// classes. A car can be foreground, a tree middle, a building background.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneLayer {
    /// Nearer than the scene's average depth by a measured margin.
    Foreground,
    /// Around the scene's average depth.
    Middle,
    /// Farther than the scene's average depth by a measured margin.
    Background,
    /// Depth evidence is missing, flat or too sparse to order this object.
    Uncertain,
}

impl SceneLayer {
    /// Whether this layer may receive translational motion by default.
    #[must_use]
    pub const fn moves(self) -> bool {
        !matches!(self, Self::Uncertain)
    }
}

/// Why an object may or may not move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MotionState {
    /// Eligible for the renderer's bounded per-object motion.
    Eligible,
    /// The protection plane marks most of the mask as detail that must stay still.
    Protected,
    /// No reliable depth layer; static until a person assigns one.
    UncertainLayer,
    /// The mask itself is not trustworthy enough to cut out.
    LowConfidence,
    /// Too few mask pixels carry depth evidence.
    SparseDepth,
    /// Moving it would expose more reconstructed background than is safe.
    TooLarge,
    /// The user turned motion off for this object.
    UserDisabled,
}

impl MotionState {
    /// Whether the renderer may translate this object.
    #[must_use]
    pub const fn eligible(self) -> bool {
        matches!(self, Self::Eligible)
    }
}

/// One object in the scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneObject {
    /// Stable id inside this scene. Preserved across cache reads and user edits; not a label
    /// index, and not assumed to fit in a texture.
    pub id: u16,
    /// The value painted into the label plane for this object, `1..=255`.
    pub label_index: u8,
    /// A class-agnostic label; `"object"` until a classifier exists.
    pub label: String,
    /// The model's predicted quality of the mask, `0..=100`. Not a probability of correctness.
    pub confidence: u8,
    /// Left, top, right, bottom in map coordinates (right/bottom exclusive).
    pub bbox: [u32; 4],
    /// Fraction of the map covered by the proposal mask, `0..=1`.
    pub area_fraction: f32,
    /// Mean relative depth over the valid mask samples, `1..=255` (`0` when none are valid).
    pub mean_depth: u8,
    /// Median relative depth over the valid mask samples. Robust to a few wrong pixels.
    pub median_depth: u8,
    /// 10th-percentile relative depth over the valid mask samples.
    pub depth_p10: u8,
    /// 90th-percentile relative depth over the valid mask samples.
    pub depth_p90: u8,
    /// Percentage of mask pixels that carried depth evidence, `0..=100`.
    pub depth_coverage: u8,
    /// Whether the protection plane marks most of the mask as detail that must not move.
    pub protected: bool,
    /// The assigned compositing layer.
    pub layer: SceneLayer,
    /// Confidence in the layer assignment, `0..=100`.
    pub layer_confidence: u8,
    /// Whether the renderer may translate it, and why not.
    pub motion: MotionState,
    /// Whether the object is shown at all. Hiding is a user-facing compositing choice.
    pub visible: bool,
    /// Model proposal or user correction.
    pub source: SceneSource,
}

/// A measured front-to-back relationship between two overlapping objects.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Occlusion {
    /// The object that should be drawn in front.
    pub front: u16,
    /// The object that should be drawn behind.
    pub back: u16,
    /// Confidence in this ordering, `0..=100`.
    pub confidence: u8,
    /// Whether the overlap had enough depth evidence to decide. An unresolved overlap is
    /// reported, not silently ordered.
    pub resolved: bool,
    /// The overlap area as a fraction of the smaller mask, `0..=1`.
    pub overlap_fraction: f32,
}

/// Scene metadata. Travels in [`crate::AnalysisMeta`] and over IPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneMeta {
    /// [`SCENE_VERSION`] at analysis time.
    pub version: u32,
    /// Where the objects came from.
    pub source: SceneSource,
    /// The segmentation model id, empty when no model ran.
    pub model_id: String,
    /// The segmentation checkpoint revision or version, empty when no model ran.
    pub model_version: String,
    /// Objects, in stable proposal order.
    pub objects: Vec<SceneObject>,
    /// Resolved and unresolved overlap relationships. Acyclic: it contains no contradictory
    /// front/back cycles, and deterministic: ties break by id.
    pub occlusion: Vec<Occlusion>,
}

impl SceneMeta {
    /// An empty scene for a result produced without segmentation.
    #[must_use]
    pub fn empty(source: SceneSource, model_id: &str, model_version: &str) -> Self {
        Self {
            version: SCENE_VERSION,
            source,
            model_id: model_id.to_owned(),
            model_version: model_version.to_owned(),
            objects: Vec::new(),
            occlusion: Vec::new(),
        }
    }

    /// A blank label plane matching the map size.
    #[must_use]
    pub fn empty_labels(width: u32, height: u32) -> MapPlane {
        MapPlane {
            width,
            height,
            data: vec![0; (width * height) as usize],
        }
    }

    /// The object a painted label value refers to.
    #[must_use]
    pub fn object_for_label(&self, label_index: u8) -> Option<&SceneObject> {
        if label_index == 0 {
            return None;
        }
        self.objects
            .iter()
            .find(|object| object.label_index == label_index)
    }

    /// The object with a stable id.
    #[must_use]
    pub fn object(&self, id: u16) -> Option<&SceneObject> {
        self.objects.iter().find(|object| object.id == id)
    }

    /// Objects the renderer may translate, nearest layer first.
    #[must_use]
    pub fn movable(&self) -> Vec<&SceneObject> {
        let mut moving: Vec<&SceneObject> = self
            .objects
            .iter()
            .filter(|object| object.visible && object.motion.eligible())
            .collect();
        moving.sort_by(|a, b| {
            b.median_depth
                .cmp(&a.median_depth)
                .then_with(|| a.id.cmp(&b.id))
        });
        moving
    }
}

/// A class-agnostic object proposal from a segmentation model.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectMask {
    /// Binary mask at the analysis map size, row-major, 0 or 1.
    pub mask: Vec<u8>,
    /// Predicted mask quality, `0..=100`.
    pub confidence: u8,
}

/// Produces class-agnostic object proposals for an image.
///
/// The input is the full decoded image because a proposal model can see small objects that a
/// 320-wide map cannot; the output mask is at the map size so it can be cached and sampled.
pub trait ObjectSegmenter: Send + Sync {
    /// A stable identifier recorded in the scene and the cache key.
    fn model_id(&self) -> &str;

    /// The checkpoint revision or implementation version.
    fn model_version(&self) -> &str;

    /// Segments the image and returns masks at `map_width` x `map_height`.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::DecodeFailed`] when the buffer is inconsistent or the model
    /// fails; the pipeline turns that into a warning and an empty scene.
    fn segment(
        &self,
        rgb: &[u8],
        width: u32,
        height: u32,
        map_width: u32,
        map_height: u32,
    ) -> Result<Vec<ObjectMask>, AnalysisError>;
}

/// Per-proposal evidence gathered in one pass over the mask.
struct Evidence {
    area: u32,
    bbox: [u32; 4],
    depth_histogram: [u32; 256],
    depth_valid: u32,
    depth_sum: u64,
    protect_sum: u64,
}

impl Evidence {
    fn new(width: u32, height: u32) -> Self {
        Self {
            area: 0,
            bbox: [width, height, 0, 0],
            depth_histogram: [0; 256],
            depth_valid: 0,
            depth_sum: 0,
            protect_sum: 0,
        }
    }

    /// The value at `fraction` of the valid depth distribution.
    fn depth_percentile(&self, fraction: f32) -> u8 {
        if self.depth_valid == 0 {
            return DEPTH_INVALID;
        }
        let target = (f64::from(self.depth_valid) * f64::from(fraction.clamp(0.0, 1.0))).round();
        let target = (target as u32).max(1);
        let mut running = 0_u32;
        for (value, count) in self.depth_histogram.iter().enumerate() {
            running += count;
            if running >= target {
                return value as u8;
            }
        }
        255
    }

    fn median_depth(&self) -> u8 {
        self.depth_percentile(0.5)
    }

    fn mean_depth(&self) -> u8 {
        if self.depth_valid == 0 {
            DEPTH_INVALID
        } else {
            (self.depth_sum / u64::from(self.depth_valid)) as u8
        }
    }

    fn coverage(&self) -> u8 {
        if self.area == 0 {
            0
        } else {
            ((f64::from(self.depth_valid) / f64::from(self.area)) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8
        }
    }
}

/// A global depth summary used to place objects relative to the scene.
struct SceneDepth {
    p05: u8,
    p95: u8,
    /// Midpoint of the interquartile range: the scene's central distance. Unlike the
    /// median it is not pinned to one mode of a bimodal depth histogram.
    centre: u8,
    spread: f32,
}

impl SceneDepth {
    fn measure(depth: &MapPlane) -> Self {
        let mut histogram = [0_u32; 256];
        let mut valid = 0_u32;
        for value in &depth.data {
            if *value != DEPTH_INVALID {
                histogram[usize::from(*value)] += 1;
                valid += 1;
            }
        }
        let percentile = |fraction: f32| -> u8 {
            if valid == 0 {
                return DEPTH_INVALID;
            }
            let target = ((f64::from(valid) * f64::from(fraction)).round() as u32).max(1);
            let mut running = 0_u32;
            for (value, count) in histogram.iter().enumerate() {
                running += count;
                if running >= target {
                    return value as u8;
                }
            }
            255
        };
        let p05 = percentile(0.05);
        let p25 = percentile(0.25);
        let p75 = percentile(0.75);
        let p95 = percentile(0.95);
        Self {
            p05,
            p95,
            centre: ((u16::from(p25) + u16::from(p75)) / 2) as u8,
            spread: f32::from(p95.saturating_sub(p05)),
        }
    }

    fn usable(&self) -> bool {
        self.p05 != DEPTH_INVALID && self.p95 != DEPTH_INVALID && self.spread >= MIN_DEPTH_SPREAD
    }
}

/// Builds the scene metadata and label plane from proposals.
///
/// The steps are deterministic and independent of the proposal array order: evidence is
/// gathered first, ownership is decided by confidence/depth/area, layers are assigned from
/// the measured depth relative to the scene, and overlap order is resolved with a
/// confidence-ordered acyclic pass.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn build_scene(
    masks: &[ObjectMask],
    depth: &MapPlane,
    protect: &MapPlane,
    map_width: u32,
    map_height: u32,
    model_id: &str,
    model_version: &str,
) -> (SceneMeta, MapPlane) {
    let count = (map_width as usize) * (map_height as usize);
    if count == 0 || depth.data.len() != count || protect.data.len() != count {
        return (
            SceneMeta::empty(SceneSource::None, "", ""),
            SceneMeta::empty_labels(map_width, map_height),
        );
    }

    // 1. Evidence, one pass per proposal.
    let mut evidence = Vec::with_capacity(masks.len().min(MAX_SCENE_OBJECTS));
    for (index, proposal) in masks.iter().take(MAX_SCENE_OBJECTS).enumerate() {
        if proposal.mask.len() != count {
            continue;
        }
        let mut stats = Evidence::new(map_width, map_height);
        for y in 0..map_height {
            for x in 0..map_width {
                let position = (y * map_width + x) as usize;
                if proposal.mask[position] == 0 {
                    continue;
                }
                stats.area += 1;
                stats.bbox[0] = stats.bbox[0].min(x);
                stats.bbox[1] = stats.bbox[1].min(y);
                stats.bbox[2] = stats.bbox[2].max(x + 1);
                stats.bbox[3] = stats.bbox[3].max(y + 1);
                stats.protect_sum += u64::from(protect.data[position]);
                let value = depth.data[position];
                if value != DEPTH_INVALID {
                    stats.depth_histogram[usize::from(value)] += 1;
                    stats.depth_valid += 1;
                    stats.depth_sum += u64::from(value);
                }
            }
        }
        if stats.area == 0 {
            continue;
        }
        evidence.push((index + 1, proposal.confidence, stats));
    }

    if evidence.is_empty() {
        return (
            SceneMeta::empty(SceneSource::None, "", ""),
            SceneMeta::empty_labels(map_width, map_height),
        );
    }

    // 2. Layers from the scene's own depth distribution.
    let scene_depth = SceneDepth::measure(depth);
    let margin = (scene_depth.spread * 0.12).max(10.0);
    let mut objects = Vec::with_capacity(evidence.len());
    for (proposal_index, confidence, stats) in &evidence {
        let median = stats.median_depth();
        let (layer, layer_confidence) = assign_layer(
            &scene_depth,
            median,
            stats.coverage(),
            *confidence,
            stats.area as f32 / count as f32,
            margin,
        );
        let protected = stats.protect_sum / u64::from(stats.area) > 128;
        let area_fraction = stats.area as f32 / count as f32;
        let motion = motion_state(
            protected,
            layer,
            *confidence,
            stats.coverage(),
            area_fraction,
        );
        objects.push(SceneObject {
            id: *proposal_index as u16,
            label_index: *proposal_index as u8,
            label: "object".to_owned(),
            confidence: *confidence,
            bbox: stats.bbox,
            area_fraction,
            mean_depth: stats.mean_depth(),
            median_depth: median,
            depth_p10: stats.depth_percentile(0.10),
            depth_p90: stats.depth_percentile(0.90),
            depth_coverage: stats.coverage(),
            protected,
            layer,
            layer_confidence,
            motion,
            visible: true,
            source: SceneSource::Model,
        });
    }

    // 3. Deterministic label ownership.
    let labels = paint_labels(masks, &objects, map_width, map_height);

    // 4. Overlap graph.
    let occlusion = build_occlusion(masks, &objects, depth, map_width, map_height);

    (
        SceneMeta {
            version: SCENE_VERSION,
            source: SceneSource::Model,
            model_id: model_id.to_owned(),
            model_version: model_version.to_owned(),
            objects,
            occlusion,
        },
        labels,
    )
}

/// Assigns a compositing layer and a confidence from measured depth.
fn assign_layer(
    scene: &SceneDepth,
    median: u8,
    coverage: u8,
    confidence: u8,
    area_fraction: f32,
    margin: f32,
) -> (SceneLayer, u8) {
    if !scene.usable() || median == DEPTH_INVALID || coverage < 35 {
        return (SceneLayer::Uncertain, coverage.min(30));
    }
    let relative = f32::from(median) - f32::from(scene.centre);
    let separation = (relative.abs() / (margin * 2.0)).clamp(0.0, 1.0);
    let layer = if area_fraction > 0.55 {
        // A region covering most of the frame is the environment, unless it sits at the
        // near extreme of the scene (a close-up wall or a dominant subject). Area is a
        // rule only for this case; it never promotes a small object to a nearer layer.
        if f32::from(median) >= f32::from(scene.p95) - margin {
            SceneLayer::Foreground
        } else {
            SceneLayer::Background
        }
    } else if relative >= margin {
        SceneLayer::Foreground
    } else if relative <= -margin {
        SceneLayer::Background
    } else {
        SceneLayer::Middle
    };
    let base = f32::from(coverage.min(100)) * 0.45
        + f32::from(confidence.min(100)) * 0.30
        + separation * 100.0 * 0.25;
    (layer, base.round().clamp(0.0, 95.0) as u8)
}

/// Whether an object may translate.
fn motion_state(
    protected: bool,
    layer: SceneLayer,
    confidence: u8,
    coverage: u8,
    area_fraction: f32,
) -> MotionState {
    if protected {
        MotionState::Protected
    } else if !layer.moves() {
        MotionState::UncertainLayer
    } else if confidence < 55 {
        MotionState::LowConfidence
    } else if coverage < 50 {
        MotionState::SparseDepth
    } else if area_fraction > 0.45 {
        MotionState::TooLarge
    } else {
        MotionState::Eligible
    }
}

/// Paints label indices into a plane with deterministic, confidence-ordered ownership.
///
/// Used for both the analysis-resolution label plane and the higher-resolution detail plane:
/// the same objects and the same priority order produce the same ownership at any resolution,
/// so the renderer's texture and the cached metadata cannot disagree about who owns a pixel.
#[must_use]
pub fn paint_labels(
    masks: &[ObjectMask],
    objects: &[SceneObject],
    width: u32,
    height: u32,
) -> MapPlane {
    let count = (width as usize) * (height as usize);
    let mut labels = vec![0_u8; count];

    // Ownership priority: higher confidence, then nearer median depth, then smaller area,
    // then lower id. This is independent of the order proposals arrived in.
    let mut order: Vec<usize> = (0..objects.len()).collect();
    order.sort_by(|&a, &b| {
        let left = &objects[a];
        let right = &objects[b];
        right
            .confidence
            .cmp(&left.confidence)
            .then_with(|| right.median_depth.cmp(&left.median_depth))
            .then_with(|| {
                left.area_fraction
                    .partial_cmp(&right.area_fraction)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| left.id.cmp(&right.id))
    });

    for &index in &order {
        let object = &objects[index];
        let Some(mask) = masks
            .get(usize::from(object.id).saturating_sub(1))
            .filter(|mask| mask.mask.len() == count)
        else {
            continue;
        };
        for (position, value) in mask.mask.iter().enumerate() {
            if *value > 0 && labels[position] == 0 {
                labels[position] = object.label_index;
            }
        }
    }
    MapPlane {
        width,
        height,
        data: labels,
    }
}

/// Builds the overlap graph, comparing depth inside each overlap region.
fn build_occlusion(
    masks: &[ObjectMask],
    objects: &[SceneObject],
    depth: &MapPlane,
    map_width: u32,
    map_height: u32,
) -> Vec<Occlusion> {
    let count = (map_width as usize) * (map_height as usize);
    let n = objects.len().min(MAX_OCCLUSION_OBJECTS);
    if n < 2 {
        return Vec::new();
    }

    // A bitmask per pixel is bounded by MAX_OCCLUSION_OBJECTS and keeps the pair pass linear
    // in pixels rather than quadratic in objects times pixels.
    let mut cover = vec![0_u16; count];
    for (index, object) in objects.iter().take(n).enumerate() {
        let Some(mask) = masks
            .get(usize::from(object.id).saturating_sub(1))
            .filter(|mask| mask.mask.len() == count)
        else {
            continue;
        };
        let bit = 1_u16 << index;
        for (position, value) in mask.mask.iter().enumerate() {
            if *value > 0 {
                cover[position] |= bit;
            }
        }
    }

    let mut overlap = vec![0_u32; n * n];
    let mut depth_valid = vec![0_u32; n * n];
    for (position, bits) in cover.iter().enumerate() {
        if bits.count_ones() < 2 {
            continue;
        }
        let value = depth.data[position];
        for a in 0..n {
            if bits & (1 << a) == 0 {
                continue;
            }
            for b in (a + 1)..n {
                if bits & (1 << b) == 0 {
                    continue;
                }
                let pair = a * n + b;
                overlap[pair] += 1;
                if value != DEPTH_INVALID {
                    depth_valid[pair] += 1;
                }
            }
        }
    }

    let mut edges = Vec::new();
    for a in 0..n {
        for b in (a + 1)..n {
            let pair = a * n + b;
            let shared = overlap[pair];
            if shared == 0 {
                continue;
            }
            let smaller = objects[a].area_fraction.min(objects[b].area_fraction) * count as f32;
            if smaller <= 0.0 {
                continue;
            }
            let fraction = shared as f32 / smaller;
            if fraction < 0.02 {
                continue;
            }
            let valid = depth_valid[pair];
            // The object's own depth coverage says whether its median is meaningful; the
            // overlap count says whether the overlap itself carried evidence.
            let coverage_a = f32::from(objects[a].depth_coverage) / 100.0;
            let coverage_b = f32::from(objects[b].depth_coverage) / 100.0;
            let (nearer, farther) = if objects[a].median_depth >= objects[b].median_depth {
                (&objects[a], &objects[b])
            } else {
                (&objects[b], &objects[a])
            };
            let difference = f32::from(nearer.median_depth) - f32::from(farther.median_depth);
            let resolved =
                valid > 0 && coverage_a >= 0.35 && coverage_b >= 0.35 && difference >= 8.0;
            let separation = (difference.abs() / 48.0).clamp(0.0, 1.0);
            let confidence = if resolved {
                let evidence = coverage_a.min(coverage_b) * 100.0;
                (evidence * 0.6 + separation * 100.0 * 0.4)
                    .round()
                    .clamp(0.0, 95.0) as u8
            } else {
                (coverage_a.min(coverage_b) * 40.0).round().clamp(0.0, 40.0) as u8
            };
            edges.push(Occlusion {
                front: nearer.id,
                back: farther.id,
                confidence,
                resolved,
                overlap_fraction: fraction.clamp(0.0, 1.0),
            });
        }
    }

    // Confidence-ordered acyclic insertion: an edge that would contradict a stronger,
    // already-accepted ordering is dropped rather than allowed to form a cycle.
    edges.sort_by(|a, b| {
        b.resolved
            .cmp(&a.resolved)
            .then_with(|| b.confidence.cmp(&a.confidence))
            .then_with(|| a.front.cmp(&b.front))
            .then_with(|| a.back.cmp(&b.back))
    });
    let mut kept: Vec<Occlusion> = Vec::new();
    for edge in edges {
        if !edge.resolved {
            kept.push(edge);
            continue;
        }
        let reaches = |from: u16, to: u16| -> bool {
            // Does the accepted graph already say `from` is behind `to` (i.e. to -> ... -> from)?
            let mut stack = vec![from];
            let mut seen = vec![false; MAX_SCENE_OBJECTS + 1];
            while let Some(current) = stack.pop() {
                if current == to {
                    return true;
                }
                if std::mem::replace(&mut seen[usize::from(current)], true) {
                    continue;
                }
                for accepted in &kept {
                    if accepted.resolved && accepted.front == current {
                        stack.push(accepted.back);
                    }
                }
            }
            false
        };
        // Adding front -> back is a contradiction when back already reaches front.
        if reaches(edge.back, edge.front) {
            continue;
        }
        kept.push(edge);
    }
    kept
}

/// Encodes the label plane as an RGBA PNG for the Studio.
///
/// Background is the brand near-black; each label index gets one of six brand tints, cycling.
/// This is a preview of the cached label plane, not a rendered wallpaper frame.
///
/// # Errors
///
/// Returns [`AnalysisError::CacheUnavailable`] when the plane size and data disagree or PNG
/// encoding fails.
pub fn labels_png(labels: &MapPlane) -> Result<Vec<u8>, AnalysisError> {
    let expected = (labels.width as usize) * (labels.height as usize);
    if labels.data.len() != expected || expected == 0 {
        return Err(AnalysisError::CacheUnavailable(
            "the label plane does not match its dimensions".to_owned(),
        ));
    }
    let mut rgba = Vec::with_capacity(expected * 4);
    for id in &labels.data {
        let [r, g, b] = if *id == 0 {
            [8_u8, 8_u8, 12_u8]
        } else {
            const TINTS: [[u8; 3]; 6] = [
                [8, 216, 232],
                [168, 82, 215],
                [242, 80, 122],
                [254, 132, 57],
                [61, 220, 151],
                [244, 244, 247],
            ];
            TINTS[usize::from(*id - 1) % TINTS.len()]
        };
        rgba.extend_from_slice(&[r, g, b, 255]);
    }
    let image = image::RgbaImage::from_raw(labels.width, labels.height, rgba).ok_or_else(|| {
        AnalysisError::CacheUnavailable("the label image is inconsistent".to_owned())
    })?;
    let mut out = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|err| AnalysisError::CacheUnavailable(format!("the label PNG: {err}")))?;
    Ok(out)
}

/// Standard base64 with padding, for embedding the preview in JSON.
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let value = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(ALPHABET[((value >> 18) & 63) as usize]));
        out.push(char::from(ALPHABET[((value >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[((value >> 6) & 63) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[(value & 63) as usize])
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(width: u32, height: u32, value: u8) -> MapPlane {
        MapPlane {
            width,
            height,
            data: vec![value; (width * height) as usize],
        }
    }

    /// A left-to-right depth ramp: left far, right near.
    fn ramp(width: u32, height: u32) -> MapPlane {
        let mut data = Vec::with_capacity((width * height) as usize);
        for _ in 0..height {
            for x in 0..width {
                data.push((20 + (x * 220 / width.max(1))) as u8);
            }
        }
        MapPlane {
            width,
            height,
            data,
        }
    }

    fn rect_mask(width: u32, height: u32, x0: u32, x1: u32) -> Vec<u8> {
        let mut mask = vec![0_u8; (width * height) as usize];
        for y in 0..height {
            for x in x0..x1.min(width) {
                mask[(y * width + x) as usize] = 1;
            }
        }
        mask
    }

    #[test]
    fn a_mask_becomes_an_object_with_a_box_and_robust_depth() {
        let (width, height) = (8_u32, 4_u32);
        let mut mask = vec![0_u8; (width * height) as usize];
        for y in 1..3 {
            for x in 2..6 {
                mask[(y * width + x) as usize] = 1;
            }
        }
        let (meta, labels) = build_scene(
            &[ObjectMask {
                mask,
                confidence: 77,
            }],
            &plane(width, height, 200),
            &plane(width, height, 10),
            width,
            height,
            "test-model",
            "rev1",
        );
        assert_eq!(meta.source, SceneSource::Model);
        assert_eq!(meta.version, SCENE_VERSION);
        assert_eq!(meta.objects.len(), 1);
        let object = &meta.objects[0];
        assert_eq!(object.id, 1);
        assert_eq!(object.label_index, 1);
        assert_eq!(object.label, "object");
        assert_eq!(object.confidence, 77);
        assert_eq!(object.bbox, [2, 1, 6, 3]);
        assert!((object.area_fraction - 0.25).abs() < 1e-6);
        assert_eq!(object.mean_depth, 200);
        assert_eq!(object.median_depth, 200);
        assert_eq!(object.depth_coverage, 100);
        assert!(!object.protected);
        assert_eq!(labels.data.iter().filter(|v| **v == 1).count(), 8);
        assert_eq!(meta.object_for_label(1).map(|o| o.id), Some(1));
        assert!(meta.object_for_label(0).is_none());
    }

    #[test]
    fn a_high_protection_mean_marks_the_object_protected_and_static() {
        let (width, height) = (4_u32, 4_u32);
        let (meta, _) = build_scene(
            &[ObjectMask {
                mask: vec![1; 16],
                confidence: 90,
            }],
            &plane(width, height, 100),
            &plane(width, height, 220),
            width,
            height,
            "m",
            "v",
        );
        assert!(meta.objects[0].protected);
        assert_eq!(meta.objects[0].motion, MotionState::Protected);
        assert!(!meta.movable().iter().any(|object| object.id == 1));
    }

    #[test]
    fn ownership_is_by_confidence_then_depth_not_proposal_order() {
        let (width, height) = (4_u32, 1_u32);
        // Proposal 0 (low confidence, far) is listed first but must lose to proposal 1
        // (high confidence) on the shared pixel.
        let (meta, labels) = build_scene(
            &[
                ObjectMask {
                    mask: vec![1, 1, 0, 0],
                    confidence: 40,
                },
                ObjectMask {
                    mask: vec![0, 1, 1, 0],
                    confidence: 90,
                },
            ],
            &plane(width, height, 100),
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.objects.len(), 2);
        // Object ids follow proposal order (stable), but the label plane is owned by the
        // higher-confidence proposal.
        assert_eq!(labels.data, vec![1, 2, 2, 0]);
        assert_eq!(meta.objects[0].id, 1);
        assert_eq!(meta.objects[1].id, 2);
    }

    #[test]
    fn equal_confidence_prefers_the_nearer_proposal() {
        let (width, height) = (2_u32, 1_u32);
        let depth = MapPlane {
            width,
            height,
            data: vec![40, 220],
        };
        let (meta, labels) = build_scene(
            &[
                ObjectMask {
                    mask: vec![1, 1],
                    confidence: 80,
                },
                ObjectMask {
                    mask: vec![1, 0],
                    confidence: 80,
                },
            ],
            &depth,
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        // Object 2's only pixel has depth 40; object 1 spans both and its median is 40
        // (the lower of two samples). Both cover pixel 0 with equal confidence and equal
        // median, so the smaller mask wins the contested pixel deterministically.
        assert_eq!(labels.data[0], 2);
        assert_eq!(meta.objects[1].median_depth, 40);
    }

    #[test]
    fn a_mask_of_the_wrong_size_is_ignored_instead_of_panicking() {
        let (meta, labels) = build_scene(
            &[ObjectMask {
                mask: vec![1, 1],
                confidence: 90,
            }],
            &plane(4, 4, 10),
            &plane(4, 4, 0),
            4,
            4,
            "m",
            "v",
        );
        assert!(meta.objects.is_empty());
        assert_eq!(meta.source, SceneSource::None);
        assert!(labels.data.iter().all(|value| *value == 0));
    }

    #[test]
    fn a_plane_of_the_wrong_size_is_refused() {
        let (meta, labels) = build_scene(
            &[ObjectMask {
                mask: vec![1; 16],
                confidence: 90,
            }],
            &plane(2, 2, 10),
            &plane(4, 4, 0),
            4,
            4,
            "m",
            "v",
        );
        assert!(meta.objects.is_empty());
        assert!(labels.data.iter().all(|value| *value == 0));
    }

    #[test]
    fn missing_depth_evidence_makes_layers_uncertain_not_guessed() {
        let (width, height) = (8_u32, 4_u32);
        let (meta, _) = build_scene(
            &[ObjectMask {
                mask: rect_mask(width, height, 0, 4),
                confidence: 90,
            }],
            &plane(width, height, DEPTH_INVALID),
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.objects[0].layer, SceneLayer::Uncertain);
        assert_eq!(meta.objects[0].depth_coverage, 0);
        assert_eq!(meta.objects[0].motion, MotionState::UncertainLayer);
    }

    #[test]
    fn a_flat_depth_plane_is_uncertain_because_it_cannot_order_anything() {
        let (width, height) = (8_u32, 4_u32);
        let (meta, _) = build_scene(
            &[ObjectMask {
                mask: rect_mask(width, height, 0, 4),
                confidence: 90,
            }],
            &plane(width, height, 128),
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.objects[0].layer, SceneLayer::Uncertain);
    }

    #[test]
    fn a_near_object_is_foreground_and_a_far_one_background() {
        let (width, height) = (16_u32, 4_u32);
        // Left half far (30), right half near (230): a clear ramp.
        let mut depth = ramp(width, height);
        // Keep the right side strongly near.
        for y in 0..height {
            for x in (width / 2)..width {
                depth.data[(y * width + x) as usize] = 230;
            }
            for x in 0..(width / 2) {
                depth.data[(y * width + x) as usize] = 30;
            }
        }
        let (meta, _) = build_scene(
            &[
                ObjectMask {
                    mask: rect_mask(width, height, 0, 4),
                    confidence: 80,
                },
                ObjectMask {
                    mask: rect_mask(width, height, 12, 16),
                    confidence: 80,
                },
            ],
            &depth,
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.objects[0].layer, SceneLayer::Background);
        assert_eq!(meta.objects[1].layer, SceneLayer::Foreground);
        assert_eq!(meta.objects[1].motion, MotionState::Eligible);
    }

    #[test]
    fn a_large_flat_region_is_demoted_to_background_but_a_near_subject_is_not() {
        let (width, height) = (16_u32, 8_u32);
        // Three depth bands: far, middle and near, each with enough pixels for the
        // scene percentiles to describe a real spread.
        let mut depth = plane(width, height, 128);
        for y in 0..height {
            for x in 0..width {
                let value = match x {
                    0..=3 => 40,
                    12..=15 => 220,
                    _ => 128,
                };
                depth.data[(y * width + x) as usize] = value;
            }
        }
        let (meta, _) = build_scene(
            &[
                // The whole frame: huge and at the scene median, so scenery.
                ObjectMask {
                    mask: vec![1; (width * height) as usize],
                    confidence: 90,
                },
                // Only the near band: a small near subject.
                ObjectMask {
                    mask: rect_mask(width, height, 12, 16),
                    confidence: 90,
                },
            ],
            &depth,
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.objects[0].layer, SceneLayer::Background);
        assert_eq!(meta.objects[0].motion, MotionState::TooLarge);
        assert_eq!(meta.objects[1].layer, SceneLayer::Foreground);
        assert_eq!(meta.objects[1].motion, MotionState::Eligible);
    }

    #[test]
    fn overlapping_objects_get_a_resolved_front_to_back_edge() {
        let (width, height) = (8_u32, 1_u32);
        let depth = MapPlane {
            width,
            height,
            data: vec![40, 40, 40, 40, 220, 220, 220, 220],
        };
        let (meta, labels) = build_scene(
            &[
                ObjectMask {
                    mask: vec![1, 1, 1, 1, 0, 0, 0, 0],
                    confidence: 80,
                },
                ObjectMask {
                    mask: vec![0, 0, 0, 1, 1, 1, 0, 0],
                    confidence: 80,
                },
            ],
            &depth,
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.objects.len(), 2);
        assert_eq!(meta.occlusion.len(), 1);
        let edge = meta.occlusion[0];
        assert_eq!(edge.front, 2, "the nearer object is in front");
        assert_eq!(edge.back, 1);
        assert!(edge.resolved);
        assert!(edge.confidence > 50);
        // Ownership follows confidence/depth, so the nearer object owns the overlap.
        assert_eq!(labels.data, vec![1, 1, 1, 2, 2, 2, 0, 0]);
    }

    #[test]
    fn an_ambiguous_overlap_is_reported_unresolved() {
        let (width, height) = (8_u32, 1_u32);
        let depth = plane(width, height, 100);
        let (meta, _) = build_scene(
            &[
                ObjectMask {
                    mask: vec![1, 1, 1, 1, 0, 0, 0, 0],
                    confidence: 80,
                },
                ObjectMask {
                    mask: vec![0, 0, 1, 1, 1, 1, 0, 0],
                    confidence: 80,
                },
            ],
            &depth,
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.occlusion.len(), 1);
        assert!(!meta.occlusion[0].resolved);
        assert!(meta.occlusion[0].confidence <= 40);
    }

    #[test]
    fn the_occlusion_graph_has_no_cycles() {
        // Three objects, each overlapping the next, with contradictory depth evidence in
        // one region. The confidence-ordered pass must keep a DAG.
        let (width, height) = (9_u32, 1_u32);
        let depth = MapPlane {
            width,
            height,
            data: vec![10, 10, 10, 200, 200, 200, 50, 50, 50],
        };
        let (meta, _) = build_scene(
            &[
                ObjectMask {
                    mask: vec![1, 1, 1, 1, 1, 1, 1, 1, 1],
                    confidence: 70,
                },
                ObjectMask {
                    mask: vec![0, 0, 0, 1, 1, 1, 1, 1, 1],
                    confidence: 80,
                },
                ObjectMask {
                    mask: vec![0, 0, 0, 0, 0, 0, 1, 1, 1],
                    confidence: 90,
                },
            ],
            &depth,
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        let mut adjacency = std::collections::BTreeMap::new();
        for edge in meta.occlusion.iter().filter(|edge| edge.resolved) {
            adjacency
                .entry(edge.front)
                .or_insert_with(Vec::new)
                .push(edge.back);
        }
        // Depth-first search for a back edge.
        fn visit(
            node: u16,
            adjacency: &std::collections::BTreeMap<u16, Vec<u16>>,
            state: &mut std::collections::BTreeMap<u16, u8>,
        ) -> bool {
            match state.get(&node).copied().unwrap_or(0) {
                1 => return true,
                2 => return false,
                _ => {}
            }
            state.insert(node, 1);
            if let Some(next) = adjacency.get(&node) {
                for &child in next {
                    if visit(child, adjacency, state) {
                        return true;
                    }
                }
            }
            state.insert(node, 2);
            false
        }
        let mut state = std::collections::BTreeMap::new();
        for &node in adjacency.keys() {
            assert!(
                !visit(node, &adjacency, &mut state),
                "cycle in occlusion graph"
            );
        }
    }

    #[test]
    fn an_empty_scene_still_has_a_plane_of_the_right_size() {
        let labels = SceneMeta::empty_labels(6, 2);
        assert_eq!(labels.data.len(), 12);
        assert!(labels.data.iter().all(|value| *value == 0));
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn the_label_preview_is_a_png_of_the_map_size() {
        let labels = MapPlane {
            width: 4,
            height: 2,
            data: vec![0, 1, 2, 0, 1, 1, 2, 2],
        };
        let png = labels_png(&labels).expect("png");
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    }

    #[test]
    fn an_inconsistent_plane_is_refused_instead_of_encoded() {
        let labels = MapPlane {
            width: 4,
            height: 4,
            data: vec![0; 3],
        };
        assert!(labels_png(&labels).is_err());
    }

    #[test]
    fn movable_objects_are_ordered_near_to_far() {
        let (width, height) = (16_u32, 4_u32);
        let mut depth = plane(width, height, 128);
        for y in 0..height {
            for x in 0..width {
                depth.data[(y * width + x) as usize] = if x < 4 {
                    30
                } else if x < 8 {
                    120
                } else {
                    230
                };
            }
        }
        let (meta, _) = build_scene(
            &[
                ObjectMask {
                    mask: rect_mask(width, height, 0, 3),
                    confidence: 90,
                },
                ObjectMask {
                    mask: rect_mask(width, height, 12, 15),
                    confidence: 90,
                },
            ],
            &depth,
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        let moving: Vec<u16> = meta.movable().iter().map(|object| object.id).collect();
        assert_eq!(moving, vec![2, 1], "nearer object first");
    }
}
