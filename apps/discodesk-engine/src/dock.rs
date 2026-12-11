//! The engine's DiscoDock service.
//!
//! One owned thread: window creation, the wgpu surface, rendering and the message pump.
//! The IPC thread only reads a status snapshot and writes settings, so a slow or stuck
//! compositor cannot block a client and a client cannot stall the dock's frames.
//!
//! # Persistence
//!
//! Settings live in `%LOCALAPPDATA%\DiscoDesk\dock.json` (see [`dd_dock::DockStore`]).
//! They are loaded once when the engine starts and saved whenever a client changes them.
//! A corrupt file falls back to defaults and is reported in the event list rather than
//! stopping the engine.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dd_dock::layout::{DockLayout, MonitorArea};
use dd_dock::{DockSettings, DockStore};
use dd_platform::desktop_host::{
    enable_per_monitor_dpi, primary_monitor_rect, primary_monitor_work_area,
};
use dd_platform::dock_window::{DockRect, DockWindow};
use dd_renderer::{DockChrome, DockRenderer};

use crate::AudioService;

/// A dock thread that keeps failing is stopped instead of spinning on a dead device.
const MAX_RENDER_FAILURES: u32 = 8;

/// How often the monitor work area is re-read, so a taskbar or resolution change is
/// picked up without restarting the dock.
const MONITOR_SCAN_INTERVAL: Duration = Duration::from_secs(2);

/// The dock's refresh interval.
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

/// The dock as reported to clients.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DockStatus {
    /// Whether the dock thread is running.
    pub running: bool,
    /// Left edge in physical pixels.
    pub x: i32,
    /// Top edge in physical pixels.
    pub top: i32,
    /// Surface width.
    pub width: u32,
    /// Surface height.
    pub height: u32,
    /// Frames presented.
    pub frames: u64,
    /// Frame requests the swap chain refused because the dock was occluded.
    pub occluded: u64,
    /// Milliseconds since the dock started.
    pub uptime_ms: u64,
    /// Time spent in the last render and present, in microseconds.
    pub frame_micros: u64,
    /// The adapter in use, once a device exists.
    pub adapter: Option<dd_renderer::AdapterSummary>,
    /// The current settings.
    pub settings: DockSettings,
    /// Last error, if the dock could not start or died.
    pub error: Option<String>,
    /// Lifecycle events, newest last, bounded.
    pub events: Vec<String>,
}

impl DockStatus {
    fn idle(settings: DockSettings) -> Self {
        Self {
            running: false,
            x: 0,
            top: 0,
            width: 0,
            height: 0,
            frames: 0,
            occluded: 0,
            uptime_ms: 0,
            frame_micros: 0,
            adapter: None,
            settings,
            error: None,
            events: Vec::new(),
        }
    }
}

struct Shared {
    status: DockStatus,
    started: Option<Instant>,
    events: VecDeque<String>,
    store: Option<DockStore>,
}

impl Shared {
    fn event(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.events.push_back(message);
        while self.events.len() > 32 {
            self.events.pop_front();
        }
        self.status.events = self.events.iter().cloned().collect();
    }
}

/// The engine's dock.
pub struct DockService {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for DockService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = self.status();
        formatter
            .debug_struct("DockService")
            .field("running", &status.running)
            .field("edge", &status.settings.edge)
            .finish()
    }
}

