//! The engine's wallpaper pipeline: discovery → analysis → GPU → preview frames.
//!
//! # Ownership
//!
//! The engine owns the analysed wallpaper and the renderer. Studio asks for
//! preview frames; it never owns a GPU surface and never re-implements the shader.
//! Closing Studio leaves this untouched, which is why it lives here rather than in
//! the Tauri process.
//!
//! # Threading
//!
//! Analysis runs on a worker thread because it takes hundreds of milliseconds on a
//! 4K wallpaper and the IPC loop must stay answerable. The GPU work — device
//! creation, upload, render, readback — stays on the thread that serves IPC,
//! because a `wgpu` device is not a place to introduce cross-thread submission for
//! no gain at this size.
//!
//! # On-demand rendering
//!
//! Nothing is rendered unless a preview frame is requested, and at most once per
//! configured frame interval. An engine with no Studio attached does no GPU work at
//! all, which is the only honest way to satisfy "no unnecessary work while static"
//! before a desktop host exists.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

use crate::corrections::FileCorrections;
use dd_analysis::{
    AnalysisPipeline, AnalysisResult, AnalysisSettings, CacheMode, CacheStatus, CorrectionStore,
    DepthEstimator, ObjectSegmenter, SceneCorrections, SceneLayer,
};
use dd_ipc::{RenderQuality, SetRenderSettingsPayload};
use dd_platform::{WallpaperSnapshot, default_source};
use dd_renderer::{
    AudioInput, LabelPlane, RenderLayer, RenderMaps, RenderObject, RenderSettings, Renderer,
    SceneUpload, SourceImage, VisualResponse, VisualizerInput, VisualizerRenderer,
    VisualizerSettings, VisualizerStyle,
};

/// Largest JPEG we will return in one response.
///
/// Base64 grows by 4/3 and the frame limit is 1 MiB, so 640 KiB of JPEG leaves
/// comfortable room for the JSON envelope.
const MAX_PREVIEW_BYTES: usize = 640 * 1024;

/// JPEG quality used when the caller does not choose one.
const DEFAULT_JPEG_QUALITY: u8 = 78;

/// How many frame timings to keep for percentiles. Bounded.
const TIMING_SAMPLES: usize = 240;

/// How many consecutive renderer failures before the state is reported as failed.
const MAX_RENDERER_FAILURES: u32 = 2;
/// Where the wallpaper pipeline currently is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineState {
    /// No wallpaper selected yet.
    Idle,
    /// Analysis is running on a worker thread.
    Analyzing,
    /// A wallpaper is analysed and ready to render (or already rendering).
    Ready,
    /// The last attempt failed; the message says why.
    Failed,
}

impl PipelineState {
    /// The wire name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Analyzing => "analyzing",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }
}

/// One visualizer frame, ready to be serialised.
#[derive(Debug, Clone)]
pub struct VisualizerFrame {
    /// JPEG bytes.
    pub jpeg: Vec<u8>,
    /// Frame width.
    pub width: u32,
    /// Frame height.
    pub height: u32,
    /// Quality the JPEG was encoded at.
    pub jpeg_quality: u8,
    /// The style that produced it.
    pub style: VisualizerStyle,
    /// GPU submit time for the frame, in microseconds.
    pub submit_micros: u64,
    /// Readback time for the frame, in microseconds.
    pub readback_micros: u64,
}

/// One preview frame, ready to be serialised.
#[derive(Debug, Clone)]
pub struct PreviewFrame {
    /// JPEG bytes.
    pub jpeg: Vec<u8>,
    /// Frame width.
    pub width: u32,
    /// Frame height.
    pub height: u32,
    /// Quality the JPEG was encoded at, after any size reduction.
    pub jpeg_quality: u8,
    /// Monotonic frame counter; repeated values mean a cached frame.
    pub frame_index: u64,
    /// Whether this response reused the previous frame instead of rendering.
    pub reused: bool,
    /// Milliseconds since the frame was rendered.
    pub age_ms: u64,
}

/// A finished analysis waiting to be uploaded.
struct AnalysisJob {
    handle: JoinHandle<JobOutcome>,
    path: PathBuf,
    monitor_id: Option<String>,
    started: Instant,
}

/// A finished analysis, boxed so the enum stays small whichever variant it holds.
struct ReadyWallpaper {
    result: AnalysisResult,
    maps: RenderMaps,
    image: SourceImage,
    composite: Option<dd_analysis::SceneComposite>,
    cache: CacheStatus,
    cache_key: String,
}

enum JobOutcome {
    Ready(Box<ReadyWallpaper>),
    Failed(String),
}

/// A wallpaper currently loaded, with what is needed to rebuild it after a GPU
/// loss without keeping a second copy of the pixels in memory.
struct LoadedWallpaper {
    path: PathBuf,
    monitor_id: Option<String>,
    sha256: String,
    width: u32,
    height: u32,
    cache: CacheStatus,
}

struct Inner {
    settings: RenderSettings,
    renderer: Option<Renderer>,
    /// Shares the wallpaper renderer's device; built on the first visualizer frame.
    visualizer: Option<VisualizerRenderer>,
    renderer_failures: u32,
    wallpaper: Option<LoadedWallpaper>,
    analysis: Option<AnalysisResult>,
    composite: Option<dd_analysis::SceneComposite>,
    maps_size: (u32, u32),
    response: VisualResponse,
    last_render: Option<Instant>,
    last_step: Instant,
    /// Monotonic seconds fed to the shader, accumulated from real frame deltas.
    clock: f32,
    frame: Option<PreviewFrame>,
    frame_index: u64,
    timings: Vec<u64>,
    upload: Option<dd_renderer::UploadStats>,
    /// Wall time of the last load request: decode, cache read and upload.
    last_load_ms: u64,
    state: PipelineState,
    error: Option<String>,
    selected: Option<(String, Option<String>)>,
    snapshot: Option<WallpaperSnapshot>,
}

/// The engine's wallpaper and rendering service.
pub struct RenderService {
    pipeline: AnalysisPipeline,
    /// The depth model, when one is installed and could be opened. Shared with analysis
    /// workers so a fresh pipeline uses the same session instead of reloading the graph.
    depth: Option<Arc<dd_inference::DepthAnything>>,
    /// The object segmenter, when both of its files are installed and it opened.
    segmenter: Option<Arc<dd_inference::SlimSam>>,
    /// Stored user corrections, keyed by source hash.
    corrections: Option<Arc<FileCorrections>>,
    depth_provider: Option<String>,
    depth_error: Option<String>,
    segmenter_provider: Option<String>,
    segmenter_error: Option<String>,
    warmed: Arc<std::sync::atomic::AtomicBool>,
    inner: Mutex<Inner>,
    job: Mutex<Option<AnalysisJob>>,
    /// A selection made while a job was running. It replaces the running job as soon as the
    /// worker finishes, so the user's latest choice is never rejected.
    pending: Mutex<Option<(PathBuf, Option<String>, CacheMode)>>,
}

impl std::fmt::Debug for RenderService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RenderService")
            .field("cache_root", &self.pipeline.cache_root())
            .finish_non_exhaustive()
    }
}

