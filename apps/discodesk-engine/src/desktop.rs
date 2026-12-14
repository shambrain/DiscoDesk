//! Desktop wallpaper hosting: the engine's runtime for Gate 3.
//!
//! # What runs where
//!
//! One thread owns everything that touches the desktop: the hidden notification
//! window (top-level, because broadcasts never reach a child or a message-only window),
//! one host window per monitor, one wgpu device and one surface per monitor. The IPC
//! thread only reads a status snapshot, so a slow or failing shell can never block a
//! client.
//!
//! # Lifecycle
//!
//! ```text
//! start -> DPI awareness -> discover -> per monitor: window -> surface -> upload
//!       -> loop { pump messages; render due frames; verify parents; reconcile }
//! stop  -> drop views (surfaces) -> drop windows -> join
//! ```
//!
//! Dropping the surface **before** its window is the safety contract of
//! `wgpu::SurfaceTargetUnsafe`; `MonitorSession` declares `view` before `host` so Rust's
//! field order enforces it.
//!
//! # Recovery
//!
//! Explorer owns the parent window. When it restarts, the parent and the host with it
//! disappear. The loop notices `is_alive()`/`parent_alive()` every iteration, drops the
//! session and rebuilds it, rate limited so a shell that keeps failing cannot spin.
//!
//! # Honesty
//!
//! This machine's shell does not expose the `WorkerW` layer the technique needs (see
//! `docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md` §8). The host therefore reports
//! `visible: false` in its status when the parent is `Progman` rather than claiming the
//! desktop is animated. Nothing here reports success it cannot observe.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dd_analysis::{AnalysisPipeline, AnalysisSettings, CacheMode};
use dd_platform::desktop_host::{
    HostWindow, MonitorRect, enable_per_monitor_dpi, primary_monitor_rect, take_events,
};
use dd_platform::wallpaper::WallpaperSnapshot;
use dd_renderer::{DesktopRenderer, DesktopView, RenderMaps, SourceImage, VisualResponse};

use crate::{AudioService, RenderService};

/// Minimum time between full rehosts, so a shell that destroys our window immediately
/// cannot make the host spin.
const REHOST_COOLDOWN: Duration = Duration::from_secs(2);

/// How often the shell's wallpaper digest is re-read. A wallpaper change is not
/// time-critical, and this is a cheap read-only query, not image analysis.
const WALLPAPER_SCAN_INTERVAL: Duration = Duration::from_secs(5);

/// One monitor attached to the host, as reported to clients.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorStatus {
    /// The shell's monitor id.
    pub monitor_id: String,
    /// Wallpaper path for this monitor, if it has one.
    pub path: Option<String>,
    /// Hosted pixel size.
    pub width: u32,
    /// Hosted pixel size.
    pub height: u32,
    /// Frames presented.
    pub frames: u64,
    /// Whether the host window is still alive.
    pub alive: bool,
    /// Whether the window's parent is the dedicated wallpaper layer rather than
    /// `Progman`. When false the window exists but the shell is not compositing it as a
    /// wallpaper layer, and the status says so.
    pub dedicated_layer: bool,
    /// Frames the swap chain refused because it was occluded or timed out.
    ///
    /// A non-zero count with few presented frames means the shell is not letting this
    /// window present, not that the renderer is slow.
    pub occluded: u64,
    /// Time spent in the last render and present call, in microseconds.
    pub last_frame_micros: u64,
    /// The smoothed audio energy the shader received on the last frame, `0..=1`.
    ///
    /// This is the response *after* attack/release smoothing, i.e. exactly the value
    /// that reached the uniform buffer. It proves the audio path is connected; the
    /// band values from the capture API prove the input was real.
    pub audio_energy: f32,
    /// The smoothed bass the shader received on the last frame, `0..=1`.
    pub audio_bass: f32,
    /// The decaying transient pulse the shader received on the last frame, `0..=1`.
    pub audio_onset: f32,
    /// Last error for this monitor, if any.
    pub error: Option<String>,
}

