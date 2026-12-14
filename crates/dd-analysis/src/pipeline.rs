//! The analysis pipeline: source bytes in, cached [`AnalysisResult`] out.
//!
//! # Order of work
//!
//! ```text
//! read file (bounded)  ->  stat again, changed?  ->  sha256
//!   ->  cache key       ->  cache hit?  ->  done
//!   ->  decode (guarded) ->  downsample ->  maps ->  palette ->  cache write
//! ```
//!
//! The cache check happens **before** decoding, so a repeated load of a 4K
//! wallpaper costs a hash and a file read rather than a decode and a full set of
//! maps.
//!
//! # Why the key is not the path
//!
//! See [`crate::cache`]. A path key would miss when the user moves a file and
//! collide when two users have `wallpaper.jpg`. The key is the content hash plus
//! everything that changes the output.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::cache::{AnalysisCache, CachedEntry};
use crate::decode::{DecodedImage, decode};
use crate::error::AnalysisError;
use crate::heuristic::LuminanceHeuristic;
use crate::maps::{
    DepthInfo, DepthSource, MapPlane, VisualMaps, build_maps, build_maps_with_depth, downsample_to,
    palette,
};
use crate::scene::{ObjectSegmenter, SceneMeta, SceneSource, build_scene};

pub use crate::heuristic::DepthEstimator;

/// Bumped whenever the produced values change meaning. Part of the cache key.
///
/// v1: Gate 2 initial maps, heuristic depth, coarse-quantised palette.
/// v2: subject protection amplified and particle-safe reweighted toward flatness.
/// v3: detail is measured against the image's own 90th-percentile edge magnitude,
///     because an absolute threshold protected 0.3% of a real soft-edged wallpaper.
/// v4: the injected depth estimator is actually used (the plane, its identity and its
///     trust), a failed model falls back to the heuristic with a warning, and a model
///     result may report confidence above the heuristic's cap.
/// v5: object segmentation produces a scene (object records plus a label plane); the cache
///     payload carries eight planes and the cache key includes the segmenter identity.
/// v6: the scene carries robust depth statistics, deterministic label ownership, an overlap
///     graph and foreground/middle/background assignment; depth `0` means "no evidence".
/// v7: segmentation runs at a bounded detail resolution (long edge 1024) and the result
///     carries a detail label plane for compositing; the cache payload has nine planes.
/// v8: stored user corrections are applied after segmentation and their revision is part of
///     the cache key.
pub const PIPELINE_VERSION: u32 = 8;

/// Long edge of the detail label plane used for compositing.
///
/// The segmenter's decoder grid is 256, so a 1024-wide plane keeps the mask's own fidelity
/// without paying for a full-resolution plane.
pub const DETAIL_MAX_EDGE: u32 = 1024;

/// Refuse sources larger than this on disk.
///
/// A wallpaper is never 64 MiB. Refusing early keeps a mis-selected video or disk
/// image from being read into memory.
pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// Knobs that change the produced result, and therefore the cache key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisSettings {
    /// Width of the analysis maps. Height follows the source aspect ratio.
    ///
    /// 320 keeps the seven planes at roughly 320x180x7 = 400 KiB for a 16:9 image,
    /// which is cheap to cache, upload and sample, while still describing a 4K
    /// wallpaper's composition far better than a 64-wide thumbnail.
    pub map_width: u32,
    /// Number of palette entries to keep.
    pub palette_colours: usize,
}

impl Default for AnalysisSettings {
    fn default() -> Self {
        Self {
            map_width: 320,
            palette_colours: 8,
        }
    }
}

impl AnalysisSettings {
    /// Rejects settings the pipeline cannot honour.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::DecodeFailed`] for an out-of-range map width or
    /// palette size.
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if !(16..=1024).contains(&self.map_width) {
            return Err(AnalysisError::DecodeFailed(format!(
                "map width {} is outside 16..=1024",
                self.map_width
            )));
        }
        if !(1..=32).contains(&self.palette_colours) {
            return Err(AnalysisError::DecodeFailed(format!(
                "palette size {} is outside 1..=32",
                self.palette_colours
            )));
        }
        Ok(())
    }

    /// The settings fingerprint folded into the cache key.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        format!(
            "mapWidth={};paletteColours={}",
            self.map_width, self.palette_colours
        )
    }
}

/// Identity of the image the result describes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    /// Lowercase hex SHA-256 of the source bytes as read.
    pub sha256: String,
    /// Decoded width after orientation.
    pub width: u32,
    /// Decoded height after orientation.
    pub height: u32,
    /// The container the decoder reported, e.g. `jpg`.
    pub format: String,
    /// The EXIF orientation that was applied, 1..=8.
    pub orientation: u16,
    /// Bytes read from disk.
    pub byte_len: u64,
}

/// Which analysis method produced this result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnalysisMethod {
    /// Deterministic heuristics only. No model was involved.
    Heuristic,
    /// A local depth model ran. Not reachable at Gate 2.
    Model,
}

/// Everything about a result except the pixel planes.
///
/// This is what crosses IPC. It is deliberately small: no plane data, no path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisMeta {
    /// The pipeline version that produced it.
    pub pipeline_version: u32,
    /// Source identity.
    pub source: SourceInfo,
    /// Which method ran.
    pub method: AnalysisMethod,
    /// Depth identity and confidence.
    pub depth: DepthInfo,
    /// Overall confidence in the visual maps, 0..=100.
    pub confidence: u8,
    /// Warnings about this analysis, e.g. a model that fell back to the heuristic.
    ///
    /// Empty when nothing went wrong. A client must show these rather than silently
    /// presenting a heuristic result as a model result.
    pub warnings: Vec<String>,
    /// The scene: object proposals, their depth ordering and protection state.
    pub scene: SceneMeta,
    /// Up to `palette_colours` dominant colours, most populous first.
    pub palette: Vec<[u8; 3]>,
    /// Mean relative luminance, 0..=1.
    pub luminance_mean: f32,
    /// Standard deviation of luminance, 0..=1.
    pub contrast: f32,
    /// Fraction of pixels the renderer should protect from particle motion.
    pub protected_fraction: f32,
    /// Fraction of pixels where particles are acceptable.
    pub particle_safe_fraction: f32,
    /// Width of the analysis maps.
    pub maps_width: u32,
    /// Height of the analysis maps.
    pub maps_height: u32,
    /// Width of the detail label plane used for compositing.
    pub detail_width: u32,
    /// Height of the detail label plane used for compositing.
    pub detail_height: u32,
    /// Wall-clock time spent decoding and building maps.
    pub analysis_micros: u64,
}

/// A validated analysis: small metadata plus the pixel planes the renderer needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisResult {
    /// Scalar metadata; also the IPC payload.
    pub meta: AnalysisMeta,
    /// The planes, at `meta.maps_width` x `meta.maps_height`.
    pub maps: VisualMaps,
    /// Object label indices per map pixel, `0` for background. Separate from `maps` so the
    /// renderer's seven-plane contract is unchanged.
    pub labels: MapPlane,
    /// The same ownership at a bounded detail resolution, for object edges at display size.
    pub detail: MapPlane,
}

