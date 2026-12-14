//! The versioned engine/Studio command protocol.
//!
//! # Scope
//!
//! Gate 0 defines the **contract** only. The command set mirrors the message
//! list in `ARCHITECTURE.md` §4, but every payload is an honest, minimal,
//! *validated* struct. No subsystem behind these commands exists yet: the
//! engine answers them with a structured error that says so, rather than
//! pretending the work was done.
//!
//! # Serialization
//!
//! Envelopes are JSON (`serde_json`) because they are low-rate control traffic
//! — settings, state, telemetry snapshots. The *frame* codec in
//! [`crate::frame`] is hand-rolled so the hot path does not pay for a
//! JSON round-trip on the header.
//!
//! # Validation
//!
//! Every inbound envelope is validated before it reaches any handler:
//!
//! * unknown command names are rejected ([`Command::from_name`]),
//! * unknown enum values are rejected rather than coerced,
//! * strings longer than the documented limits are rejected,
//! * paths are checked for length and for absolute/relative shape,
//! * numeric fields are range-checked.
//!
//! Path *content* is not validated against the file system here. The engine
//! resolves and opens paths in the owning subsystem, under the same
//! permissions as the process, and reports failures as
//! [`crate::error::ErrorCode::NotFound`] or
//! [`crate::error::ErrorCode::PermissionDenied`].

use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, IpcError};

/// The protocol version spoken by this build.
///
/// Incrementing this value invalidates every older peer. The engine rejects a
/// frame whose version differs with
/// [`crate::error::ErrorCode::ProtocolVersionMismatch`].
pub const PROTOCOL_VERSION: u16 = 1;

/// Maximum length of a free-form identifier or path string, in bytes.
pub const MAX_STRING_BYTES: usize = 1024;

/// Maximum length of a display-name style string, in bytes.
pub const MAX_NAME_BYTES: usize = 256;

/// The command set of the protocol.
///
/// This enum is `#[non_exhaustive]`: new commands may be added in a later
/// protocol revision. A decoder must therefore reject an unknown name rather
/// than silently ignoring it, which [`Command::from_name`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Command {
    /// Ask for the current engine state.
    GetEngineStatus,
    /// Ask for the platform capability matrix.
    GetPlatformCapabilities,
    /// Ask for the list of selectable audio sources.
    GetAudioSources,
    /// Select the audio source.
    SetAudioSource,
    /// Apply a vibe preset.
    SetVibePreset,
    /// Change individual effect settings.
    SetEffectSettings,
    /// Import a wallpaper for analysis.
    ImportWallpaper,
    /// Cancel a running job.
    CancelJob,
    /// Apply a wallpaper package.
    ApplyPackage,
    /// Pause the engine.
    Pause,
    /// Resume the engine.
    Resume,
    /// Toggle the paused state.
    TogglePause,
    /// Change the performance policy.
    SetPerformancePolicy,
    /// Ask for a diagnostics snapshot.
    GetDiagnosticsSnapshot,
    /// Ask for the current audio capture telemetry (Gate 1).
    GetAudioTelemetry,
    /// Start audio capture (Gate 1). Idempotent.
    StartAudio,
    /// Stop audio capture (Gate 1). Idempotent.
    StopAudio,
    /// Ask what wallpaper each monitor is showing and which source is selected
    /// (Gate 2). Read-only.
    GetWallpapers,
    /// Select the wallpaper source to load and render (Gate 2).
    SelectWallpaper,
    /// Re-run analysis, ignoring the cache (Gate 2).
    AnalyzeWallpaper,
    /// Ask for the analysis result metadata and cache status (Gate 2).
    GetAnalysis,
    /// Change the renderer's motion and quality settings (Gate 2).
    SetRenderSettings,
    /// Ask for renderer state, adapter and frame timings (Gate 2).
    GetRenderTelemetry,
    /// Ask for one preview frame rendered by the engine's GPU renderer (Gate 2).
    GetPreviewFrame,
    /// Replace the stored user corrections for the selected wallpaper.
    SetSceneCorrections,
    /// Ask for the model registry, on-disk state and active execution providers.
    GetModelStatus,
    /// Ask for one visualizer frame driven by the live audio features (Phase 4).
    GetVisualizerFrame,
    /// Start hosting the animated wallpaper behind the desktop icons (Gate 3).
    StartDesktopHost,
    /// Stop desktop hosting and restore the normal desktop (Gate 3).
    StopDesktopHost,
    /// Ask for desktop host state, monitors and recovery events (Gate 3).
    GetDesktopHostStatus,
    /// Show the native DiscoDock (Phase 5).
    StartDock,
    /// Hide the native dock and stop its thread (Phase 5).
    StopDock,
    /// Ask for dock state, position, frames and settings (Phase 5).
    GetDockStatus,
    /// Replace the dock settings and persist them (Phase 5).
    SetDockSettings,
    /// Ask the engine to shut down.
    ShutdownEngine,
}