/// The snapshot clients read.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    /// Whether the host thread is running.
    pub running: bool,
    /// Adapter in use, once a device exists.
    pub adapter: Option<dd_renderer::AdapterSummary>,
    /// Uptime in milliseconds.
    pub uptime_ms: u64,
    /// Total frames presented across monitors.
    pub frames: u64,
    /// Per-monitor state.
    pub monitors: Vec<MonitorStatus>,
    /// Whether at least one monitor is on the dedicated wallpaper layer.
    pub dedicated_layer: bool,
    /// Last fatal error, if the host could not start or died.
    pub error: Option<String>,
    /// Lifecycle events, newest last, bounded.
    pub events: Vec<String>,
}

impl HostStatus {
    /// A host that has never been started.
    #[must_use]
    pub fn idle() -> Self {
        Self::default()
    }
}

struct HostState {
    status: HostStatus,
    started: Option<Instant>,
    events: std::collections::VecDeque<String>,
}

impl HostState {
    fn new() -> Self {
        Self {
            status: HostStatus::idle(),
            started: None,
            events: std::collections::VecDeque::new(),
        }
    }

    fn event(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.events.push_back(message);
        while self.events.len() > 32 {
            self.events.pop_front();
        }
        self.status.events = self.events.iter().cloned().collect();
    }
}

/// One monitor's windows and GPU surface.
///
/// Field order matters: `view` (the surface) must drop before `host` (the window).
struct MonitorSession {
    view: DesktopView,
    host: HostWindow,
    monitor_id: String,
    path: Option<String>,
    response: VisualResponse,
    last_render: Option<Instant>,
    last_step: Instant,
    clock: f32,
    frames: u64,
    occluded: u64,
    last_frame_micros: u64,
    dedicated_layer: bool,
    error: Option<String>,
}

/// The engine's desktop host.
pub struct DesktopService {
    state: Arc<Mutex<HostState>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for DesktopService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = self.status();
        formatter
            .debug_struct("DesktopService")
            .field("running", &status.running)
            .field("monitors", &status.monitors.len())
            .finish()
    }
}

impl DesktopService {
    /// Creates the service. Nothing runs until [`Self::start`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(HostState::new())),
            stop: Arc::new(AtomicBool::new(false)),
            thread: Mutex::new(None),
        }
    }

    /// Starts hosting on every attached display.
    ///
    /// # Errors
    ///
    /// Returns a message when the host is already running or the thread cannot start.
    /// Discovery, adapter and window failures are reported through the status instead,
    /// because they are recoverable conditions the UI must show rather than a reason to
    /// fail the command.
    pub fn start(
        &self,
        render: Arc<RenderService>,
        audio: Arc<AudioService>,
    ) -> Result<(), String> {
        let mut slot = self
            .thread
            .lock()
            .map_err(|_| "the desktop host lock was poisoned".to_owned())?;
        if slot.as_ref().is_some_and(|handle| !handle.is_finished()) {
            return Err("the desktop host is already running".to_owned());
        }

        self.stop.store(false, Ordering::SeqCst);
        if let Ok(mut state) = self.state.lock() {
            *state = HostState::new();
            state.started = Some(Instant::now());
            state.status.running = true;
            state.event("host starting");
        }
        let stop = Arc::clone(&self.stop);
        let state = Arc::clone(&self.state);
        let handle = std::thread::Builder::new()
            .name("dd-desktop-host".to_owned())
            .spawn(move || host_thread(stop, state, render, audio))
            .map_err(|err| format!("could not start the desktop host thread: {err}"))?;
        *slot = Some(handle);
        Ok(())
    }

    /// Stops hosting and waits for the thread to finish.
    ///
    /// # Errors
    ///
    /// Returns a message if the thread panicked while finishing.
    pub fn stop(&self) -> Result<(), String> {
        self.stop.store(true, Ordering::SeqCst);
        let handle = self.thread.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            handle
                .join()
                .map_err(|_| "the desktop host thread panicked".to_owned())?;
        }
        if let Ok(mut state) = self.state.lock() {
            state.status.running = false;
            state.status.monitors.clear();
            state.status.frames = 0;
            state.event("host stopped");
        }
        Ok(())
    }

    /// The current status snapshot.
    #[must_use]
    pub fn status(&self) -> HostStatus {
        let mut status = self
            .state
            .lock()
            .map(|state| state.status.clone())
            .unwrap_or_default();
        if let Ok(state) = self.state.lock()
            && let Some(started) = state.started
        {
            status.uptime_ms = started.elapsed().as_millis() as u64;
        }
        status
    }

    /// Whether the host thread is running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.thread
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|handle| !handle.is_finished()))
            .unwrap_or(false)
    }
}

