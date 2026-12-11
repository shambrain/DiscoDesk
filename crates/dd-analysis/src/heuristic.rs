//! The Gate 2 depth fallback, behind the real model seam.
//!
//! # What this is
//!
//! A deterministic luminance-and-blur heuristic. Brighter, smoother regions are
//! read as *nearer* than darker, busier regions. That is a plausible ordering for
//! most photographs and a wrong one for plenty of others, which is exactly why it
//! is labelled a heuristic, carries a low confidence, and is used only to move the
//! image by a few pixels.
//!
//! # What this is not
//!
//! It is not monocular depth estimation and must never be described as AI
//! inference. No model, weights or runtime are involved in this file.
//!
//! # The seam
//!
//! [`DepthEstimator`] is implemented by this heuristic today. A verified local
//! model (with redistributable weights, a recorded checkpoint hash, and a measured
//! runtime cost) would implement the same trait, report a real `model_id` and
//! `model_version`, and return [`DepthSource::Model`]. [`crate::pipeline`] already
//! folds that identity into the cache key, so switching implementations
//! invalidates cached results rather than mixing them.

use crate::error::AnalysisError;
use crate::maps::{DepthInfo, DepthSource, MapPlane, box_blur, luminance};

/// Produces a relative depth plane for an image.
pub trait DepthEstimator: Send + Sync {
    /// A stable identifier recorded in the cache key and the result.
    fn model_id(&self) -> &str;

    /// The implementation version, or the checkpoint hash for a model.
    fn model_version(&self) -> &str;

    /// Whether this is a heuristic or a real model.
    fn source(&self) -> DepthSource;

    /// How much the renderer should trust this estimator's plane, `0..=100`.
    ///
    /// This is a self-assessment, not a probability of correctness: a depth model
    /// reports the trust its adapter calibrated, and the heuristic reports its own
    /// cap so it can never look as trustworthy as a model. The pipeline combines it
    /// with image-based terms (exposure, detail, resolution) and a per-method cap.
    fn confidence(&self) -> u8 {
        60
    }

    /// Produces a `width * height` plane, row-major, 0 = far, 255 = near.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::DecodeFailed`] if `rgb` does not match the
    /// declared dimensions.
    fn estimate(&self, rgb: &[u8], width: u32, height: u32) -> Result<MapPlane, AnalysisError>;
}

/// The deterministic depth fallback.
#[derive(Debug, Clone, Copy, Default)]
pub struct LuminanceHeuristic;

impl LuminanceHeuristic {
    /// The identifier recorded in results and cache keys.
    pub const ID: &'static str = "heuristic-luminance-v1";

    /// Builds the plane from an existing luminance plane, so callers that already
    /// computed luminance do not compute it twice.
    #[must_use]
    pub fn from_luminance(lum: &[u8], width: u32, height: u32) -> MapPlane {
        if lum.is_empty() || width == 0 || height == 0 {
            return MapPlane {
                width,
                height,
                data: Vec::new(),
            };
        }

        let blurred = box_blur(lum, width, height, 3);
        let min = blurred.iter().copied().min().unwrap_or(0);
        let max = blurred.iter().copied().max().unwrap_or(255);
        let span = f32::from(max.saturating_sub(min)).max(1.0);

        // A photograph that is almost uniform in luminance carries almost no
        // depth ordering. Flattening the plane in that case is better than
        // amplifying sensor noise into a fake relief that the renderer would then
        // displace.
        let flat = span < 12.0;
        let data = blurred
            .iter()
            .map(|&value| {
                if flat {
                    128
                } else {
                    let normalised = f32::from(value.saturating_sub(min)) / span;
                    (normalised.clamp(0.0, 1.0) * 255.0).round() as u8
                }
            })
            .collect();

        MapPlane {
            width,
            height,
            data,
        }
    }

    /// Confidence for this plane, derived from how much luminance range it had.
    ///
    /// A flat image scores low, so the renderer reduces parallax instead of
    /// inventing relief.
    #[must_use]
    pub fn confidence_for(lum: &[u8]) -> u8 {
        if lum.is_empty() {
            return 0;
        }
        let min = lum.iter().copied().min().unwrap_or(0);
        let max = lum.iter().copied().max().unwrap_or(0);
        let spread = f32::from(max.saturating_sub(min)) / 255.0;
        // 0.35 spread of full range is already a normal photograph; cap at 45
        // because a heuristic must never look as trustworthy as a real model.
        ((spread / 0.35).clamp(0.0, 1.0) * 45.0).round() as u8
    }
}