impl Command {
    /// The wire name of this command.
    ///
    /// These names are part of the protocol and must not change within a
    /// protocol version.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::GetEngineStatus => "GetEngineStatus",
            Self::GetPlatformCapabilities => "GetPlatformCapabilities",
            Self::GetAudioSources => "GetAudioSources",
            Self::SetAudioSource => "SetAudioSource",
            Self::SetVibePreset => "SetVibePreset",
            Self::SetEffectSettings => "SetEffectSettings",
            Self::ImportWallpaper => "ImportWallpaper",
            Self::CancelJob => "CancelJob",
            Self::ApplyPackage => "ApplyPackage",
            Self::Pause => "Pause",
            Self::Resume => "Resume",
            Self::TogglePause => "TogglePause",
            Self::SetPerformancePolicy => "SetPerformancePolicy",
            Self::GetDiagnosticsSnapshot => "GetDiagnosticsSnapshot",
            Self::GetAudioTelemetry => "GetAudioTelemetry",
            Self::StartAudio => "StartAudio",
            Self::StopAudio => "StopAudio",
            Self::GetWallpapers => "GetWallpapers",
            Self::SelectWallpaper => "SelectWallpaper",
            Self::AnalyzeWallpaper => "AnalyzeWallpaper",
            Self::GetAnalysis => "GetAnalysis",
            Self::SetRenderSettings => "SetRenderSettings",
            Self::GetRenderTelemetry => "GetRenderTelemetry",
            Self::GetPreviewFrame => "GetPreviewFrame",
            Self::SetSceneCorrections => "SetSceneCorrections",
            Self::GetModelStatus => "GetModelStatus",
            Self::GetVisualizerFrame => "GetVisualizerFrame",
            Self::StartDesktopHost => "StartDesktopHost",
            Self::StopDesktopHost => "StopDesktopHost",
            Self::GetDesktopHostStatus => "GetDesktopHostStatus",
            Self::StartDock => "StartDock",
            Self::StopDock => "StopDock",
            Self::GetDockStatus => "GetDockStatus",
            Self::SetDockSettings => "SetDockSettings",
            Self::ShutdownEngine => "ShutdownEngine",
        }
    }

    /// Parses a wire name into a command.
    ///
    /// Unknown names are an error, never a default. This is what makes the
    /// `#[non_exhaustive]` marker safe on the wire.
    pub fn from_name(name: &str) -> Result<Self, IpcError> {
        match name {
            "GetEngineStatus" => Ok(Self::GetEngineStatus),
            "GetPlatformCapabilities" => Ok(Self::GetPlatformCapabilities),
            "GetAudioSources" => Ok(Self::GetAudioSources),
            "SetAudioSource" => Ok(Self::SetAudioSource),
            "SetVibePreset" => Ok(Self::SetVibePreset),
            "SetEffectSettings" => Ok(Self::SetEffectSettings),
            "ImportWallpaper" => Ok(Self::ImportWallpaper),
            "CancelJob" => Ok(Self::CancelJob),
            "ApplyPackage" => Ok(Self::ApplyPackage),
            "Pause" => Ok(Self::Pause),
            "Resume" => Ok(Self::Resume),
            "TogglePause" => Ok(Self::TogglePause),
            "SetPerformancePolicy" => Ok(Self::SetPerformancePolicy),
            "GetDiagnosticsSnapshot" => Ok(Self::GetDiagnosticsSnapshot),
            "GetAudioTelemetry" => Ok(Self::GetAudioTelemetry),
            "StartAudio" => Ok(Self::StartAudio),
            "StopAudio" => Ok(Self::StopAudio),
            "GetWallpapers" => Ok(Self::GetWallpapers),
            "SelectWallpaper" => Ok(Self::SelectWallpaper),
            "AnalyzeWallpaper" => Ok(Self::AnalyzeWallpaper),
            "GetAnalysis" => Ok(Self::GetAnalysis),
            "SetRenderSettings" => Ok(Self::SetRenderSettings),
            "GetRenderTelemetry" => Ok(Self::GetRenderTelemetry),
            "GetPreviewFrame" => Ok(Self::GetPreviewFrame),
            "SetSceneCorrections" => Ok(Self::SetSceneCorrections),
            "GetModelStatus" => Ok(Self::GetModelStatus),
            "GetVisualizerFrame" => Ok(Self::GetVisualizerFrame),
            "StartDesktopHost" => Ok(Self::StartDesktopHost),
            "StopDesktopHost" => Ok(Self::StopDesktopHost),
            "GetDesktopHostStatus" => Ok(Self::GetDesktopHostStatus),
            "StartDock" => Ok(Self::StartDock),
            "StopDock" => Ok(Self::StopDock),
            "GetDockStatus" => Ok(Self::GetDockStatus),
            "SetDockSettings" => Ok(Self::SetDockSettings),
            "ShutdownEngine" => Ok(Self::ShutdownEngine),
            other => Err(IpcError::UnknownCommand(other.to_owned())),
        }
    }

    /// Every command in the protocol.
    #[must_use]
    pub fn all() -> &'static [Self] {
        &[
            Self::GetEngineStatus,
            Self::GetPlatformCapabilities,
            Self::GetAudioSources,
            Self::SetAudioSource,
            Self::SetVibePreset,
            Self::SetEffectSettings,
            Self::ImportWallpaper,
            Self::CancelJob,
            Self::ApplyPackage,
            Self::Pause,
            Self::Resume,
            Self::TogglePause,
            Self::SetPerformancePolicy,
            Self::GetDiagnosticsSnapshot,
            Self::GetAudioTelemetry,
            Self::StartAudio,
            Self::StopAudio,
            Self::GetWallpapers,
            Self::SelectWallpaper,
            Self::AnalyzeWallpaper,
            Self::GetAnalysis,
            Self::SetRenderSettings,
            Self::GetRenderTelemetry,
            Self::GetPreviewFrame,
            Self::SetSceneCorrections,
            Self::GetModelStatus,
            Self::GetVisualizerFrame,
            Self::StartDesktopHost,
            Self::StopDesktopHost,
            Self::GetDesktopHostStatus,
            Self::StartDock,
            Self::StopDock,
            Self::GetDockStatus,
            Self::SetDockSettings,
            Self::ShutdownEngine,
        ]
    }
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// The audio source selection mode.
///
/// Unknown values are rejected by [`AudioSourceMode::from_u8`]; there is no
/// "default" mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AudioSourceMode {
    /// Let the engine choose, subject to capability probing.
    Auto,
    /// Use the system mix.
    SystemMix,
    /// Use one specific application.
    Application,
}

