//! SAM-class segmentation: SlimSAM-77 and EfficientSAM-Ti.
//!
//! # What this produces
//!
//! Class-agnostic object proposals from an automatic point grid: a set of binary masks with
//! a predicted IoU, area and bounding box. There are **no semantic labels**; a mask is an
//! object candidate, not a cat. The analysis layer decides which proposals become scene
//! objects.
//!
//! # Why two models
//!
//! SlimSAM-77 and EfficientSAM-Ti are both Apache-2.0 and pin to the same SAM decoder shape,
//! so the same grid and filtering can drive both. They differ in batching: SlimSAM's decoder
//! takes a `point_batch_size` dimension and can answer many prompts at once, while
//! EfficientSAM's decoder is fixed to one prompt set per call. The probe measures which is
//! faster on the reference machine; the shipped default is chosen from that.
//!
//! # Preprocessing
//!
//! Both take 1024x1024: the image is fitted with its aspect ratio preserved and padded with
//! black (as SAM is trained), then normalised with mean `[0.485, 0.456, 0.406]` and std
//! `[0.229, 0.224, 0.225]`. Prompts are in that padded coordinate frame, normalised to 0..1.

use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use dd_analysis::{AnalysisError, ObjectMask, ObjectSegmenter};

use crate::error::InferenceError;
use crate::provider::Provider;

/// The square the encoders expect.
pub const SAM_INPUT_SIDE: u32 = 1024;
/// The low-resolution mask the decoders produce.
pub const MASK_SIDE: u32 = 256;

/// Prompt grid edge; `GRID * GRID` points are tried per image.
pub const GRID: u32 = 10;
/// Prompts per decoder call (bounded mask memory: `CHUNK * 3 * 256 * 256 * 4` bytes).
const CHUNK: usize = 8;
/// Proposals kept per image.
const MAX_PROPOSALS: usize = 12;
/// Reject masks smaller than this fraction of the valid image.
const MIN_AREA: f32 = 0.004;
/// Reject masks larger than this fraction (the whole background).
const MAX_AREA: f32 = 0.92;
/// Reject proposals whose predicted IoU is below this (0..1).
const MIN_IOU: f32 = 0.55;
/// Two kept masks above this overlap are treated as the same object.
const DEDUPE_IOU: f32 = 0.6;

/// One candidate object.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    /// Binary mask at the requested output size, row-major, 0 or 1.
    pub mask: Vec<u8>,
    /// Width of [`Self::mask`].
    pub width: u32,
    /// Height of [`Self::mask`].
    pub height: u32,
    /// Predicted IoU, 0..=100.
    pub confidence: u8,
    /// Left, top, right, bottom in mask coordinates (right/bottom exclusive).
    pub bbox: [u32; 4],
    /// Fraction of the valid image covered, 0..=1.
    pub area_fraction: f32,
}

/// The result of one automatic proposal pass.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposals {
    /// Kept proposals, largest first.
    pub proposals: Vec<Proposal>,
    /// Which model produced them.
    pub model_id: String,
    /// Checkpoint identity.
    pub model_version: String,
    /// Prompt points that were evaluated.
    pub prompts: usize,
    /// Time spent in the vision encoder, microseconds.
    pub encoder_micros: u64,
    /// Time spent in the prompt/mask decoder(s), microseconds.
    pub decoder_micros: u64,
}

/// Where the image sits inside the 1024 square.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fit {
    pub(crate) x0: u32,
    pub(crate) y0: u32,
    pub(crate) valid_width: u32,
    pub(crate) valid_height: u32,
}

impl Fit {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        let scale =
            (SAM_INPUT_SIDE as f32 / width as f32).min(SAM_INPUT_SIDE as f32 / height as f32);
        let valid_width = ((width as f32 * scale).round() as u32).clamp(1, SAM_INPUT_SIDE);
        let valid_height = ((height as f32 * scale).round() as u32).clamp(1, SAM_INPUT_SIDE);
        Self {
            x0: (SAM_INPUT_SIDE - valid_width) / 2,
            y0: (SAM_INPUT_SIDE - valid_height) / 2,
            valid_width,
            valid_height,
        }
    }
}

