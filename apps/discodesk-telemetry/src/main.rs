//! Audio telemetry CLI.
//!
//! Reads live capture and DSP state **from the engine over the same versioned
//! IPC contract the Studio uses**. It never opens WASAPI itself: a second
//! capture client would compete with the engine, and the point of the engine is
//! that it owns the audio device.
//!
//! ```text
//! discodesk-telemetry                      one human-readable snapshot
//! discodesk-telemetry --watch              continuous human display
//! discodesk-telemetry --json --interval 100  machine-readable, 10 Hz
//! discodesk-telemetry --count 20 --json    bounded, for scripts and CI
//! ```

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Parser;
use dd_ipc::protocol::{PROTOCOL_VERSION, RequestEnvelope, ResponseEnvelope};
use dd_ipc::{Frame, IpcError};
use serde_json::Value;

/// The band keys, in output order, for the human display.
const BAND_KEYS: [&str; 6] = [
    "subBass",
    "punch",
    "warmth",
    "presence",
    "brilliance",
    "air",
];

#[derive(Debug, Parser)]
#[command(
    name = "discodesk-telemetry",
    version,
    about = "Read live audio telemetry from a running DiscoDesk engine",
    disable_help_subcommand = true
)]
struct Cli {
    /// Print one JSON object per sample instead of a human display.
    #[arg(long)]
    json: bool,

    /// Keep sampling until interrupted.
    #[arg(long)]
    watch: bool,

    /// Milliseconds between samples.
    #[arg(long, value_name = "MS", default_value_t = 500)]
    interval: u64,

    /// Stop after this many samples. Overrides --watch.
    #[arg(long, value_name = "N")]
    count: Option<u64>,

    /// Explicit engine endpoint. Defaults to the shared derivation.
    #[arg(long, value_name = "PATH")]
    endpoint: Option<String>,

    /// Ask the engine to start audio capture before sampling.
    #[arg(long)]
    start: bool,

    /// Ask the engine to stop audio capture before sampling.
    #[arg(long)]
    stop: bool,

    /// Print the desktop wallpaper discovery snapshot (read-only) and exit.
    #[arg(long)]
    wallpapers: bool,

    /// Print the current wallpaper analysis result and exit.
    #[arg(long)]
    analysis: bool,

    /// Print renderer telemetry (adapter, timings, settings) and exit.
    #[arg(long)]
    render: bool,

    /// Ask the engine for preview frames and write them as JPEG into this
    /// directory. Exercises the real GPU renderer over IPC.
    #[arg(long, value_name = "DIR")]
    preview_dir: Option<std::path::PathBuf>,

    /// How many preview frames to request in `--preview-dir` mode.
    #[arg(long, value_name = "N", default_value_t = 3)]
    frames: u64,

    /// Ask the engine for visualizer frames and write them as JPEG into this directory.
    #[arg(long, value_name = "DIR")]
    visualizer: Option<std::path::PathBuf>,

    /// Style to render in `--visualizer` mode (kebab-case, for example `pulse-orb`).
    /// Absent renders every style.
    #[arg(long, value_name = "NAME")]
    style: Option<String>,

    /// Ask the engine to shut down and exit.
    #[arg(long)]
    shutdown: bool,

    /// Turn motion on or off in the engine, then print the render telemetry.
    #[arg(long, value_name = "on|off")]
    motion: Option<String>,

    /// Turn reduced motion on or off in the engine, then print the render telemetry.
    #[arg(long, value_name = "on|off")]
    reduced_motion: Option<String>,

    /// Set the motion intensity, 0..=1, then print the render telemetry.
    #[arg(long, value_name = "0..1")]
    intensity: Option<f32>,

    /// Merge a JSON object of render settings (for example `{"particles":0}`), then
    /// print the render telemetry. Diagnostic and automation use.
    #[arg(long, value_name = "JSON")]
    settings: Option<String>,

    /// Read the settings JSON patch from a file. Avoids shell quoting problems on Windows.
    #[arg(long, value_name = "PATH")]
    settings_file: Option<String>,

    /// Print the desktop host status and exit.
    #[arg(long)]
    host_status: bool,

    /// Select a wallpaper file to load and host, then start hosting.
    #[arg(long, value_name = "PATH")]
    select: Option<String>,

    /// Replace the stored scene corrections for the selected wallpaper. JSON:
    /// {"sourceSha256":"...","objects":[{"id":1,"protected":true}]}
    #[arg(long, value_name = "JSON")]
    corrections: Option<String>,