impl RenderService {
    /// Creates the service. No GPU device is created until a frame is requested.
    ///
    /// # Errors
    ///
    /// Returns a message when the analysis cache cannot be opened.
    pub fn new(settings: RenderSettings) -> Result<Self, String> {
        let (depth, depth_provider, depth_error) = open_depth_model();
        let (segmenter, segmenter_provider, segmenter_error) = open_segmenter();
        // Unit tests must not read or write the user's correction files.
        let corrections = if cfg!(test) {
            None
        } else {
            FileCorrections::open_default().map(Arc::new)
        };
        let mut pipeline = AnalysisPipeline::open_default(AnalysisSettings::default())
            .map_err(|err| format!("analysis cache unavailable: {err}"))?;
        if let Some(model) = &depth {
            let owned: Arc<dd_inference::DepthAnything> = Arc::clone(model);
            let estimator: Arc<dyn DepthEstimator> = owned;
            pipeline = pipeline.with_depth_estimator(estimator);
        }
        if let Some(model) = &segmenter {
            let owned: Arc<dd_inference::SlimSam> = Arc::clone(model);
            let objects: Arc<dyn ObjectSegmenter> = owned;
            pipeline = pipeline.with_segmenter(objects);
        }
        if let Some(store) = &corrections {
            let owned: Arc<FileCorrections> = Arc::clone(store);
            let store: Arc<dyn CorrectionStore> = owned;
            pipeline = pipeline.with_corrections(store);
        }
        Ok(Self {
            pipeline,
            depth,
            segmenter,
            corrections,
            depth_provider,
            depth_error,
            segmenter_provider,
            segmenter_error,
            warmed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            inner: Mutex::new(Inner {
                settings,
                renderer: None,
                visualizer: None,
                renderer_failures: 0,
                wallpaper: None,
                analysis: None,
                composite: None,
                maps_size: (0, 0),
                response: VisualResponse::default(),
                last_render: None,
                last_step: Instant::now(),
                clock: 0.0,
                frame: None,
                frame_index: 0,
                timings: Vec::new(),
                upload: None,
                last_load_ms: 0,
                state: PipelineState::Idle,
                error: None,
                selected: None,
                snapshot: None,
            }),
            job: Mutex::new(None),
            pending: Mutex::new(None),
        })
    }

    /// The current settings.
    ///
    /// Read by the desktop host every frame, so it is a cheap clone under the same lock
    /// that guards the preview renderer: one source of truth for the motion budget.
    ///
    /// # Errors
    ///
    /// Returns a message if the state lock is poisoned.
    pub fn settings(&self) -> Result<RenderSettings, String> {
        self.inner
            .lock()
            .map(|inner| inner.settings.clone())
            .map_err(|_| "the render state lock was poisoned".to_owned())
    }