impl AudioSourceMode {
    /// The numeric wire value.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::SystemMix => 1,
            Self::Application => 2,
        }
    }

    /// Parses the numeric wire value.
    pub fn from_u8(value: u8) -> Result<Self, IpcError> {
        match value {
            0 => Ok(Self::Auto),
            1 => Ok(Self::SystemMix),
            2 => Ok(Self::Application),
            other => Err(IpcError::MalformedPayload(format!(
                "unknown audio source mode {other}"
            ))),
        }
    }
}

/// The payload of the `SetAudioSource` command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAudioSourcePayload {
    /// The selection mode.
    pub mode: AudioSourceMode,
    /// The stable source identifier. Required for
    /// [`AudioSourceMode::Application`], forbidden otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
}

impl SetAudioSourcePayload {
    /// Validates the payload against the mode.
    pub fn validate(&self) -> Result<(), IpcError> {
        if let Some(id) = &self.source_id {
            validate_identifier(id, "source_id")?;
        }
        match (self.mode, &self.source_id) {
            (AudioSourceMode::Application, None) => Err(IpcError::InvalidArgument(
                "source_id is required when mode is Application".to_owned(),
            )),
            (AudioSourceMode::Auto, Some(_)) | (AudioSourceMode::SystemMix, Some(_)) => {
                Err(IpcError::InvalidArgument(
                    "source_id must be absent unless mode is Application".to_owned(),
                ))
            }
            _ => Ok(()),
        }
    }
}

/// The payload of the `SetVibePreset` command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetVibePresetPayload {
    /// The stable preset identifier.
    pub preset_id: String,
}

impl SetVibePresetPayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_identifier(&self.preset_id, "preset_id")
    }
}

/// The payload of the `SetEffectSettings` command.
///
/// Effects are addressed by name. Each effect carries a bounded intensity in
/// `0.0..=1.0` and an enable flag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetEffectSettingsPayload {
    /// The effect name.
    pub effect: String,
    /// Whether the effect is enabled.
    pub enabled: bool,
    /// Effect intensity, `0.0..=1.0`.
    pub intensity: f32,
}

impl SetEffectSettingsPayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_identifier(&self.effect, "effect")?;
        if !self.intensity.is_finite() {
            return Err(IpcError::InvalidArgument(
                "intensity must be a finite number".to_owned(),
            ));
        }
        if !(0.0..=1.0).contains(&self.intensity) {
            return Err(IpcError::InvalidArgument(
                "intensity must be within 0.0..=1.0".to_owned(),
            ));
        }
        Ok(())
    }
}

/// The payload of the `ImportWallpaper` command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportWallpaperPayload {
    /// The absolute path of the image to import.
    pub path: String,
    /// Whether the engine may run local depth inference for this import.
    ///
    /// The default is `false`: depth inference is optional and every
    /// AI-derived effect must have a deterministic fallback.
    #[serde(default)]
    pub allow_depth_inference: bool,
}

impl ImportWallpaperPayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_path(&self.path, "path")
    }
}

/// The payload of the `CancelJob` command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelJobPayload {
    /// The identifier of the job to cancel.
    pub job_id: String,
}

impl CancelJobPayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_identifier(&self.job_id, "job_id")
    }
}

/// The payload of the `ApplyPackage` command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyPackagePayload {
    /// The package identifier or the path of a `.ddpkg` file.
    pub package_id: String,
}

impl ApplyPackagePayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_identifier(&self.package_id, "package_id")
    }
}

/// The frame-rate cap options of the performance policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FrameRateCap {
    /// 24 frames per second.
    Fps24,
    /// 30 frames per second. The product default.
    Fps30,
    /// 60 frames per second.
    Fps60,
}

impl FrameRateCap {
    /// The numeric wire value.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Fps24 => 24,
            Self::Fps30 => 30,
            Self::Fps60 => 60,
        }
    }

    /// Parses the numeric wire value.
    pub fn from_u8(value: u8) -> Result<Self, IpcError> {
        match value {
            24 => Ok(Self::Fps24),
            30 => Ok(Self::Fps30),
            60 => Ok(Self::Fps60),
            other => Err(IpcError::MalformedPayload(format!(
                "unknown frame rate cap {other}"
            ))),
        }
    }
}

/// The payload of the `SetPerformancePolicy` command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPerformancePolicyPayload {
    /// The frame-rate cap.
    pub frame_rate_cap: FrameRateCap,
    /// Whether rendering pauses while a full-screen application covers the
    /// display.
    pub pause_on_fullscreen: bool,
    /// Whether rendering pauses while the display is asleep.
    pub pause_on_display_sleep: bool,
    /// Whether rendering pauses while the system is on battery.
    pub pause_on_battery: bool,
}

impl SetPerformancePolicyPayload {
    /// Validates the payload.
    ///
    /// The boolean flags are always valid, so this exists to keep the
    /// validation surface uniform across payloads.
    pub fn validate(&self) -> Result<(), IpcError> {
        Ok(())
    }
}

/// The quality level a preview is rendered at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RenderQuality {
    /// Small and cheap.
    Low,
    /// The default.
    Balanced,
    /// Full-size preview for a visual review.
    High,
}

