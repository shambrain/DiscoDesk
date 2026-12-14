//! The DiscoDesk background engine.
//!
//! # What this process does
//!
//! 1. Initialises diagnostics (console only unless file logging is requested).
//! 2. Creates a current-user-only local IPC endpoint and announces it.
//! 3. Owns WASAPI system loopback capture and the deterministic DSP (Gate 1).
//! 4. Owns wallpaper discovery, local analysis, the analysis cache and the wgpu
//!    renderer (Gate 2), and serves preview frames as encoded images.
//! 5. Serves the versioned command protocol until `ShutdownEngine` arrives.
//!
//! It owns the desktop wallpaper host as well (Gate 3): `StartDesktopHost` places a
//! child window in the shell's wallpaper layer and presents the same pipeline there.
//! `GetPlatformCapabilities` reports `wallpaperHosting: true` on Windows.
//!
//! # Shutdown
//!
//! The documented graceful path is the `ShutdownEngine` command, which is what
//! Studio uses. The engine then stops its listener, releases the endpoint and
//! exits `0`.
//!
//! Ctrl-C is **not** intercepted at Gate 0: there is no console control
//! handler yet, so Ctrl-C terminates the process. The named pipe is released
//! by the OS when the process exits, so this does not leak the endpoint. This
//! limitation is recorded in `docs/IMPLEMENTATION_STATE.md` rather than being
//! papered over with an untested handler.
//!
//! # Security
//!
//! The endpoint is local-only. On Windows the pipe carries an explicit SDDL
//! descriptor granting only the owning user and `LOCAL SYSTEM`; remote clients
//! are rejected. See `dd_ipc::transport::windows`.

#![forbid(unsafe_code)]

mod corrections;
mod desktop;
mod dock;
mod render;

use std::process::ExitCode;

use std::sync::{Arc, Mutex};

use clap::Parser;
use dd_analysis::CacheMode;
use dd_audio::{AudioRuntime, AudioRuntimeConfig, CaptureState};
use dd_core::{Engine, EngineState};
use dd_diagnostics::LogOptions;
use dd_ipc::IpcError;
use dd_ipc::frame::Frame;
use dd_ipc::protocol::{
    Command, ErrorPayload, GetPreviewFramePayload, GetVisualizerFramePayload, PROTOCOL_VERSION,
    RequestEnvelope, ResponseEnvelope, SelectWallpaperPayload, SetDockSettingsPayload,
    SetRenderSettingsPayload,
};
use dd_ipc::transport::{Listener, Transport};
use dd_renderer::{AudioInput, RenderSettings, VisualizerInput, VisualizerSettings};
use desktop::DesktopService;
use dock::DockService;
use render::RenderService;
use serde_json::json;

#[derive(Debug, Parser)]
#[command(
    name = "discodesk-engine",
    version,
    about = "DiscoDesk background engine (Gate 0: IPC and lifecycle only)",
    disable_help_subcommand = true
)]
struct Cli {
    /// Diagnostics filter, for example `info` or `discodesk_engine=debug,info`.
    #[arg(long, value_name = "FILTER", default_value = "info")]
    log_level: String,

    /// Write a rotating local log file into this directory (opt-in).
    ///
    /// Without this flag no file is written at all.
    #[arg(long, value_name = "DIR")]
    log_dir: Option<std::path::PathBuf>,

    /// Print the endpoint path and exit. Does not start the engine.
    #[arg(long)]
    print_endpoint: bool,

    /// Override the endpoint path or pipe name.
    ///
    /// Supplying this bypasses the per-user default. The endpoint still
    /// carries the current-user security descriptor.
    #[arg(long, value_name = "PATH")]
    endpoint: Option<String>,
}

/// Owns the audio capture runtime and translates it into protocol payloads.
///
/// The engine binary is the composition root: `dd-core` owns engine state and
/// `dd-audio` owns capture. This type is the only place the two meet, so neither
/// crate has to know about the other.
pub(crate) struct AudioService {
    runtime: Mutex<Option<AudioRuntime>>,
}

impl AudioService {
    fn new() -> Self {
        Self {
            runtime: Mutex::new(None),
        }
    }

    /// Starts capture if it is not already running. Idempotent.
    fn start(&self, engine: &Engine) -> Result<(), String> {
        let mut guard = self
            .runtime
            .lock()
            .map_err(|_| "the audio runtime lock was poisoned".to_owned())?;
        if guard.is_none() {
            *guard = Some(AudioRuntime::start(AudioRuntimeConfig::default()));
            engine
                .begin_listening()
                .map_err(|err| format!("engine state: {err}"))?;
        }
        Ok(())
    }

    /// Stops capture if it is running. Idempotent.
    fn stop(&self, engine: &Engine) {
        let taken = self.runtime.lock().ok().and_then(|mut guard| guard.take());
        if let Some(runtime) = taken {
            runtime.stop();
        }
        // The engine keeps running; only audio ownership ends.
        let _ = engine.end_listening();
    }

