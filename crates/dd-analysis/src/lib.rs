//! DiscoDesk local wallpaper analysis.
//!
//! # Scope
//!
//! This crate answers "what is in this image?" once, offline, and caches the
//! answer. It never runs in the render loop: analysis is import/change work.
//!
//! # Honesty about depth
//!
//! There is **no verified local depth model** at Gate 2. Every depth map in this
//! build is produced by [`heuristic::LuminanceHeuristic`], a deterministic
//! luminance/blur function labelled [`DepthSource::Heuristic`] and carrying a low
//! confidence. The result says so in [`AnalysisResult::method`] and
//! [`AnalysisResult::depth`], and the renderer reduces parallax accordingly.
//! A model can be dropped in behind [`DepthEstimator`] later without touching the
//! renderer, and because the model identity is part of the cache key, its arrival
//! invalidates old entries instead of mixing outputs.
//!
//! ```no_run
//! use dd_analysis::{AnalysisPipeline, AnalysisSettings};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let pipeline = AnalysisPipeline::open_default(AnalysisSettings::default())?;
//! let outcome = pipeline.analyze_file(std::path::Path::new("C:/pics/a.jpg"))?;
//! println!("{} {:?}", outcome.result.meta.source.sha256, outcome.cache);
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod cache;
pub mod composite;
pub mod corrections;
pub mod decode;
pub mod error;
pub mod heuristic;
pub mod maps;
pub mod pipeline;
pub mod scene;

pub use cache::{AnalysisCache, CachedEntry, DEFAULT_BUDGET_BYTES};
pub use composite::{
    MAX_HOLE_FRACTION, ObjectLayer, ObjectQuality, SceneComposite, build_composite, quality_by_id,
};
pub use corrections::{
    CORRECTIONS_VERSION, CorrectionStore, MAX_CORRECTIONS, ObjectCorrection, SceneCorrections,
};
pub use decode::{DecodedImage, MAX_SOURCE_PIXELS, check_pixel_budget, decode};
pub use error::AnalysisError;
pub use heuristic::LuminanceHeuristic;
pub use maps::{
    DepthInfo, DepthSource, MapPlane, VisualMaps, build_maps, build_maps_with_depth, palette,
};
pub use pipeline::{
    AnalysisMethod, AnalysisOutcome, AnalysisPipeline, AnalysisResult, AnalysisSettings,
    AnalysisWork, CacheMode, CacheStatus, DETAIL_MAX_EDGE, DepthEstimator, PIPELINE_VERSION,
    SourceInfo,
};
pub use scene::{
    DEPTH_INVALID, MAX_OCCLUSION_OBJECTS, MAX_SCENE_OBJECTS, MIN_DEPTH_SPREAD, MotionState,
    ObjectMask, ObjectSegmenter, Occlusion, SCENE_VERSION, SceneLayer, SceneMeta, SceneObject,
    SceneSource, base64_encode, build_scene, labels_png,
};