impl AnalysisResult {
    /// Whether every plane matches the declared map dimensions.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        let expected = (self.meta.maps_width as usize) * (self.meta.maps_height as usize);
        self.maps.planes().all(|plane| {
            plane.width == self.meta.maps_width
                && plane.height == self.meta.maps_height
                && plane.data.len() == expected
        }) && self.labels.width == self.meta.maps_width
            && self.labels.height == self.meta.maps_height
            && self.labels.data.len() == expected
            && self.detail.width == self.meta.detail_width
            && self.detail.height == self.meta.detail_height
            && self.detail.data.len()
                == (self.meta.detail_width as usize) * (self.meta.detail_height as usize)
    }
}

/// Whether a result came from the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CacheStatus {
    /// A valid entry was found and reused.
    Hit,
    /// No entry existed; the image was analysed.
    Miss,
    /// An entry existed but was corrupt or from another version; it was replaced.
    Invalid,
}

/// The result of one analysis request.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisOutcome {
    /// The analysis.
    pub result: AnalysisResult,
    /// Whether the cache served it.
    pub cache: CacheStatus,
    /// The content-addressed key, for diagnostics.
    pub cache_key: String,
}

/// Whether the cache may be used for this request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheMode {
    /// Reuse a valid entry when one exists.
    UseCache,
    /// Ignore any entry and recompute, replacing it.
    Recompute,
}

/// Runs analysis and owns the cache.
pub struct AnalysisPipeline {
    cache: AnalysisCache,
    settings: AnalysisSettings,
    depth: Arc<dyn DepthEstimator>,
    /// Optional object segmentation. Absent means the scene metadata says `none` and no
    /// object plane is produced; the visual maps are unaffected either way.
    segmenter: Option<Arc<dyn ObjectSegmenter>>,
    /// Stored user corrections, applied after segmentation and keyed by the source hash.
    corrections: Option<Arc<dyn crate::corrections::CorrectionStore>>,
}

impl std::fmt::Debug for AnalysisPipeline {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AnalysisPipeline")
            .field("root", &self.cache.root())
            .field("settings", &self.settings)
            .field("depth_model", &self.depth.model_id())
            .finish()
    }
}

impl AnalysisPipeline {
    /// Opens the cache under the user's local application-data directory.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::CacheUnavailable`] when no such directory exists
    /// or cannot be created.
    pub fn open_default(settings: AnalysisSettings) -> Result<Self, AnalysisError> {
        Self::with_cache(AnalysisCache::open_default()?, settings)
    }

    /// Uses an already-open cache.
    ///
    /// # Errors
    ///
    /// Returns the validation error for out-of-range settings.
    pub fn with_cache(
        cache: AnalysisCache,
        settings: AnalysisSettings,
    ) -> Result<Self, AnalysisError> {
        settings.validate()?;
        Ok(Self {
            cache,
            settings,
            depth: Arc::new(LuminanceHeuristic),
            segmenter: None,
            corrections: None,
        })
    }

    /// Replaces the depth estimator. The model identity enters the cache key.
    #[must_use]
    pub fn with_depth_estimator(mut self, estimator: Arc<dyn DepthEstimator>) -> Self {
        self.depth = estimator;
        self
    }

    /// Adds object segmentation. Its identity enters the cache key.
    #[must_use]
    pub fn with_segmenter(mut self, segmenter: Arc<dyn ObjectSegmenter>) -> Self {
        self.segmenter = Some(segmenter);
        self
    }

    /// Adds stored user corrections. Their revision enters the cache key.
    #[must_use]
    pub fn with_corrections(
        mut self,
        corrections: Arc<dyn crate::corrections::CorrectionStore>,
    ) -> Self {
        self.corrections = Some(corrections);
        self
    }

    /// The active settings.
    #[must_use]
    pub fn settings(&self) -> AnalysisSettings {
        self.settings
    }

    /// The cache root, for diagnostics.
    #[must_use]
    pub fn cache_root(&self) -> &Path {
        self.cache.root()
    }

    /// The cache key this pipeline would use for `source_bytes`.
    #[must_use]
    pub fn key_for(&self, source_bytes: &[u8]) -> String {
        // The corrections revision is part of the identity: editing a protection or layer
        // must not reuse the scene produced before the edit.
        let revision = self
            .corrections
            .as_ref()
            .map_or(0, |store| store.revision(&sha256_hex(source_bytes)));
        let fingerprint = format!("{};corrections={revision}", self.settings.fingerprint());
        AnalysisCache::key(
            source_bytes,
            PIPELINE_VERSION,
            &fingerprint,
            self.depth.model_id(),
            self.depth.model_version(),
            self.segmenter
                .as_ref()
                .map_or("", |segmenter| segmenter.model_id()),
            self.segmenter
                .as_ref()
                .map_or("", |segmenter| segmenter.model_version()),
        )
    }

    /// Reads, hashes and analyses a file.
    ///
    /// The file is opened read-only. Its modification time and length are checked
    /// after reading, so a file edited during the read is reported as
    /// [`AnalysisError::SourceChanged`] instead of analysed half-old.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::ReadFailed`] when the path is not a readable file,
    /// [`AnalysisError::TooManyPixels`] or [`AnalysisError::DecodeFailed`] for
    /// unusable images, and the cache errors from [`Self::analyze_bytes`].
    pub fn analyze_file(&self, path: &Path) -> Result<AnalysisOutcome, AnalysisError> {
        self.analyze_file_with(path, CacheMode::UseCache)
    }

    /// As [`Self::analyze_file`], optionally ignoring an existing cache entry.
    ///
    /// # Errors
    ///
    /// As [`Self::analyze_file`].
    pub fn analyze_file_with(
        &self,
        path: &Path,
        mode: CacheMode,
    ) -> Result<AnalysisOutcome, AnalysisError> {
        let bytes = read_source(path)?;
        self.analyze_bytes_with(&bytes, mode)
    }

    /// Analyses bytes already in memory.
    ///
    /// # Errors
    ///
    /// Propagates decode, pixel-budget and cache errors.
    pub fn analyze_bytes(&self, bytes: &[u8]) -> Result<AnalysisOutcome, AnalysisError> {
        self.analyze_bytes_with(bytes, CacheMode::UseCache)
    }

    /// As [`Self::analyze_bytes`], optionally ignoring an existing cache entry.
    ///
    /// # Errors
    ///
    /// Propagates decode, pixel-budget and cache errors.
    pub fn analyze_bytes_with(
        &self,
        bytes: &[u8],
        mode: CacheMode,
    ) -> Result<AnalysisOutcome, AnalysisError> {
        if bytes.is_empty() {
            return Err(AnalysisError::EmptySource);
        }
        let key = self.key_for(bytes);
        let lookup = self.lookup(&key, mode);
        if let Lookup::Hit(result) = lookup {
            return Ok(self.outcome(*result, CacheStatus::Hit, key));
        }
        // Decode happens only after the cache check, so a repeated load costs a
        // hash and a file read rather than a decode.
        let decoded = decode(bytes)?;
        Ok(self.complete(bytes, &decoded, lookup.status(), key))
    }