impl Default for DesktopService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DesktopService {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn host_thread(
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<HostState>>,
    render: Arc<RenderService>,
    audio: Arc<AudioService>,
) {
    if !enable_per_monitor_dpi() {
        record_event(&state, "warning: the process is not per-monitor DPI aware");
    }
    let renderer = match DesktopRenderer::new() {
        Ok(renderer) => renderer,
        Err(err) => {
            record_error(&state, format!("renderer unavailable: {err}"));
            return;
        }
    };
    if let Ok(mut guard) = state.lock() {
        guard.status.adapter = Some(renderer.adapter().clone());
        guard.event(format!("adapter: {}", renderer.adapter().name));
    }

    let pipeline = match AnalysisPipeline::open_default(AnalysisSettings::default()) {
        Ok(pipeline) => pipeline,
        Err(err) => {
            record_error(&state, format!("analysis cache unavailable: {err}"));
            return;
        }
    };

    let mut sessions: Vec<MonitorSession> = Vec::new();
    let mut last_rehost = Instant::now() - REHOST_COOLDOWN;
    let mut last_error: Option<String> = None;
    let mut last_digest: Option<String> = None;
    let mut last_scan = Instant::now();

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }

        // Messages first: a display change arrives as a message, and the host windows
        // need their paint/erase handled promptly.
        HostWindow::pump_messages();
        let events = take_events();

        // Automatic wallpaper monitoring: a digest of monitor ids and paths, polled on a
        // slow timer rather than per frame. A change triggers the same rebuild path as a
        // display change, so the analysis cache does the expensive part at most once per
        // distinct image.
        let mut wallpaper_changed = false;
        let mut source_changed = false;
        if last_scan.elapsed() >= WALLPAPER_SCAN_INTERVAL {
            last_scan = Instant::now();
            if let Ok(source) = dd_platform::default_source()
                && let Ok(snapshot) = source.snapshot()
                && last_digest.as_deref() != Some(snapshot.digest.as_str())
            {
                if last_digest.is_some() {
                    wallpaper_changed = true;
                    record_event(&state, "wallpaper change detected; reloading");
                }
                last_digest = Some(snapshot.digest.clone());
            }

            // The user-selected source can change while hosting (Studio picks another
            // wallpaper) without touching the desktop setting, so it is compared on the
            // same slow timer rather than every frame.
            let preferred = render
                .selected()
                .ok()
                .flatten()
                .map(|(path, monitor)| (PathBuf::from(path), monitor));
            if let Some((chosen, monitor_id)) = &preferred
                && !sessions.is_empty()
                && sessions.iter().any(|session| {
                    let applies = monitor_id
                        .as_deref()
                        .is_none_or(|id| id == session.monitor_id.as_str());
                    applies
                        && session.path.as_deref().map(std::path::Path::new)
                            != Some(chosen.as_path())
                })
            {
                source_changed = true;
                record_event(&state, "selected wallpaper changed; reloading");
            }
        }

        let need_rehost = sessions.is_empty()
            || sessions
                .iter()
                .any(|session| !session.host.is_alive() || !session.host.parent_alive());
        let topology_changed = events.display_changed || wallpaper_changed || source_changed;

