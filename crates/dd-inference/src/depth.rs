//! Depth Anything V2 Small as a [`dd_analysis::DepthEstimator`].
//!
//! # Preprocessing
//!
//! The pinned ONNX export takes `pixel_values` of shape `[1, 3, 518, 518]` with the
//! normalisation from `preprocessor_config.json` (rescale 1/255, mean
//! `[0.485, 0.456, 0.406]`, std `[0.229, 0.224, 0.225]`). The image is fitted into the
//! square with its aspect ratio preserved and edge pixels replicated into the bar, so a
//! 21:9 wallpaper is not squashed into a square. The valid rectangle is what the result is
//! read back from, so the bars never influence the map.
//!
//! # Output
//!
//! `predicted_depth` is **relative inverse depth**, larger = nearer. It is normalised
//! per image to `0..=255` and bilinearly resampled onto the analysis grid. It is never
//! reported as metric distance, and the plane carries no object identity.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use dd_analysis::{AnalysisError, DepthEstimator, DepthSource, MapPlane};

use crate::error::InferenceError;
use crate::provider::{Provider, candidates};

/// The square input the pinned export expects.
pub const INPUT_SIDE: u32 = 518;

/// Channel means from the pinned `preprocessor_config.json`.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
/// Channel standard deviations from the same file.
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// A loaded Depth Anything V2 Small session.
pub struct DepthAnything {
    /// Kept alive so the session's runtime outlives it.
    _environment: &'static ort::environment::Environment,
    session: Mutex<ort::session::Session>,
    provider: Provider,
    model_version: String,
    last_micros: AtomicU64,
}

impl std::fmt::Debug for DepthAnything {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DepthAnything")
            .field("provider", &self.provider.name())
            .field("model_version", &self.model_version)
            .field("last_micros", &self.last_micros.load(Ordering::Relaxed))
            .finish()
    }
}

impl DepthAnything {
    /// Opens the pinned export with an explicit provider.
    ///
    /// `model_version` is the manifest revision; it enters the analysis cache key, so a
    /// different checkpoint can never reuse a result produced by this one.
    ///
    /// # Errors
    ///
    /// Returns [`InferenceError::Environment`] when ONNX Runtime cannot start,
    /// [`InferenceError::Load`] when the file is not a usable graph, and
    /// [`InferenceError::Interface`] when the graph's inputs are not the expected single
    /// image tensor.
    pub fn open(
        model: &Path,
        provider: Provider,
        model_version: &str,
    ) -> Result<Self, InferenceError> {
        let environment = crate::environment()?;
        let mut builder = ort::session::Session::builder(environment)
            .map_err(|err| InferenceError::SessionConfig(err.to_string()))?;
        if provider == Provider::DirectMl {
            if !crate::provider::directml_compiled() {
                return Err(InferenceError::Environment(
                    "DirectML was requested but this build has no directml feature".to_owned(),
                ));
            }
            builder = builder
                .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])
                .map_err(|err| InferenceError::SessionConfig(err.to_string()))?;
        }
        let session = builder
            .commit_from_file(model)
            .map_err(|source| InferenceError::Load {
                path: model.display().to_string(),
                source,
            })?;
        if session.inputs().len() != 1 {
            return Err(InferenceError::Interface(format!(
                "expected one input, found {}",
                session.inputs().len()
            )));
        }
        if session.outputs().is_empty() {
            return Err(InferenceError::Interface(
                "the graph has no outputs".to_owned(),
            ));
        }
        Ok(Self {
            _environment: environment,
            session: Mutex::new(session),
            provider,
            model_version: model_version.to_owned(),
            last_micros: AtomicU64::new(0),
        })
    }

    /// Opens the model with the best provider this build can create, falling back to CPU.
    ///
    /// # Errors
    ///
    /// Returns the last failure when no provider could create a session.
    pub fn open_best(model: &Path, model_version: &str) -> Result<Self, InferenceError> {
        let mut last: Option<InferenceError> = None;
        for provider in candidates() {
            match Self::open(model, provider, model_version) {
                Ok(session) => return Ok(session),
                Err(err) => last = Some(err),
            }
        }
        Err(last.unwrap_or_else(|| {
            InferenceError::Environment("no execution provider is available".to_owned())
        }))
    }

    /// The provider the session was created with.
    #[must_use]
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// Wall-clock time of the last successful inference, in microseconds.
    #[must_use]
    pub fn last_inference_micros(&self) -> u64 {
        self.last_micros.load(Ordering::Relaxed)
    }

    /// Runs the model on an RGB8 buffer and returns the relative depth plane at
    /// `width` x `height`.
    fn infer(&self, rgb: &[u8], width: u32, height: u32) -> Result<MapPlane, AnalysisError> {
        let expected = (width as usize) * (height as usize) * 3;
        if rgb.len() < expected || width == 0 || height == 0 {
            return Err(AnalysisError::DecodeFailed(format!(
                "the depth input is {} bytes, expected {expected}",
                rgb.len()
            )));
        }
        let layout = Layout::fit(width, height);
        let input = preprocess(rgb, width, height, &layout);
        let tensor = ort::value::Tensor::from_array((
            [1_usize, 3, INPUT_SIDE as usize, INPUT_SIDE as usize],
            input.into_boxed_slice(),
        ))
        .map_err(|err| AnalysisError::DecodeFailed(format!("the depth tensor: {err}")))?;

        let started = Instant::now();
        let mut session = self
            .session
            .lock()
            .map_err(|_| AnalysisError::DecodeFailed("the depth session is busy".to_owned()))?;
        let values = {
            let outputs = session
                .run(ort::inputs![tensor])
                .map_err(|err| AnalysisError::DecodeFailed(format!("depth inference: {err}")))?;
            let (shape, data) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|err| AnalysisError::DecodeFailed(format!("the depth output: {err}")))?;
            let count = shape.num_elements();
            if count < (INPUT_SIDE * INPUT_SIDE) as usize {
                return Err(AnalysisError::DecodeFailed(format!(
                    "the depth output has {count} values, expected {}",
                    INPUT_SIDE * INPUT_SIDE
                )));
            }
            data.to_vec()
        };
        drop(session);
        self.last_micros
            .store(started.elapsed().as_micros() as u64, Ordering::Relaxed);

        let cropped = normalise(&values, &layout);
        Ok(resample(
            &cropped,
            layout.valid_width,
            layout.valid_height,
            width,
            height,
        ))
    }
}