    /// Analyses an already-decoded image.
    ///
    /// Used when the caller needs the pixels themselves — the renderer does, to
    /// upload them as a texture — so decoding twice would be wasted work. The
    /// cache check still happens first, and the decoded buffer is ignored on a hit.
    ///
    /// # Errors
    ///
    /// Propagates cache and map-building errors.
    pub fn analyze_decoded(
        &self,
        bytes: &[u8],
        decoded: &DecodedImage,
        mode: CacheMode,
    ) -> Result<AnalysisOutcome, AnalysisError> {
        if !decoded.is_consistent() {
            return Err(AnalysisError::DecodeFailed(
                "the decoded buffer does not match its dimensions".to_owned(),
            ));
        }
        let key = self.key_for(bytes);
        let lookup = self.lookup(&key, mode);
        if let Lookup::Hit(result) = lookup {
            return Ok(self.outcome(*result, CacheStatus::Hit, key));
        }
        Ok(self.complete(bytes, decoded, lookup.status(), key))
    }

    /// Reads, analyses and **returns the decoded pixels** as well as the result.
    ///
    /// This is what the engine uses to produce a wallpaper texture and its
    /// analysis in one pass. The file is read once and decoded once; on a cache hit
    /// only the map computation is skipped.
    ///
    /// # Errors
    ///
    /// As [`Self::analyze_file`].
    pub fn analyze_file_for_render(
        &self,
        path: &Path,
        mode: CacheMode,
    ) -> Result<AnalysisWork, AnalysisError> {
        let bytes = read_source(path)?;
        let key = self.key_for(&bytes);
        let lookup = self.lookup(&key, mode);
        // The pixels are needed for the texture even on a hit.
        let decoded = decode(&bytes)?;
        let outcome = match lookup {
            Lookup::Hit(result) => self.outcome(*result, CacheStatus::Hit, key),
            other => self.complete(&bytes, &decoded, other.status(), key),
        };
        Ok(AnalysisWork { outcome, decoded })
    }

    /// The cache state for `key`.
    fn lookup(&self, key: &str, mode: CacheMode) -> Lookup {
        if mode == CacheMode::Recompute {
            return Lookup::Miss;
        }
        match self.cache.read(key) {
            Ok(Some(entry)) => match decode_entry(&entry) {
                Ok(result) => Lookup::Hit(Box::new(result)),
                // A stale or damaged entry is replaced rather than surfaced as a
                // failure: the user asked for a wallpaper, not for a cache.
                Err(_) => Lookup::Invalid,
            },
            Ok(None) => Lookup::Miss,
            Err(_) => Lookup::Invalid,
        }
    }

    /// Computes, stores and wraps a result for an already-decoded image.
    fn complete(
        &self,
        bytes: &[u8],
        decoded: &DecodedImage,
        status: CacheStatus,
        key: String,
    ) -> AnalysisOutcome {
        let result = self.compute_from_decoded(bytes, decoded);
        self.store(&key, &result);
        self.outcome(result, status, key)
    }

    fn outcome(&self, result: AnalysisResult, cache: CacheStatus, key: String) -> AnalysisOutcome {
        AnalysisOutcome {
            result,
            cache,
            cache_key: key,
        }
    }

    fn store(&self, key: &str, result: &AnalysisResult) {
        // A cache write failure must not fail the analysis the user asked for:
        // the wallpaper still needs to render. The miss shows up as a slower next
        // load, which the caller reports through `cacheRoot` diagnostics.
        if let Ok(entry) = encode_entry(result) {
            let _ = self.cache.write(key, &entry);
        }
    }

    fn compute_from_decoded(&self, bytes: &[u8], decoded: &DecodedImage) -> AnalysisResult {
        let started = Instant::now();
        let (small, map_width, map_height) = downsample_to(
            &decoded.rgb,
            decoded.width,
            decoded.height,
            self.settings.map_width,
        );

        // The estimator is asked first; a model's plane is resampled onto the map
        // grid by `build_maps_with_depth`. A failure is not fatal: the deterministic
        // heuristic still produces a usable scene, and the warning says what failed.
        let mut warnings = Vec::new();
        let (maps, depth_source, model_used) = match self
            .depth
            .estimate(&small, map_width, map_height)
        {
            Ok(plane) => {
                let model = matches!(self.depth.source(), DepthSource::Model);
                (
                    build_maps_with_depth(&small, map_width, map_height, Some(plane)),
                    self.depth.source(),
                    model,
                )
            }
            Err(err) => {
                warnings.push(format!(
                        "the depth model {} did not produce a plane ({err}); the deterministic heuristic was used",
                        self.depth.model_id()
                    ));
                (
                    build_maps(&small, map_width, map_height),
                    DepthSource::Heuristic,
                    false,
                )
            }
        };

        let lum = &maps.luminance.data;
        let luminance_mean = mean_unit(lum);
        let contrast = std_dev_unit(lum);
        let protected_fraction = fraction_above(&maps.protect.data, 128);
        let particle_safe_fraction = fraction_above(&maps.particle_safe.data, 140);

        let depth_confidence = if model_used {
            self.depth.confidence()
        } else {
            LuminanceHeuristic::confidence_for(lum)
        };
        let confidence = overall_confidence(
            decoded,
            depth_confidence,
            luminance_mean,
            contrast,
            if model_used { 92.0 } else { 65.0 },
        );

        // Objects are proposed once at a bounded detail resolution (the decoder's own grid
        // is far coarser than the wallpaper, so asking for map width would throw away edge
        // detail for free). The map-resolution masks are derived by nearest downsampling for
        // the scene statistics; the detail masks produce the detail label plane the renderer
        // and compositor sample.
        let detail_width = decoded.width.min(DETAIL_MAX_EDGE);
        let detail_height = ((u64::from(decoded.height) * u64::from(detail_width))
            / u64::from(decoded.width.max(1)))
        .max(1) as u32;
        let (mut scene, labels, detail) = match &self.segmenter {
            Some(segmenter) => match segmenter.segment(
                &decoded.rgb,
                decoded.width,
                decoded.height,
                detail_width,
                detail_height,
            ) {
                Ok(detail_masks) => {
                    let map_masks: Vec<crate::scene::ObjectMask> = detail_masks
                        .iter()
                        .map(|mask| crate::scene::ObjectMask {
                            mask: downsample_mask(
                                &mask.mask,
                                detail_width,
                                detail_height,
                                map_width,
                                map_height,
                            ),
                            confidence: mask.confidence,
                        })
                        .collect();
                    let (scene, labels) = build_scene(
                        &map_masks,
                        &maps.depth,
                        &maps.protect,
                        map_width,
                        map_height,
                        segmenter.model_id(),
                        segmenter.model_version(),
                    );
                    let detail = crate::scene::paint_labels(
                        &detail_masks,
                        &scene.objects,
                        detail_width,
                        detail_height,
                    );
                    (scene, labels, detail)
                }
                Err(err) => {
                    warnings.push(format!(
                        "the segmentation model {} did not produce objects ({err}); the scene is empty",
                        segmenter.model_id()
                    ));
                    (
                        SceneMeta::empty(SceneSource::None, "", ""),
                        SceneMeta::empty_labels(map_width, map_height),
                        SceneMeta::empty_labels(detail_width, detail_height),
                    )
                }
            },
            None => (
                SceneMeta::empty(SceneSource::None, "", ""),
                SceneMeta::empty_labels(map_width, map_height),
                SceneMeta::empty_labels(detail_width, detail_height),
            ),
        };

        // Stored user corrections are applied after segmentation, never written into the model
        // result. A correction for an object the new scene no longer contains is reported and
        // ignored rather than transferred to a different object.
        if let Some(store) = &self.corrections {
            let source_sha = sha256_hex(bytes);
            if let Some(corrections) = store.load(&source_sha) {
                let applied = corrections.apply(&mut scene);
                let stale = corrections.objects.len().saturating_sub(applied);
                if stale > 0 {
                    warnings.push(format!(
                        "{stale} stored correction(s) refer to objects that no longer exist and were ignored"
                    ));
                }
            }
        }

        let result = AnalysisResult {
            meta: AnalysisMeta {
                pipeline_version: PIPELINE_VERSION,
                source: SourceInfo {
                    sha256: sha256_hex(bytes),
                    width: decoded.width,
                    height: decoded.height,
                    format: decoded.format.clone(),
                    orientation: decoded.orientation,
                    byte_len: bytes.len() as u64,
                },
                method: if model_used {
                    AnalysisMethod::Model
                } else {
                    AnalysisMethod::Heuristic
                },
                depth: DepthInfo {
                    source: depth_source,
                    model_id: if model_used {
                        self.depth.model_id().to_owned()
                    } else {
                        LuminanceHeuristic::ID.to_owned()
                    },
                    model_version: if model_used {
                        self.depth.model_version().to_owned()
                    } else {
                        String::new()
                    },
                    confidence: depth_confidence,
                },
                confidence,
                warnings,
                scene,
                palette: palette(&small, self.settings.palette_colours),
                luminance_mean,
                contrast,
                protected_fraction,
                particle_safe_fraction,
                maps_width: map_width,
                maps_height: map_height,
                detail_width,
                detail_height,
                analysis_micros: 0,
            },
            maps,
            labels,
            detail,
        };

        AnalysisResult {
            meta: AnalysisMeta {
                analysis_micros: started.elapsed().as_micros() as u64,
                ..result.meta
            },
            ..result
        }
    }
}