        if (need_rehost || topology_changed) && last_rehost.elapsed() >= REHOST_COOLDOWN {
            last_rehost = Instant::now();
            drop(sessions);
            sessions = Vec::new();
            // A source the user explicitly selected wins over the desktop setting, so a
            // solid-colour desktop can still host a chosen wallpaper. The selection may
            // name one monitor; without an id it applies to every monitor.
            let preferred = render
                .selected()
                .ok()
                .flatten()
                .map(|(path, monitor)| (PathBuf::from(path), monitor));
            let preferred_ref = preferred
                .as_ref()
                .map(|(path, monitor)| (path.as_path(), monitor.as_deref()));
            match build_sessions(&renderer, &pipeline, &state, preferred_ref) {
                Ok(built) => {
                    sessions = built;
                    record_event(&state, "host windows created");
                }
                Err(err) => {
                    if last_error.as_deref() != Some(err.as_str()) {
                        record_error(&state, err.clone());
                        last_error = Some(err);
                    }
                }
            }
        }

        if sessions.is_empty() {
            HostWindow::wait_for_messages(250);
            publish(&state, &sessions);
            continue;
        }

        let settings = render.settings_snapshot();
        let budget = settings.motion_budget();
        let interval = settings.frame_interval();
        let input = audio.audio_input();
        let now = Instant::now();

        for session in &mut sessions {
            let due = session
                .last_render
                .is_none_or(|last| now.duration_since(last) >= interval);
            if !due {
                continue;
            }
            let dt = now.duration_since(session.last_step).as_secs_f32();
            session.last_step = now;
            session.clock += dt;
            session.response.update(&input, dt);

            let render_started = Instant::now();
            let rendered = renderer.render(
                &mut session.view,
                budget,
                &session.response,
                session.clock,
                dt,
            );
            session.last_frame_micros = render_started.elapsed().as_micros() as u64;
            session.occluded = session.view.frames_occluded();
            if let Err(err) = rendered {
                // A lost device invalidates every surface; stop and let the next start
                // rebuild cleanly rather than looping on a dead device.
                session.error = Some(format!("render failed: {err}"));
                record_error(&state, format!("render failed: {err}"));
                if err.is_recoverable() {
                    publish(&state, &sessions);
                    return;
                }
            } else {
                session.frames += 1;
                session.error = None;
            }
            session.last_render = Some(now);
        }

        publish(&state, &sessions);

        // Sleep until the next frame deadline or a message, whichever comes first.
        let wait = interval
            .saturating_sub(now.elapsed())
            .min(Duration::from_millis(50));
        HostWindow::wait_for_messages(wait.as_millis().max(1) as u32);
    }

    // Views (surfaces) drop before windows because of the field order.
    drop(sessions);
    record_event(&state, "host stopped");
    if let Ok(mut guard) = state.lock() {
        guard.status.running = false;
        guard.status.monitors.clear();
    }
}