/// The payload of the `SelectWallpaper` command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectWallpaperPayload {
    /// The wallpaper path exactly as discovery reported it.
    pub source: String,
    /// The monitor whose selection this is. When absent, the source is selected
    /// for every monitor that shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_id: Option<String>,
}

impl SelectWallpaperPayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_path(&self.source, "source")?;
        if let Some(monitor) = &self.monitor_id {
            validate_identifier(monitor, "monitor_id")?;
        }
        // A relative path is meaningless to the engine and is refused rather than
        // resolved against whatever the engine's working directory happens to be.
        let path = std::path::Path::new(&self.source);
        if !path.is_absolute() {
            return Err(IpcError::InvalidArgument(
                "source must be an absolute path".to_owned(),
            ));
        }
        if path.extension().is_none() {
            return Err(IpcError::InvalidArgument(
                "source must name a file with an extension".to_owned(),
            ));
        }
        Ok(())
    }
}

/// A compositing layer on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneLayerWire {
    /// Nearer than the scene average.
    Foreground,
    /// Around the scene average.
    Middle,
    /// Farther than the scene average.
    Background,
    /// No reliable depth.
    Uncertain,
}

/// One object's user overrides, as sent by the Studio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SceneObjectCorrectionPayload {
    /// Stable scene object id.
    pub id: u16,
    /// Show or hide the object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Protect the object from motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected: Option<bool>,
    /// Assign a layer by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<SceneLayerWire>,
    /// Allow or forbid motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_enabled: Option<bool>,
    /// Per-object motion multiplier, `0..=1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intensity: Option<f32>,
}

/// The payload of the `SetSceneCorrections` command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetSceneCorrectionsPayload {
    /// The source image these corrections belong to.
    pub source_sha256: String,
    /// One record per corrected object.
    pub objects: Vec<SceneObjectCorrectionPayload>,
}

impl SetSceneCorrectionsPayload {
    /// Validates the payload before it can reach the store.
    ///
    /// # Errors
    ///
    /// Returns [`IpcError::InvalidArgument`] for a malformed hash, a zero or duplicate id, too
    /// many records, or a non-finite / out-of-range intensity.
    pub fn validate(&self) -> Result<(), IpcError> {
        if self.source_sha256.len() != 64
            || !self
                .source_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(IpcError::InvalidArgument(
                "sourceSha256 must be 64 hex characters".to_owned(),
            ));
        }
        if self.objects.len() > 255 {
            return Err(IpcError::InvalidArgument(
                "at most 255 object corrections are supported".to_owned(),
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for object in &self.objects {
            if object.id == 0 {
                return Err(IpcError::InvalidArgument(
                    "object id 0 is the background".to_owned(),
                ));
            }
            if !seen.insert(object.id) {
                return Err(IpcError::InvalidArgument(format!(
                    "object id {} is corrected twice",
                    object.id
                )));
            }
            if let Some(intensity) = object.intensity
                && (!intensity.is_finite() || !(0.0..=1.0).contains(&intensity))
            {
                return Err(IpcError::InvalidArgument(format!(
                    "object {} intensity must be within 0..=1",
                    object.id
                )));
            }
        }
        Ok(())
    }
}

/// A named motion character. The profile scales the explicit controls; it never replaces
/// them, so the engine and the renderer stay the single source of the hard caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MotionProfile {
    /// Restrained.
    Calm,
    /// The reviewed default.
    #[default]
    Balanced,
    /// Stronger, still inside the same caps.
    Expressive,
    /// The explicit slider values, unscaled.
    Custom,
}

/// The payload of the `SetRenderSettings` command.///
/// The wire shape mirrors `dd_renderer::RenderSettings`; the engine converts it.
/// Every value is checked here as well as in the renderer, because the protocol is
/// the boundary where hostile input arrives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetRenderSettingsPayload {
    /// Master motion switch.
    pub motion_enabled: bool,
    /// Remove parallax, breathing and particles.
    pub reduced_motion: bool,
    /// Audio reaction, `0..=1`.
    pub intensity: f32,
    /// Parallax amount, `0..=1`.
    pub parallax: f32,
    /// Breathing amount, `0..=1`.
    pub breathing: f32,
    /// Particle amount, `0..=1`.
    pub particles: f32,
    /// Preview frame-rate limit: 15, 24, 30 or 60.
    pub frame_rate_limit: u32,
    /// Preview quality.
    pub quality: RenderQuality,
    /// Named motion character. Absent from an older client means `Custom`, which preserves
    /// exactly the values it sent.
    #[serde(default = "default_motion_profile")]
    pub profile: MotionProfile,
}

/// The profile an older client's payload implies: its explicit values, unscaled.
const fn default_motion_profile() -> MotionProfile {
    MotionProfile::Custom
}

impl SetRenderSettingsPayload {
    /// The frame-rate values a client may request.
    pub const FRAME_RATES: [u32; 4] = [15, 24, 30, 60];

    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        for (name, value) in [
            ("intensity", self.intensity),
            ("parallax", self.parallax),
            ("breathing", self.breathing),
            ("particles", self.particles),
        ] {
            if !value.is_finite() {
                return Err(IpcError::InvalidArgument(format!(
                    "{name} must be a finite number"
                )));
            }
            if !(0.0..=1.0).contains(&value) {
                return Err(IpcError::InvalidArgument(format!(
                    "{name} must be within 0..=1, got {value}"
                )));
            }
        }
        if !Self::FRAME_RATES.contains(&self.frame_rate_limit) {
            return Err(IpcError::InvalidArgument(format!(
                "frame_rate_limit must be one of {:?}, got {}",
                Self::FRAME_RATES,
                self.frame_rate_limit
            )));
        }
        Ok(())
    }
}