    /// Builds the telemetry payload for `GetAudioTelemetry`.
    fn telemetry_json(&self, engine: &Engine) -> serde_json::Value {
        let guard = self.runtime.lock().ok();
        let telemetry = guard
            .as_ref()
            .and_then(|option| option.as_ref())
            .map(|runtime| runtime.telemetry());

        // Promote to AudioActive only once frames actually flow, and return to
        // Listening when they stop. No state is invented that the capture layer
        // did not report.
        if let Some(telemetry) = &telemetry {
            let flowing = telemetry.dsp_frames > 0
                && matches!(
                    telemetry.state,
                    CaptureState::Streaming | CaptureState::Silent
                );
            let state = engine.state();
            if flowing && matches!(state, EngineState::Listening) {
                let _ = engine.mark_audio_active();
            } else if !flowing && matches!(state, EngineState::AudioActive) {
                let _ = engine.end_listening();
            }
        }

        let audio = telemetry
            .as_ref()
            .map(|value| serde_json::to_value(value).unwrap_or(serde_json::Value::Null))
            .unwrap_or_else(|| {
                serde_json::json!({
                    "state": "Stopped",
                    "note": "audio capture is not running; send StartAudio",
                })
            });

        serde_json::json!({
            "engineState": engine.state().name(),
            "audio": audio,
        })
    }

    /// The latest audio snapshot in the renderer's units.
    ///
    /// Frames younger than the staleness window are used as they are; a stopped
    /// capture or a removed device yields a silent snapshot with an age that the
    /// response treats as stale, so the image decays instead of freezing.
    pub(crate) fn audio_input(&self) -> AudioInput {
        let Ok(guard) = self.runtime.lock() else {
            return AudioInput::silent();
        };
        let Some(runtime) = guard.as_ref() else {
            return AudioInput::silent();
        };
        let telemetry = runtime.telemetry();
        let Some(frame) = telemetry.frame else {
            return AudioInput {
                age_ms: u32::MAX,
                ..AudioInput::silent()
            };
        };
        AudioInput {
            bands: frame.bands,
            band_envelopes: frame.band_envelopes,
            level_rms: frame.level_rms,
            level_peak: frame.level_peak,
            smoothed_level: frame.smoothed_level,
            spectral_flux: frame.spectral_flux,
            onset: frame.onset,
            onset_strength: frame.onset_strength,
            is_silent: frame.is_silent,
            age_ms: telemetry.frame_age_ms.unwrap_or(0).min(u64::from(u32::MAX)) as u32,
        }
    }