impl DepthEstimator for DepthAnything {
    fn model_id(&self) -> &str {
        "depth-anything-v2-small"
    }

    fn model_version(&self) -> &str {
        &self.model_version
    }

    fn source(&self) -> DepthSource {
        DepthSource::Model
    }

    fn confidence(&self) -> u8 {
        // Relative depth from a small model: useful for a few pixels of parallax and for
        // layer ordering, not a metric reconstruction. The pipeline still applies its own
        // image-based terms and a 92 cap.
        78
    }

    fn estimate(&self, rgb: &[u8], width: u32, height: u32) -> Result<MapPlane, AnalysisError> {
        self.infer(rgb, width, height)
    }
}

/// Where the image sits inside the 518x518 square.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    x0: u32,
    y0: u32,
    valid_width: u32,
    valid_height: u32,
}

impl Layout {
    fn fit(width: u32, height: u32) -> Self {
        let scale = (INPUT_SIDE as f32 / width as f32).min(INPUT_SIDE as f32 / height as f32);
        let valid_width = ((width as f32 * scale).round() as u32).clamp(1, INPUT_SIDE);
        let valid_height = ((height as f32 * scale).round() as u32).clamp(1, INPUT_SIDE);
        Self {
            x0: (INPUT_SIDE - valid_width) / 2,
            y0: (INPUT_SIDE - valid_height) / 2,
            valid_width,
            valid_height,
        }
    }
}

/// Fits, normalises and lays the image out as NCHW.
fn preprocess(rgb: &[u8], width: u32, height: u32, layout: &Layout) -> Vec<f32> {
    let side = INPUT_SIDE as usize;
    let mut planes = vec![0.0_f32; 3 * side * side];
    for y in 0..side {
        for x in 0..side {
            // Bilinear sample of the source at the destination pixel centre.
            let sx = if layout.valid_width <= 1 {
                0.0
            } else {
                (x as f32 - layout.x0 as f32) * (width as f32 - 1.0)
                    / (layout.valid_width as f32 - 1.0)
            };
            let sy = if layout.valid_height <= 1 {
                0.0
            } else {
                (y as f32 - layout.y0 as f32) * (height as f32 - 1.0)
                    / (layout.valid_height as f32 - 1.0)
            };
            let (r, g, b) = sample(rgb, width, height, sx, sy);
            let index = y * side + x;
            planes[index] = (r / 255.0 - MEAN[0]) / STD[0];
            planes[side * side + index] = (g / 255.0 - MEAN[1]) / STD[1];
            planes[2 * side * side + index] = (b / 255.0 - MEAN[2]) / STD[2];
        }
    }
    planes
}

/// Bilinear RGB sample with clamped coordinates, so the bar replicates the edge.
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

