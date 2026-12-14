//! Tauri commands exposed to the Studio frontend.
//!
//! These are deliberately thin: they forward to [`EngineClient`] and convert
//! failures into a serialisable error. No engine state is derived here.

use std::sync::Arc;

use crate::engine_client::{EngineClient, EngineView, PipeConnector};
use tauri::State;

/// Application state managed by Tauri.
#[derive(Debug)]
pub struct StudioState {
    /// The single engine client. One client means at most one live connection,
    /// which bounds the Studio's work regardless of how often the UI polls.
    pub client: Arc<EngineClient<PipeConnector>>,
}

/// Returns the current engine status view.
///
/// Runs on a blocking thread because the IPC exchange is synchronous. The
/// frontend guards against overlapping calls, so at most one blocking task is
/// alive at a time.
///
/// # Errors
///
/// Returns an error string only if the blocking task itself cannot be joined
/// (for example because it panicked). Engine conditions such as "not running"
/// or "protocol mismatch" are *not* errors here: they are valid
/// [`EngineView`] values, so the UI can render them as states rather than as a
/// rejected promise.
#[tauri::command]
pub async fn engine_status(state: State<'_, StudioState>) -> Result<EngineView, String> {
    let client = Arc::clone(&state.client);
    tauri::async_runtime::spawn_blocking(move || client.status())
        .await
        .map_err(|err| format!("engine status task failed: {err}"))
}

/// Returns the engine's live audio telemetry.
///
/// Same blocking-thread pattern as `engine_status`: one in-flight call at a
/// time, guarded by the frontend.
///
/// # Errors
///
/// Returns an error string only if the task cannot be joined or the exchange
/// fails at the transport level.
#[tauri::command]
pub async fn audio_telemetry(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    let client = Arc::clone(&state.client);
    tauri::async_runtime::spawn_blocking(move || {
        client.audio_telemetry().map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("audio telemetry task failed: {err}"))?
}

/// Runs one blocking engine call off the async runtime.
///
/// Every Gate 2 command has the same shape: clone the client, forward the request
/// on a blocking thread, convert the failure to a string. Keeping it in one helper
/// is what stops each command slowly acquiring its own retry or error policy.
async fn blocking<T, F>(state: &State<'_, StudioState>, action: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(Arc<EngineClient<PipeConnector>>) -> Result<T, String> + Send + 'static,
{
    let client = Arc::clone(&state.client);
    tauri::async_runtime::spawn_blocking(move || action(client))
        .await
        .map_err(|err| format!("engine task failed: {err}"))?
}

/// The desktop wallpaper each monitor is showing, as discovered by the engine.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn wallpapers(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.wallpapers().map_err(|err| err.to_string())
    })
    .await
}

/// The analysis of the loaded wallpaper, including cache status and confidence.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn wallpaper_analysis(
    state: State<'_, StudioState>,
) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.analysis().map_err(|err| err.to_string())
    })
    .await
}

/// Asks the engine to load and analyse a wallpaper source.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn select_wallpaper(
    state: State<'_, StudioState>,
    source: String,
    monitor_id: Option<String>,
) -> Result<serde_json::Value, String> {
    blocking(&state, move |client| {
        client
            .select_wallpaper(&source, monitor_id.as_deref())
            .map_err(|err| err.to_string())
    })
    .await
}

/// Re-runs analysis of the loaded wallpaper, ignoring the cache.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn analyze_wallpaper(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.analyze_wallpaper().map_err(|err| err.to_string())
    })
    .await
}

/// Applies render settings supplied by the UI.
///
/// The payload is validated against the protocol contract here as well as in the
/// engine: the Studio is a separate process and must not rely on the engine being
/// the only thing that can send it bad values.
///
/// # Errors
///
/// Returns an error string for a malformed or out-of-range payload, or when the
/// exchange fails.
#[tauri::command]
pub async fn set_render_settings(
    state: State<'_, StudioState>,
    settings: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let payload: dd_ipc::SetRenderSettingsPayload = serde_json::from_value(settings)
        .map_err(|err| format!("render settings are not valid: {err}"))?;
    payload.validate().map_err(|err| err.to_string())?;
    blocking(&state, move |client| {
        client
            .set_render_settings(&payload)
            .map_err(|err| err.to_string())
    })
    .await
}