/// The cache lookup outcome for one key.
enum Lookup {
    Hit(Box<AnalysisResult>),
    Miss,
    Invalid,
}

impl Lookup {
    fn status(&self) -> CacheStatus {
        match self {
            Self::Hit(_) => CacheStatus::Hit,
            Self::Miss => CacheStatus::Miss,
            Self::Invalid => CacheStatus::Invalid,
        }
    }
}

/// A render-oriented analysis: the result plus the pixels it was computed from.
#[derive(Debug)]
pub struct AnalysisWork {
    /// Analysis metadata, maps, cache status and key.
    pub outcome: AnalysisOutcome,
    /// The decoded image, at full source resolution, for texture upload.
    pub decoded: DecodedImage,
}

/// Reads a source file, refusing anything implausibly large and re-checking that
/// it did not change while being read.
fn read_source(path: &Path) -> Result<Vec<u8>, AnalysisError> {
    let metadata = std::fs::metadata(path)
        .map_err(|err| AnalysisError::ReadFailed(format!("{}: {err}", path.display())))?;
    if !metadata.is_file() {
        return Err(AnalysisError::ReadFailed(format!(
            "{}: not a file",
            path.display()
        )));
    }
    if metadata.len() == 0 {
        return Err(AnalysisError::EmptySource);
    }
    if metadata.len() > MAX_SOURCE_BYTES {
        return Err(AnalysisError::ReadFailed(format!(
            "{}: {} bytes exceeds the {MAX_SOURCE_BYTES} byte source limit",
            path.display(),
            metadata.len()
        )));
    }
    let before = (metadata.len(), metadata.modified().ok());

    let bytes = std::fs::read(path)
        .map_err(|err| AnalysisError::ReadFailed(format!("{}: {err}", path.display())))?;

    let after_metadata = std::fs::metadata(path)
        .map_err(|err| AnalysisError::ReadFailed(format!("{}: {err}", path.display())))?;
    let after = (after_metadata.len(), after_metadata.modified().ok());
    if before != after || bytes.len() as u64 != after.0 {
        return Err(AnalysisError::SourceChanged);
    }
    Ok(bytes)
}

/// Nearest/max downsampling of a binary mask to the map grid.
///
/// Max-pooling over the source cell, not point sampling: a thin wheel spoke or a railing must
/// not disappear from the statistics just because the map grid lands between its pixels.
fn downsample_mask(mask: &[u8], width: u32, height: u32, to_width: u32, to_height: u32) -> Vec<u8> {
    let count = (to_width as usize) * (to_height as usize);
    if width == 0 || height == 0 || to_width == 0 || to_height == 0 {
        return vec![0; count];
    }
    if mask.len() != (width as usize) * (height as usize) {
        return vec![0; count];
    }
    if width == to_width && height == to_height {
        return mask.to_vec();
    }
    let mut out = vec![0_u8; count];
    for y in 0..to_height {
        let y0 = (u64::from(y) * u64::from(height) / u64::from(to_height)) as u32;
        let y1 = (((u64::from(y) + 1) * u64::from(height) / u64::from(to_height)) as u32)
            .max(y0 + 1)
            .min(height);
        for x in 0..to_width {
            let x0 = (u64::from(x) * u64::from(width) / u64::from(to_width)) as u32;
            let x1 = (((u64::from(x) + 1) * u64::from(width) / u64::from(to_width)) as u32)
                .max(x0 + 1)
                .min(width);
            let mut any = false;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    if mask[(sy * width + sx) as usize] > 0 {
                        any = true;
                        break;
                    }
                }
                if any {
                    break;
                }
            }
            if any {
                out[(y * to_width + x) as usize] = 1;
            }
        }
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    crate::cache::hex_lower(&hasher.finalize())
}

fn mean_unit(data: &[u8]) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let sum: u64 = data.iter().map(|&value| u64::from(value)).sum();
    sum as f32 / data.len() as f32 / 255.0
}

fn std_dev_unit(data: &[u8]) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let mean = mean_unit(data);
    let variance = data
        .iter()
        .map(|&value| {
            let difference = f32::from(value) / 255.0 - mean;
            difference * difference
        })
        .sum::<f32>()
        / data.len() as f32;
    variance.sqrt()
}

fn fraction_above(data: &[u8], threshold: u8) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let count = data.iter().filter(|&&value| value > threshold).count();
    count as f32 / data.len() as f32
}

/// Overall confidence.
///
/// Deliberately conservative: `cap` is 65 for the deterministic heuristic and 92 for
/// a real model, so a heuristic can never look as trustworthy as a model and a model
/// can never claim certainty. A flat or extremely dark image is treated as low
/// confidence so the renderer chooses stillness.
fn overall_confidence(
    decoded: &DecodedImage,
    depth_confidence: u8,
    luminance_mean: f32,
    contrast: f32,
    cap: f32,
) -> u8 {
    let resolution = (decoded.width.min(decoded.height) as f32 / 720.0).clamp(0.0, 1.0);
    let exposure = if luminance_mean < 0.06 || luminance_mean > 0.97 {
        0.2
    } else {
        1.0
    };
    let detail = (contrast / 0.18).clamp(0.0, 1.0);
    let score = 0.45 * f32::from(depth_confidence) / 45.0 + 0.25 * resolution + 0.30 * detail;
    let score = score * exposure;
    (score.clamp(0.0, 1.0) * cap).round() as u8
}