/// Builds the 1024x1024 NCHW input, black-padded, normalised.
pub(crate) fn preprocess(rgb: &[u8], width: u32, height: u32, fit: &Fit) -> Vec<f32> {
    let side = SAM_INPUT_SIDE as usize;
    let mut planes = vec![0.0_f32; 3 * side * side];
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    for y in 0..side {
        for x in 0..side {
            let inside = x >= fit.x0 as usize
                && y >= fit.y0 as usize
                && x < (fit.x0 + fit.valid_width) as usize
                && y < (fit.y0 + fit.valid_height) as usize;
            if !inside {
                continue;
            }
            let sx = (x as f32 - fit.x0 as f32) * (width as f32 - 1.0)
                / (fit.valid_width as f32 - 1.0).max(1.0);
            let sy = (y as f32 - fit.y0 as f32) * (height as f32 - 1.0)
                / (fit.valid_height as f32 - 1.0).max(1.0);
            let (r, g, b) = sample(rgb, width, height, sx, sy);
            let index = y * side + x;
            planes[index] = (r / 255.0 - MEAN[0]) / STD[0];
            planes[side * side + index] = (g / 255.0 - MEAN[1]) / STD[1];
            planes[2 * side * side + index] = (b / 255.0 - MEAN[2]) / STD[2];
        }
    }
    planes
}

fn sample(rgb: &[u8], width: u32, height: u32, x: f32, y: f32) -> (f32, f32, f32) {
    let x = x.clamp(0.0, width as f32 - 1.0);
    let y = y.clamp(0.0, height as f32 - 1.0);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let at = |px: u32, py: u32, channel: usize| {
        f32::from(rgb[((py * width + px) as usize) * 3 + channel])
    };
    let mut out = (0.0, 0.0, 0.0);
    for (channel, slot) in [&mut out.0, &mut out.1, &mut out.2].into_iter().enumerate() {
        let top = at(x0, y0, channel) * (1.0 - fx) + at(x1, y0, channel) * fx;
        let bottom = at(x0, y1, channel) * (1.0 - fx) + at(x1, y1, channel) * fx;
        *slot = top * (1.0 - fy) + bottom * fy;
    }
    out
}

/// The grid points in padded 1024 pixel coordinates (what the decoder expects, not 0..1).
pub(crate) fn prompt_grid(fit: &Fit) -> Vec<(f32, f32)> {
    let mut points = Vec::with_capacity((GRID * GRID) as usize);
    for row in 0..GRID {
        for column in 0..GRID {
            let x = fit.x0 as f32 + (column as f32 + 0.5) * fit.valid_width as f32 / GRID as f32;
            let y = fit.y0 as f32 + (row as f32 + 0.5) * fit.valid_height as f32 / GRID as f32;
            points.push((
                x.clamp(0.0, SAM_INPUT_SIDE as f32),
                y.clamp(0.0, SAM_INPUT_SIDE as f32),
            ));
        }
    }
    points
}