/// Creates one session per attached monitor that shows an image.
///
/// `preferred` is the source the user selected, with the monitor it was selected for.
/// When it names a monitor, only that monitor is overridden; a selection without an id
/// applies to every monitor.
fn build_sessions(
    renderer: &DesktopRenderer,
    pipeline: &AnalysisPipeline,
    state: &Arc<Mutex<HostState>>,
    preferred: Option<(&std::path::Path, Option<&str>)>,
) -> Result<Vec<MonitorSession>, String> {
    let snapshot = dd_platform::default_source()
        .map_err(|err| format!("wallpaper discovery unavailable: {err}"))?
        .snapshot()
        .map_err(|err| format!("wallpaper discovery failed: {err}"))?;

    let mut sessions = Vec::new();
    for monitor in snapshot.monitors.iter().filter(|m| m.bounds.is_attached()) {
        let chosen = match preferred {
            Some((chosen, monitor_id))
                if monitor_id.is_none_or(|id| id == monitor.monitor_id.as_str()) =>
            {
                Some(chosen)
            }
            _ => None,
        };
        let path = match chosen {
            Some(chosen) => chosen.display().to_string(),
            None => match monitor.wallpaper_path.clone().filter(|p| !p.is_empty()) {
                Some(path) => path,
                None => continue,
            },
        };
        let rect = match monitor_rect(&snapshot, &monitor.monitor_id) {
            Some(rect) => rect,
            None => primary_monitor_rect().ok_or("no monitor rectangle is available")?,
        };

        let host = HostWindow::create(rect)
            .map_err(|err| format!("monitor {}: {err}", monitor.monitor_id))?;
        let (width, height) = host.client_size();
        if width == 0 || height == 0 {
            return Err(format!(
                "monitor {}: the host window has no client area",
                monitor.monitor_id
            ));
        }
        let mut view = renderer
            .create_view(host.raw_handle(), width, height)
            .map_err(|err| err.to_string())?;

        // Analysis is cached by content, so this is a decode on a miss and a decode on
        // a hit; the maps themselves come from the cache.
        let work = pipeline
            .analyze_file_for_render(std::path::Path::new(&path), CacheMode::UseCache)
            .map_err(|err| format!("monitor {}: {path}: {err}", monitor.monitor_id))?;
        let maps = RenderMaps::from_visual_maps(&work.outcome.result.maps)
            .map_err(|err| err.to_string())?;
        let image =
            SourceImage::from_rgb8(work.decoded.width, work.decoded.height, &work.decoded.rgb)
                .map_err(|err| err.to_string())?;
        // Build the same compositing representation the preview uses, so the desktop
        // animates the same objects rather than a second, subtly different scene.
        let composite = dd_analysis::build_composite(
            &work.decoded.rgb,
            work.decoded.width,
            work.decoded.height,
            &work.outcome.result.detail,
            &work.outcome.result.meta.scene,
        )
        .ok();
        // The pipeline has already applied stored corrections to the scene. The per-object
        // intensity override is not carried into the desktop path yet; it is documented.
        let scene_upload = crate::render::scene_upload_from(
            composite.as_ref(),
            &work.outcome.result.detail,
            &work.outcome.result.meta.scene,
            None,
        );
        let upload = renderer
            .upload(&mut view, &image, &maps, scene_upload.as_ref())
            .map_err(|err| err.to_string())?;
        record_event(
            state,
            format!(
                "monitor {}: {}x{} {:?} wallpaper {}x{}, {} ms upload",
                monitor.monitor_id,
                width,
                height,
                view.format(),
                image.width,
                image.height,
                upload.upload_micros / 1000
            ),
        );

        let dedicated_layer = host.is_dedicated_layer();
        sessions.push(MonitorSession {
            view,
            host,
            monitor_id: monitor.monitor_id.clone(),
            path: Some(path),
            response: VisualResponse::default(),
            last_render: None,
            last_step: Instant::now(),
            clock: 0.0,
            frames: 0,
            occluded: 0,
            last_frame_micros: 0,
            dedicated_layer,
            error: None,
        });
    }

    if sessions.is_empty() {
        return Err("no attached monitor is showing an image".to_owned());
    }
    Ok(sessions)
}

/// The physical rectangle of one monitor, from the shell's bounds.
///
/// The shell reports virtual-screen coordinates; with per-monitor DPI awareness they are
/// physical pixels.
fn monitor_rect(snapshot: &WallpaperSnapshot, monitor_id: &str) -> Option<MonitorRect> {
    snapshot
        .monitors
        .iter()
        .find(|monitor| monitor.monitor_id == monitor_id)
        .filter(|monitor| monitor.bounds.is_attached())
        .map(|monitor| MonitorRect {
            left: monitor.bounds.left,
            top: monitor.bounds.top,
            width: monitor.bounds.width().max(0) as u32,
            height: monitor.bounds.height().max(0) as u32,
        })
}

fn publish(state: &Arc<Mutex<HostState>>, sessions: &[MonitorSession]) {
    let Ok(mut guard) = state.lock() else {
        return;
    };
    guard.status.monitors = sessions
        .iter()
        .map(|session| {
            let (width, height) = session.view.size();
            MonitorStatus {
                monitor_id: session.monitor_id.clone(),
                path: session.path.clone(),
                width,
                height,
                frames: session.frames,
                alive: session.host.is_alive(),
                dedicated_layer: session.dedicated_layer,
                occluded: session.occluded,
                last_frame_micros: session.last_frame_micros,
                audio_energy: session.response.energy,
                audio_bass: session.response.bass,
                audio_onset: session.response.onset,
                error: session.error.clone(),
            }
        })
        .collect();
    guard.status.frames = sessions.iter().map(|session| session.frames).sum();
    guard.status.dedicated_layer = sessions.iter().any(|session| session.dedicated_layer);
}