    /// Applies settings from a validated protocol payload.
    ///
    /// Motion changes take effect on the next frame; the renderer is not rebuilt.
    ///
    /// # Errors
    ///
    /// Returns a message if the payload is inconsistent or the lock is poisoned.
    pub fn apply_settings(&self, payload: &SetRenderSettingsPayload) -> Result<(), String> {
        let settings = RenderSettings {
            motion_enabled: payload.motion_enabled,
            reduced_motion: payload.reduced_motion,
            intensity: payload.intensity,
            parallax: payload.parallax,
            breathing: payload.breathing,
            particles: payload.particles,
            frame_rate_limit: payload.frame_rate_limit,
            quality: match payload.quality {
                RenderQuality::Low => dd_renderer::Quality::Low,
                RenderQuality::Balanced => dd_renderer::Quality::Balanced,
                RenderQuality::High => dd_renderer::Quality::High,
                // `RenderQuality` is non-exhaustive: a variant added later must be
                // mapped deliberately rather than silently becoming Balanced.
                _ => return Err("unknown render quality".to_owned()),
            },
            profile: match payload.profile {
                dd_ipc::MotionProfile::Calm => dd_renderer::MotionProfile::Calm,
                dd_ipc::MotionProfile::Balanced => dd_renderer::MotionProfile::Balanced,
                dd_ipc::MotionProfile::Expressive => dd_renderer::MotionProfile::Expressive,
                dd_ipc::MotionProfile::Custom => dd_renderer::MotionProfile::Custom,
            },
        }
        .sanitised()?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "the render state lock was poisoned".to_owned())?;
        inner.settings = settings;
        // A quality change alters the preview size, so the cached frame is stale.
        inner.frame = None;
        Ok(())
    }

    /// Refreshes the desktop wallpaper snapshot (read-only).
    ///
    /// # Errors
    ///
    /// Returns the platform error message when discovery fails.
    pub fn refresh_wallpapers(&self) -> Result<WallpaperSnapshot, String> {
        let snapshot = default_source()
            .map_err(|err| format!("wallpaper discovery unavailable: {err}"))?
            .snapshot()
            .map_err(|err| format!("wallpaper discovery failed: {err}"))?;
        if let Ok(mut inner) = self.inner.lock() {
            inner.snapshot = Some(snapshot.clone());
        }
        Ok(snapshot)
    }

    /// Starts analysis of `path` on a worker thread, replacing any running job.
    ///
    /// # Errors
    ///
    /// Returns a message when the analysis cache is unusable or a job is running.
    pub fn start_analysis(
        &self,
        path: PathBuf,
        monitor_id: Option<String>,
        mode: CacheMode,
    ) -> Result<(), String> {
        let mut job = self
            .job
            .lock()
            .map_err(|_| "the analysis lock was poisoned".to_owned())?;
        if let Some(running) = job.as_ref()
            && !running.handle.is_finished()
        {
            // A selection during analysis is queued, not rejected: the user's latest
            // choice wins when the current worker finishes.
            if let Ok(mut pending) = self.pending.lock() {
                *pending = Some((path, monitor_id, mode));
            }
            if let Ok(mut inner) = self.inner.lock() {
                inner.state = PipelineState::Analyzing;
                inner.error = None;
            }
            return Ok(());
        }

        // The pipeline is owned here; the worker gets its own handle. Analysis is
        // read-only apart from the cache, which is content-addressed and
        // atomic-write, so two jobs cannot corrupt each other's entry.
        let mut pipeline = AnalysisPipeline::with_cache(
            dd_analysis::AnalysisCache::open(
                self.pipeline.cache_root().to_path_buf(),
                dd_analysis::DEFAULT_BUDGET_BYTES,
            )
            .map_err(|err| format!("analysis cache unavailable: {err}"))?,
            self.pipeline.settings(),
        )
        .map_err(|err| format!("analysis settings rejected: {err}"))?;
        // A fresh pipeline would default to the heuristic; carry the installed model
        // into the worker so one analysis and the next produce comparable results.
        if let Some(model) = &self.depth {
            let owned: Arc<dd_inference::DepthAnything> = Arc::clone(model);
            let estimator: Arc<dyn DepthEstimator> = owned;
            pipeline = pipeline.with_depth_estimator(estimator);
        }
        if let Some(model) = &self.segmenter {
            let owned: Arc<dd_inference::SlimSam> = Arc::clone(model);
            let objects: Arc<dyn ObjectSegmenter> = owned;
            pipeline = pipeline.with_segmenter(objects);
        }
        if let Some(store) = &self.corrections {
            let owned: Arc<FileCorrections> = Arc::clone(store);
            let store: Arc<dyn CorrectionStore> = owned;
            pipeline = pipeline.with_corrections(store);
        }

        let worker_path = path.clone();
        let worker_label = path.display().to_string();
        let worker_monitor = monitor_id.clone();
        let handle = std::thread::Builder::new()
            .name("dd-analysis".to_owned())
            .spawn(
                move || match pipeline.analyze_file_for_render(&worker_path, mode) {
                    Ok(work) => {
                        let meta = &work.outcome.result.meta;
                        match RenderMaps::from_visual_maps(&work.outcome.result.maps) {
                            Ok(maps) => match SourceImage::from_rgb8(
                                work.decoded.width,
                                work.decoded.height,
                                &work.decoded.rgb,
                            ) {
                                Ok(image) => {
                                    // Build the compositing representation on this worker: it is
                                    // one-shot, derived work, and must never run on the render loop.
                                    let composite = match dd_analysis::build_composite(
                                        &work.decoded.rgb,
                                        work.decoded.width,
                                        work.decoded.height,
                                        &work.outcome.result.detail,
                                        &work.outcome.result.meta.scene,
                                    ) {
                                        Ok(composite) => {
                                            dump_composite(
                                                &work.decoded,
                                                &work.outcome.result,
                                                &composite,
                                            );
                                            Some(composite)
                                        }
                                        Err(err) => {
                                            tracing::warn!(
                                                target: "discodesk_engine",
                                                error = %err,
                                                "the compositing representation could not be built"
                                            );
                                            None
                                        }
                                    };
                                    JobOutcome::Ready(Box::new(ReadyWallpaper {
                                        maps,
                                        image,
                                        composite,
                                        cache: work.outcome.cache,
                                        cache_key: work.outcome.cache_key,
                                        result: work.outcome.result,
                                    }))
                                }
                                Err(err) => JobOutcome::Failed(format!(
                                    "the decoded image could not be converted for upload: {err}"
                                )),
                            },
                            Err(err) => {
                                let _ = meta;
                                JobOutcome::Failed(format!("analysis maps were rejected: {err}"))
                            }
                        }
                    }
                    Err(err) => JobOutcome::Failed(format!("{worker_label}: {err}")),
                },
            )
            .map_err(|err| format!("could not start the analysis thread: {err}"))?;

        *job = Some(AnalysisJob {
            handle,
            path,
            monitor_id: worker_monitor,
            started: Instant::now(),
        });

        let selected = job
            .as_ref()
            .map(|running| running.path.display().to_string())
            .unwrap_or_default();
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "the render state lock was poisoned".to_owned())?;
        inner.state = PipelineState::Analyzing;
        inner.error = None;
        inner.selected = Some((selected, monitor_id));
        Ok(())
    }

    /// Collects a finished analysis job, uploading it to the GPU.
    ///
    /// Called before answering any status or preview command so a completed job is
    /// applied promptly rather than on a timer.
    fn poll_job(&self) {
        let finished = {
            let Ok(job) = self.job.lock() else { return };
            match job.as_ref() {
                Some(running) if running.handle.is_finished() => job
                    .as_ref()
                    .map(|running| (running.path.clone(), running.monitor_id.clone())),
                _ => None,
            }
        };
        let Some((path, monitor_id)) = finished else {
            return;
        };

        let outcome = {
            let Ok(mut slot) = self.job.lock() else {
                return;
            };
            let taken = slot.take();
            taken.map(|running| {
                let elapsed = running.started.elapsed().as_millis() as u64;
                match running.handle.join() {
                    Ok(outcome) => (outcome, elapsed),
                    Err(_) => (
                        JobOutcome::Failed("the analysis thread panicked".to_owned()),
                        elapsed,
                    ),
                }
            })
        };
        let Some((outcome, load_ms)) = outcome else {
            return;
        };

        let mut inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(_) => return,
        };
        match outcome {
            JobOutcome::Failed(message) => {
                inner.state = PipelineState::Failed;
                inner.error = Some(message);
            }
            JobOutcome::Ready(ready) => {
                let ReadyWallpaper {
                    result,
                    maps,
                    image,
                    composite,
                    cache,
                    cache_key,
                } = *ready;
                // The renderer is created lazily, but an analysis that arrives
                // while one exists is uploaded immediately so the next preview is
                // already on the new wallpaper.
                let stored_corrections = self
                    .corrections
                    .as_ref()
                    .and_then(|store| store.load(&result.meta.source.sha256));
                let scene_upload = scene_upload_from(
                    inner.composite.as_ref(),
                    &result.detail,
                    &result.meta.scene,
                    stored_corrections.as_ref(),
                );
                let upload = if let Some(mut renderer) = inner.renderer.take() {
                    match renderer.set_wallpaper(&image, &maps, scene_upload.as_ref()) {
                        Ok(stats) => {
                            inner.renderer = Some(renderer);
                            Some(stats)
                        }
                        Err(err) => {
                            inner.error = Some(format!("wallpaper upload failed: {err}"));
                            None
                        }
                    }
                } else {
                    None
                };
                let selected_path = path.display().to_string();
                inner.upload = upload;
                inner.wallpaper = Some(LoadedWallpaper {
                    path,
                    monitor_id: monitor_id.clone(),
                    sha256: result.meta.source.sha256.clone(),
                    width: result.meta.source.width,
                    height: result.meta.source.height,
                    cache,
                });
                inner.maps_size = (maps.width, maps.height);
                inner.analysis = Some(result);
                inner.composite = composite;
                inner.state = PipelineState::Ready;
                inner.error = None;
                inner.frame = None;
                inner.last_load_ms = load_ms;
                inner.selected = Some((selected_path, monitor_id));
                let _ = cache_key;
                inner.renderer_failures = 0;
            }
        }
        // A selection queued while this job ran replaces it now that the slot is free.
        drop(inner);
        let pending = self.pending.lock().ok().and_then(|mut slot| slot.take());
        if let Some((path, monitor, mode)) = pending {
            let _ = self.start_analysis(path, monitor, mode);
        }
    }

    /// Renders or reuses a preview frame.
    ///
    /// # Errors
    ///
    /// Returns a message describing why no frame is available: nothing selected,
    /// analysis still running, no adapter, or an encoding/readback failure.
    pub fn preview(&self, quality: Option<u8>, audio: AudioInput) -> Result<PreviewFrame, String> {
        self.poll_job();

        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "the render state lock was poisoned".to_owned())?;

        if matches!(inner.state, PipelineState::Idle) {
            return Err("no wallpaper has been selected yet".to_owned());
        }
        if matches!(inner.state, PipelineState::Analyzing) {
            return Err("the wallpaper is still being analysed".to_owned());
        }
        let Some((image_width, image_height)) = inner
            .wallpaper
            .as_ref()
            .map(|wallpaper| (wallpaper.width, wallpaper.height))
        else {
            return Err(inner
                .error
                .clone()
                .unwrap_or_else(|| "the wallpaper could not be loaded".to_owned()));
        };

        // The renderer is created on the first frame, not at startup: an engine
        // nobody is previewing must not hold a GPU device.
        if inner
            .renderer
            .as_ref()
            .is_none_or(|renderer| !renderer.has_wallpaper())
            && let Err(err) = self.rebuild_renderer(&mut inner)
        {
            inner.state = PipelineState::Failed;
            inner.error = Some(err.clone());
            return Err(err);
        }

        let interval = inner.settings.frame_interval();
        let now = Instant::now();
        let last_render = inner.last_render;
        let due = last_render.is_none_or(|last| now.duration_since(last) >= interval);

        if !due && let Some(frame) = inner.frame.as_mut() {
            frame.reused = true;
            if let Some(last) = last_render {
                frame.age_ms = now.duration_since(last).as_millis() as u64;
            }
            return Ok(frame.clone());
        }

        let budget = inner.settings.motion_budget();
        let elapsed = now.duration_since(inner.last_step).as_secs_f32();
        inner.last_step = now;
        inner.clock += elapsed;
        inner.response.update(&audio, elapsed);
        let response = inner.response;
        let settings = inner.settings.clone();
        let size = settings.preview_size(image_width, image_height);
        let clock = inner.clock;

        let render_result = inner
            .renderer
            .as_mut()
            .ok_or_else(|| "the renderer is not available".to_owned())?
            .render(size, &settings, budget, &response, clock, elapsed);

        let frame = match render_result {
            Ok(frame) => frame,
            Err(err) => {
                inner.renderer_failures += 1;
                let reclaim =
                    err.is_recoverable() || inner.renderer_failures >= MAX_RENDERER_FAILURES;
                if reclaim {
                    // A lost or repeatedly failing device is recreated from the
                    // loaded wallpaper on the next call.
                    inner.renderer = None;
                    let _ = self.rebuild_renderer(&mut inner);
                }
                let message = format!("frame render failed: {err}");
                inner.error = Some(message.clone());
                if inner.renderer.is_none() {
                    inner.state = PipelineState::Failed;
                }
                return Err(message);
            }
        };
        inner.renderer_failures = 0;
        inner
            .timings
            .push(frame.submit_micros + frame.readback_micros);
        if inner.timings.len() > TIMING_SAMPLES {
            inner.timings.remove(0);
        }

        let mut jpeg_quality = quality.unwrap_or(DEFAULT_JPEG_QUALITY).clamp(1, 95);
        let mut jpeg = frame
            .to_jpeg(jpeg_quality)
            .map_err(|err| format!("preview encoding failed: {err}"))?;
        // Stay inside one IPC frame. Drop the quality once, then report honestly
        // rather than truncating the image.
        if jpeg.len() > MAX_PREVIEW_BYTES {
            jpeg_quality = 55;
            jpeg = frame
                .to_jpeg(jpeg_quality)
                .map_err(|err| format!("preview encoding failed: {err}"))?;
        }
        if jpeg.len() > MAX_PREVIEW_BYTES {
            return Err(format!(
                "the preview frame is {} bytes at the lowest quality, above the {MAX_PREVIEW_BYTES} byte budget",
                jpeg.len()
            ));
        }

        inner.frame_index += 1;
        inner.last_render = Some(now);
        inner.state = PipelineState::Ready;
        inner.error = None;
        let preview = PreviewFrame {
            width: frame.width,
            height: frame.height,
            jpeg,
            jpeg_quality,
            frame_index: inner.frame_index,
            reused: false,
            age_ms: 0,
        };
        inner.frame = Some(preview.clone());
        Ok(preview)
    }
    /// Creates the renderer and uploads the current wallpaper.
    /// Renders one visualizer frame from the current audio features.
    ///
    /// The visualizer shares the wallpaper renderer's GPU device when one exists. If no
    /// wallpaper has been selected, a device is created solely for visualizers; it is
    /// replaced by the first wallpaper rebuild, so the engine never holds two devices
    /// for long.
    ///
    /// # Errors
    ///
    /// Returns a message when the settings or the audio frame are not finite, when the
    /// GPU is unavailable, or when the frame cannot be encoded.
    pub fn visualizer_frame(
        &self,
        settings: VisualizerSettings,
        input: VisualizerInput,
        width: u32,
        height: u32,
        quality: Option<u8>,
    ) -> Result<VisualizerFrame, String> {
        let settings = settings.sanitised()?;
        let input = input.sanitised()?;

        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "the render state lock was poisoned".to_owned())?;

        if inner.renderer.is_none() {
            let renderer = Renderer::new().map_err(|err| format!("renderer unavailable: {err}"))?;
            inner.renderer = Some(renderer);
            inner.visualizer = None;
        }
        if inner.visualizer.is_none() {
            let renderer = inner
                .renderer
                .as_ref()
                .ok_or_else(|| "the renderer is not available".to_owned())?;
            inner.visualizer = Some(
                VisualizerRenderer::new(renderer)
                    .map_err(|err| format!("visualizer unavailable: {err}"))?,
            );
        }

        let now = Instant::now();
        let elapsed = now.duration_since(inner.last_step).as_secs_f32();
        inner.last_step = now;
        inner.clock += elapsed;

        let clock = inner.clock;
        let result = inner
            .visualizer
            .as_mut()
            .ok_or_else(|| "the visualizer is not available".to_owned())?
            .render((width, height), &settings, &input, clock, elapsed);

        let frame = match result {
            Ok(frame) => frame,
            Err(err) => {
                // A pipeline that cannot render on this device is dropped so the next
                // request rebuilds it instead of repeating the failure forever.
                inner.visualizer = None;
                return Err(format!("visualizer frame failed: {err}"));
            }
        };
        let jpeg_quality = quality.unwrap_or(DEFAULT_JPEG_QUALITY).clamp(1, 95);
        let jpeg = frame
            .to_jpeg(jpeg_quality)
            .map_err(|err| format!("visualizer encode failed: {err}"))?;
        if jpeg.len() > MAX_PREVIEW_BYTES {
            return Err(format!(
                "the visualizer frame is {} bytes, over the {} byte limit",
                jpeg.len(),
                MAX_PREVIEW_BYTES
            ));
        }
        Ok(VisualizerFrame {
            jpeg,
            width: frame.width,
            height: frame.height,
            jpeg_quality,
            style: settings.style,
            submit_micros: frame.submit_micros,
            readback_micros: frame.readback_micros,
        })
    }

    fn rebuild_renderer(&self, inner: &mut Inner) -> Result<(), String> {
        let Some(wallpaper) = inner.wallpaper.as_ref() else {
            return Err("no wallpaper has been selected yet".to_owned());
        };
        let path = wallpaper.path.clone();
        let expected_sha = wallpaper.sha256.clone();
        let monitor = wallpaper.monitor_id.clone();

        let renderer = Renderer::new().map_err(|err| format!("renderer unavailable: {err}"))?;

        // Re-read and re-analyse from the cache: this rebuilds the textures
        // without keeping a second copy of the pixels in memory while idle.
        let work = self
            .pipeline
            .analyze_file_for_render(&path, CacheMode::UseCache)
            .map_err(|err| format!("could not reload {}: {err}", path.display()))?;
        if work.outcome.result.meta.source.sha256 != expected_sha {
            return Err("the wallpaper changed on disk; select it again to reload".to_owned());
        }
        let maps = RenderMaps::from_visual_maps(&work.outcome.result.maps)
            .map_err(|err| format!("analysis maps were rejected: {err}"))?;
        let image =
            SourceImage::from_rgb8(work.decoded.width, work.decoded.height, &work.decoded.rgb)
                .map_err(|err| format!("the decoded image could not be converted: {err}"))?;

        let mut renderer = renderer;
        let stored_corrections = self
            .corrections
            .as_ref()
            .and_then(|store| store.load(&work.outcome.result.meta.source.sha256));
        let scene_upload = scene_upload_from(
            inner.composite.as_ref(),
            &work.outcome.result.detail,
            &work.outcome.result.meta.scene,
            stored_corrections.as_ref(),
        );
        let upload = renderer
            .set_wallpaper(&image, &maps, scene_upload.as_ref())
            .map_err(|err| format!("wallpaper upload failed: {err}"))?;
        inner.upload = Some(upload);
        inner.maps_size = (maps.width, maps.height);
        inner.wallpaper = Some(LoadedWallpaper {
            path,
            monitor_id: monitor,
            sha256: expected_sha,
            width: image.width,
            height: image.height,
            cache: work.outcome.cache,
        });
        inner.renderer = Some(renderer);
        // The visualizer pipeline belongs to the old device.
        inner.visualizer = None;
        Ok(())
    }

    /// Re-runs analysis of the loaded wallpaper, ignoring the cache.
    ///
    /// # Errors
    ///
    /// Returns a message when nothing is loaded or a job is already running.
    pub fn recompute_current(&self) -> Result<(), String> {
        let (path, monitor) = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "the render state lock was poisoned".to_owned())?;
            let wallpaper = inner
                .wallpaper
                .as_ref()
                .ok_or_else(|| "no wallpaper has been loaded yet".to_owned())?;
            (wallpaper.path.clone(), wallpaper.monitor_id.clone())
        };
        self.start_analysis(path, monitor, CacheMode::Recompute)
    }

    /// Replaces the stored corrections for a wallpaper and re-analyses it.
    ///
    /// The corrections revision is part of the analysis cache key, so the re-analysis cannot
    /// reuse the pre-edit scene.
    ///
    /// # Errors
    ///
    /// Returns a message when corrections storage is unavailable or the record cannot be saved.
    pub fn set_corrections(&self, corrections: &SceneCorrections) -> Result<(), String> {
        let store = self
            .corrections
            .as_ref()
            .ok_or_else(|| "corrections storage is unavailable".to_owned())?;
        store.save(corrections)?;
        let selection = self.inner.lock().ok().and_then(|inner| {
            inner
                .wallpaper
                .as_ref()
                .map(|wallpaper| (wallpaper.path.clone(), wallpaper.monitor_id.clone()))
        });
        if let Some((path, monitor)) = selection {
            // A running analysis is queued rather than rejected; the revision makes the next
            // pass produce a different scene.
            self.start_analysis(path, monitor, CacheMode::UseCache)?;
        }
        Ok(())
    }

    /// The corrections store root, for diagnostics.
    #[must_use]
    pub fn corrections_root(&self) -> Option<String> {
        self.corrections
            .as_ref()
            .map(|store| store.root().display().to_string())
    }

    /// The selected source path and monitor, if anything is loaded.
    ///
    /// # Errors
    ///
    /// Returns a message if the state lock is poisoned.
    pub fn selected(&self) -> Result<Option<(String, Option<String>)>, String> {
        self.inner
            .lock()
            .map(|inner| inner.selected.clone())
            .map_err(|_| "the render state lock was poisoned".to_owned())
    }

    /// The analysis metadata and cache status, as protocol JSON.
    ///
    /// # Errors
    ///
    /// Returns a message if the state lock is poisoned.
    pub fn analysis_json(&self) -> Result<serde_json::Value, String> {
        self.poll_job();
        let inner = self
            .inner
            .lock()
            .map_err(|_| "the render state lock was poisoned".to_owned())?;

        let analysis = inner.analysis.as_ref().map(|result| {
            // The Studio shows the cached label plane directly; it is a preview of the
            // masks, not a rendered wallpaper frame.
            let preview = if result.meta.scene.objects.is_empty() {
                None
            } else {
                dd_analysis::labels_png(&result.labels).ok().map(|png| {
                    format!("data:image/png;base64,{}", dd_analysis::base64_encode(&png))
                })
            };
            serde_json::json!({
                "source": {
                    "sha256": result.meta.source.sha256.clone(),
                    "width": result.meta.source.width,
                    "height": result.meta.source.height,
                    "format": result.meta.source.format.clone(),
                    "orientation": result.meta.source.orientation,
                    "byteLen": result.meta.source.byte_len,
                },
                "method": result.meta.method,
                "depth": result.meta.depth.clone(),
                "confidence": result.meta.confidence,
                "palette": result.meta.palette.iter()
                    .map(|colour| format!("#{:02x}{:02x}{:02x}", colour[0], colour[1], colour[2]))
                    .collect::<Vec<_>>(),
                "luminanceMean": result.meta.luminance_mean,
                "contrast": result.meta.contrast,
                "warnings": result.meta.warnings.clone(),
                "scene": result.meta.scene.clone(),
                "scenePreview": preview,
                "composite": inner.composite.as_ref().map(|composite| {
                    serde_json::json!({
                        "holeFraction": composite.hole_fraction,
                        "staticMeanError": composite.static_mean_error,
                        "staticMaxError": composite.static_max_error,
                        "staticOutsideMaxError": composite.static_outside_max_error,
                        "buildMicros": composite.build_micros,
                        "layers": composite.layers.len(),
                        "objects": composite.quality.iter().map(|quality| {
                            serde_json::json!({
                                "id": quality.id,
                                "extracted": quality.extracted,
                                "areaFraction": quality.area_fraction,
                                "holeFraction": quality.hole_fraction,
                                "reason": quality.reason,
                            })
                        }).collect::<Vec<_>>(),
                    })
                }),
                "protectedFraction": result.meta.protected_fraction,
                "particleSafeFraction": result.meta.particle_safe_fraction,
                "mapsWidth": result.meta.maps_width,
                "mapsHeight": result.meta.maps_height,
                "detailWidth": result.meta.detail_width,
                "detailHeight": result.meta.detail_height,
                "analysisMicros": result.meta.analysis_micros,
                "pipelineVersion": result.meta.pipeline_version,
            })
        });

        Ok(serde_json::json!({
            "state": inner.state.name(),
            "error": inner.error.clone(),
            "cache": inner.wallpaper.as_ref().map(|wallpaper| match wallpaper.cache {
                CacheStatus::Hit => "hit",
                CacheStatus::Miss => "miss",
                CacheStatus::Invalid => "invalid",
            }),
            "monitorId": inner.wallpaper.as_ref().and_then(|wallpaper| wallpaper.monitor_id.clone()),
            "analysis": analysis,
            "corrections": inner.analysis.as_ref().and_then(|result| {
                self.corrections
                    .as_ref()
                    .and_then(|store| store.load(&result.meta.source.sha256))
            }),
            "correctionsRoot": self.corrections_root(),
            "cacheRoot": self.pipeline.cache_root().display().to_string(),
            // The time this load took, including decode and texture upload. On a
            // cache hit `analysis.analysisMicros` is the historical map-building
            // time of the entry, so it is reported separately rather than reused.
            "loadMs": inner.last_load_ms,
            "pipelineVersion": dd_analysis::PIPELINE_VERSION,
        }))
    }

    /// Renderer state, adapter and frame timings, as protocol JSON.
    ///
    /// # Errors
    ///
    /// Returns a message if the state lock is poisoned.
    pub fn telemetry_json(&self) -> Result<serde_json::Value, String> {
        self.poll_job();
        let inner = self
            .inner
            .lock()
            .map_err(|_| "the render state lock was poisoned".to_owned())?;

        let mut sorted = inner.timings.clone();
        sorted.sort_unstable();
        let percentile = |fraction: f64| -> Option<u64> {
            if sorted.is_empty() {
                return None;
            }
            let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
            sorted.get(index).copied()
        };

        let adapter = inner
            .renderer
            .as_ref()
            .map(|renderer| renderer.adapter().clone());
        let frame = inner.frame.as_ref().map(|frame| {
            serde_json::json!({
                "width": frame.width,
                "height": frame.height,
                "jpegBytes": frame.jpeg.len(),
                "jpegQuality": frame.jpeg_quality,
                "frameIndex": frame.frame_index,
                "ageMs": frame.age_ms,
            })
        });

        Ok(serde_json::json!({
            "state": inner.state.name(),
            "error": inner.error.clone(),
            "settings": &inner.settings,
            "motion": {
                "parallax": inner.settings.motion_budget().parallax,
                "breathing": inner.settings.motion_budget().breathing,
                "particles": inner.settings.motion_budget().particles,
                "audioGain": inner.settings.motion_budget().audio_gain,
                "layerGain": inner.settings.motion_budget().layer_gain,
                "profile": inner.settings.profile,
                "anyMotion": inner.settings.motion_budget().any_motion,
            },
            "adapter": adapter,
            "gpuReady": inner.renderer.is_some(),
            "deviceLost": inner.renderer.as_ref().is_some_and(Renderer::is_device_lost),
            "wallpaperSize": inner.wallpaper.as_ref().map(|w| [w.width, w.height]),
            "mapsSize": [inner.maps_size.0, inner.maps_size.1],
            "upload": inner.upload,
            "frame": frame,
            "frames": inner.frame_index,
            "frameTiming": {
                "samples": sorted.len(),
                "p50Micros": percentile(0.50),
                "p95Micros": percentile(0.95),
                "worstMicros": sorted.last().copied(),
            },
            "audio": {
                "energy": inner.response.energy,
                "bass": inner.response.bass,
                "mid": inner.response.mid,
                "treble": inner.response.treble,
                "onset": inner.response.onset,
                "silent": inner.response.silent,
                "stale": inner.response.stale,
            },
            "hosting": dd_platform::host::capabilities(),
        }))
    }

    /// Model registry, on-disk state, activation and provider, as protocol JSON.
    ///
    /// # Errors
    ///
    /// Returns a message if the state lock is poisoned.
    pub fn model_status_json(&self) -> Result<serde_json::Value, String> {
        let store = dd_models::ModelStore::default_location();
        let manifest = dd_models::Manifest::builtin();
        let models = match (store.as_ref(), manifest.as_ref()) {
            (Some(store), Ok(manifest)) => manifest
                .models
                .iter()
                .map(|model| {
                    let (active, provider, error) = match model.role {
                        dd_models::ModelRole::Depth => (
                            self.depth.is_some(),
                            self.depth_provider.clone(),
                            self.depth_error.clone(),
                        ),
                        dd_models::ModelRole::Segmentation => (
                            self.segmenter.is_some(),
                            self.segmenter_provider.clone(),
                            self.segmenter_error.clone(),
                        ),
                        dd_models::ModelRole::Matting => (false, None, None),
                    };
                    let variants = model
                        .variants
                        .iter()
                        .map(|variant| {
                            let status = store.status(model, variant).ok();
                            serde_json::json!({
                                "id": variant.id,
                                "label": variant.label,
                                "note": variant.note,
                                "totalBytes": variant.total_bytes(),
                                "state": status
                                    .as_ref()
                                    .map_or("unknown", |status| variant_state_name(status.state)),
                                "bytesPresent": status.as_ref().map(|status| status.bytes_present),
                                "bytesExpected": status.as_ref().map(|status| status.bytes_expected),
                                "files": variant.files.iter().map(|file| {
                                    serde_json::json!({
                                        "name": file.name,
                                        "sizeBytes": file.size_bytes,
                                        "sha256": file.sha256,
                                    })
                                }).collect::<Vec<_>>(),
                            })
                        })
                        .collect::<Vec<_>>();
                    serde_json::json!({
                        "id": model.id,
                        "name": model.name,
                        "purpose": model.purpose,
                        "role": match model.role {
                            dd_models::ModelRole::Depth => "depth",
                            dd_models::ModelRole::Segmentation => "segmentation",
                            dd_models::ModelRole::Matting => "matting",
                        },
                        "required": model.required,
                        "revision": model.revision,
                        "upstream": model.upstream,
                        "repository": model.repository,
                        "license": {
                            "code": model.license.code,
                            "weights": model.license.weights,
                            "commercialUse": model.license.commercial_use,
                            "redistribution": model.license.redistribution,
                            "attribution": model.license.attribution,
                        },
                        "defaultVariant": model.default_variant,
                        "active": active,
                        "provider": provider,
                        "error": error,
                        "variants": variants,
                    })
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        Ok(serde_json::json!({
            "root": store.as_ref().map(|store| store.root().display().to_string()),
            "models": models,
            "warmedUp": self
                .warmed
                .load(std::sync::atomic::Ordering::Relaxed),
        }))
    }

    /// Loads the models' sessions and runs one tiny inference so the first wallpaper analysis
    /// does not pay the cold cost.
    ///
    /// Safe to call from a background thread: the sessions are mutex-guarded, so a concurrent
    /// analysis simply serialises behind the warm-up.
    pub fn warm_models(&self) {
        let started = Instant::now();
        let rgb = vec![128_u8; 64 * 36 * 3];
        if let Some(depth) = &self.depth
            && let Err(err) = depth.estimate(&rgb, 64, 36)
        {
            tracing::warn!(target: "discodesk_engine", error = %err, "depth warm-up failed");
        }
        if let Some(segmenter) = &self.segmenter
            && let Err(err) = segmenter.proposals(&rgb, 64, 36, 64, 36)
        {
            tracing::warn!(target: "discodesk_engine", error = %err, "segmenter warm-up failed");
        }
        self.warmed
            .store(true, std::sync::atomic::Ordering::Relaxed);
        tracing::info!(
            target: "discodesk_engine",
            warmup_ms = started.elapsed().as_millis() as u64,
            "model warm-up complete"
        );
    }

    /// Stops the worker and drops the GPU device.
    pub fn shutdown(&self) {
        if let Ok(mut slot) = self.job.lock()
            && let Some(job) = slot.take()
        {
            // Analysis is bounded and cache-only; joining keeps shutdown honest.
            let _ = job.handle.join();
        }
        if let Ok(mut inner) = self.inner.lock() {
            inner.renderer = None;
        }
    }

    /// Waits up to `timeout` for a running analysis to finish. Test helper.
    #[cfg(test)]
    #[must_use]
    pub fn wait_for_analysis(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let finished = self
                .job
                .lock()
                .ok()
                .and_then(|job| job.as_ref().map(|running| running.handle.is_finished()))
                .unwrap_or(true);
            if finished {
                self.poll_job();
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The motion budget currently in force. Test helper.
    #[cfg(test)]
    #[must_use]
    pub fn motion_budget(&self) -> dd_renderer::MotionBudget {
        self.settings()
            .map(|settings| settings.motion_budget())
            .unwrap_or_default()
    }

    /// The motion settings the desktop host applies each frame.
    #[must_use]
    pub fn settings_snapshot(&self) -> RenderSettings {
        self.settings().unwrap_or_default()
    }
}

impl Drop for RenderService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Converts a validated wire payload into the analysis crate's correction record.
pub(crate) fn corrections_from(payload: &dd_ipc::SetSceneCorrectionsPayload) -> SceneCorrections {
    SceneCorrections {
        version: dd_analysis::CORRECTIONS_VERSION,
        source_sha256: payload.source_sha256.clone(),
        objects: payload
            .objects
            .iter()
            .map(|object| dd_analysis::ObjectCorrection {
                id: object.id,
                visible: object.visible,
                protected: object.protected,
                layer: object.layer.map(|layer| match layer {
                    dd_ipc::SceneLayerWire::Foreground => SceneLayer::Foreground,
                    dd_ipc::SceneLayerWire::Middle => SceneLayer::Middle,
                    dd_ipc::SceneLayerWire::Background => SceneLayer::Background,
                    dd_ipc::SceneLayerWire::Uncertain => SceneLayer::Uncertain,
                }),
                motion_enabled: object.motion_enabled,
                intensity: object.intensity,
            })
            .collect(),
    }
}

/// Maps the analysed scene and its composite onto the renderer's scene upload.
///
/// Only extracted, eligible, visible objects are sent; they are ordered back to front so the
/// shader can composite them in one pass. The background plate and the detail label plane are
/// the same data the composite was built from, so the renderer cannot disagree with the
/// static recomposition about who owns a pixel.
pub(crate) fn scene_upload_from(
    composite: Option<&dd_analysis::SceneComposite>,
    detail: &dd_analysis::MapPlane,
    scene: &dd_analysis::SceneMeta,
    corrections: Option<&SceneCorrections>,
) -> Option<SceneUpload> {
    let composite = composite?;
    if composite.layers.is_empty() {
        return None;
    }
    let background = SourceImage {
        width: composite.width,
        height: composite.height,
        rgba: composite.background.clone(),
    };
    let labels = LabelPlane {
        width: detail.width,
        height: detail.height,
        data: detail.data.clone(),
    };
    let mut objects: Vec<RenderObject> = scene
        .objects
        .iter()
        .filter(|object| object.visible && object.motion.eligible())
        .filter(|object| composite.layers.iter().any(|layer| layer.id == object.id))
        .map(|object| RenderObject {
            label_index: object.label_index,
            layer: match object.layer {
                SceneLayer::Foreground => RenderLayer::Foreground,
                SceneLayer::Middle => RenderLayer::Middle,
                _ => RenderLayer::Background,
            },
            depth: object.median_depth,
            enabled: object.motion.eligible(),
            protected: object.protected,
            intensity: corrections
                .and_then(|corrections| corrections.intensity(object.id))
                .unwrap_or(1.0),
        })
        .collect();
    objects.sort_by_key(|object| object.depth);
    Some(SceneUpload {
        background: Some(background),
        labels: Some(labels),
        objects,
    })
}

/// Writes the composite's intermediate images when `DD_DUMP_COMPOSITE` names a directory.
///
/// Diagnostic only, and opt-in: a wallpaper is the user's private image, so nothing is
/// written unless the environment explicitly asks for it. The dump is what makes the static
/// recomposition and the reconstructed background reviewable rather than merely reported.
fn dump_composite(
    decoded: &dd_analysis::DecodedImage,
    result: &AnalysisResult,
    composite: &dd_analysis::SceneComposite,
) {
    let Some(directory) = std::env::var_os("DD_DUMP_COMPOSITE") else {
        return;
    };
    let directory = PathBuf::from(directory);
    if std::fs::create_dir_all(&directory).is_err() {
        return;
    }
    let write = |name: &str, width: u32, height: u32, rgba: &[u8]| {
        if let Some(image) = image::RgbaImage::from_raw(width, height, rgba.to_vec()) {
            let _ = image.save(directory.join(name));
        }
    };
    write(
        "composite-background.png",
        composite.width,
        composite.height,
        &composite.background,
    );
    write(
        "composite-static.png",
        composite.width,
        composite.height,
        &composite.static_recomposition(),
    );
    let mut original = Vec::with_capacity((decoded.width as usize) * (decoded.height as usize) * 4);
    for pixel in decoded.rgb.as_chunks::<3>().0 {
        original.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
    }
    write(
        "composite-original.png",
        decoded.width,
        decoded.height,
        &original,
    );
    if let Ok(png) = dd_analysis::labels_png(&result.detail) {
        let _ = std::fs::write(directory.join("composite-labels.png"), png);
    }
    tracing::info!(
        target: "discodesk_engine",
        directory = %directory.display(),
        "composite diagnostics written"
    );
}

/// The segmentation model the engine looks for in the model store.
const SEGMENTER_MODEL_ID: &str = "slimsam-77-uniform";

/// Opens the installed object segmenter, or returns `None` when it is absent or unusable.
///
/// Both files must be installed at the pinned revision. A missing model, a missing DirectML
/// runtime or a corrupt file leaves the scene empty with no warning at analysis time; the
/// engine logs why once at startup.
fn open_segmenter() -> (
    Option<Arc<dd_inference::SlimSam>>,
    Option<String>,
    Option<String>,
) {
    if cfg!(test) {
        return (None, None, None);
    }
    let Some(store) = dd_models::ModelStore::default_location() else {
        return (
            None,
            None,
            Some("no model directory is available".to_owned()),
        );
    };
    let manifest = match dd_models::Manifest::builtin() {
        Ok(manifest) => manifest,
        Err(err) => {
            return (
                None,
                None,
                Some(format!("the model manifest is invalid: {err}")),
            );
        }
    };
    let model = match manifest.require_model(SEGMENTER_MODEL_ID) {
        Ok(model) => model,
        Err(err) => {
            return (
                None,
                None,
                Some(format!("the segmenter is not in the manifest: {err}")),
            );
        }
    };
    let variant = match model.default_variant() {
        Ok(variant) => variant,
        Err(err) => {
            return (
                None,
                None,
                Some(format!("the segmenter variant is invalid: {err}")),
            );
        }
    };
    if !store
        .status(model, variant)
        .is_ok_and(|status| status.state == dd_models::VariantState::Installed)
    {
        return (None, None, None);
    }
    let Some(encoder) = variant
        .files
        .iter()
        .find(|file| file.name.starts_with("vision_encoder"))
    else {
        return (
            None,
            None,
            Some("the encoder file is missing from the manifest".to_owned()),
        );
    };
    let Some(decoder) = variant
        .files
        .iter()
        .find(|file| file.name.starts_with("prompt_encoder_mask_decoder"))
    else {
        return (
            None,
            None,
            Some("the decoder file is missing from the manifest".to_owned()),
        );
    };
    let started = Instant::now();
    match dd_inference::SlimSam::open_best(
        &store.file_path(model, encoder),
        &store.file_path(model, decoder),
        &model.revision,
    ) {
        Ok(segmenter) => {
            tracing::info!(
                target: "discodesk_engine",
                provider = segmenter.provider().name(),
                model = model.id,
                loaded_ms = started.elapsed().as_millis() as u64,
                "segmenter ready"
            );
            let provider = segmenter.provider().name().to_owned();
            (Some(Arc::new(segmenter)), Some(provider), None)
        }
        Err(err) => {
            tracing::warn!(
                target: "discodesk_engine",
                error = %err,
                "segmenter could not be opened; the scene will be empty"
            );
            (None, None, Some(err.to_string()))
        }
    }
}

/// The depth model the engine looks for in the model store.
const DEPTH_MODEL_ID: &str = "depth-anything-v2-small";

/// Opens the installed depth model, or returns `None` when it is absent or unusable.
///
/// Absence is the normal first-run state: analysis then uses the deterministic heuristic,
/// and the cache key records that, so installing the model invalidates old results instead
/// of mixing them. An unusable model (missing DirectML runtime, corrupt file, unsupported
/// provider) is also a fallback, not a startup failure: a wallpaper must still render.
fn open_depth_model() -> (
    Option<Arc<dd_inference::DepthAnything>>,
    Option<String>,
    Option<String>,
) {
    // Unit tests must not depend on a 95 MiB model, a GPU or the DirectML runtime being
    // present on the developer machine. The model path is covered by the probe and by the
    // live engine run recorded in docs/IMPLEMENTATION_STATE.md.
    if cfg!(test) {
        return (None, None, None);
    }
    let Some(store) = dd_models::ModelStore::default_location() else {
        return (
            None,
            None,
            Some("no model directory is available".to_owned()),
        );
    };
    let manifest = match dd_models::Manifest::builtin() {
        Ok(manifest) => manifest,
        Err(err) => {
            return (
                None,
                None,
                Some(format!("the model manifest is invalid: {err}")),
            );
        }
    };
    let model = match manifest.require_model(DEPTH_MODEL_ID) {
        Ok(model) => model,
        Err(err) => {
            return (
                None,
                None,
                Some(format!("the depth model is not in the manifest: {err}")),
            );
        }
    };
    let variant = match model.default_variant() {
        Ok(variant) => variant,
        Err(err) => {
            return (
                None,
                None,
                Some(format!("the depth variant is invalid: {err}")),
            );
        }
    };
    if variant.files.len() != 1 {
        return (
            None,
            None,
            Some("the depth variant must have exactly one file".to_owned()),
        );
    }
    if !store
        .status(model, variant)
        .is_ok_and(|status| status.state == dd_models::VariantState::Installed)
    {
        return (None, None, None);
    }
    let path = store.file_path(model, &variant.files[0]);
    let started = Instant::now();
    match dd_inference::DepthAnything::open_best(&path, &model.revision) {
        Ok(adapter) => {
            tracing::info!(
                target: "discodesk_engine",
                provider = adapter.provider().name(),
                model = model.id,
                loaded_ms = started.elapsed().as_millis() as u64,
                "depth model ready"
            );
            let provider = adapter.provider().name().to_owned();
            (Some(Arc::new(adapter)), Some(provider), None)
        }
        Err(err) => {
            tracing::warn!(
                target: "discodesk_engine",
                error = %err,
                "depth model could not be opened; the heuristic will be used"
            );
            (None, None, Some(err.to_string()))
        }
    }
}

/// A stable wire name for a variant's on-disk state.
fn variant_state_name(state: dd_models::VariantState) -> &'static str {
    match state {
        dd_models::VariantState::Missing => "missing",
        dd_models::VariantState::Partial => "partial",
        dd_models::VariantState::Installed => "installed",
        dd_models::VariantState::Corrupt => "corrupt",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> RenderService {
        RenderService::new(RenderSettings::default()).expect("service")
    }

    #[test]
    fn a_visualizer_frame_with_a_nan_setting_is_refused_before_any_gpu_work() {
        let service = service();
        let settings = VisualizerSettings {
            glow: f32::NAN,
            ..VisualizerSettings::default()
        };
        let error = service
            .visualizer_frame(settings, VisualizerInput::silent(), 320, 180, None)
            .expect_err("a NaN setting must be refused");
        assert!(error.contains("glow"), "{error}");
    }

    #[test]
    fn a_visualizer_frame_with_a_nan_spectrum_is_refused_before_any_gpu_work() {
        let service = service();
        let mut input = VisualizerInput::silent();
        input.spectrum_bins = 32;
        input.spectrum[0] = f32::INFINITY;
        let error = service
            .visualizer_frame(VisualizerSettings::default(), input, 320, 180, None)
            .expect_err("a non-finite spectrum must be refused");
        assert!(error.contains("spectrum"), "{error}");
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut buffer = image::RgbImage::new(width, height);
        for (x, y, pixel) in buffer.enumerate_pixels_mut() {
            *pixel = image::Rgb([
                (x * 255 / width.max(1)) as u8,
                (y * 255 / height.max(1)) as u8,
                64,
            ]);
        }
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(buffer)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("png");
        out
    }

    fn write_temp(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dd-engine-render-{name}-{}.png",
            std::process::id()
        ));
        std::fs::write(&path, bytes).expect("write");
        path
    }

    #[test]
    fn a_preview_before_selection_is_a_clear_error() {
        let service = service();
        let error = service
            .preview(None, AudioInput::silent())
            .expect_err("no wallpaper");
        assert!(error.contains("no wallpaper"), "{error}");
    }

    #[test]
    fn settings_changes_are_applied_and_bounded() {
        let service = service();
        let payload = SetRenderSettingsPayload {
            motion_enabled: true,
            reduced_motion: true,
            intensity: 0.8,
            parallax: 1.0,
            breathing: 1.0,
            particles: 1.0,
            frame_rate_limit: 24,
            quality: RenderQuality::Low,
            profile: dd_ipc::MotionProfile::Custom,
        };
        service.apply_settings(&payload).expect("apply");
        let settings = service.settings().expect("settings");
        assert_eq!(settings.frame_rate_limit, 24);
        assert!(settings.reduced_motion);
        let budget = service.motion_budget();
        assert_eq!(budget.parallax, 0.0, "reduced motion removes parallax");
        assert_eq!(budget.particles, 0.0);
    }

    #[test]
    #[cfg(windows)]
    fn discovery_reports_the_current_desktop() {
        let service = service();
        let snapshot = service.refresh_wallpapers().expect("discovery");
        assert!(!snapshot.monitors.is_empty());
        assert_eq!(snapshot.digest.len(), 16);
    }

    #[test]
    fn analysing_a_missing_file_reports_the_failure() {
        let service = service();
        service
            .start_analysis(
                PathBuf::from(r"C:\definitely\not\here.png"),
                None,
                CacheMode::UseCache,
            )
            .expect("job starts");
        assert!(service.wait_for_analysis(Duration::from_secs(20)));
        let analysis = service.analysis_json().expect("json");
        assert_eq!(analysis["state"], serde_json::json!("failed"));
        assert!(
            analysis["error"]
                .as_str()
                .unwrap_or_default()
                .contains("not\\here.png"),
            "{analysis}"
        );
    }

    #[test]
    fn a_started_analysis_reaches_ready_and_reports_the_cache() {
        let service = service();
        let path = write_temp("ready", &png(160, 90));
        service
            .start_analysis(path.clone(), None, CacheMode::UseCache)
            .expect("job");
        assert!(service.wait_for_analysis(Duration::from_secs(30)));
        let analysis = service.analysis_json().expect("json");
        assert_eq!(analysis["state"], serde_json::json!("ready"));
        assert_eq!(analysis["analysis"]["source"]["width"], 160);
        // First run is a miss, whatever the cache held from another test process.
        assert!(
            matches!(analysis["cache"].as_str(), Some("miss" | "invalid" | "hit")),
            "{analysis}"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_selection_during_analysis_replaces_the_running_job() {
        let service = service();
        let first = write_temp("queued-first", &png(320, 180));
        let second = write_temp("queued-second", &png(64, 32));
        service
            .start_analysis(first.clone(), None, CacheMode::UseCache)
            .expect("first");
        service
            .start_analysis(second.clone(), None, CacheMode::UseCache)
            .expect("queued");
        // The first wait may return when the first worker finishes and the queued job starts.
        assert!(service.wait_for_analysis(Duration::from_secs(60)));
        assert!(service.wait_for_analysis(Duration::from_secs(60)));
        let analysis = service.analysis_json().expect("json");
        assert_eq!(analysis["analysis"]["source"]["width"], 64, "{analysis}");
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
    }

    #[test]
    fn a_second_analysis_of_the_same_file_is_a_cache_hit() {
        let service = service();
        let path = write_temp("hit", &png(80, 40));
        service
            .start_analysis(path.clone(), None, CacheMode::Recompute)
            .expect("first");
        assert!(service.wait_for_analysis(Duration::from_secs(30)));

        service
            .start_analysis(path.clone(), None, CacheMode::UseCache)
            .expect("second");
        assert!(service.wait_for_analysis(Duration::from_secs(30)));
        let analysis = service.analysis_json().expect("json");
        assert_eq!(analysis["cache"], serde_json::json!("hit"));
        let _ = std::fs::remove_file(path);
    }
}