/// Crops the valid rectangle, then maps the finite range to 0..=255.
fn normalise(values: &[f32], layout: &Layout) -> Vec<f32> {
    let side = INPUT_SIDE as usize;
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    let mut cropped = Vec::with_capacity((layout.valid_width * layout.valid_height) as usize);
    for y in 0..layout.valid_height {
        for x in 0..layout.valid_width {
            let value = values[((y + layout.y0) as usize) * side + (x + layout.x0) as usize];
            if value.is_finite() {
                min = min.min(value);
                max = max.max(value);
                cropped.push(value);
            } else {
                cropped.push(0.0);
            }
        }
    }
    let span = (max - min).max(1e-6);
    for value in &mut cropped {
        *value = ((*value - min) / span).clamp(0.0, 1.0);
    }
    cropped
}

/// Bilinear resample of a normalised grid onto the analysis plane.
fn resample(
    values: &[f32],
    from_width: u32,
    from_height: u32,
    to_width: u32,
    to_height: u32,
) -> MapPlane {
    let mut data = vec![0_u8; (to_width * to_height) as usize];
    if from_width == 0 || from_height == 0 {
        return MapPlane {
            width: to_width,
            height: to_height,
            data,
        };
    }
    for y in 0..to_height {
        let sy = if to_height <= 1 {
            0.0
        } else {
            y as f32 * (from_height as f32 - 1.0) / (to_height as f32 - 1.0)
        };
        for x in 0..to_width {
            let sx = if to_width <= 1 {
                0.0
            } else {
                x as f32 * (from_width as f32 - 1.0) / (to_width as f32 - 1.0)
            };
            let x0 = sx.floor() as u32;
            let y0 = sy.floor() as u32;
            let x1 = (x0 + 1).min(from_width - 1);
            let y1 = (y0 + 1).min(from_height - 1);
            let fx = sx - x0 as f32;
            let fy = sy - y0 as f32;
            let at = |px: u32, py: u32| values[(py * from_width + px) as usize];
            let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
            let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
            let value = top * (1.0 - fy) + bottom * fy;
            data[(y * to_width + x) as usize] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    MapPlane {
        width: to_width,
        height: to_height,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_image_is_letterboxed_not_squashed() {
        let layout = Layout::fit(3440, 1440);
        assert_eq!(layout.valid_width, INPUT_SIDE);
        assert!(layout.valid_height < INPUT_SIDE);
        assert_eq!(layout.y0, (INPUT_SIDE - layout.valid_height) / 2);
        assert_eq!(layout.x0, 0);
    }

    #[test]
    fn a_tall_image_is_letterboxed_on_the_x_axis() {
        let layout = Layout::fit(1080, 1920);
        assert_eq!(layout.valid_height, INPUT_SIDE);
        assert!(layout.valid_width < INPUT_SIDE);
        assert_eq!(layout.x0, (INPUT_SIDE - layout.valid_width) / 2);
    }

    #[test]
    fn preprocessing_produces_three_normalised_planes() {
        let rgb = vec![128_u8; 64 * 32 * 3];
        let layout = Layout::fit(64, 32);
        let planes = preprocess(&rgb, 64, 32, &layout);
        assert_eq!(planes.len(), 3 * (INPUT_SIDE * INPUT_SIDE) as usize);
        // Mid grey maps to (0.502 - mean) / std per channel, not to zero.
        let centre = (INPUT_SIDE * INPUT_SIDE / 2) as usize;
        assert!((planes[centre] - (0.502 - MEAN[0]) / STD[0]).abs() < 0.05);
    }

    #[test]
    fn normalisation_maps_the_cropped_range_to_the_full_byte_range() {
        let side = INPUT_SIDE as usize;
        let mut values = vec![f32::NAN; side * side];
        let layout = Layout::fit(INPUT_SIDE, INPUT_SIDE);
        values[0] = 2.0;
        values[1] = 4.0;
        values[side] = 3.0;
        values[side + 1] = 5.0;
        let cropped = normalise(&values, &layout);
        assert_eq!(cropped.len(), side * side);
        assert_eq!(cropped[0], 0.0);
        assert!((cropped[1] - 2.0 / 3.0).abs() < 1e-6);
        assert!((cropped[side] - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(cropped[side + 1], 1.0);
    }

    #[test]
    fn resampling_hits_the_requested_size_and_keeps_the_order() {
        let plane = resample(&[0.0, 1.0, 1.0, 0.0], 2, 2, 4, 4);
        assert_eq!((plane.width, plane.height), (4, 4));
        assert_eq!(plane.data.len(), 16);
        assert!(plane.data[0] < plane.data[3]);
    }
}