    /// The latest audio frame in the visualizer's units.
    ///
    /// The DSP analyses the mono system mix, so `channels` is 1: the stereo styles draw
    /// a single trace rather than inventing a second channel. A missing or stopped
    /// capture yields a silent frame.
    pub(crate) fn visualizer_input(&self) -> VisualizerInput {
        let Ok(guard) = self.runtime.lock() else {
            return VisualizerInput::silent();
        };
        let Some(runtime) = guard.as_ref() else {
            return VisualizerInput::silent();
        };
        let telemetry = runtime.telemetry();
        let Some(frame) = telemetry.frame else {
            return VisualizerInput::silent();
        };

        let mut input = VisualizerInput::silent();
        let bins = frame.spectrum_len().min(input.spectrum.len());
        input.spectrum[..bins].copy_from_slice(&frame.spectrum.values()[..bins]);
        input.spectrum_bins = bins as u16;
        input.waveform = frame.waveform;
        input.bands = frame.bands;
        input.level_rms = frame.level_rms;
        input.level_peak = frame.level_peak;
        input.onset = frame.onset_strength;
        input.channels = 1;
        input.silent = frame.is_silent;
        input
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(&cli) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("discodesk-engine: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<ExitCode, String> {
    let endpoint = cli.endpoint.clone().unwrap_or_else(default_endpoint);

    if cli.print_endpoint {
        println!("{endpoint}");
        return Ok(ExitCode::SUCCESS);
    }

    let options = LogOptions {
        filter: cli.log_level.clone(),
        file_logging_enabled: cli.log_dir.is_some(),
        log_directory: cli.log_dir.clone(),
        ..LogOptions::default()
    };
    // The guard must outlive the serve loop; dropping it flushes the writer.
    let _diagnostics = dd_diagnostics::init(&options).map_err(|err| err.to_string())?;

    let engine = Engine::new();
    let audio = Arc::new(AudioService::new());
    engine.start().map_err(|err| err.to_string())?;

    // Gate 2: the engine owns the wallpaper pipeline. A failure here must not stop
    // audio capture, so the engine keeps serving and every render command reports
    // the reason.
    let render = match RenderService::new(RenderSettings::default()) {
        Ok(service) => Some(Arc::new(service)),
        Err(err) => {
            eprintln!("wallpaper pipeline unavailable: {err}");
            None
        }
    };

    // Warm the installed models on a background thread: the first wallpaper analysis should
    // not pay the cold encoder cost, and startup must not wait for the warm-up.
    if let Some(service) = &render {
        let warm = Arc::clone(service);
        let _ = std::thread::Builder::new()
            .name("dd-model-warmup".to_owned())
            .spawn(move || warm.warm_models());
    }

    // Gate 3: desktop hosting is opt-in. Nothing is placed behind the icons until a
    // client asks, so starting the engine never changes the desktop by itself.
    let desktop = Arc::new(DesktopService::new());

    // Phase 5: the dock is a separate opt-in window. It loads the saved settings here so
    // the first status already reports what the user chose last time.
    let dock = Arc::new(DockService::new());

    let mut listener = dd_ipc::listener(&endpoint).map_err(|err| match err {
        IpcError::EndpointUnavailable(detail) => {
            format!("could not create the IPC endpoint at {endpoint}: {detail}")
        }
        other => format!("could not create the IPC endpoint at {endpoint}: {other}"),
    })?;

    // This line is the readiness signal a supervisor or a test waits for.
    println!("engine ready, endpoint: {endpoint}");
    println!(
        "protocol version {PROTOCOL_VERSION}; state {}",
        engine.state().name()
    );

    tracing::info!(
        target: "discodesk_engine",
        endpoint = %endpoint,
        protocol_version = PROTOCOL_VERSION,
        "engine listening"
    );

    // Gate 1: the engine owns audio capture for as long as it runs. Studio may
    // stop and restart it over IPC, but closing Studio never does.
    let audio_start = audio.start(&engine);
    if let Err(err) = &audio_start {
        tracing::warn!(target: "discodesk_engine", error = %err, "audio capture did not start");
        eprintln!("audio capture unavailable: {err}");
    }

    // Phase 5: a dock the user asked to keep is started with the engine. Defaults are
    // off, so a fresh install never puts a window on the desktop unasked.
    if dock.settings().enabled_on_start
        && let Err(err) = dock.start(Arc::clone(&audio))
    {
        tracing::warn!(target: "discodesk_engine", error = %err, "dock did not start");
    }

    // Gate 2: load whatever Windows is actually showing, so the first preview is
    // already correct without the user choosing anything. Discovery is read-only
    // and never changes the desktop.
    if let Some(render) = render.as_ref() {
        match render.refresh_wallpapers() {
            Ok(snapshot) => {
                let sources = snapshot.distinct_sources();
                if let Some((path, monitors)) = sources.first() {
                    match render.start_analysis(
                        std::path::PathBuf::from(path),
                        monitors.first().cloned(),
                        CacheMode::UseCache,
                    ) {
                        Ok(()) => {
                            tracing::info!(
                                target: "discodesk_engine",
                                sources = sources.len(),
                                monitors = monitors.len(),
                                "wallpaper analysis started"
                            );
                            println!("wallpaper: analysing the current desktop wallpaper");
                        }
                        Err(err) => eprintln!("wallpaper analysis did not start: {err}"),
                    }
                } else {
                    println!("wallpaper: the desktop is not showing an image");
                }
            }
            Err(err) => eprintln!("wallpaper discovery unavailable: {err}"),
        }
    }

    let outcome = serve(
        &engine,
        &audio,
        render.as_ref(),
        &desktop,
        &dock,
        listener.as_mut(),
    );

    // Always attempt a clean stop, even if serving failed. The dock and the desktop are
    // restored first so the user's screen comes back before audio stops.
    if let Err(err) = dock.stop() {
        tracing::warn!(target: "discodesk_engine", error = %err, "dock did not stop cleanly");
    }
    if let Err(err) = desktop.stop() {
        tracing::warn!(target: "discodesk_engine", error = %err, "desktop host did not stop cleanly");
    }
    audio.stop(&engine);
    if let Some(render) = render.as_ref() {
        render.shutdown();
    }
    if let Err(err) = engine.stop() {
        tracing::warn!(target: "discodesk_engine", error = %err, "engine stop failed");
    }
    drop(listener);

    match outcome {
        Ok(()) => {
            tracing::info!(target: "discodesk_engine", "engine shut down");
            println!("engine stopped");
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => Err(format!("serving failed: {err}")),
    }
}

/// The default endpoint for the current user.
///
/// Delegated to `dd_ipc` so the Studio computes exactly the same name. Two
/// independent derivations would let the two processes open different pipes
/// while both appearing correct.
fn default_endpoint() -> String {
    dd_ipc::default_endpoint_path()
}

/// The engine services a command may touch.
///
/// Grouped so the dispatcher stays inside the argument limit and so a future service
/// cannot be added to one call site and forgotten at another.
struct Services<'a> {
    engine: &'a Engine,
    audio: &'a Arc<AudioService>,
    render: Option<&'a Arc<RenderService>>,
    desktop: &'a Arc<DesktopService>,
    dock: &'a Arc<DockService>,
}

/// Accepts and serves connections until a client requests shutdown.
fn serve(
    engine: &Engine,
    audio: &Arc<AudioService>,
    render: Option<&Arc<RenderService>>,
    desktop: &Arc<DesktopService>,
    dock: &Arc<DockService>,
    listener: &mut dyn Listener,
) -> Result<(), IpcError> {
    let services = Services {
        engine,
        audio,
        render,
        desktop,
        dock,
    };
    loop {
        let mut transport = match listener.accept() {
            Ok(transport) => transport,
            Err(err) => {
                // A failed accept is recoverable: log it and keep serving so a
                // single bad client cannot take the engine down.
                tracing::warn!(target: "discodesk_engine", error = %err, "accept failed");
                continue;
            }
        };

        match serve_connection(&services, transport.as_mut()) {
            Ok(ConnectionOutcome::Shutdown) => return Ok(()),
            Ok(ConnectionOutcome::Closed) => {}
            Err(err) => {
                // Same reasoning as above: a protocol error on one connection
                // must not stop the engine.
                tracing::warn!(target: "discodesk_engine", error = %err, "connection ended");
            }
        }
    }
}

/// What a finished connection asked the engine to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnectionOutcome {
    /// Keep serving other clients.
    Closed,
    /// The client asked the engine to shut down.
    Shutdown,
}

/// Serves one connection.
fn serve_connection(
    services: &Services<'_>,
    transport: &mut dyn Transport,
) -> Result<ConnectionOutcome, IpcError> {
    loop {
        let frame = match transport.recv_frame() {
            Ok(frame) => frame,
            Err(IpcError::PeerClosed) => return Ok(ConnectionOutcome::Closed),
            Err(err @ IpcError::ProtocolVersionMismatch { .. }) => {
                // The frame carried a version this build does not speak. We
                // cannot correlate a reply because the request was never
                // decoded, so close and let the client report the mismatch.
                // An envelope-level version mismatch *is* answered below.
                tracing::warn!(
                    target: "discodesk_engine.ipc",
                    error = %err,
                    "closing connection: frame protocol version mismatch"
                );
                return Ok(ConnectionOutcome::Closed);
            }
            Err(err) => return Err(err),
        };

        let request: RequestEnvelope = match serde_json::from_slice(&frame.payload) {
            Ok(request) => request,
            Err(err) => {
                // We cannot recover a request id from malformed JSON.
                let payload = ErrorPayload::new(
                    dd_ipc::ErrorCode::MalformedPayload,
                    format!("request envelope was not valid JSON: {err}"),
                );
                send_response(transport, &ResponseEnvelope::err(0, &payload))?;
                return Ok(ConnectionOutcome::Closed);
            }
        };

        let request_id = request.request_id;

        // `validate` performs the protocol-version check and the per-command
        // payload validation. Both are answerable and correlate to the client's
        // request id.
        let command = match request.validate() {
            Ok(command) => command,
            Err(err) => {
                send_response(transport, &ResponseEnvelope::from_error(request_id, &err))?;
                // A version mismatch is unrecoverable: the rest of this
                // connection may use a different wire contract, so close.
                // Every other validation failure (unknown command, bad
                // argument, malformed payload) leaves the connection usable,
                // which is what docs/IPC_PROTOCOL.md documents.
                if matches!(err, IpcError::ProtocolVersionMismatch { .. }) {
                    return Ok(ConnectionOutcome::Closed);
                }
                continue;
            }
        };

        tracing::debug!(
            target: "discodesk_engine.ipc",
            command = command.name(),
            request_id,
            "handling command"
        );

        let (response, shutdown) = handle(services, command, request.payload.as_ref(), request_id);
        send_response(transport, &response)?;

        if shutdown {
            return Ok(ConnectionOutcome::Shutdown);
        }
    }
}

/// Encodes and sends a response frame.
fn send_response(
    transport: &mut dyn Transport,
    response: &ResponseEnvelope,
) -> Result<(), IpcError> {
    let bytes = serde_json::to_vec(response)
        .map_err(|err| IpcError::MalformedPayload(format!("could not encode response: {err}")))?;
    let frame = Frame {
        version: PROTOCOL_VERSION,
        payload: bytes,
    };
    transport.send_frame(&frame)
}

/// Answers one command.
///
/// Returns the response and whether the engine should shut down afterwards.
fn handle(
    services: &Services<'_>,
    command: Command,
    payload: Option<&serde_json::Value>,
    request_id: u64,
) -> (ResponseEnvelope, bool) {
    let Services {
        engine,
        audio,
        render,
        desktop,
        dock,
    } = *services;
    match command {
        Command::GetEngineStatus => {
            let status = engine.status();
            let body = json!({
                "state": status.state.name(),
                "engineVersion": status.engine_version(),
                "protocolVersion": PROTOCOL_VERSION,
                "uptimeMs": status.uptime_ms,
                "surfaceCount": status.surface_count,
                "isRunning": status.state.is_running(),
                "paused": status.state.is_paused(),
            });
            (ResponseEnvelope::ok(request_id, Some(body)), false)
        }

        Command::GetPlatformCapabilities => {
            // Capabilities are reported from real interfaces, not guesses. Audio
            // capture works, so it is supported; per-application capture needs
            // Windows build 20348+ and is probed in Gate 6; desktop wallpaper hosting
            // ships on Windows, and other platforms report it unsupported rather than
            // "unknown".
            let hosting = dd_platform::host::capabilities();
            let body = json!({
                "probed": true,
                "os": std::env::consts::OS,
                "note": "wallpaper hosting is implemented at Gate 3 (desktop host)",
                "wallpaperHosting": hosting.wallpaper_hosting,
                "systemAudioCapture": cfg!(windows),
                "perAppAudioCapture": "unknown",
                "wallpaperChangeDetection": cfg!(windows),
                "hosting": hosting,
            });
            (ResponseEnvelope::ok(request_id, Some(body)), false)
        }

        Command::GetDiagnosticsSnapshot => {
            // No event ring buffer is wired yet. Returning an empty list plus an
            // explicit explanation is honest; inventing events would not be.
            let body = json!({
                "events": [],
                "note": "diagnostic event buffering is not wired; \
                         use --log-dir to opt into a rotating file log",
            });
            (ResponseEnvelope::ok(request_id, Some(body)), false)
        }

        Command::GetAudioTelemetry => {
            let body = audio.telemetry_json(engine);
            (ResponseEnvelope::ok(request_id, Some(body)), false)
        }

        Command::StartAudio => match audio.start(engine) {
            Ok(()) => {
                let body = audio.telemetry_json(engine);
                (ResponseEnvelope::ok(request_id, Some(body)), false)
            }
            Err(err) => {
                let payload = ErrorPayload::new(dd_ipc::ErrorCode::Internal, err);
                (ResponseEnvelope::err(request_id, &payload), false)
            }
        },

        Command::StopAudio => {
            audio.stop(engine);
            let body = serde_json::json!({
                "engineState": engine.state().name(),
                "audio": { "state": "Stopped" },
            });
            (ResponseEnvelope::ok(request_id, Some(body)), false)
        }

        Command::GetWallpapers => with_render(render, request_id, |service| {
            let snapshot = service.refresh_wallpapers()?;
            let selected = service.selected()?;
            let monitors: Vec<serde_json::Value> = snapshot
                .monitors
                .iter()
                .map(|monitor| {
                    serde_json::json!({
                        "monitorId": monitor.monitor_id,
                        "width": monitor.bounds.width(),
                        "height": monitor.bounds.height(),
                        "left": monitor.bounds.left,
                        "top": monitor.bounds.top,
                        "attached": monitor.bounds.is_attached(),
                        "kind": monitor.kind,
                        "path": monitor.wallpaper_path,
                    })
                })
                .collect();
            let sources: Vec<serde_json::Value> = snapshot
                .distinct_sources()
                .into_iter()
                .map(|(path, monitors)| serde_json::json!({ "path": path, "monitors": monitors }))
                .collect();
            Ok(serde_json::json!({
                "backend": "windows-idesktopwallpaper",
                "slideshow": snapshot.slideshow,
                "digest": snapshot.digest,
                "monitors": monitors,
                "sources": sources,
                "imageLess": snapshot.is_image_less(),
                "selected": selected.map(|(path, monitor)| {
                    serde_json::json!({ "path": path, "monitorId": monitor })
                }),
                "hosting": dd_platform::host::capabilities(),
            }))
        }),

        Command::SelectWallpaper => {
            let parsed = payload
                .cloned()
                .and_then(|value| serde_json::from_value::<SelectWallpaperPayload>(value).ok());
            match parsed {
                Some(selection) => with_render(render, request_id, |service| {
                    service.start_analysis(
                        std::path::PathBuf::from(&selection.source),
                        selection.monitor_id,
                        CacheMode::UseCache,
                    )?;
                    service.analysis_json()
                }),
                None => {
                    invalid_argument(request_id, "SelectWallpaper requires a validated payload")
                }
            }
        }

        Command::AnalyzeWallpaper => with_render(render, request_id, |service| {
            service.recompute_current()?;
            service.analysis_json()
        }),

        Command::GetAnalysis => with_render(render, request_id, |service| service.analysis_json()),

        Command::SetRenderSettings => {
            let parsed = payload
                .cloned()
                .and_then(|value| serde_json::from_value::<SetRenderSettingsPayload>(value).ok());
            match parsed {
                Some(settings) => with_render(render, request_id, |service| {
                    service.apply_settings(&settings)?;
                    service.telemetry_json()
                }),
                None => {
                    invalid_argument(request_id, "SetRenderSettings requires a validated payload")
                }
            }
        }

        Command::GetRenderTelemetry => {
            with_render(render, request_id, |service| service.telemetry_json())
        }

        Command::GetModelStatus => {
            with_render(render, request_id, |service| service.model_status_json())
        }

        Command::GetPreviewFrame => {
            let quality = payload
                .cloned()
                .and_then(|value| serde_json::from_value::<GetPreviewFramePayload>(value).ok())
                .and_then(|request| request.quality);
            with_render(render, request_id, |service| {
                let frame = service.preview(quality, audio.audio_input())?;
                Ok(serde_json::json!({
                    "image": format!(
                        "data:image/jpeg;base64,{}",
                        dd_ipc::base64::encode(&frame.jpeg)
                    ),
                    "width": frame.width,
                    "height": frame.height,
                    "jpegBytes": frame.jpeg.len(),
                    "jpegQuality": frame.jpeg_quality,
                    "frameIndex": frame.frame_index,
                    "reused": frame.reused,
                    "ageMs": frame.age_ms,
                }))
            })
        }

        Command::SetSceneCorrections => {
            let parsed = payload.cloned().and_then(|value| {
                serde_json::from_value::<dd_ipc::SetSceneCorrectionsPayload>(value).ok()
            });
            match parsed {
                Some(parsed) => match parsed.validate() {
                    Ok(()) => with_render(render, request_id, |service| {
                        let corrections = render::corrections_from(&parsed);
                        service.set_corrections(&corrections)?;
                        service.analysis_json()
                    }),
                    Err(err) => invalid_argument(request_id, &err.to_string()),
                },
                None => invalid_argument(
                    request_id,
                    "SetSceneCorrections requires a validated payload",
                ),
            }
        }

        Command::GetVisualizerFrame => {
            let request = payload
                .cloned()
                .and_then(|value| serde_json::from_value::<GetVisualizerFramePayload>(value).ok())
                .unwrap_or(GetVisualizerFramePayload {
                    settings: None,
                    width: None,
                    height: None,
                    quality: None,
                });
            with_render(render, request_id, |service| {
                let settings = match request.settings {
                    Some(value) => serde_json::from_value::<VisualizerSettings>(value)
                        .map_err(|err| format!("the visualizer settings are invalid: {err}"))?,
                    None => VisualizerSettings::default(),
                };
                let frame = service.visualizer_frame(
                    settings,
                    audio.visualizer_input(),
                    request.width.unwrap_or(640),
                    request.height.unwrap_or(360),
                    request.quality,
                )?;
                Ok(json!({
                    "image": format!(
                        "data:image/jpeg;base64,{}",
                        dd_ipc::base64::encode(&frame.jpeg)
                    ),
                    "width": frame.width,
                    "height": frame.height,
                    "jpegBytes": frame.jpeg.len(),
                    "jpegQuality": frame.jpeg_quality,
                    "style": frame.style.label(),
                    "styleId": frame.style.index(),
                    "submitMicros": frame.submit_micros,
                    "readbackMicros": frame.readback_micros,
                }))
            })
        }

        Command::StartDesktopHost => {
            // Hosting needs the wallpaper pipeline (for settings and cache) as well as
            // audio; without it there is nothing to render.
            let Some(render) = render else {
                let payload = ErrorPayload::new(
                    dd_ipc::ErrorCode::Internal,
                    "the wallpaper pipeline is unavailable in this engine process",
                );
                return (ResponseEnvelope::err(request_id, &payload), false);
            };
            match desktop.start(Arc::clone(render), Arc::clone(audio)) {
                Ok(()) => (
                    ResponseEnvelope::ok(request_id, Some(desktop_status(desktop))),
                    false,
                ),
                Err(err) => {
                    let payload = ErrorPayload::new(dd_ipc::ErrorCode::Internal, err);
                    (ResponseEnvelope::err(request_id, &payload), false)
                }
            }
        }

        Command::StopDesktopHost => match desktop.stop() {
            Ok(()) => (
                ResponseEnvelope::ok(request_id, Some(desktop_status(desktop))),
                false,
            ),
            Err(err) => {
                let payload = ErrorPayload::new(dd_ipc::ErrorCode::Internal, err);
                (ResponseEnvelope::err(request_id, &payload), false)
            }
        },

        Command::GetDesktopHostStatus => (
            ResponseEnvelope::ok(request_id, Some(desktop_status(desktop))),
            false,
        ),

        Command::StartDock => match dock.start(Arc::clone(audio)) {
            Ok(()) => (
                ResponseEnvelope::ok(request_id, Some(dock_json(dock))),
                false,
            ),
            Err(err) => {
                let payload = ErrorPayload::new(dd_ipc::ErrorCode::Internal, err);
                (ResponseEnvelope::err(request_id, &payload), false)
            }
        },

        Command::StopDock => match dock.stop() {
            Ok(()) => (
                ResponseEnvelope::ok(request_id, Some(dock_json(dock))),
                false,
            ),
            Err(err) => {
                let payload = ErrorPayload::new(dd_ipc::ErrorCode::Internal, err);
                (ResponseEnvelope::err(request_id, &payload), false)
            }
        },

        Command::GetDockStatus => (
            ResponseEnvelope::ok(request_id, Some(dock_json(dock))),
            false,
        ),

        Command::SetDockSettings => {
            let parsed = payload
                .cloned()
                .and_then(|value| serde_json::from_value::<SetDockSettingsPayload>(value).ok());
            let Some(request) = parsed else {
                return invalid_argument(request_id, "SetDockSettings requires a settings object");
            };
            let settings = match serde_json::from_value::<dd_dock::DockSettings>(request.settings) {
                Ok(settings) => settings,
                Err(err) => {
                    return invalid_argument(
                        request_id,
                        &format!("the dock settings are invalid: {err}"),
                    );
                }
            };
            match dock.set_settings(settings) {
                Ok(()) => (
                    ResponseEnvelope::ok(request_id, Some(dock_json(dock))),
                    false,
                ),
                Err(err) => {
                    let payload = ErrorPayload::new(dd_ipc::ErrorCode::InvalidArgument, err);
                    (ResponseEnvelope::err(request_id, &payload), false)
                }
            }
        }

        Command::ShutdownEngine => {
            let body = json!({
                "state": EngineState::Stopped.name(),
                "message": "engine is shutting down",
            });
            (ResponseEnvelope::ok(request_id, Some(body)), true)
        }

        // Everything else belongs to a later gate. The answer names the gate so
        // a client can show something accurate instead of a generic failure.
        other => {
            let gate = gate_for(other);
            let payload = ErrorPayload::new(
                dd_ipc::ErrorCode::NotImplemented,
                format!("{} is not implemented; it belongs to {gate}", other.name()),
            );
            (ResponseEnvelope::err(request_id, &payload), false)
        }
    }
}

/// Runs a render command, mapping the service's absence and its errors to
/// structured protocol errors rather than a panic or an empty success.
fn with_render(
    render: Option<&Arc<RenderService>>,
    request_id: u64,
    action: impl FnOnce(&RenderService) -> Result<serde_json::Value, String>,
) -> (ResponseEnvelope, bool) {
    let Some(service) = render else {
        let payload = ErrorPayload::new(
            dd_ipc::ErrorCode::Internal,
            "the wallpaper pipeline is unavailable in this engine process",
        );
        return (ResponseEnvelope::err(request_id, &payload), false);
    };
    match action(service) {
        Ok(body) => (ResponseEnvelope::ok(request_id, Some(body)), false),
        Err(message) => {
            // A renderer that is still analysing, has no adapter, or hit a device
            // error is a recoverable condition, not a protocol violation.
            let payload = ErrorPayload::new(dd_ipc::ErrorCode::Internal, message);
            (ResponseEnvelope::err(request_id, &payload), false)
        }
    }
}

/// The dock status as a protocol object.
fn dock_json(dock: &DockService) -> serde_json::Value {
    serde_json::to_value(dock.status()).unwrap_or(serde_json::Value::Null)
}

/// The desktop host status, plus a `compositing` marker and a `visible` claim gate.
///
/// `visible` is **not** derived from internal state: a window can be alive, presenting and
/// parented into a wallpaper layer while the compositor still does not show it. Only an
/// actual desktop capture (the diagnostic script) establishes compositing, so this reports
/// `false` and says `not-verified` until that evidence exists.
fn desktop_status(desktop: &DesktopService) -> serde_json::Value {
    let status = desktop.status();
    let mut body = serde_json::to_value(&status).unwrap_or_else(|_| json!({}));
    body["visible"] = json!(false);
    body["compositing"] = json!("not-verified");
    body["threadRunning"] = json!(desktop.is_running());
    body["hostingAvailable"] = json!(cfg!(windows));
    body
}

fn invalid_argument(request_id: u64, message: &str) -> (ResponseEnvelope, bool) {
    let payload = ErrorPayload::new(dd_ipc::ErrorCode::InvalidArgument, message);
    (ResponseEnvelope::err(request_id, &payload), false)
}
/// The gate that will implement a command.
#[must_use]
const fn gate_for(command: Command) -> &'static str {
    match command {
        Command::GetAudioSources => "Gate 6 (per-application capture)",
        Command::SetAudioSource => "Gate 6 (per-application source selection)",
        Command::Pause | Command::Resume | Command::TogglePause => {
            "Gate 1 (engine lifecycle beyond idle)"
        }
        Command::SetEffectSettings | Command::SetVibePreset | Command::SetPerformancePolicy => {
            "Gate 2 (renderer) and Gate 4 (Studio presets)"
        }
        Command::ImportWallpaper | Command::CancelJob => "Gate 5 (image analysis and cache)",
        Command::ApplyPackage => "M3 (package format)",
        _ => "a later gate",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds the service group the dispatcher expects, around a fresh engine.
    fn group<'a>(
        engine: &'a Engine,
        audio: &'a Arc<AudioService>,
        desktop: &'a Arc<DesktopService>,
        dock: &'a Arc<DockService>,
    ) -> Services<'a> {
        Services {
            engine,
            audio,
            render: None,
            desktop,
            dock,
        }
    }

    #[test]
    fn every_command_has_a_defined_answer() {
        // Guards against a new `Command` variant silently falling through to
        // the catch-all without a gate mapping.
        let audio = Arc::new(AudioService::new());
        let desktop = Arc::new(DesktopService::new());
        let dock = Arc::new(DockService::new());
        for command in Command::all() {
            // Starting the real host or dock would put windows on the developer's
            // desktop; those paths are covered by the ignored hardware tests and the
            // diagnostics.
            if matches!(command, Command::StartDesktopHost | Command::StartDock) {
                assert!(!command.name().is_empty());
                continue;
            }
            let engine = Engine::new();
            engine.start().expect("engine should start");
            let (response, shutdown) =
                handle(&group(&engine, &audio, &desktop, &dock), *command, None, 7);
            assert_eq!(response.request_id, 7);
            assert_eq!(response.version, PROTOCOL_VERSION);
            match command {
                Command::GetEngineStatus
                | Command::GetPlatformCapabilities
                | Command::GetDiagnosticsSnapshot
                | Command::GetAudioTelemetry
                | Command::StartAudio
                | Command::StopAudio
                | Command::StopDesktopHost
                | Command::GetDesktopHostStatus
                | Command::StopDock
                | Command::GetDockStatus
                | Command::ShutdownEngine => assert!(response.is_ok(), "{command} should succeed"),
                _ => assert!(!response.is_ok(), "{command} should be refused"),
            }
            assert_eq!(shutdown, matches!(command, Command::ShutdownEngine));
        }
    }

    #[test]
    fn status_reports_idle_ready() {
        let engine = Engine::new();
        engine.start().expect("start");
        let desktop = Arc::new(DesktopService::new());
        let audio = Arc::new(AudioService::new());
        let dock = Arc::new(DockService::new());
        let (response, _) = handle(
            &group(&engine, &audio, &desktop, &dock),
            Command::GetEngineStatus,
            None,
            1,
        );
        let body = response.result.expect("status body");
        assert_eq!(body["state"], json!("IdleReady"));
        assert_eq!(body["isRunning"], json!(true));
        assert_eq!(body["surfaceCount"], json!(0));
        assert_eq!(body["protocolVersion"], json!(PROTOCOL_VERSION));
    }

    #[test]
    fn capabilities_report_what_exists_and_what_does_not() {
        let engine = Engine::new();
        let desktop = Arc::new(DesktopService::new());
        let audio = Arc::new(AudioService::new());
        let dock = Arc::new(DockService::new());
        let (response, _) = handle(
            &group(&engine, &audio, &desktop, &dock),
            Command::GetPlatformCapabilities,
            None,
            2,
        );
        let body = response.result.expect("capability body");
        assert_eq!(body["probed"], json!(true));
        // Gate 3 ships the desktop host on Windows; other platforms report it honestly.
        assert_eq!(body["wallpaperHosting"], json!(cfg!(windows)));
        assert_eq!(body["hosting"]["wallpaperHosting"], json!(cfg!(windows)));
        assert_eq!(body["systemAudioCapture"], json!(cfg!(windows)));
        // Per-application capture is not probed yet, and "unknown" is not
        // "unsupported".
        assert_eq!(body["perAppAudioCapture"], json!("unknown"));
    }

    #[test]
    fn deferred_commands_name_their_gate() {
        let engine = Engine::new();
        let desktop = Arc::new(DesktopService::new());
        let audio = Arc::new(AudioService::new());
        let dock = Arc::new(DockService::new());
        let (response, _) = handle(
            &group(&engine, &audio, &desktop, &dock),
            Command::GetAudioSources,
            None,
            3,
        );
        let error = response.error.expect("deferred command must be refused");
        assert_eq!(error.error_code(), Some(dd_ipc::ErrorCode::NotImplemented));
        assert!(
            error.message.contains("Gate 6"),
            "message should name the gate, got: {}",
            error.message
        );
    }

    #[test]
    fn default_endpoint_is_non_empty_and_local() {
        let endpoint = default_endpoint();
        assert!(!endpoint.is_empty());
        assert!(endpoint.contains(dd_ipc::ENDPOINT_STEM));
        #[cfg(windows)]
        assert!(endpoint.starts_with(r"\\.\pipe\"));
    }
}