/// Picks the best of the three masks per prompt and checks the tensor sizes.
///
/// Both decoders return `[prompts][3]` scores and `[prompts][3][256][256]` logits, so this is
/// shared: a shape that does not match is an interface error, not something to guess around.
fn candidates_from(
    ious: &[f32],
    masks: &[f32],
    prompts: usize,
    iou_values: usize,
    mask_values: usize,
    model: &str,
) -> Result<Vec<Candidate>, InferenceError> {
    let per_prompt = 3_usize;
    let plane = (MASK_SIDE * MASK_SIDE) as usize;
    if iou_values != prompts * per_prompt {
        return Err(InferenceError::Interface(format!(
            "{model} returned {iou_values} IoU scores for {prompts} prompts"
        )));
    }
    if mask_values != prompts * per_prompt * plane {
        return Err(InferenceError::Interface(format!(
            "{model} returned {mask_values} mask values for {prompts} prompts"
        )));
    }
    let mut candidates = Vec::with_capacity(prompts);
    for index in 0..prompts {
        let base = index * per_prompt;
        // A prompt on the background often yields an all-negative "nothing here" mask with a
        // high predicted IoU. It is not an object: consider only masks that contain pixels.
        let best = (0..per_prompt)
            .filter(|choice| {
                let start = (base + choice) * plane;
                masks[start..start + plane].iter().any(|value| *value > 0.0)
            })
            .max_by(|a, b| {
                ious[base + a]
                    .partial_cmp(&ious[base + b])
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        let Some(best) = best else {
            continue;
        };
        let start = (base + best) * plane;
        candidates.push(Candidate {
            logits: masks[start..start + plane].to_vec(),
            iou: ious[base + best],
        });
    }
    Ok(candidates)
}

/// A binary mask at 256x256 plus its predicted IoU, before filtering.
struct Candidate {
    logits: Vec<f32>,
    iou: f32,
}

/// Applies the filter, dedupe and size cap to a set of candidates.
///
/// Area and overlap are measured on the 256x256 decoder mask inside the valid rectangle, so
/// the cost does not scale with the wallpaper resolution; only the kept proposals are
/// converted to the output grid.
fn select(candidates: &[Candidate], fit: &Fit, width: u32, height: u32) -> Vec<Proposal> {
    let mut kept: Vec<(Proposal, Vec<u8>)> = Vec::new();
    for candidate in candidates {
        if candidate.iou < MIN_IOU {
            continue;
        }
        let binary = valid_binary(&candidate.logits, fit);
        let area =
            binary.iter().filter(|value| **value > 0).count() as f32 / binary.len().max(1) as f32;
        if area < MIN_AREA || area > MAX_AREA {
            continue;
        }
        if kept
            .iter()
            .any(|(_, other)| binary_iou(&binary, other) > DEDUPE_IOU)
        {
            continue;
        }
        let mask = to_output(&candidate.logits, fit, width, height);
        let bbox = bounds(&mask.mask, width, height);
        kept.push((
            Proposal {
                confidence: (candidate.iou * 100.0).round().clamp(0.0, 100.0) as u8,
                area_fraction: area,
                bbox,
                ..mask
            },
            binary,
        ));
    }
    let mut proposals: Vec<Proposal> = kept.into_iter().map(|(proposal, _)| proposal).collect();
    proposals.sort_by(|a, b| {
        b.area_fraction
            .partial_cmp(&a.area_fraction)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    proposals.truncate(MAX_PROPOSALS);
    proposals
}

/// The binary mask inside the valid rectangle, sampled on the 256 grid.
///
/// Working at 256 keeps the filter independent of the wallpaper resolution: a 5120x2880
/// image and a 320x180 image cost the same here.
fn valid_binary(logits: &[f32], fit: &Fit) -> Vec<u8> {
    let side = MASK_SIDE as usize;
    let width = usize::try_from(fit.valid_width.div_ceil(4))
        .unwrap_or(1)
        .max(1);
    let height = usize::try_from(fit.valid_height.div_ceil(4))
        .unwrap_or(1)
        .max(1);
    let x0 = (fit.x0 / 4) as usize;
    let y0 = (fit.y0 / 4) as usize;
    let mut binary = vec![0_u8; width * height];
    for y in 0..height {
        let source_y = (y0 + y).min(side - 1);
        for x in 0..width {
            let source_x = (x0 + x).min(side - 1);
            if logits[source_y * side + source_x] > 0.0 {
                binary[y * width + x] = 1;
            }
        }
    }
    binary
}

fn binary_iou(a: &[u8], b: &[u8]) -> f32 {
    let mut intersection = 0_u32;
    let mut union = 0_u32;
    for (left, right) in a.iter().zip(b) {
        let l = u32::from(*left > 0);
        let r = u32::from(*right > 0);
        intersection += l & r;
        union += l | r;
    }
    if union == 0 {
        0.0
    } else {
        intersection as f32 / union as f32
    }
}

fn bounds(mask: &[u8], width: u32, height: u32) -> [u32; 4] {
    let mut left = width;
    let mut top = height;
    let mut right = 0_u32;
    let mut bottom = 0_u32;
    for y in 0..height {
        for x in 0..width {
            if mask[(y * width + x) as usize] > 0 {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    [left, top, right, bottom]
}

/// Converts a 256x256 padded-frame logit mask to the requested output grid.
fn to_output(logits: &[f32], fit: &Fit, width: u32, height: u32) -> Proposal {
    let mut mask = vec![0_u8; (width * height) as usize];
    for y in 0..height {
        // The decoder mask covers the 1024 padded frame at 256, so the sampling
        // coordinate is computed in 1024 space and divided by four.
        let padded_y = fit.y0 as f32 + (y as f32 + 0.5) * fit.valid_height as f32 / height as f32;
        let source_y = (padded_y / (SAM_INPUT_SIDE as f32 / MASK_SIDE as f32))
            .clamp(0.0, (MASK_SIDE - 1) as f32) as usize;
        for x in 0..width {
            let padded_x = fit.x0 as f32 + (x as f32 + 0.5) * fit.valid_width as f32 / width as f32;
            let source_x = (padded_x / (SAM_INPUT_SIDE as f32 / MASK_SIDE as f32))
                .clamp(0.0, (MASK_SIDE - 1) as f32) as usize;
            if logits[source_y * MASK_SIDE as usize + source_x] > 0.0 {
                mask[(y * width + x) as usize] = 1;
            }
        }
    }
    Proposal {
        mask,
        width,
        height,
        confidence: 0,
        bbox: [0, 0, 0, 0],
        area_fraction: 0.0,
    }
}

/// The output grid a proposal pass is measured against.
struct Target {
    fit: Fit,
    width: u32,
    height: u32,
}

/// Encoder/decoder timings for one pass.
struct Timing {
    prompts: usize,
    encoder_micros: u64,
    decoder_micros: u64,
}

/// Runs the shared pipeline over one image and returns filtered proposals.
fn finish(
    candidates: Vec<Candidate>,
    target: Target,
    timing: Timing,
    model_id: &str,
    model_version: &str,
) -> Proposals {
    Proposals {
        proposals: select(&candidates, &target.fit, target.width, target.height),
        model_id: model_id.to_owned(),
        model_version: model_version.to_owned(),
        prompts: timing.prompts,
        encoder_micros: timing.encoder_micros,
        decoder_micros: timing.decoder_micros,
    }
}

/// SlimSAM-77 uniform, split encoder/decoder.
pub struct SlimSam {
    _environment: &'static ort::environment::Environment,
    encoder: Mutex<ort::session::Session>,
    decoder: Mutex<ort::session::Session>,
    provider: Provider,
    model_version: String,
}

impl std::fmt::Debug for SlimSam {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SlimSam")
            .field("provider", &self.provider.name())
            .finish()
    }
}

impl SlimSam {
    /// Opens the split export (vision encoder + prompt encoder/mask decoder).
    ///
    /// # Errors
    ///
    /// As [`crate::DepthAnything::open`], plus an interface check that the decoder exposes
    /// the expected `input_points`/`input_labels`/`image_embeddings` tensors.
    pub fn open(
        encoder: &Path,
        decoder: &Path,
        provider: Provider,
        model_version: &str,
    ) -> Result<Self, InferenceError> {
        let environment = crate::environment()?;
        let encoder_session = crate::open_session(environment, encoder, provider)?;
        let decoder_session = crate::open_session(environment, decoder, provider)?;
        let names: Vec<&str> = decoder_session
            .inputs()
            .iter()
            .map(|input| input.name())
            .collect();
        for required in ["input_points", "input_labels", "image_embeddings"] {
            if !names.contains(&required) {
                return Err(InferenceError::Interface(format!(
                    "the SlimSAM decoder has no {required} input"
                )));
            }
        }
        Ok(Self {
            _environment: environment,
            encoder: Mutex::new(encoder_session),
            decoder: Mutex::new(decoder_session),
            provider,
            model_version: model_version.to_owned(),
        })
    }

    /// Opens the model with the best available provider.
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_best(
        encoder: &Path,
        decoder: &Path,
        model_version: &str,
    ) -> Result<Self, InferenceError> {
        crate::open_best(|provider| Self::open(encoder, decoder, provider, model_version))
    }

    /// The provider the sessions were created with.
    #[must_use]
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// Runs automatic proposals on an RGB8 image.
    ///
    /// # Errors
    ///
    /// Returns [`InferenceError::Interface`] for a shape the adapter cannot explain and
    /// [`InferenceError::Run`] for runtime failures.
    pub fn proposals(
        &self,
        rgb: &[u8],
        width: u32,
        height: u32,
        out_width: u32,
        out_height: u32,
    ) -> Result<Proposals, InferenceError> {
        let fit = Fit::new(width, height);
        let input = preprocess(rgb, width, height, &fit);
        let tensor = ort::value::Tensor::from_array((
            [1_usize, 3, SAM_INPUT_SIDE as usize, SAM_INPUT_SIDE as usize],
            input.into_boxed_slice(),
        ))?;

        let encoder_started = Instant::now();
        let (embeddings, positional) = {
            let mut encoder = self.encoder.lock().map_err(|_| InferenceError::Busy)?;
            let outputs = encoder.run(ort::inputs!["pixel_values" => tensor])?;
            let embeddings = extract(&outputs, 0)?;
            let positional = extract(&outputs, 1)?;
            (embeddings, positional)
        };
        let encoder_micros = encoder_started.elapsed().as_micros() as u64;

        let embeddings_tensor = ort::value::Tensor::from_array((
            [1_usize, 256, 64, 64],
            embeddings.into_boxed_slice(),
        ))?;
        let positional_tensor = ort::value::Tensor::from_array((
            [1_usize, 256, 64, 64],
            positional.into_boxed_slice(),
        ))?;

        let points = prompt_grid(&fit);
        let decoder_started = Instant::now();
        let mut candidates = Vec::new();
        let mut decoder = self.decoder.lock().map_err(|_| InferenceError::Busy)?;
        for chunk in points.chunks(CHUNK) {
            let prompt_count = chunk.len();
            let mut coords = Vec::with_capacity(prompt_count * 2);
            for (x, y) in chunk {
                coords.push(*x);
                coords.push(*y);
            }
            let coords_tensor = ort::value::Tensor::from_array((
                [1_usize, prompt_count, 1_usize, 2_usize],
                coords.into_boxed_slice(),
            ))?;
            let labels = vec![1_i64; prompt_count];
            let labels_tensor = ort::value::Tensor::from_array((
                [1_usize, prompt_count, 1_usize],
                labels.into_boxed_slice(),
            ))?;
            let outputs = decoder.run(ort::inputs![
                "image_embeddings" => embeddings_tensor.upcast_ref(),
                "image_positional_embeddings" => positional_tensor.upcast_ref(),
                "input_points" => coords_tensor,
                "input_labels" => labels_tensor
            ])?;
            let (iou_shape, ious) = outputs["iou_scores"].try_extract_tensor::<f32>()?;
            let (mask_shape, masks) = outputs["pred_masks"].try_extract_tensor::<f32>()?;
            candidates.extend(candidates_from(
                ious,
                masks,
                prompt_count,
                iou_shape.num_elements(),
                mask_shape.num_elements(),
                "SlimSAM",
            )?);
        }
        drop(decoder);
        let decoder_micros = decoder_started.elapsed().as_micros() as u64;

        Ok(finish(
            candidates,
            Target {
                fit,
                width: out_width,
                height: out_height,
            },
            Timing {
                prompts: points.len(),
                encoder_micros,
                decoder_micros,
            },
            "slimsam-77-uniform",
            &self.model_version,
        ))
    }
}

impl ObjectSegmenter for SlimSam {
    fn model_id(&self) -> &str {
        "slimsam-77-uniform"
    }

    fn model_version(&self) -> &str {
        &self.model_version
    }

    fn segment(
        &self,
        rgb: &[u8],
        width: u32,
        height: u32,
        map_width: u32,
        map_height: u32,
    ) -> Result<Vec<ObjectMask>, AnalysisError> {
        let proposals = self
            .proposals(rgb, width, height, map_width, map_height)
            .map_err(|err| AnalysisError::DecodeFailed(format!("slimsam: {err}")))?;
        Ok(proposals
            .proposals
            .into_iter()
            .map(|proposal| ObjectMask {
                mask: proposal.mask,
                confidence: proposal.confidence,
            })
            .collect())
    }
}

/// EfficientSAM-Ti, split encoder/decoder from the official repository.
///
/// **Measured and not adopted.** It loads and runs on DirectML, but with the documented
/// `batched_point_coords` interface its masks do not follow the prompt: three coordinate
/// conventions produced 0-2 degenerate full-width proposals instead of objects, and its
/// decoder costs one call per prompt (674-787 ms for 100 prompts versus SlimSAM's batched
/// 364 ms). The adapter is kept so a future export with a working prompt path can be re-tested;
/// it is not wired into analysis and the probe uses it only for that comparison.
pub struct EfficientSam {
    _environment: &'static ort::environment::Environment,
    encoder: Mutex<ort::session::Session>,
    decoder: Mutex<ort::session::Session>,
    provider: Provider,
    model_version: String,
}

impl std::fmt::Debug for EfficientSam {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EfficientSam")
            .field("provider", &self.provider.name())
            .finish()
    }
}

impl EfficientSam {
    /// Opens the split export.
    ///
    /// # Errors
    ///
    /// As [`crate::open_session`], plus an interface check for the decoder's tensors.
    pub fn open(
        encoder: &Path,
        decoder: &Path,
        provider: Provider,
        model_version: &str,
    ) -> Result<Self, InferenceError> {
        let environment = crate::environment()?;
        let encoder_session = crate::open_session(environment, encoder, provider)?;
        let decoder_session = crate::open_session(environment, decoder, provider)?;
        let names: Vec<&str> = decoder_session
            .inputs()
            .iter()
            .map(|input| input.name())
            .collect();
        for required in [
            "image_embeddings",
            "batched_point_coords",
            "batched_point_labels",
            "orig_im_size",
        ] {
            if !names.contains(&required) {
                return Err(InferenceError::Interface(format!(
                    "the EfficientSAM decoder has no {required} input"
                )));
            }
        }
        Ok(Self {
            _environment: environment,
            encoder: Mutex::new(encoder_session),
            decoder: Mutex::new(decoder_session),
            provider,
            model_version: model_version.to_owned(),
        })
    }

    /// Opens the model with the best available provider.
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_best(
        encoder: &Path,
        decoder: &Path,
        model_version: &str,
    ) -> Result<Self, InferenceError> {
        crate::open_best(|provider| Self::open(encoder, decoder, provider, model_version))
    }

    /// The provider the sessions were created with.
    #[must_use]
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// Runs automatic proposals on an RGB8 image.
    ///
    /// # Errors
    ///
    /// Returns [`InferenceError::Interface`] for an unexpected shape and
    /// [`InferenceError::Run`] for runtime failures.
    pub fn proposals(
        &self,
        rgb: &[u8],
        width: u32,
        height: u32,
        out_width: u32,
        out_height: u32,
    ) -> Result<Proposals, InferenceError> {
        let fit = Fit::new(width, height);
        let input = preprocess(rgb, width, height, &fit);
        let tensor = ort::value::Tensor::from_array((
            [1_usize, 3, SAM_INPUT_SIDE as usize, SAM_INPUT_SIDE as usize],
            input.into_boxed_slice(),
        ))?;

        let encoder_started = Instant::now();
        let embeddings = {
            let mut encoder = self.encoder.lock().map_err(|_| InferenceError::Busy)?;
            let outputs = encoder.run(ort::inputs!["batched_images" => tensor])?;
            let (shape, data) = outputs["image_embeddings"].try_extract_tensor::<f32>()?;
            if shape.num_elements() != 256 * 64 * 64 {
                return Err(InferenceError::Interface(format!(
                    "EfficientSAM produced {} embedding values",
                    shape.num_elements()
                )));
            }
            data.to_vec()
        };
        let encoder_micros = encoder_started.elapsed().as_micros() as u64;
        let embeddings_tensor = ort::value::Tensor::from_array((
            [1_usize, 256, 64, 64],
            embeddings.into_boxed_slice(),
        ))?;
        let original_size = ort::value::Tensor::from_array((
            [2_usize],
            vec![i64::from(MASK_SIDE), i64::from(MASK_SIDE)].into_boxed_slice(),
        ))?;

        let points = prompt_grid(&fit);
        let decoder_started = Instant::now();
        let mut candidates = Vec::with_capacity(points.len());
        let mut decoder = self.decoder.lock().map_err(|_| InferenceError::Busy)?;
        for (x, y) in &points {
            // Measured: neither the padded 1024 frame, the unpadded resized frame nor 0..1
            // normalisation makes this export follow the prompt. The unpadded frame is kept
            // because it is what EfficientSAM's own ResizeLongestSide produces.
            let coords = ort::value::Tensor::from_array((
                [1_usize, 1_usize, 1_usize, 2_usize],
                vec![*x - fit.x0 as f32, *y - fit.y0 as f32].into_boxed_slice(),
            ))?;
            let labels = ort::value::Tensor::from_array((
                [1_usize, 1_usize, 1_usize],
                vec![1.0_f32].into_boxed_slice(),
            ))?;
            let outputs = decoder.run(ort::inputs![
                "image_embeddings" => embeddings_tensor.upcast_ref(),
                "batched_point_coords" => coords,
                "batched_point_labels" => labels,
                "orig_im_size" => original_size.upcast_ref()
            ])?;
            let (iou_shape, ious) = outputs["iou_predictions"].try_extract_tensor::<f32>()?;
            let (mask_shape, masks) = outputs["output_masks"].try_extract_tensor::<f32>()?;
            if std::env::var_os("DD_SEGMENT_DEBUG").is_some() {
                let plane = (MASK_SIDE * MASK_SIDE) as usize;
                let mut stats = Vec::new();
                for m in 0..3 {
                    let slice = &masks[m * plane..(m + 1) * plane];
                    let positive = slice.iter().filter(|v| **v > 0.0).count() as f32 / plane as f32;
                    stats.push((ious.get(m).copied().unwrap_or(0.0), positive));
                }
                eprintln!("efficientsam per-mask (iou, frac>0) = {stats:?}");
            }
            candidates.extend(candidates_from(
                ious,
                masks,
                1,
                iou_shape.num_elements(),
                mask_shape.num_elements(),
                "EfficientSAM",
            )?);
        }
        drop(decoder);
        let decoder_micros = decoder_started.elapsed().as_micros() as u64;

        Ok(finish(
            candidates,
            Target {
                fit,
                width: out_width,
                height: out_height,
            },
            Timing {
                prompts: points.len(),
                encoder_micros,
                decoder_micros,
            },
            "efficient-sam-ti",
            &self.model_version,
        ))
    }
}

fn extract(
    outputs: &ort::session::SessionOutputs<'_>,
    index: usize,
) -> Result<Vec<f32>, InferenceError> {
    let (shape, data) = outputs[index].try_extract_tensor::<f32>()?;
    if shape.num_elements() != 256 * 64 * 64 {
        return Err(InferenceError::Interface(format!(
            "unexpected image embedding size {}",
            shape.num_elements()
        )));
    }
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_image_is_letterboxed_with_black_bars() {
        let fit = Fit::new(1024, 256);
        assert_eq!(fit.valid_width, SAM_INPUT_SIDE);
        assert_eq!(fit.valid_height, 256);
        assert_eq!(fit.x0, 0);
        assert_eq!(fit.y0, (SAM_INPUT_SIDE - 256) / 2);
    }

    #[test]
    fn the_grid_stays_inside_the_valid_region() {
        let fit = Fit::new(1024, 256);
        let points = prompt_grid(&fit);
        assert_eq!(points.len(), (GRID * GRID) as usize);
        let (_, y) = points[0];
        let top = fit.y0 as f32;
        let bottom = (fit.y0 + fit.valid_height) as f32;
        assert!(y >= top && y <= bottom, "{y} outside {top}..{bottom}");
        let (x, _) = points[points.len() - 1];
        assert!(x >= fit.x0 as f32 && x <= (fit.x0 + fit.valid_width) as f32);
    }

    #[test]
    fn preprocessing_puts_zero_in_the_padding_and_signal_in_the_band() {
        let rgb = vec![200_u8; 64 * 16 * 3];
        let fit = Fit::new(64, 16);
        let planes = preprocess(&rgb, 64, 16, &fit);
        let side = SAM_INPUT_SIDE as usize;
        // Top-left corner is padding, not the image.
        assert_eq!(planes[0], 0.0);
        // The centre row is signal.
        let centre = (SAM_INPUT_SIDE / 2) as usize * side + (SAM_INPUT_SIDE / 2) as usize;
        assert!((planes[centre] - (200.0 / 255.0 - 0.485) / 0.229).abs() < 0.01);
    }

    #[test]
    fn a_logit_mask_becomes_a_binary_output_in_the_valid_rect() {
        let fit = Fit::new(100, 50);
        let mut logits = vec![-10.0_f32; (MASK_SIDE * MASK_SIDE) as usize];
        for y in 100..140 {
            for x in 200..260 {
                logits[y * MASK_SIDE as usize + x] = 10.0;
            }
        }
        let proposal = to_output(&logits, &fit, 100, 50);
        assert_eq!((proposal.width, proposal.height), (100, 50));
        let on = proposal.mask.iter().filter(|v| **v > 0).count();
        assert!(on > 0, "expected a mask");
        assert!(proposal.mask.iter().filter(|v| **v > 0).count() < 100 * 50);
    }
}