/// The payload of the `GetPreviewFrame` command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetPreviewFramePayload {
    /// JPEG quality, `1..=95`. Absent uses the engine default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
}

impl GetPreviewFramePayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        if let Some(quality) = self.quality
            && !(1..=95).contains(&quality)
        {
            return Err(IpcError::InvalidArgument(format!(
                "quality must be within 1..=95, got {quality}"
            )));
        }
        Ok(())
    }
}

/// The payload of the `GetVisualizerFrame` command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetVisualizerFramePayload {
    /// The visualizer settings object. Absent uses the engine's default style and
    /// preset; unknown fields are rejected by the renderer's deserialiser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<serde_json::Value>,
    /// Output width in pixels, `64..=1920`. Absent uses 640.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Output height in pixels, `64..=1080`. Absent uses 360.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// JPEG quality, `1..=95`. Absent uses the engine default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
}

impl GetVisualizerFramePayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        if let Some(width) = self.width
            && !(64..=1920).contains(&width)
        {
            return Err(IpcError::InvalidArgument(format!(
                "width must be within 64..=1920, got {width}"
            )));
        }
        if let Some(height) = self.height
            && !(64..=1080).contains(&height)
        {
            return Err(IpcError::InvalidArgument(format!(
                "height must be within 64..=1080, got {height}"
            )));
        }
        if let Some(quality) = self.quality
            && !(1..=95).contains(&quality)
        {
            return Err(IpcError::InvalidArgument(format!(
                "quality must be within 1..=95, got {quality}"
            )));
        }
        Ok(())
    }
}

/// The payload of the `SetDockSettings` command.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetDockSettingsPayload {
    /// The complete dock settings object. The engine validates it field by field; this
    /// layer only refuses a value that is not an object at all.
    pub settings: serde_json::Value,
}

impl SetDockSettingsPayload {
    /// Validates the payload.
    pub fn validate(&self) -> Result<(), IpcError> {
        if !self.settings.is_object() {
            return Err(IpcError::InvalidArgument(
                "settings must be a JSON object".to_owned(),
            ));
        }
        Ok(())
    }
}

/// The error body carried by a failure response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorPayload {
    /// The stable numeric error code.
    pub code: u16,
    /// A short, human-readable description. It must not contain user data.
    pub message: String,
}

impl ErrorPayload {
    /// Builds an error payload from a known code.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.as_u16(),
            message: message.into(),
        }
    }

    /// Builds an error payload from an [`IpcError`].
    #[must_use]
    pub fn from_error(error: &IpcError) -> Self {
        Self {
            code: error.code().as_u16(),
            message: error.to_string(),
        }
    }

    /// The stable code, if it is a known one.
    #[must_use]
    pub fn error_code(&self) -> Option<ErrorCode> {
        ErrorCode::from_u16(self.code)
    }
}

/// A request envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestEnvelope {
    /// The protocol version the client speaks.
    pub version: u16,
    /// The client-chosen request identifier, used to correlate responses.
    pub request_id: u64,
    /// The command name.
    pub command: String,
    /// The command payload, if the command has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
}