    /// Read the corrections JSON from a file instead of the shell. Avoids quoting problems
    /// on Windows.
    #[arg(long, value_name = "PATH")]
    corrections_file: Option<String>,

    /// Start desktop hosting, print the status, then exit.
    #[arg(long)]
    host_start: bool,

    /// Stop desktop hosting, print the status, then exit.
    #[arg(long)]
    host_stop: bool,

    /// Show the native dock, print its status, then exit.
    #[arg(long)]
    dock_start: bool,

    /// Hide the native dock, print its status, then exit.
    #[arg(long)]
    dock_stop: bool,

    /// Print the dock status and exit.
    #[arg(long)]
    dock_status: bool,

    /// Print the model registry, disk state and active providers, then exit.
    #[arg(long)]
    models: bool,

    /// Set the dock edge (bottom, top, left, right) before starting or printing.
    #[arg(long, value_name = "EDGE")]
    dock_edge: Option<String>,

    /// Set the dock's embedded visualizer style before starting or printing.
    #[arg(long, value_name = "NAME")]
    dock_style: Option<String>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let endpoint = cli
        .endpoint
        .clone()
        .unwrap_or_else(dd_ipc::default_endpoint_path);

    match run(&cli, &endpoint) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("discodesk-telemetry: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli, endpoint: &str) -> Result<ExitCode, String> {
    let mut transport = dd_ipc::connect(endpoint).map_err(|err| match err {
        IpcError::EndpointUnavailable(detail) => {
            format!("the engine is not running, or its endpoint is unavailable: {detail}")
        }
        other => format!("could not connect to the engine: {other}"),
    })?;

    if cli.start {
        let _ = request(transport.as_mut(), 1, "StartAudio", None);
    }
    if cli.stop {
        let _ = request(transport.as_mut(), 2, "StopAudio", None);
    }

    let mut request_id = 10_u64;

    if let Some(path) = &cli.select {
        let payload = serde_json::json!({ "source": path });
        let selected = request(
            transport.as_mut(),
            request_id,
            "SelectWallpaper",
            Some(payload),
        )?;
        request_id = request_id.wrapping_add(1).max(1);
        if !cli.host_start {
            print_response(cli.json, &selected);
            return Ok(ExitCode::SUCCESS);
        }
    }

    if cli.corrections.is_some() || cli.corrections_file.is_some() {
        let json = if let Some(path) = &cli.corrections_file {
            std::fs::read_to_string(path).map_err(|err| format!("could not read {path}: {err}"))?
        } else {
            cli.corrections.clone().unwrap_or_default()
        };
        let payload: Value = serde_json::from_str(&json)
            .map_err(|err| format!("corrections are not valid JSON: {err}"))?;
        let response = request(
            transport.as_mut(),
            request_id,
            "SetSceneCorrections",
            Some(payload),
        )?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }

    if cli.host_start || cli.host_stop || cli.host_status {
        let command = if cli.host_start {
            "StartDesktopHost"
        } else if cli.host_stop {
            "StopDesktopHost"
        } else {
            "GetDesktopHostStatus"
        };
        let response = request(transport.as_mut(), request_id, command, None)?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }

    if cli.dock_start
        || cli.dock_stop
        || cli.dock_status
        || cli.dock_edge.is_some()
        || cli.dock_style.is_some()
    {
        // Settings are patched onto the engine's current dock settings so a single flag
        // never has to resend every field.
        if cli.dock_edge.is_some() || cli.dock_style.is_some() {
            let current = request(transport.as_mut(), request_id, "GetDockStatus", None)?;
            request_id = request_id.wrapping_add(1).max(1);
            let mut settings = current
                .result
                .as_ref()
                .and_then(|result| result.get("settings"))
                .cloned()
                .ok_or("the engine did not report its dock settings")?;
            if let Some(edge) = &cli.dock_edge {
                if !matches!(edge.as_str(), "bottom" | "top" | "left" | "right") {
                    return Err(format!(
                        "--dock-edge must be bottom, top, left or right, got {edge}"
                    ));
                }
                settings["edge"] = Value::String(edge.clone());
            }
            if let Some(style) = &cli.dock_style {
                settings["visualizer"]["style"] = Value::String(style.clone());
            }
            let applied = request(
                transport.as_mut(),
                request_id,
                "SetDockSettings",
                Some(serde_json::json!({ "settings": settings })),
            )?;
            request_id = request_id.wrapping_add(1).max(1);
            if !cli.dock_start && !cli.dock_stop {
                print_response(cli.json, &applied);
                return Ok(ExitCode::SUCCESS);
            }
        }

        if cli.dock_start || cli.dock_stop {
            let command = if cli.dock_start {
                "StartDock"
            } else {
                "StopDock"
            };
            let response = request(transport.as_mut(), request_id, command, None)?;
            request_id = request_id.wrapping_add(1).max(1);
            if !cli.dock_status {
                print_response(cli.json, &response);
                return Ok(ExitCode::SUCCESS);
            }
        }

        let response = request(transport.as_mut(), request_id, "GetDockStatus", None)?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }

    if cli.motion.is_some()
        || cli.reduced_motion.is_some()
        || cli.intensity.is_some()
        || cli.settings.is_some()
        || cli.settings_file.is_some()
    {
        let telemetry = request(transport.as_mut(), request_id, "GetRenderTelemetry", None)?;
        let mut settings = telemetry
            .result
            .as_ref()
            .and_then(|result| result.get("settings"))
            .cloned()
            .ok_or("the engine did not report its render settings")?;
        if let Some(value) = &cli.motion {
            settings["motionEnabled"] = Value::Bool(parse_switch("--motion", value)?);
        }
        if let Some(value) = &cli.reduced_motion {
            settings["reducedMotion"] = Value::Bool(parse_switch("--reduced-motion", value)?);
        }
        if let Some(value) = cli.intensity {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("--intensity must be between 0 and 1, got {value}"));
            }
            settings["intensity"] = serde_json::json!(value);
        }
        let raw = if let Some(raw) = &cli.settings {
            Some(raw.clone())
        } else if let Some(path) = &cli.settings_file {
            Some(
                std::fs::read_to_string(path)
                    .map_err(|err| format!("could not read {path}: {err}"))?,
            )
        } else {
            None
        };
        if let Some(raw) = raw {
            let patch: Value = serde_json::from_str(&raw)
                .map_err(|err| format!("--settings is not valid JSON: {err}"))?;
            let Value::Object(patch) = patch else {
                return Err("--settings must be a JSON object".to_owned());
            };
            let Value::Object(target) = &mut settings else {
                return Err("the engine's settings are not an object".to_owned());
            };
            target.extend(patch);
        }
        request_id = request_id.wrapping_add(1).max(1);
        let applied = request(
            transport.as_mut(),
            request_id,
            "SetRenderSettings",
            Some(settings),
        )?;
        print_response(cli.json, &applied);
        return Ok(ExitCode::SUCCESS);
    }

    if cli.shutdown {
        let response = request(transport.as_mut(), request_id, "ShutdownEngine", None)?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }

    if cli.wallpapers {
        let response = request(transport.as_mut(), request_id, "GetWallpapers", None)?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }
    if cli.analysis {
        let response = request(transport.as_mut(), request_id, "GetAnalysis", None)?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }
    if cli.render {
        let response = request(transport.as_mut(), request_id, "GetRenderTelemetry", None)?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }
    if cli.models {
        let response = request(transport.as_mut(), request_id, "GetModelStatus", None)?;
        print_response(cli.json, &response);
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(directory) = &cli.preview_dir {
        return write_previews(
            transport.as_mut(),
            directory,
            cli.frames,
            &mut request_id,
            cli.json,
        );
    }

    if let Some(directory) = &cli.visualizer {
        return write_visualizers(
            transport.as_mut(),
            directory,
            cli.frames,
            cli.style.as_deref(),
            &mut request_id,
            cli.json,
        );
    }

    let limit = cli.count.unwrap_or(if cli.watch { u64::MAX } else { 1 });
    let interval = Duration::from_millis(cli.interval.max(10));
    let mut printed = 0_u64;
    let deadline = Instant::now() + Duration::from_secs(60 * 60 * 24);

    while printed < limit && Instant::now() < deadline {
        let response = match request(transport.as_mut(), request_id, "GetAudioTelemetry", None) {
            Ok(response) => {
                request_id = request_id.wrapping_add(1).max(1);
                response
            }
            Err(err) => return Err(format!("telemetry request failed: {err}")),
        };

        if cli.json {
            println!("{}", compact(&response));
        } else {
            print_human(&response);
        }
        printed += 1;

        if printed < limit {
            std::thread::sleep(interval);
        }
    }

    Ok(ExitCode::SUCCESS)
}