/// Packs a result into the cache container's two blobs.
fn encode_entry(result: &AnalysisResult) -> Result<CachedEntry, AnalysisError> {
    let metadata = serde_json::to_vec(&result.meta)
        .map_err(|err| AnalysisError::CacheUnavailable(err.to_string()))?;
    let mut payload =
        Vec::with_capacity(result.meta.maps_width as usize * result.meta.maps_height as usize * 8);
    for plane in result.maps.planes() {
        payload.extend_from_slice(&plane.data);
    }
    payload.extend_from_slice(&result.labels.data);
    payload.extend_from_slice(&result.detail.data);
    Ok(CachedEntry {
        pipeline_version: PIPELINE_VERSION,
        metadata,
        payload,
    })
}

/// Unpacks and validates a cache entry.
///
/// Rejects a different pipeline version, malformed JSON, and any plane whose
/// length disagrees with the declared map size, so a half-understood entry is
/// never handed to the renderer.
fn decode_entry(entry: &CachedEntry) -> Result<AnalysisResult, AnalysisError> {
    if entry.pipeline_version != PIPELINE_VERSION {
        return Err(AnalysisError::CacheRejected(format!(
            "pipeline version {} is not {PIPELINE_VERSION}",
            entry.pipeline_version
        )));
    }
    let meta: AnalysisMeta = serde_json::from_slice(&entry.metadata)
        .map_err(|err| AnalysisError::CacheRejected(format!("metadata: {err}")))?;
    if meta.pipeline_version != PIPELINE_VERSION {
        return Err(AnalysisError::CacheRejected(
            "metadata pipeline version disagrees with the container".to_owned(),
        ));
    }
    if meta.maps_width == 0 || meta.maps_height == 0 {
        return Err(AnalysisError::CacheRejected(
            "metadata declares an empty map".to_owned(),
        ));
    }
    if meta.detail_width == 0 || meta.detail_height == 0 {
        return Err(AnalysisError::CacheRejected(
            "metadata declares an empty detail plane".to_owned(),
        ));
    }

    let plane_len = meta.maps_width as usize * meta.maps_height as usize;
    let detail_len = meta.detail_width as usize * meta.detail_height as usize;
    let expected = plane_len
        .checked_mul(8)
        .and_then(|total| total.checked_add(detail_len))
        .ok_or_else(|| AnalysisError::CacheRejected("plane size overflow".to_owned()))?;
    if entry.payload.len() != expected {
        return Err(AnalysisError::CacheRejected(format!(
            "payload is {} bytes, {expected} expected for {}x{} + detail {}x{}",
            entry.payload.len(),
            meta.maps_width,
            meta.maps_height,
            meta.detail_width,
            meta.detail_height
        )));
    }

    let mut planes = entry.payload.chunks_exact(plane_len);
    let mut next = || {
        planes
            .next()
            .map(|data| MapPlane {
                width: meta.maps_width,
                height: meta.maps_height,
                data: data.to_vec(),
            })
            .ok_or_else(|| AnalysisError::CacheRejected("missing plane".to_owned()))
    };

    let maps = VisualMaps {
        luminance: next()?,
        edge: next()?,
        highlight: next()?,
        saliency: next()?,
        depth: next()?,
        particle_safe: next()?,
        protect: next()?,
    };
    let labels = next()?;
    let detail = MapPlane {
        width: meta.detail_width,
        height: meta.detail_height,
        data: entry.payload[entry.payload.len() - detail_len..].to_vec(),
    };

    let result = AnalysisResult {
        meta,
        maps,
        labels,
        detail,
    };
    if !result.is_consistent() {
        return Err(AnalysisError::CacheRejected(
            "a plane does not match the declared map size".to_owned(),
        ));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};
    use std::io::Cursor;
    use std::path::PathBuf;

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "dd-analysis-pipeline-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }

        fn pipeline(&self, settings: AnalysisSettings) -> AnalysisPipeline {
            let cache = AnalysisCache::open(self.0.join("cache"), 32 * 1024 * 1024).expect("cache");
            AnalysisPipeline::with_cache(cache, settings).expect("pipeline")
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).expect("write source");
            path
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut buffer = RgbImage::new(width, height);
        for (x, y, pixel) in buffer.enumerate_pixels_mut() {
            let r = (x * 255 / width.max(1)) as u8;
            let g = (y * 255 / height.max(1)) as u8;
            *pixel = image::Rgb([r, g, 96]);
        }
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(buffer)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode");
        out
    }

    #[test]
    fn a_render_analysis_returns_the_pixels_and_still_hits_the_cache() {
        let root = TempRoot::new("render-work");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let path = root.write("a.png", &png(120, 60));

        let first = pipeline
            .analyze_file_for_render(&path, CacheMode::UseCache)
            .expect("first");
        assert_eq!(first.outcome.cache, CacheStatus::Miss);
        assert_eq!((first.decoded.width, first.decoded.height), (120, 60));
        assert!(first.decoded.is_consistent());
        assert_eq!(first.decoded.rgb.len(), 120 * 60 * 3);

        let second = pipeline
            .analyze_file_for_render(&path, CacheMode::UseCache)
            .expect("second");
        assert_eq!(second.outcome.cache, CacheStatus::Hit);
        assert_eq!(
            second.outcome.result.meta.source.sha256,
            first.outcome.result.meta.source.sha256
        );
        // The pixels are returned on a hit too: the renderer needs them.
        assert_eq!(second.decoded.width, 120);
        assert_eq!(
            second.outcome.result.maps.depth.data,
            first.outcome.result.maps.depth.data
        );
    }
    #[test]
    fn a_first_analysis_is_a_miss_and_the_second_is_a_hit() {
        let root = TempRoot::new("hit");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let path = root.write("a.png", &png(200, 100));

        let first = pipeline.analyze_file(&path).expect("first");
        assert_eq!(first.cache, CacheStatus::Miss);
        assert_eq!(first.result.meta.source.width, 200);
        assert_eq!(first.result.meta.source.height, 100);
        assert!(first.result.is_consistent());

        let second = pipeline.analyze_file(&path).expect("second");
        assert_eq!(second.cache, CacheStatus::Hit);
        assert_eq!(second.cache_key, first.cache_key);
        assert_eq!(
            second.result.meta.source.sha256,
            first.result.meta.source.sha256
        );
        // A hit must return exactly the same planes, not a re-derivation.
        assert_eq!(second.result.maps.depth.data, first.result.maps.depth.data);
    }

    #[test]
    fn changing_one_byte_of_the_source_is_a_new_key() {
        let root = TempRoot::new("changed");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let path = root.write("a.png", &png(64, 64));
        let first = pipeline.analyze_file(&path).expect("first");
        let mut bytes = std::fs::read(&path).expect("read");
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        std::fs::write(&path, &bytes).expect("write");
        let second = pipeline.analyze_file(&path).expect("second");
        assert_eq!(second.cache, CacheStatus::Miss);
        assert_ne!(second.cache_key, first.cache_key);
    }

    #[test]
    fn moving_the_file_still_hits_because_the_key_is_the_content() {
        let root = TempRoot::new("move");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let bytes = png(80, 40);
        let first_path = root.write("first.png", &bytes);
        let first = pipeline.analyze_file(&first_path).expect("first");
        let second_path = root.write("renamed.png", &bytes);
        let second = pipeline.analyze_file(&second_path).expect("second");
        assert_eq!(first.cache, CacheStatus::Miss);
        assert_eq!(second.cache, CacheStatus::Hit);
    }

    #[test]
    fn a_recompute_ignores_the_cache_and_replaces_the_entry() {
        let root = TempRoot::new("recompute");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let path = root.write("a.png", &png(48, 48));
        let first = pipeline.analyze_file(&path).expect("first");
        assert_eq!(first.cache, CacheStatus::Miss);
        let forced = pipeline
            .analyze_file_with(&path, CacheMode::Recompute)
            .expect("forced");
        assert_eq!(forced.cache, CacheStatus::Miss);
        let after = pipeline.analyze_file(&path).expect("after");
        assert_eq!(after.cache, CacheStatus::Hit);
    }

    #[test]
    fn different_settings_produce_a_different_key_and_maps() {
        let root = TempRoot::new("settings");
        let bytes = png(160, 90);
        let small = root
            .pipeline(AnalysisSettings {
                map_width: 64,
                palette_colours: 4,
            })
            .analyze_bytes(&bytes)
            .expect("small");
        let large = root
            .pipeline(AnalysisSettings {
                map_width: 128,
                palette_colours: 4,
            })
            .analyze_bytes(&bytes)
            .expect("large");
        assert_ne!(small.cache_key, large.cache_key);
        assert_eq!(small.result.meta.maps_width, 64);
        assert_eq!(large.result.meta.maps_width, 128);
    }

    #[test]
    fn a_corrupt_cache_entry_is_replaced_rather_than_failing_the_load() {
        let root = TempRoot::new("corrupt");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let bytes = png(64, 64);
        let first = pipeline.analyze_bytes(&bytes).expect("first");
        let entry_path = pipeline
            .cache_root()
            .join(format!("{}.ddcache", first.cache_key));
        let mut stored = std::fs::read(&entry_path).expect("read entry");
        let last = stored.len() - 1;
        stored[last] ^= 0xFF;
        std::fs::write(&entry_path, &stored).expect("corrupt");

        let second = pipeline.analyze_bytes(&bytes).expect("second");
        assert_eq!(second.cache, CacheStatus::Invalid);
        assert_eq!(
            second.result.meta.source.sha256,
            first.result.meta.source.sha256
        );

        let third = pipeline.analyze_bytes(&bytes).expect("third");
        assert_eq!(third.cache, CacheStatus::Hit);
    }

    #[test]
    fn a_result_from_another_pipeline_version_is_rejected() {
        let result = AnalysisResult {
            meta: AnalysisMeta {
                pipeline_version: PIPELINE_VERSION,
                source: SourceInfo {
                    sha256: "0".repeat(64),
                    width: 4,
                    height: 4,
                    format: "png".to_owned(),
                    orientation: 1,
                    byte_len: 1,
                },
                method: AnalysisMethod::Heuristic,
                depth: DepthInfo::heuristic(10),
                confidence: 10,
                palette: vec![[1, 2, 3]],
                luminance_mean: 0.5,
                contrast: 0.1,
                protected_fraction: 0.1,
                particle_safe_fraction: 0.2,
                warnings: Vec::new(),
                scene: SceneMeta::empty(SceneSource::None, "", ""),
                maps_width: 4,
                maps_height: 4,
                detail_width: 4,
                detail_height: 4,
                analysis_micros: 0,
            },
            maps: build_maps(&[9_u8; 4 * 4 * 3], 4, 4),
            labels: SceneMeta::empty_labels(4, 4),
            detail: SceneMeta::empty_labels(4, 4),
        };
        let mut entry = encode_entry(&result).expect("encode");
        entry.pipeline_version = PIPELINE_VERSION + 1;
        assert!(decode_entry(&entry).is_err());
    }

    #[test]
    fn a_payload_with_the_wrong_plane_size_is_rejected() {
        let mut result = AnalysisResult {
            meta: AnalysisMeta {
                pipeline_version: PIPELINE_VERSION,
                source: SourceInfo {
                    sha256: "0".repeat(64),
                    width: 8,
                    height: 8,
                    format: "png".to_owned(),
                    orientation: 1,
                    byte_len: 1,
                },
                method: AnalysisMethod::Heuristic,
                depth: DepthInfo::heuristic(10),
                confidence: 10,
                palette: vec![],
                luminance_mean: 0.5,
                contrast: 0.1,
                protected_fraction: 0.0,
                particle_safe_fraction: 0.0,
                warnings: Vec::new(),
                scene: SceneMeta::empty(SceneSource::None, "", ""),
                maps_width: 8,
                maps_height: 8,
                detail_width: 8,
                detail_height: 8,
                analysis_micros: 0,
            },
            maps: build_maps(&[9_u8; 8 * 8 * 3], 8, 8),
            labels: SceneMeta::empty_labels(8, 8),
            detail: SceneMeta::empty_labels(8, 8),
        };
        let mut entry = encode_entry(&result).expect("encode");
        entry.payload.truncate(64);
        assert!(matches!(
            decode_entry(&entry),
            Err(AnalysisError::CacheRejected(_))
        ));
        // And the untouched entry round-trips.
        result.meta.palette = vec![[1, 2, 3]];
        let entry = encode_entry(&result).expect("encode");
        let decoded = decode_entry(&entry).expect("decode");
        assert_eq!(decoded.meta.palette, vec![[1, 2, 3]]);
    }

    #[test]
    fn an_unreadable_path_is_a_read_failure_with_the_path_named() {
        let root = TempRoot::new("missing");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let error = pipeline
            .analyze_file(&root.0.join("nope.jpg"))
            .expect_err("missing");
        assert!(matches!(error, AnalysisError::ReadFailed(_)), "{error:?}");
    }

    #[test]
    fn a_directory_is_refused() {
        let root = TempRoot::new("dir");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let error = pipeline.analyze_file(&root.0).expect_err("directory");
        assert!(matches!(error, AnalysisError::ReadFailed(_)));
    }

    #[test]
    fn an_empty_file_is_refused_before_decoding() {
        let root = TempRoot::new("empty");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let path = root.write("empty.png", b"");
        assert_eq!(
            pipeline.analyze_file(&path).expect_err("empty"),
            AnalysisError::EmptySource
        );
    }

    #[test]
    fn a_garbage_file_is_an_unsupported_format_not_a_crash() {
        let root = TempRoot::new("garbage");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let path = root.write("x.png", b"not an image, just text");
        assert!(matches!(
            pipeline.analyze_file(&path).expect_err("garbage"),
            AnalysisError::UnsupportedFormat(_) | AnalysisError::DecodeFailed(_)
        ));
    }

    #[test]
    fn invalid_settings_are_rejected_at_construction() {
        let cache = AnalysisCache::open(
            std::env::temp_dir().join(format!("dd-analysis-bad-settings-{}", std::process::id())),
            1024,
        )
        .expect("cache");
        assert!(
            AnalysisPipeline::with_cache(
                cache,
                AnalysisSettings {
                    map_width: 4,
                    palette_colours: 8
                }
            )
            .is_err()
        );
    }

    #[test]
    fn the_heuristic_is_labelled_and_never_claims_a_model() {
        let root = TempRoot::new("method");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let outcome = pipeline.analyze_bytes(&png(32, 32)).expect("analysis");
        assert_eq!(outcome.result.meta.method, AnalysisMethod::Heuristic);
        assert_eq!(outcome.result.meta.depth.source, DepthSource::Heuristic);
        assert!(outcome.result.meta.depth.model_version.is_empty());
        assert!(outcome.result.meta.confidence <= 65);
    }

    #[test]
    fn a_unicode_path_is_read_and_cached() {
        // Windows paths are UTF-16; a non-ASCII directory and file name must work
        // through std::fs without the analysis re-encoding anything.
        let root = TempRoot::new("unicode");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let path = root.write("图片 – test ✓.png", &png(40, 30));
        let first = pipeline.analyze_file(&path).expect("unicode path");
        assert_eq!(first.cache, CacheStatus::Miss);
        assert_eq!(first.result.meta.source.width, 40);
        let second = pipeline.analyze_file(&path).expect("second");
        assert_eq!(second.cache, CacheStatus::Hit);
    }

    #[test]
    fn the_palette_is_bounded_by_the_setting() {
        let root = TempRoot::new("palette");
        let pipeline = root.pipeline(AnalysisSettings {
            map_width: 64,
            palette_colours: 3,
        });
        let outcome = pipeline.analyze_bytes(&png(64, 64)).expect("analysis");
        assert!(outcome.result.meta.palette.len() <= 3);
    }

    /// A stand-in segmenter: the left half of the map, or a deliberate failure.
    struct FakeSegmenter {
        fail: bool,
    }

    impl ObjectSegmenter for FakeSegmenter {
        fn model_id(&self) -> &str {
            "fake-segmenter"
        }

        fn model_version(&self) -> &str {
            "v1"
        }

        fn segment(
            &self,
            _rgb: &[u8],
            _width: u32,
            _height: u32,
            map_width: u32,
            map_height: u32,
        ) -> Result<Vec<crate::scene::ObjectMask>, AnalysisError> {
            if self.fail {
                return Err(AnalysisError::DecodeFailed(
                    "intentional segmenter failure".to_owned(),
                ));
            }
            let mut mask = vec![0_u8; (map_width * map_height) as usize];
            for y in 0..map_height {
                for x in 0..(map_width / 2).max(1) {
                    mask[(y * map_width + x) as usize] = 1;
                }
            }
            Ok(vec![crate::scene::ObjectMask {
                mask,
                confidence: 88,
            }])
        }
    }

    fn segmented_pipeline(root: &TempRoot, fail: bool) -> AnalysisPipeline {
        root.pipeline(AnalysisSettings::default())
            .with_segmenter(Arc::new(FakeSegmenter { fail }))
    }

    #[test]
    fn a_segmenter_produces_a_scene_that_survives_the_cache() {
        let root = TempRoot::new("scene");
        let pipeline = segmented_pipeline(&root, false);
        let path = root.write("a.png", &png(160, 90));
        let first = pipeline.analyze_file(&path).expect("analysis");
        assert_eq!(first.cache, CacheStatus::Miss);
        assert_eq!(first.result.meta.scene.source, SceneSource::Model);
        assert_eq!(first.result.meta.scene.model_id, "fake-segmenter");
        assert_eq!(first.result.meta.scene.objects.len(), 1);
        let object = &first.result.meta.scene.objects[0];
        assert_eq!(object.id, 1);
        assert_eq!(object.label, "object");
        assert_eq!(object.confidence, 88);
        let labelled = first
            .result
            .labels
            .data
            .iter()
            .filter(|value| **value == 1)
            .count();
        assert!(labelled > 0);
        assert_eq!(
            labelled as u32,
            first.result.labels.data.len() as u32 / 2,
            "left half"
        );

        let second = pipeline.analyze_file(&path).expect("cached");
        assert_eq!(second.cache, CacheStatus::Hit);
        assert_eq!(second.result.labels.data, first.result.labels.data);
        assert_eq!(second.result.meta.scene, first.result.meta.scene);
    }

    #[test]
    fn segmentation_runs_at_detail_resolution_and_the_detail_plane_is_cached() {
        let root = TempRoot::new("detail-plane");
        let pipeline = segmented_pipeline(&root, false);
        let path = root.write("wide.png", &png(1200, 300));
        let first = pipeline.analyze_file(&path).expect("analysis");
        assert_eq!(first.cache, CacheStatus::Miss);
        assert_eq!(first.result.meta.detail_width, 1024);
        assert_eq!(first.result.meta.detail_height, 256);
        assert_eq!(first.result.detail.width, 1024);
        assert_eq!(first.result.detail.height, 256);
        assert!(first.result.detail.data.contains(&1));

        let second = pipeline.analyze_file(&path).expect("cached");
        assert_eq!(second.cache, CacheStatus::Hit);
        assert_eq!(second.result.detail.data, first.result.detail.data);
        assert_eq!(second.result.meta.scene, first.result.meta.scene);
    }

    struct MemoryCorrections {
        record: std::sync::Mutex<Option<crate::corrections::SceneCorrections>>,
        revision: std::sync::atomic::AtomicU64,
    }

    impl MemoryCorrections {
        fn new() -> Self {
            Self {
                record: std::sync::Mutex::new(None),
                revision: std::sync::atomic::AtomicU64::new(0),
            }
        }

        fn set(&self, record: crate::corrections::SceneCorrections) {
            if let Ok(mut slot) = self.record.lock() {
                *slot = Some(record);
            }
            self.revision
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl crate::corrections::CorrectionStore for MemoryCorrections {
        fn load(&self, _sha: &str) -> Option<crate::corrections::SceneCorrections> {
            self.record.lock().ok().and_then(|slot| slot.clone())
        }

        fn revision(&self, _sha: &str) -> u64 {
            self.revision.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn correction(id: u16, protected: bool) -> crate::corrections::SceneCorrections {
        crate::corrections::SceneCorrections {
            version: crate::corrections::CORRECTIONS_VERSION,
            source_sha256: "a".repeat(64),
            objects: vec![crate::corrections::ObjectCorrection {
                id,
                visible: None,
                protected: Some(protected),
                layer: None,
                motion_enabled: None,
                intensity: None,
            }],
        }
    }

    #[test]
    fn stored_corrections_are_applied_and_change_the_cache_key() {
        let root = TempRoot::new("corrections");
        let store = Arc::new(MemoryCorrections::new());
        let pipeline = root
            .pipeline(AnalysisSettings::default())
            .with_segmenter(Arc::new(FakeSegmenter { fail: false }))
            .with_corrections(store.clone());
        let bytes = png(160, 90);
        let before = pipeline.analyze_bytes(&bytes).expect("first");
        assert!(!before.result.meta.scene.objects[0].protected);

        store.set(correction(1, true));
        let key_after = pipeline.key_for(&bytes);
        assert_ne!(key_after, before.cache_key, "the revision enters the key");
        let after = pipeline.analyze_bytes(&bytes).expect("second");
        assert_eq!(after.cache, CacheStatus::Miss);
        let object = &after.result.meta.scene.objects[0];
        assert!(object.protected);
        assert_eq!(object.motion, crate::scene::MotionState::Protected);
    }

    #[test]
    fn a_stale_correction_is_reported_and_ignored() {
        let root = TempRoot::new("corrections-stale");
        let store = Arc::new(MemoryCorrections::new());
        store.set(correction(99, true));
        let pipeline = root
            .pipeline(AnalysisSettings::default())
            .with_segmenter(Arc::new(FakeSegmenter { fail: false }))
            .with_corrections(store);
        let outcome = pipeline.analyze_bytes(&png(96, 54)).expect("analysis");
        assert!(
            outcome
                .result
                .meta
                .warnings
                .iter()
                .any(|warning| warning.contains("no longer exist")),
            "{:?}",
            outcome.result.meta.warnings
        );
        assert!(
            outcome
                .result
                .meta
                .scene
                .objects
                .iter()
                .all(|object| !object.protected)
        );
    }

    #[test]
    fn a_failing_segmenter_warns_and_leaves_an_empty_scene() {
        let root = TempRoot::new("scene-failed");
        let pipeline = segmented_pipeline(&root, true);
        let path = root.write("a.png", &png(96, 54));
        let out = pipeline.analyze_file(&path).expect("analysis");
        assert_eq!(out.result.meta.scene.source, SceneSource::None);
        assert!(out.result.meta.scene.objects.is_empty());
        assert!(out.result.labels.data.iter().all(|value| *value == 0));
        assert!(
            out.result
                .meta
                .warnings
                .iter()
                .any(|warning| warning.contains("segmentation model fake-segmenter")),
            "{:?}",
            out.result.meta.warnings
        );
    }

    #[test]
    fn the_segmenter_identity_changes_the_cache_key() {
        let root = TempRoot::new("scene-key");
        let plain = root.pipeline(AnalysisSettings::default());
        let segmented = segmented_pipeline(&root, false);
        let key_a = plain.key_for(b"same bytes");
        let key_b = segmented.key_for(b"same bytes");
        assert_ne!(key_a, key_b);
    }

    #[test]
    fn protected_and_particle_fractions_are_fractions() {
        let root = TempRoot::new("fractions");
        let pipeline = root.pipeline(AnalysisSettings::default());
        let meta = pipeline
            .analyze_bytes(&png(96, 54))
            .expect("analysis")
            .result
            .meta;
        assert!((0.0..=1.0).contains(&meta.protected_fraction));
        assert!((0.0..=1.0).contains(&meta.particle_safe_fraction));
        assert!((0.0..=1.0).contains(&meta.luminance_mean));
        assert!((0.0..=1.0).contains(&meta.contrast));
    }

    /// A stand-in model: a constant plane, or a deliberate failure.
    struct ConstantDepth {
        value: u8,
        fail: bool,
    }

    impl DepthEstimator for ConstantDepth {
        fn model_id(&self) -> &str {
            "constant-test-depth"
        }

        fn model_version(&self) -> &str {
            "v1"
        }

        fn source(&self) -> DepthSource {
            DepthSource::Model
        }

        fn confidence(&self) -> u8 {
            80
        }

        fn estimate(
            &self,
            _rgb: &[u8],
            width: u32,
            height: u32,
        ) -> Result<MapPlane, AnalysisError> {
            if self.fail {
                return Err(AnalysisError::DecodeFailed(
                    "intentional test failure".to_owned(),
                ));
            }
            Ok(MapPlane {
                width,
                height,
                data: vec![self.value; (width * height) as usize],
            })
        }
    }

    fn model_pipeline(root: &TempRoot, fail: bool) -> AnalysisPipeline {
        let cache =
            AnalysisCache::open(root.0.join("cache"), 32 * 1024 * 1024).expect("cache root");
        AnalysisPipeline::with_cache(cache, AnalysisSettings::default())
            .expect("pipeline")
            .with_depth_estimator(Arc::new(ConstantDepth { value: 203, fail }))
    }

    #[test]
    fn an_injected_model_plane_is_used_and_reported() {
        let root = TempRoot::new("model-depth");
        let pipeline = model_pipeline(&root, false);
        let path = root.write("a.png", &png(160, 90));
        let out = pipeline.analyze_file(&path).expect("analysis");

        assert_eq!(out.result.meta.method, AnalysisMethod::Model);
        assert_eq!(out.result.meta.depth.source, DepthSource::Model);
        assert_eq!(out.result.meta.depth.model_id, "constant-test-depth");
        assert_eq!(out.result.meta.depth.model_version, "v1");
        assert_eq!(out.result.meta.depth.confidence, 80);
        assert!(
            out.result.meta.confidence > 65,
            "a model may exceed the heuristic cap, got {}",
            out.result.meta.confidence
        );
        assert!(out.result.meta.warnings.is_empty());
        // The injected plane is the depth plane, not the luminance heuristic.
        assert!(out.result.maps.depth.data.iter().all(|&value| value == 203));
    }

    #[test]
    fn a_failing_model_falls_back_to_the_heuristic_with_a_warning() {
        let root = TempRoot::new("model-failed");
        let pipeline = model_pipeline(&root, true);
        let path = root.write("a.png", &png(160, 90));
        let out = pipeline.analyze_file(&path).expect("analysis");

        assert_eq!(out.result.meta.method, AnalysisMethod::Heuristic);
        assert_eq!(out.result.meta.depth.source, DepthSource::Heuristic);
        assert_eq!(out.result.meta.depth.model_id, LuminanceHeuristic::ID);
        assert!(out.result.meta.depth.confidence <= 45);
        assert!(out.result.meta.confidence <= 65);
        assert_eq!(out.result.meta.warnings.len(), 1);
        assert!(
            out.result.meta.warnings[0].contains("did not produce a plane"),
            "{}",
            out.result.meta.warnings[0]
        );
        // The failed model's plane is not silently used.
        assert!(!out.result.maps.depth.data.iter().all(|&value| value == 203));
    }

    #[test]
    fn the_model_identity_changes_the_cache_key() {
        let root = TempRoot::new("model-key");
        let plain = root.pipeline(AnalysisSettings::default());
        let modeled = model_pipeline(&root, false);
        let path = root.write("a.png", &png(64, 64));

        let heuristic = plain.analyze_file(&path).expect("heuristic");
        let ai = modeled.analyze_file(&path).expect("model");
        assert_ne!(heuristic.cache_key, ai.cache_key);
        assert_eq!(heuristic.cache, CacheStatus::Miss);
        assert_eq!(ai.cache, CacheStatus::Miss);
    }
}