impl DepthEstimator for LuminanceHeuristic {
    fn model_id(&self) -> &str {
        Self::ID
    }

    fn model_version(&self) -> &str {
        ""
    }

    fn source(&self) -> DepthSource {
        DepthSource::Heuristic
    }

    fn confidence(&self) -> u8 {
        // The cap `confidence_for` can reach: a heuristic never reports model trust.
        45
    }

    fn estimate(&self, rgb: &[u8], width: u32, height: u32) -> Result<MapPlane, AnalysisError> {
        let expected = width as usize * height as usize * 3;
        if rgb.len() < expected {
            return Err(AnalysisError::DecodeFailed(format!(
                "rgb buffer is {} bytes, {expected} required for {width}x{height}",
                rgb.len()
            )));
        }
        let mut lum = vec![0_u8; width as usize * height as usize];
        for (index, sample) in lum.iter_mut().enumerate() {
            let base = index * 3;
            *sample = luminance(rgb[base], rgb[base + 1], rgb[base + 2]);
        }
        Ok(Self::from_luminance(&lum, width, height))
    }
}

impl LuminanceHeuristic {
    /// The [`DepthInfo`] recorded in a result for this estimator.
    #[must_use]
    pub fn info(&self, confidence: u8) -> DepthInfo {
        DepthInfo {
            source: DepthSource::Heuristic,
            model_id: Self::ID.to_owned(),
            model_version: String::new(),
            confidence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(width: u32, height: u32) -> Vec<u8> {
        let mut rgb = Vec::new();
        for _y in 0..height {
            for x in 0..width {
                let value = ((x * 255) / (width - 1)) as u8;
                rgb.extend_from_slice(&[value, value, value]);
            }
        }
        rgb
    }

    #[test]
    fn a_gradient_produces_a_full_range_plane() {
        let estimator = LuminanceHeuristic;
        let plane = estimator.estimate(&gradient(64, 8), 64, 8).expect("plane");
        assert_eq!(plane.width, 64);
        assert_eq!(plane.height, 8);
        assert_eq!(plane.data.len(), 64 * 8);
        let min = *plane.data.iter().min().expect("non-empty");
        let max = *plane.data.iter().max().expect("non-empty");
        assert!(max > 240, "near end {max}");
        assert!(min < 15, "far end {min}");
    }

    #[test]
    fn a_uniform_image_is_flat_rather_than_amplified_noise() {
        let rgb = vec![90_u8; 32 * 32 * 3];
        let plane = LuminanceHeuristic.estimate(&rgb, 32, 32).expect("plane");
        assert!(
            plane.data.iter().all(|&value| value == 128),
            "a flat source must produce a flat plane"
        );
    }

    #[test]
    fn a_mismatched_buffer_is_rejected_not_panicked() {
        let error = LuminanceHeuristic
            .estimate(&[0, 0, 0], 10, 10)
            .expect_err("too small");
        assert!(matches!(error, AnalysisError::DecodeFailed(_)));
    }

    #[test]
    fn confidence_tracks_luminance_spread_and_is_capped_below_a_model() {
        assert_eq!(LuminanceHeuristic::confidence_for(&[]), 0);
        assert_eq!(LuminanceHeuristic::confidence_for(&[100; 64]), 0);
        let wide: Vec<u8> = (0..=255).collect();
        let confidence = LuminanceHeuristic::confidence_for(&wide);
        assert!(confidence > 30, "got {confidence}");
        assert!(confidence <= 45, "a heuristic must stay modest");
    }

    #[test]
    fn the_identity_is_recorded_as_a_heuristic_with_no_model_version() {
        let estimator = LuminanceHeuristic;
        assert_eq!(estimator.source(), DepthSource::Heuristic);
        assert_eq!(estimator.model_id(), "heuristic-luminance-v1");
        assert!(estimator.model_version().is_empty());
        let info = estimator.info(20);
        assert_eq!(info.source, DepthSource::Heuristic);
        assert_eq!(info.confidence, 20);
    }
}