/// Sends one command and returns the response envelope.
fn request(
    transport: &mut dyn dd_ipc::Transport,
    request_id: u64,
    command_name: &str,
    body: Option<Value>,
) -> Result<ResponseEnvelope, String> {
    let command = dd_ipc::Command::from_name(command_name)
        .map_err(|err| format!("unknown command {command_name}: {err}"))?;
    let mut envelope = RequestEnvelope::new(request_id, command);
    envelope.payload = body;
    let payload =
        serde_json::to_vec(&envelope).map_err(|err| format!("could not encode request: {err}"))?;

    transport
        .send_frame(&Frame {
            version: PROTOCOL_VERSION,
            payload,
        })
        .map_err(|err| err.to_string())?;

    let frame = transport.recv_frame().map_err(|err| err.to_string())?;
    let response: ResponseEnvelope =
        serde_json::from_slice(&frame.payload).map_err(|err| format!("bad response: {err}"))?;

    if let Some(error) = &response.error {
        return Err(format!("engine error {}: {}", error.code, error.message));
    }
    Ok(response)
}

/// Parses an `on`/`off` command-line switch.
fn parse_switch(name: &str, value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" => Ok(true),
        "off" | "false" | "0" => Ok(false),
        other => Err(format!("{name} expects on or off, got {other}")),
    }
}