/// Replaces the stored scene corrections for the selected wallpaper.
///
/// The payload is validated here as well as in the engine: the Studio is a separate process and
/// must not rely on the engine being the only thing that can send it bad values.
///
/// # Errors
///
/// Returns an error string for a malformed record or when the exchange fails.
#[tauri::command]
pub async fn set_scene_corrections(
    state: State<'_, StudioState>,
    source_sha256: String,
    objects: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let payload = serde_json::json!({ "sourceSha256": source_sha256, "objects": objects });
    let payload: dd_ipc::SetSceneCorrectionsPayload = serde_json::from_value(payload)
        .map_err(|err| format!("corrections are not valid: {err}"))?;
    payload.validate().map_err(|err| err.to_string())?;
    blocking(&state, move |client| {
        client
            .set_scene_corrections(&payload)
            .map_err(|err| err.to_string())
    })
    .await
}

/// The model registry, on-disk state and active execution providers.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn model_status(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.model_status().map_err(|err| err.to_string())
    })
    .await
}

/// Renderer state, adapter and frame timings.
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn render_telemetry(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.render_telemetry().map_err(|err| err.to_string())
    })
    .await
}

/// One preview frame rendered by the engine's GPU renderer.
///
/// # Errors
///
/// Returns an error string when the engine is still analysing, has no adapter, or
/// the exchange fails.
#[tauri::command]
pub async fn preview_frame(
    state: State<'_, StudioState>,
    quality: Option<u8>,
) -> Result<serde_json::Value, String> {
    blocking(&state, move |client| {
        client.preview_frame(quality).map_err(|err| err.to_string())
    })
    .await
}

/// Requests one visualizer frame from the engine's GPU visualizer.
///
/// # Errors
///
/// Returns an error string when the settings are invalid, no audio frame exists,
/// or the exchange fails.
#[tauri::command]
pub async fn visualizer_frame(
    state: State<'_, StudioState>,
    settings: serde_json::Value,
    width: Option<u32>,
    height: Option<u32>,
    quality: Option<u8>,
) -> Result<serde_json::Value, String> {
    blocking(&state, move |client| {
        client
            .visualizer_frame(settings, width, height, quality)
            .map_err(|err| err.to_string())
    })
    .await
}

/// Starts hosting the animated wallpaper behind the desktop icons.
///
/// # Errors
///
/// Returns an error string when the exchange fails. A host that could not place a
/// window is still a successful command: the status says why.
#[tauri::command]
pub async fn start_desktop_host(
    state: State<'_, StudioState>,
) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.start_desktop_host().map_err(|err| err.to_string())
    })
    .await
}

/// Stops desktop hosting.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn stop_desktop_host(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.stop_desktop_host().map_err(|err| err.to_string())
    })
    .await
}

/// Desktop host status.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn desktop_host_status(
    state: State<'_, StudioState>,
) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.desktop_host_status().map_err(|err| err.to_string())
    })
    .await
}

/// Shows the native dock.
///
/// # Errors
///
/// Returns an error string when the exchange fails. A dock that could not place its
/// window is still a successful command: the status says why.
#[tauri::command]
pub async fn start_dock(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.start_dock().map_err(|err| err.to_string())
    })
    .await
}

/// Hides the native dock.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn stop_dock(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.stop_dock().map_err(|err| err.to_string())
    })
    .await
}

/// Dock status.
///
/// # Errors
///
/// Returns an error string when the exchange fails.
#[tauri::command]
pub async fn dock_status(state: State<'_, StudioState>) -> Result<serde_json::Value, String> {
    blocking(&state, |client| {
        client.dock_status().map_err(|err| err.to_string())
    })
    .await
}

/// Replaces the dock settings and persists them.
///
/// # Errors
///
/// Returns an error string when the exchange fails or the engine rejects the settings.
#[tauri::command]
pub async fn set_dock_settings(
    state: State<'_, StudioState>,
    settings: serde_json::Value,
) -> Result<serde_json::Value, String> {
    blocking(&state, move |client| {
        client
            .set_dock_settings(settings)
            .map_err(|err| err.to_string())
    })
    .await
}

/// Returns the endpoint the Studio is configured to use, for diagnostics.
#[tauri::command]
#[must_use]
pub fn engine_endpoint(state: State<'_, StudioState>) -> String {
    state.client.endpoint()
}

/// Releases this client's engine connection without affecting the engine.
///
/// The engine keeps running; only this client's pipe handle is released. This
/// exists so the frontend can release the handle when the window closes
/// instead of waiting for process exit.
#[tauri::command]
pub fn engine_disconnect(state: State<'_, StudioState>) {
    state.client.disconnect();
}