impl RequestEnvelope {
    /// Builds a request envelope for a command without a payload.
    #[must_use]
    pub fn new(request_id: u64, command: Command) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id,
            command: command.name().to_owned(),
            payload: None,
        }
    }

    /// Builds a request envelope for a command with a payload.
    ///
    /// Returns an error if the payload cannot be serialized.
    pub fn with_payload(
        request_id: u64,
        command: Command,
        payload: &serde_json::Value,
    ) -> Result<Self, IpcError> {
        Ok(Self {
            version: PROTOCOL_VERSION,
            request_id,
            command: command.name().to_owned(),
            payload: Some(payload.clone()),
        })
    }

    /// Validates the envelope.
    ///
    /// Checks the protocol version, the command name and the command-specific
    /// payload. A payload that is present for a command that takes none is
    /// rejected, so that a malformed client cannot smuggle data past the
    /// handler.
    pub fn validate(&self) -> Result<Command, IpcError> {
        if self.version != PROTOCOL_VERSION {
            return Err(IpcError::ProtocolVersionMismatch {
                found: self.version,
                expected: PROTOCOL_VERSION,
            });
        }

        let command = Command::from_name(&self.command)?;

        match command {
            Command::SetAudioSource => {
                let payload = self.typed_payload::<SetAudioSourcePayload>(command)?;
                payload.validate()?;
            }
            Command::SetVibePreset => {
                let payload = self.typed_payload::<SetVibePresetPayload>(command)?;
                payload.validate()?;
            }
            Command::SetEffectSettings => {
                let payload = self.typed_payload::<SetEffectSettingsPayload>(command)?;
                payload.validate()?;
            }
            Command::ImportWallpaper => {
                let payload = self.typed_payload::<ImportWallpaperPayload>(command)?;
                payload.validate()?;
            }
            Command::CancelJob => {
                let payload = self.typed_payload::<CancelJobPayload>(command)?;
                payload.validate()?;
            }
            Command::ApplyPackage => {
                let payload = self.typed_payload::<ApplyPackagePayload>(command)?;
                payload.validate()?;
            }
            Command::SetPerformancePolicy => {
                let payload = self.typed_payload::<SetPerformancePolicyPayload>(command)?;
                payload.validate()?;
            }
            Command::SelectWallpaper => {
                let payload = self.typed_payload::<SelectWallpaperPayload>(command)?;
                payload.validate()?;
            }
            Command::SetRenderSettings => {
                let payload = self.typed_payload::<SetRenderSettingsPayload>(command)?;
                payload.validate()?;
            }
            Command::GetPreviewFrame => {
                // The payload is optional: omitting it uses the engine default.
                if self.payload.is_some() {
                    let payload = self.typed_payload::<GetPreviewFramePayload>(command)?;
                    payload.validate()?;
                }
            }
            Command::GetVisualizerFrame => {
                if self.payload.is_some() {
                    let payload = self.typed_payload::<GetVisualizerFramePayload>(command)?;
                    payload.validate()?;
                }
            }
            Command::SetSceneCorrections => {
                let payload = self.typed_payload::<SetSceneCorrectionsPayload>(command)?;
                payload.validate()?;
            }
            Command::SetDockSettings => {
                let payload = self.typed_payload::<SetDockSettingsPayload>(command)?;
                payload.validate()?;
            }
            Command::GetEngineStatus
            | Command::GetPlatformCapabilities
            | Command::GetAudioSources
            | Command::Pause
            | Command::Resume
            | Command::TogglePause
            | Command::GetDiagnosticsSnapshot
            | Command::GetAudioTelemetry
            | Command::StartAudio
            | Command::StopAudio
            | Command::GetWallpapers
            | Command::AnalyzeWallpaper
            | Command::GetAnalysis
            | Command::GetRenderTelemetry
            | Command::GetModelStatus
            | Command::StartDesktopHost
            | Command::StopDesktopHost
            | Command::GetDesktopHostStatus
            | Command::StartDock
            | Command::StopDock
            | Command::GetDockStatus
            | Command::ShutdownEngine => {
                if self.payload.is_some() {
                    return Err(IpcError::InvalidArgument(format!(
                        "command {} does not accept a payload",
                        command.name()
                    )));
                }
            }
        }

        Ok(command)
    }

    /// Decodes the typed payload for a command.
    fn typed_payload<T: serde::de::DeserializeOwned>(
        &self,
        command: Command,
    ) -> Result<T, IpcError> {
        let raw = self.payload.as_ref().ok_or_else(|| {
            IpcError::InvalidArgument(format!("command {} requires a payload", command.name()))
        })?;

        serde_json::from_value(raw.clone()).map_err(|err| {
            IpcError::MalformedPayload(format!("invalid payload for {}: {err}", command.name()))
        })
    }
}

/// A response envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseEnvelope {
    /// The protocol version the engine speaks.
    pub version: u16,
    /// The request identifier this response answers.
    pub request_id: u64,
    /// The successful result body, if the command succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// The error body, if the command failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorPayload>,
}

impl ResponseEnvelope {
    /// Builds a successful response.
    #[must_use]
    pub fn ok(request_id: u64, result: Option<serde_json::Value>) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id,
            result,
            error: None,
        }
    }

    /// Builds a failed response.
    #[must_use]
    pub fn err(request_id: u64, error: &ErrorPayload) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id,
            result: None,
            error: Some(error.clone()),
        }
    }

    /// Builds a failed response from an [`IpcError`].
    #[must_use]
    pub fn from_error(request_id: u64, error: &IpcError) -> Self {
        Self::err(request_id, &ErrorPayload::from_error(error))
    }

    /// Whether this response carries a successful result.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.error.is_none()
    }
}

/// Validates a bounded identifier string.
///
/// Identifiers are opaque, non-empty and bounded. They are not paths and are
/// not required to be printable.
fn validate_identifier(value: &str, field: &str) -> Result<(), IpcError> {
    if value.is_empty() {
        return Err(IpcError::InvalidArgument(format!(
            "{field} must not be empty"
        )));
    }
    if value.len() > MAX_STRING_BYTES {
        return Err(IpcError::InvalidArgument(format!(
            "{field} exceeds the {MAX_STRING_BYTES} byte limit"
        )));
    }
    Ok(())
}

/// Validates a bounded path string.
///
/// The path must be absolute, must not contain a NUL byte and must not exceed
/// the string limit. The *file system* is not touched here; the owning
/// subsystem resolves and opens the path under the process's own permissions.
fn validate_path(value: &str, field: &str) -> Result<(), IpcError> {
    if value.is_empty() {
        return Err(IpcError::InvalidArgument(format!(
            "{field} must not be empty"
        )));
    }
    if value.len() > MAX_STRING_BYTES {
        return Err(IpcError::InvalidArgument(format!(
            "{field} exceeds the {MAX_STRING_BYTES} byte limit"
        )));
    }
    if value.contains('\0') {
        return Err(IpcError::InvalidArgument(format!(
            "{field} must not contain a NUL byte"
        )));
    }
    if !is_absolute_path(value) {
        return Err(IpcError::InvalidArgument(format!(
            "{field} must be an absolute path"
        )));
    }
    Ok(())
}