impl DockService {
    /// Loads the saved settings and creates the service. Nothing runs until [`Self::start`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_store(DockStore::default_location())
    }

    /// Builds the service around an explicit store.
    ///
    /// `None` keeps every change in memory only: tests and diagnostics must not rewrite
    /// the user's saved dock.
    #[must_use]
    pub fn with_store(store: Option<DockStore>) -> Self {
        let mut events = VecDeque::new();
        let settings = match store.as_ref().map(DockStore::load) {
            Some(Ok(Some(settings))) => settings,
            Some(Ok(None)) => DockSettings::default(),
            Some(Err(err)) => {
                events.push_back(format!("saved dock settings were ignored: {err}"));
                DockSettings::default()
            }
            None => DockSettings::default(),
        };
        let mut status = DockStatus::idle(settings);
        status.events = events.iter().cloned().collect();
        Self {
            shared: Arc::new(Mutex::new(Shared {
                status,
                started: None,
                events,
                store,
            })),
            stop: Arc::new(AtomicBool::new(false)),
            thread: Mutex::new(None),
        }
    }

    /// The current settings.
    #[must_use]
    pub fn settings(&self) -> DockSettings {
        self.shared
            .lock()
            .map(|shared| shared.status.settings.clone())
            .unwrap_or_default()
    }

    /// Replaces the settings, persists them, and lets a running dock apply them.
    ///
    /// # Errors
    ///
    /// Returns a message when the settings are not finite or cannot be saved. A save
    /// failure still applies the change for this session; the message says it was not
    /// persisted.
    pub fn set_settings(&self, settings: DockSettings) -> Result<(), String> {
        let settings = settings.sanitised()?;
        let (save_result, path) = {
            let Ok(mut shared) = self.shared.lock() else {
                return Err("the dock state lock was poisoned".to_owned());
            };
            let path = shared
                .store
                .as_ref()
                .map(|store| store.path().to_path_buf());
            let result = shared.store.as_ref().map(|store| store.save(&settings));
            shared.status.settings = settings;
            shared.event("settings updated");
            (result, path)
        };
        match save_result {
            Some(Err(err)) => Err(format!(
                "the dock settings were applied but not saved{}: {err}",
                path.map(|path| format!(" to {}", path.display()))
                    .unwrap_or_default()
            )),
            _ => Ok(()),
        }
    }

    /// Starts the dock on a dedicated thread.
    ///
    /// # Errors
    ///
    /// Returns a message when the dock is already running or the thread cannot spawn.
    pub fn start(&self, audio: Arc<AudioService>) -> Result<(), String> {
        let mut slot = self
            .thread
            .lock()
            .map_err(|_| "the dock thread lock was poisoned".to_owned())?;
        if slot.as_ref().is_some_and(|handle| !handle.is_finished()) {
            return Err("the dock is already running".to_owned());
        }
        self.stop.store(false, Ordering::SeqCst);
        if let Ok(mut shared) = self.shared.lock() {
            shared.status = DockStatus::idle(shared.status.settings.clone());
            shared.started = Some(Instant::now());
            shared.status.running = true;
            shared.event("dock starting");
        }
        let stop = Arc::clone(&self.stop);
        let shared = Arc::clone(&self.shared);
        let handle = std::thread::Builder::new()
            .name("dd-dock".to_owned())
            .spawn(move || dock_thread(stop, shared, audio))
            .map_err(|err| format!("could not start the dock thread: {err}"))?;
        *slot = Some(handle);
        Ok(())
    }

    /// Stops the dock and waits for its thread.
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
                .map_err(|_| "the dock thread panicked".to_owned())?;
        }
        if let Ok(mut shared) = self.shared.lock() {
            shared.status.running = false;
            shared.status.frames = 0;
            shared.status.width = 0;
            shared.status.height = 0;
            // A stopped dock has no uptime; leaving the start instant behind would make the
            // status report a clock that keeps running.
            shared.started = None;
            shared.event("dock stopped");
        }
        Ok(())
    }

    /// The current status snapshot.
    #[must_use]
    pub fn status(&self) -> DockStatus {
        let Ok(shared) = self.shared.lock() else {
            return DockStatus::idle(DockSettings::default());
        };
        let mut status = shared.status.clone();
        if let Some(started) = shared.started {
            status.uptime_ms = started.elapsed().as_millis() as u64;
        }
        status
    }
}

impl Default for DockService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DockService {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn dock_thread(stop: Arc<AtomicBool>, shared: Arc<Mutex<Shared>>, audio: Arc<AudioService>) {
    if !enable_per_monitor_dpi() {
        record_event(&shared, "warning: the process is not per-monitor DPI aware");
    }

    let mut window: Option<DockWindow> = None;
    let mut renderer: Option<DockRenderer> = None;
    let mut area: Option<MonitorArea> = None;
    let mut last_scan = Instant::now() - MONITOR_SCAN_INTERVAL;
    let mut last_frame = Instant::now();
    let mut clock = 0.0_f32;
    let mut failures = 0_u32;

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        DockWindow::pump_messages();

        let settings = shared
            .lock()
            .map(|shared| shared.status.settings.clone())
            .unwrap_or_default();

        if last_scan.elapsed() >= MONITOR_SCAN_INTERVAL || area.is_none() {
            last_scan = Instant::now();
            area = monitor_area();
        }
        let Some(area) = area else {
            record_error(&shared, "no monitor is available for the dock".to_owned());
            DockWindow::wait_for_messages(250);
            continue;
        };

        let layout = DockLayout::compute(area, &settings);
        let rect = DockRect {
            x: layout.x,
            y: layout.y,
            width: layout.width,
            height: layout.height,
        };
        let radius = settings.pixel_radius();

        let alive = window.as_ref().is_some_and(DockWindow::is_alive);
        if !alive {
            drop(renderer.take());
            drop(window.take());
            match DockWindow::create(rect, radius) {
                Ok(created) => {
                    record_event(&shared, format!("dock window created at {rect:?}"));
                    window = Some(created);
                }
                Err(err) => {
                    record_error(&shared, err);
                    DockWindow::wait_for_messages(500);
                    continue;
                }
            }
        } else if window.as_ref().is_some_and(|window| window.rect() != rect)
            && let Some(window) = window.as_mut()
            && let Err(err) = window.set_rect(rect, radius)
        {
            record_error(&shared, err);
        }

        if renderer.is_none() {
            let Some(window_ref) = window.as_ref() else {
                DockWindow::wait_for_messages(250);
                continue;
            };
            let (width, height) = window_ref.client_size();
            match DockRenderer::new(window_ref.raw_handle(), width, height) {
                Ok(created) => {
                    if let Ok(mut shared) = shared.lock() {
                        shared.status.adapter = Some(created.adapter().clone());
                    }
                    renderer = Some(created);
                    failures = 0;
                }
                Err(err) => {
                    record_error(&shared, format!("dock renderer unavailable: {err}"));
                    DockWindow::wait_for_messages(500);
                    continue;
                }
            }
        }