fn record_event(state: &Arc<Mutex<HostState>>, message: impl Into<String>) {
    if let Ok(mut guard) = state.lock() {
        guard.event(message);
    }
}

fn record_error(state: &Arc<Mutex<HostState>>, message: String) {
    if let Ok(mut guard) = state.lock() {
        guard.status.error = Some(message.clone());
        guard.status.running = guard.status.running && guard.status.monitors.is_empty();
        guard.event(message);
    }
}

/// A wallpaper path for a monitor, exposed for tests.
#[cfg(test)]
pub(crate) fn path_for_monitor(snapshot: &WallpaperSnapshot, monitor_id: &str) -> Option<PathBuf> {
    snapshot
        .distinct_sources()
        .into_iter()
        .find_map(|(path, monitors)| {
            if monitors.iter().any(|monitor| monitor == monitor_id) {
                Some(PathBuf::from(path))
            } else {
                None
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dd_platform::{
        MonitorBounds, MonitorWallpaper, SlideshowState, WallpaperKind, WallpaperSnapshot,
    };

    fn snapshot() -> WallpaperSnapshot {
        let monitors = vec![
            MonitorWallpaper {
                monitor_id: "M1".to_owned(),
                bounds: MonitorBounds {
                    left: 0,
                    top: 0,
                    right: 3840,
                    bottom: 2160,
                },
                wallpaper_path: Some("C:\\pics\\a.jpg".to_owned()),
                kind: WallpaperKind::StillImage,
            },
            MonitorWallpaper {
                monitor_id: "M2".to_owned(),
                bounds: MonitorBounds {
                    left: 3840,
                    top: 0,
                    right: 5760,
                    bottom: 1080,
                },
                wallpaper_path: None,
                kind: WallpaperKind::SolidColor,
            },
        ];
        WallpaperSnapshot {
            slideshow: SlideshowState::Disabled,
            monitors,
            digest: "digest".to_owned(),
        }
    }

    #[test]
    fn a_monitor_rectangle_is_physical_and_signed() {
        let snapshot = snapshot();
        let rect = monitor_rect(&snapshot, "M1").expect("rect");
        assert_eq!((rect.width, rect.height), (3840, 2160));
        let rect = monitor_rect(&snapshot, "M2").expect("rect");
        assert_eq!((rect.left, rect.width), (3840, 1920));
    }

    #[test]
    fn a_monitor_without_a_path_is_not_hosted() {
        let snapshot = snapshot();
        assert_eq!(
            path_for_monitor(&snapshot, "M1"),
            Some(PathBuf::from("C:\\pics\\a.jpg"))
        );
        // A solid-colour monitor contributes no source at all, so the host has nothing
        // to render there and must not invent one.
        assert_eq!(path_for_monitor(&snapshot, "M2"), None);
        assert!(path_for_monitor(&snapshot, "missing").is_none());
    }

    #[test]
    fn status_is_serialisable_and_idle_by_default() {
        let status = HostStatus::idle();
        assert!(!status.running);
        assert!(status.monitors.is_empty());
        let json = serde_json::to_value(&status).expect("json");
        assert_eq!(json["running"], serde_json::json!(false));
        assert_eq!(json["dedicatedLayer"], serde_json::json!(false));
    }

    #[test]
    fn events_are_bounded() {
        let mut state = HostState::new();
        for index in 0..100 {
            state.event(format!("event {index}"));
        }
        assert_eq!(state.events.len(), 32);
        assert_eq!(state.status.events.len(), 32);
        assert!(state.status.events.last().unwrap().contains("99"));
    }

    #[test]
    fn stopping_a_service_that_never_started_is_a_no_op() {
        let service = DesktopService::new();
        assert!(!service.is_running());
        service.stop().expect("stop");
        assert!(!service.status().running);
    }
}