/// Returns whether `value` looks like an absolute path on this platform.
///
/// On Windows this accepts `C:\...`, `\\server\share\...` and `\\?\C:\...`.
/// On Unix it accepts a leading `/`.
#[must_use]
pub fn is_absolute_path(value: &str) -> bool {
    #[cfg(windows)]
    {
        let bytes = value.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/';
        }
        // UNC: \\server\share\...  and extended-length: \\?\...
        value.starts_with("\\\\")
    }
    #[cfg(not(windows))]
    {
        value.starts_with('/')
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_command_name_round_trips() {
        for command in Command::all() {
            assert_eq!(
                Command::from_name(command.name()).expect("name should parse"),
                *command
            );
        }
    }

    #[test]
    fn unknown_command_names_are_rejected() {
        assert!(matches!(
            Command::from_name("NotACommand"),
            Err(IpcError::UnknownCommand(_))
        ));
        assert!(matches!(
            Command::from_name("getenginestatus"),
            Err(IpcError::UnknownCommand(_))
        ));
        assert!(matches!(
            Command::from_name(""),
            Err(IpcError::UnknownCommand(_))
        ));
    }

    #[test]
    fn command_names_are_unique() {
        let mut names: Vec<&str> = Command::all().iter().map(|c| c.name()).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "duplicate command name in the protocol");
    }

    #[test]
    fn the_visualizer_payload_is_range_checked() {
        let valid = GetVisualizerFramePayload {
            settings: None,
            width: Some(960),
            height: Some(540),
            quality: Some(80),
        };
        assert!(valid.validate().is_ok());

        for (width, height, quality) in [
            (Some(10), None, None),
            (None, Some(5000), None),
            (None, None, Some(0)),
            (None, None, Some(96)),
        ] {
            let payload = GetVisualizerFramePayload {
                settings: None,
                width,
                height,
                quality,
            };
            assert!(
                payload.validate().is_err(),
                "accepted {width:?}x{height:?} quality {quality:?}"
            );
        }
    }

    #[test]
    fn a_visualizer_payload_round_trips_through_json() {
        let payload = GetVisualizerFramePayload {
            settings: Some(serde_json::json!({ "style": "pulse-orb", "glow": 0.4 })),
            width: Some(640),
            height: Some(360),
            quality: Some(82),
        };
        let json = serde_json::to_string(&payload).expect("serialise");
        let back: GetVisualizerFramePayload = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(payload, back);
    }

    #[test]
    fn envelope_rejects_a_version_mismatch() {
        let mut envelope = RequestEnvelope::new(1, Command::GetEngineStatus);
        envelope.version = 2;
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::ProtocolVersionMismatch {
                found: 2,
                expected: 1
            })
        ));
    }

    #[test]
    fn envelope_rejects_an_unknown_command() {
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "DefinitelyNotACommand".to_owned(),
            payload: None,
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::UnknownCommand(_))
        ));
    }

    #[test]
    fn envelope_rejects_a_payload_on_a_payloadless_command() {
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "GetEngineStatus".to_owned(),
            payload: Some(json!({"unexpected": true})),
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn envelope_rejects_a_missing_payload() {
        let envelope = RequestEnvelope::new(1, Command::SetVibePreset);
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn envelope_rejects_an_oversized_string() {
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "SetVibePreset".to_owned(),
            payload: Some(json!({ "preset_id": "x".repeat(MAX_STRING_BYTES + 1) })),
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn envelope_rejects_an_empty_identifier() {
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "SetVibePreset".to_owned(),
            payload: Some(json!({ "preset_id": "" })),
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn envelope_rejects_a_non_absolute_import_path() {
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "ImportWallpaper".to_owned(),
            payload: Some(json!({ "path": "relative/image.png" })),
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn envelope_rejects_a_nul_byte_in_a_path() {
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "ImportWallpaper".to_owned(),
            payload: Some(json!({ "path": "C:\\a\u{0}b.png" })),
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn envelope_rejects_an_unknown_enum_value() {
        // `AudioSourceMode` is encoded numerically on the wire so that an
        // unknown value is detectable rather than silently coerced.
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "SetAudioSource".to_owned(),
            payload: Some(json!({ "mode": 99, "source_id": null })),
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::MalformedPayload(_))
        ));
    }

    #[test]
    fn envelope_rejects_an_out_of_range_intensity() {
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            request_id: 1,
            command: "SetEffectSettings".to_owned(),
            payload: Some(json!({ "effect": "depth", "enabled": true, "intensity": 1.5 })),
        };
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn envelope_rejects_a_non_finite_intensity() {
        // JSON has no NaN literal, so a non-finite value can only arrive from a
        // hand-crafted payload. Check the validator directly.
        let payload = SetEffectSettingsPayload {
            effect: "depth".to_owned(),
            enabled: true,
            intensity: f32::NAN,
        };
        assert!(payload.validate().is_err());
    }

    #[test]
    fn audio_source_mode_requires_a_source_id_only_for_applications() {
        let missing = SetAudioSourcePayload {
            mode: AudioSourceMode::Application,
            source_id: None,
        };
        assert!(missing.validate().is_err());

        let extra = SetAudioSourcePayload {
            mode: AudioSourceMode::SystemMix,
            source_id: Some("app".to_owned()),
        };
        assert!(extra.validate().is_err());

        let good = SetAudioSourcePayload {
            mode: AudioSourceMode::Application,
            source_id: Some("app".to_owned()),
        };
        assert!(good.validate().is_ok());
    }

    #[test]
    fn audio_source_mode_rejects_unknown_values() {
        assert!(AudioSourceMode::from_u8(0).is_ok());
        assert!(AudioSourceMode::from_u8(1).is_ok());
        assert!(AudioSourceMode::from_u8(2).is_ok());
        assert!(AudioSourceMode::from_u8(3).is_err());
    }

    #[test]
    fn frame_rate_cap_rejects_unknown_values() {
        assert!(FrameRateCap::from_u8(24).is_ok());
        assert!(FrameRateCap::from_u8(30).is_ok());
        assert!(FrameRateCap::from_u8(60).is_ok());
        assert!(FrameRateCap::from_u8(120).is_err());
    }

    #[test]
    fn a_wallpaper_selection_requires_an_absolute_path() {
        let mut envelope = RequestEnvelope::new(3, Command::SelectWallpaper);
        envelope.payload = Some(json!({ "source": "C:\\pics\\a.jpg" }));
        assert!(envelope.validate().is_ok());

        envelope.payload = Some(json!({ "source": "a.jpg" }));
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));

        envelope.payload = Some(json!({ "source": "C:\\pics\\a" }));
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn a_wallpaper_selection_rejects_unknown_fields() {
        let mut envelope = RequestEnvelope::new(4, Command::SelectWallpaper);
        envelope.payload = Some(json!({ "source": "C:\\a.jpg", "run": "calc.exe" }));
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::MalformedPayload(_))
        ));
    }

    #[test]
    fn render_settings_are_validated_at_the_protocol_boundary() {
        let payload = json!({
            "motionEnabled": true,
            "reducedMotion": false,
            "intensity": 0.4,
            "parallax": 0.3,
            "breathing": 0.2,
            "particles": 0.1,
            "frameRateLimit": 60,
            "quality": "balanced"
        });
        let mut envelope = RequestEnvelope::new(5, Command::SetRenderSettings);
        envelope.payload = Some(payload.clone());
        assert!(envelope.validate().is_ok());

        // In-range numbers but outside the protocol contract: refused by the
        // values check, not by the decoder.
        for (field, value) in [
            ("intensity", json!(1.5)),
            ("parallax", json!(-0.1)),
            ("breathing", json!(2.0)),
            ("particles", json!(40.0)),
        ] {
            let mut bad = payload.clone();
            bad[field] = value;
            envelope.payload = Some(bad);
            assert!(
                matches!(envelope.validate(), Err(IpcError::InvalidArgument(_))),
                "{field} should have been refused as out of range"
            );
        }

        // A missing or wrongly-typed field is a malformed payload.
        let mut bad = payload.clone();
        bad["particles"] = json!("lots");
        envelope.payload = Some(bad);
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::MalformedPayload(_))
        ));

        let mut bad = payload.clone();
        bad["frameRateLimit"] = json!(137);
        envelope.payload = Some(bad);
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));

        let mut bad = payload;
        bad["quality"] = json!("ultra");
        envelope.payload = Some(bad);
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::MalformedPayload(_))
        ));
    }

    #[test]
    fn render_settings_reject_non_finite_numbers() {
        // JSON has no NaN literal, and `serde_json` refuses an out-of-range float
        // at parse time, so a client cannot deliver one through the envelope. The
        // finite check in `validate` guards the same property for any caller that
        // builds the payload in process.
        assert!(serde_json::from_str::<f32>("1e400").is_err());

        let payload = SetRenderSettingsPayload {
            motion_enabled: true,
            reduced_motion: false,
            intensity: f32::NAN,
            parallax: 0.3,
            breathing: 0.2,
            particles: 0.1,
            frame_rate_limit: 30,
            quality: RenderQuality::Low,
            profile: MotionProfile::Balanced,
        };
        assert!(matches!(
            payload.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn a_preview_frame_quality_is_bounded() {
        let mut envelope = RequestEnvelope::new(7, Command::GetPreviewFrame);
        assert!(envelope.validate().is_ok(), "payload is optional");

        envelope.payload = Some(json!({ "quality": 80 }));
        assert!(envelope.validate().is_ok());

        envelope.payload = Some(json!({ "quality": 0 }));
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));

        envelope.payload = Some(json!({ "quality": 100 }));
        assert!(matches!(
            envelope.validate(),
            Err(IpcError::InvalidArgument(_))
        ));
    }

    #[test]
    fn the_payloadless_gate_2_commands_reject_a_payload() {
        for command in [
            Command::GetWallpapers,
            Command::AnalyzeWallpaper,
            Command::GetAnalysis,
            Command::GetRenderTelemetry,
        ] {
            let mut envelope = RequestEnvelope::new(8, command);
            envelope.payload = Some(json!({ "anything": true }));
            assert!(
                matches!(envelope.validate(), Err(IpcError::InvalidArgument(_))),
                "{command} accepted a payload"
            );
        }
    }
    #[test]
    fn response_envelopes_report_success_and_failure() {
        let ok = ResponseEnvelope::ok(7, Some(json!({"state": "Stopped"})));
        assert!(ok.is_ok());
        assert_eq!(ok.request_id, 7);

        let err = ResponseEnvelope::from_error(8, &IpcError::UnknownCommand("X".to_owned()));
        assert!(!err.is_ok());
        let payload = err.error.expect("error payload should be present");
        assert_eq!(payload.code, ErrorCode::UnknownCommand.as_u16());
        assert_eq!(
            payload.error_code(),
            Some(ErrorCode::UnknownCommand),
            "error code should map back to the known variant"
        );
    }

    #[test]
    fn envelopes_round_trip_through_json() {
        let envelope = RequestEnvelope::new(42, Command::GetEngineStatus);
        let json_text = serde_json::to_string(&envelope).expect("serialize");
        let parsed: RequestEnvelope = serde_json::from_str(&json_text).expect("deserialize");
        assert_eq!(parsed, envelope);
    }

    #[test]
    fn absolute_path_detection_matches_the_platform() {
        if cfg!(windows) {
            assert!(is_absolute_path(r"C:\Users\x\y.png"));
            assert!(is_absolute_path(r"\\server\share\x.png"));
            assert!(!is_absolute_path("relative/x.png"));
            assert!(!is_absolute_path(""));
        } else {
            assert!(is_absolute_path("/home/user/x.png"));
            assert!(!is_absolute_path("relative/x.png"));
        }
    }
}