        // Keep the surface matched to the window; a DPI change can alter the client size
        // without the layout changing.
        if let (Some(window_ref), Some(active)) = (window.as_ref(), renderer.as_mut()) {
            let (width, height) = window_ref.client_size();
            if (width, height) != active.size()
                && let Err(err) = active.resize(width, height)
            {
                record_error(&shared, err.to_string());
            }
        }

        let input = audio.visualizer_input();
        let now = Instant::now();
        let dt = now.duration_since(last_frame).as_secs_f32();
        last_frame = now;
        clock += dt;

        let chrome = DockChrome {
            accent: settings.accent,
            opacity: settings.opacity,
            corner_radius: radius as f32,
            border: 1.0,
        };
        let mut rebuild = false;
        let mut stop_for_failures = false;
        if let Some(active) = renderer.as_mut() {
            let started = Instant::now();
            match active.render(
                chrome,
                settings.show_visualizer,
                &settings.visualizer,
                &input,
                clock,
                dt,
            ) {
                Ok(()) => {
                    failures = 0;
                    if let Ok(mut shared) = shared.lock() {
                        shared.status.frames = active.frames_presented();
                        shared.status.occluded = active.frames_occluded();
                        shared.status.frame_micros = started.elapsed().as_micros() as u64;
                        shared.status.width = active.size().0;
                        shared.status.height = active.size().1;
                        shared.status.x = rect.x;
                        shared.status.top = rect.y;
                        shared.status.error = None;
                    }
                }
                Err(err) => {
                    failures += 1;
                    record_error(&shared, format!("dock render failed: {err}"));
                    // A lost device is rebuilt; repeated failures stop the thread instead
                    // of spinning on a dead adapter.
                    if err.is_recoverable() || failures >= MAX_RENDER_FAILURES {
                        rebuild = true;
                        stop_for_failures = failures >= MAX_RENDER_FAILURES;
                    }
                }
            }
        }
        if rebuild {
            renderer = None;
            if stop_for_failures {
                break;
            }
        }

        let wait = FRAME_INTERVAL
            .saturating_sub(now.elapsed())
            .min(Duration::from_millis(50));
        DockWindow::wait_for_messages(wait.as_millis().max(1) as u32);
    }

    drop(renderer);
    drop(window);
    if let Ok(mut shared) = shared.lock() {
        shared.status.running = false;
        shared.status.width = 0;
        shared.status.height = 0;
        shared.event("dock stopped");
    }
}

fn monitor_area() -> Option<MonitorArea> {
    // The dock anchors to the work area, so it sits above the taskbar. Falling back to
    // the full monitor is better than not showing a dock at all.
    let rect = primary_monitor_work_area().or_else(primary_monitor_rect)?;
    Some(MonitorArea {
        left: rect.left,
        top: rect.top,
        width: rect.width,
        height: rect.height,
    })
}

fn record_event(state: &Arc<Mutex<Shared>>, message: impl Into<String>) {
    if let Ok(mut shared) = state.lock() {
        shared.event(message);
    }
}

fn record_error(state: &Arc<Mutex<Shared>>, message: String) {
    if let Ok(mut shared) = state.lock() {
        shared.status.error = Some(message.clone());
        // A failing frame repeats the same message; only the transition is news.
        if shared.events.back() != Some(&message) {
            shared.event(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dd_dock::DockEdge;

    #[test]
    fn an_idle_service_reports_the_saved_or_default_settings() {
        let service = DockService::with_store(None);
        let status = service.status();
        assert!(!status.running);
        assert_eq!(status.frames, 0);
        assert!(matches!(
            status.settings.edge,
            DockEdge::Bottom | DockEdge::Top | DockEdge::Left | DockEdge::Right
        ));
    }

    #[test]
    fn settings_are_validated_before_they_are_stored() {
        let service = DockService::with_store(None);
        let bad = DockSettings {
            opacity: f32::NAN,
            ..DockSettings::default()
        };
        assert!(service.set_settings(bad).is_err());
        let good = DockSettings {
            edge: DockEdge::Top,
            ..DockSettings::default()
        };
        service.set_settings(good.clone()).expect("valid settings");
        assert_eq!(service.settings().edge, DockEdge::Top);
    }

    #[test]
    fn stopping_a_service_that_never_started_is_a_no_op() {
        let service = DockService::with_store(None);
        service.stop().expect("stop");
        assert!(!service.status().running);
    }

    #[test]
    fn every_edge_survives_a_settings_round_trip() {
        let service = DockService::with_store(None);
        for edge in DockEdge::ALL {
            let settings = DockSettings {
                edge,
                ..DockSettings::default()
            };
            service.set_settings(settings).expect("valid");
            assert_eq!(service.settings().edge, edge);
        }
    }
}