/// Prints a response in the selected format.
fn print_response(json: bool, response: &ResponseEnvelope) {
    if json {
        println!("{}", compact(response));
    } else {
        match &response.result {
            Some(value) => println!(
                "{}",
                serde_json::to_string_pretty(value).unwrap_or_default()
            ),
            None => println!("(no result)"),
        }
    }
}

/// The sixteen style names the engine's visualizer accepts, in menu order.
///
/// Duplicated here on purpose: the diagnostic CLI must not pull wgpu into its build just
/// to enumerate an enum. The engine rejects an unknown name, so a stale list fails loudly.
const VISUALIZER_STYLES: [&str; 16] = [
    "classic-bars",
    "peak-matrix",
    "plasma-thread",
    "pulse-orb",
    "waveform",
    "circular-spectrum",
    "spectrum-ribbon",
    "mountain-area",
    "waterfall",
    "mirror-bars",
    "stereo-scope",
    "vu-meter",
    "phase-scope",
    "particle-spectrum",
    "aurora-spectrum",
    "led-matrix",
];

/// Requests visualizer frames and writes them as JPEG files.
///
/// The frames are rendered by the engine's real GPU visualizer from the live audio
/// features over IPC; the CLI never touches a GPU and never re-implements the shader.
fn write_visualizers(
    transport: &mut dyn dd_ipc::Transport,
    directory: &std::path::Path,
    frames: u64,
    style: Option<&str>,
    request_id: &mut u64,
    json: bool,
) -> Result<ExitCode, String> {
    std::fs::create_dir_all(directory)
        .map_err(|err| format!("could not create {}: {err}", directory.display()))?;

    let frames = frames.clamp(1, 30);
    let styles: Vec<String> = match style {
        Some(name) => vec![name.to_owned()],
        None => VISUALIZER_STYLES
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
    };

    let mut rows = Vec::new();
    for (style_index, name) in styles.iter().enumerate() {
        for frame_index in 0..frames {
            let response = request(
                transport,
                *request_id,
                "GetVisualizerFrame",
                Some(serde_json::json!({
                    "settings": { "style": name },
                    "width": 640,
                    "height": 360,
                    "quality": 85,
                })),
            )?;
            *request_id = request_id.wrapping_add(1).max(1);
            let result = response.result.ok_or("the engine returned no frame")?;

            let image = text(&result, "image").ok_or("the frame had no image data")?;
            let encoded = image
                .strip_prefix("data:image/jpeg;base64,")
                .ok_or("the frame was not a base64 JPEG data URL")?;
            let bytes = dd_ipc::base64::decode(encoded)
                .map_err(|err| format!("the frame was not valid base64: {err}"))?;
            if !bytes.starts_with(&[0xFF, 0xD8]) {
                return Err("the engine returned bytes that are not a JPEG".to_owned());
            }

            let path = directory.join(format!("{style_index:02}-{name}-{frame_index:02}.jpg"));
            std::fs::write(&path, &bytes)
                .map_err(|err| format!("could not write {}: {err}", path.display()))?;
            rows.push(serde_json::json!({
                "file": path.display().to_string(),
                "style": name,
                "styleId": number(&result, "styleId"),
                "width": number(&result, "width"),
                "height": number(&result, "height"),
                "jpegBytes": bytes.len(),
                "submitMicros": number(&result, "submitMicros"),
                "readbackMicros": number(&result, "readbackMicros"),
            }));
        }
    }

    let report = directory.join("visualizer-report.json");
    std::fs::write(
        &report,
        serde_json::to_vec_pretty(&serde_json::json!({
            "styles": styles.len(),
            "framesPerStyle": frames,
            "frames": rows,
        }))
        .map_err(|err| err.to_string())?,
    )
    .map_err(|err| format!("could not write {}: {err}", report.display()))?;

    if json {
        println!(
            "{}",
            serde_json::json!({
                "directory": directory.display().to_string(),
                "styles": styles.len(),
                "frames": rows.len(),
                "report": report.display().to_string(),
            })
        );
    } else {
        println!(
            "wrote {} frame(s) across {} style(s) to {}",
            rows.len(),
            styles.len(),
            directory.display()
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Requests preview frames and writes them next to a small report.
///
/// The frames come from the engine's real GPU renderer over IPC; the CLI never
/// touches a GPU and never re-implements the shader.
fn write_previews(
    transport: &mut dyn dd_ipc::Transport,
    directory: &std::path::Path,
    frames: u64,
    request_id: &mut u64,
    json: bool,
) -> Result<ExitCode, String> {
    std::fs::create_dir_all(directory)
        .map_err(|err| format!("could not create {}: {err}", directory.display()))?;

    let frames = frames.clamp(1, 60);
    let mut rows = Vec::new();
    let mut previous_index: Option<u64> = None;
    let mut new_frames = 0_u64;

    for index_of_frame in 0..frames {
        let response = request(
            transport,
            *request_id,
            "GetPreviewFrame",
            Some(serde_json::json!({ "quality": 82 })),
        )?;
        *request_id = request_id.wrapping_add(1).max(1);
        let result = response.result.ok_or("the engine returned no frame")?;

        let image = text(&result, "image").ok_or("the frame had no image data")?;
        let encoded = image
            .strip_prefix("data:image/jpeg;base64,")
            .ok_or("the frame was not a base64 JPEG data URL")?;
        let bytes = dd_ipc::base64::decode(encoded)
            .map_err(|err| format!("the frame was not valid base64: {err}"))?;
        if !bytes.starts_with(&[0xFF, 0xD8]) {
            return Err("the engine returned bytes that are not a JPEG".to_owned());
        }

        let path = directory.join(format!("preview-{index_of_frame:02}.jpg"));
        std::fs::write(&path, &bytes)
            .map_err(|err| format!("could not write {}: {err}", path.display()))?;

        let index = number(&result, "frameIndex").unwrap_or(0.0) as u64;
        if previous_index != Some(index) {
            new_frames += 1;
        }
        previous_index = Some(index);

        rows.push(serde_json::json!({
            "file": path.display().to_string(),
            "width": number(&result, "width"),
            "height": number(&result, "height"),
            "jpegBytes": bytes.len(),
            "jpegQuality": number(&result, "jpegQuality"),
            "frameIndex": index,
            "reused": result.get("reused").and_then(Value::as_bool).unwrap_or(false),
            "ageMs": number(&result, "ageMs"),
        }));

        if index_of_frame + 1 < frames {
            std::thread::sleep(Duration::from_millis(120));
        }
    }

    let report = serde_json::json!({
        "framesRequested": frames,
        "distinctFrames": new_frames,
        "frames": rows,
    });
    let report_path = directory.join("preview-report.json");
    std::fs::write(
        &report_path,
        serde_json::to_vec_pretty(&report).map_err(|err| err.to_string())?,
    )
    .map_err(|err| format!("could not write {}: {err}", report_path.display()))?;

    if json {
        println!("{}", report);
    } else {
        println!(
            "wrote {frames} frame(s) to {} ({new_frames} newly rendered)",
            directory.display()
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Renders the response as one JSON line.
fn compact(response: &ResponseEnvelope) -> String {
    response
        .result
        .as_ref()
        .map(|value| value.to_string())
        .unwrap_or_else(|| "{}".to_owned())
}

/// Renders the response as a human display.
fn print_human(response: &ResponseEnvelope) {
    let empty = Value::Null;
    let root = response.result.as_ref().unwrap_or(&empty);
    let audio = root.get("audio").unwrap_or(&empty);

    let state = text(audio, "state").unwrap_or_else(|| "unknown".to_owned());
    let backend = text(audio, "backend").unwrap_or_else(|| "-".to_owned());
    let device = text(audio, "deviceName").unwrap_or_else(|| "(none)".to_owned());
    let rate = number(audio, "sampleRate").unwrap_or(0.0);
    let channels = number(audio, "channels").unwrap_or(0.0);
    let encoding = text(audio, "encoding").unwrap_or_else(|| "-".to_owned());

    println!();
    println!(
        "engine state : {}",
        text(root, "engineState").unwrap_or_default()
    );
    println!("capture      : {state}  ({backend})");
    println!("device       : {device}");
    println!("format       : {rate:.0} Hz, {channels:.0} ch, {encoding}");

    if let Some(frame) = audio.get("frame").filter(|value| !value.is_null()) {
        let loudness = number(frame, "loudnessDbfs").unwrap_or(-120.0);
        let rms = number(frame, "levelRms").unwrap_or(0.0);
        let peak = number(frame, "levelPeak").unwrap_or(0.0);
        let flux = number(frame, "spectralFlux").unwrap_or(0.0);
        let onset = frame.get("onset").and_then(Value::as_bool).unwrap_or(false);

        println!("level        : {loudness:.1} dBFS   rms {rms:.3}   peak {peak:.3}");
        println!();

        let envelopes = frame.get("bandEnvelopes");
        let raw = frame.get("bands");
        for (index, key) in BAND_KEYS.iter().enumerate() {
            let value = envelopes
                .and_then(|array| array.get(index))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let instantaneous = raw
                .and_then(|array| array.get(index))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            println!(
                "  {key:<11} {} {:>5.2}  (raw {:.2})",
                bar(value),
                value,
                instantaneous
            );
        }

        println!();
        println!(
            "flux         : {flux:.2}{}",
            if onset { "   onset!" } else { "" }
        );
    } else {
        println!("frame        : none yet (is anything playing?)");
    }

    if let Some(stats) = audio.get("stats") {
        println!(
            "packets      : {}  silent {}  dropped {}  restarts {}  device changes {}",
            number(stats, "packets").unwrap_or(0.0),
            number(stats, "silentPackets").unwrap_or(0.0),
            number(stats, "droppedSamples").unwrap_or(0.0),
            number(stats, "restarts").unwrap_or(0.0),
            number(stats, "deviceChanges").unwrap_or(0.0)
        );
    }

    println!(
        "buffer       : {}/{} samples",
        number(audio, "bufferFill").unwrap_or(0.0),
        number(audio, "bufferCapacity").unwrap_or(0.0)
    );
    println!(
        "dsp          : {} us last, {} us worst, {} frames, hop {:.2} Hz",
        number(audio, "dspLastMicros").unwrap_or(0.0),
        number(audio, "dspMaxMicros").unwrap_or(0.0),
        number(audio, "dspFrames").unwrap_or(0.0),
        number(audio, "hopRateHz").unwrap_or(0.0)
    );
    if let Some(age) = audio.get("frameAgeMs").and_then(Value::as_u64) {
        println!("frame age    : {age} ms");
    }
    if let Some(error) = audio
        .get("stats")
        .and_then(|stats| text(stats, "lastError"))
    {
        println!("last error   : {error}");
    }
}

/// A 24-cell bar.
fn bar(value: f64) -> String {
    let clamped = value.clamp(0.0, 1.0);
    let filled = (clamped * 24.0).round() as usize;
    format!("[{}{}]", "#".repeat(filled), "-".repeat(24 - filled))
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key)?.as_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_fixed_width_and_clamped() {
        assert_eq!(bar(0.0), format!("[{}]", "-".repeat(24)));
        assert_eq!(bar(1.0), format!("[{}]", "#".repeat(24)));
        assert_eq!(bar(5.0), format!("[{}]", "#".repeat(24)));
        assert_eq!(bar(-1.0), format!("[{}]", "-".repeat(24)));
        assert_eq!(bar(0.5).len(), 26);
    }

    #[test]
    fn missing_fields_are_tolerated() {
        let value = serde_json::json!({ "state": "Streaming" });
        assert_eq!(text(&value, "state").as_deref(), Some("Streaming"));
        assert_eq!(text(&value, "absent"), None);
        assert_eq!(number(&value, "absent"), None);
    }
}
