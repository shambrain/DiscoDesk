//! Dock settings: what the user chose, in the units the dock draws.

use serde::{Deserialize, Serialize};

use dd_renderer::{VisualizerSettings, VisualizerStyle};

/// The settings file format version.
///
/// Bump this when a field changes meaning. [`crate::DockStore`] refuses a file from a
/// newer version rather than guessing, and migrates older versions explicitly.
pub const DOCK_SETTINGS_VERSION: u32 = 1;

/// Which monitor edge the dock is anchored to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockEdge {
    /// Along the bottom edge, horizontally centred.
    Bottom,
    /// Along the top edge, horizontally centred.
    Top,
    /// Along the left edge, vertically centred.
    Left,
    /// Along the right edge, vertically centred.
    Right,
}

impl DockEdge {
    /// Every edge, in menu order.
    pub const ALL: [Self; 4] = [Self::Bottom, Self::Top, Self::Left, Self::Right];

    /// A stable name for the UI and telemetry.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    /// Whether the dock is wider than it is tall on this edge.
    #[must_use]
    pub const fn is_horizontal(self) -> bool {
        matches!(self, Self::Bottom | Self::Top)
    }
}

/// Everything the dock needs to draw itself.
///
/// Sizes are **physical pixels** at the display's current DPI, because the engine is
/// per-monitor DPI aware and the surface is created at physical size. `scale` multiplies
/// the configured width and height, so one preset looks right on a 1080p and a 4K panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DockSettings {
    /// Start the dock automatically when the engine starts.
    pub enabled_on_start: bool,
    /// Which edge the dock sits on.
    pub edge: DockEdge,
    /// The monitor id to use, or `None` for the primary monitor.
    pub monitor_id: Option<String>,
    /// Dock width before scaling, in physical pixels.
    pub width: u32,
    /// Dock height before scaling, in physical pixels.
    pub height: u32,
    /// Uniform scale applied to width, height and corner radius.
    pub scale: f32,
    /// Horizontal nudge from the anchored position.
    pub offset_x: i32,
    /// Vertical nudge from the anchored position.
    pub offset_y: i32,
    /// Gap between the dock and the screen edge.
    pub margin: u32,
    /// Corner radius before scaling.
    pub corner_radius: u32,
    /// Panel opacity, `0.4..=1`.
    pub opacity: f32,
    /// Accent colour, sRGB `0..=1`. Defaults to the brand cyan.
    pub accent: [f32; 3],
    /// Whether the embedded spectrum is drawn.
    pub show_visualizer: bool,
    /// The embedded visualizer's settings.
    pub visualizer: VisualizerSettings,
    /// Reserved: hide the dock when the pointer leaves it. Stored now so a later
    /// release does not have to migrate the file.
    pub auto_hide: bool,
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            enabled_on_start: false,
            edge: DockEdge::Bottom,
            monitor_id: None,
            width: 560,
            height: 92,
            scale: 1.0,
            offset_x: 0,
            offset_y: 0,
            margin: 14,
            corner_radius: 24,
            opacity: 0.92,
            accent: [0.03, 0.85, 0.91],
            show_visualizer: true,
            visualizer: embedded_visualizer(),
            auto_hide: false,
        }
    }
}

impl DockSettings {
    /// The embedded spectrum's starter settings.
    ///
    /// The dock is narrow, so the spectrum is a thin ribbon of bars with no backdrop of
    /// its own: the panel behind it is the dock's chrome.
    #[must_use]
    pub fn embedded_visualizer() -> VisualizerSettings {
        embedded_visualizer()
    }

    /// Clamps every value into its supported range and rejects non-finite numbers.
    ///
    /// # Errors
    ///
    /// Returns a message naming the first non-finite field. A NaN reaches the GPU as a
    /// black or invisible dock, so it is refused rather than clamped.
    pub fn sanitised(mut self) -> Result<Self, String> {
        for (name, value) in [
            ("scale", self.scale),
            ("opacity", self.opacity),
            ("accent", self.accent[0]),
            ("accent.g", self.accent[1]),
            ("accent.b", self.accent[2]),
        ] {
            if !value.is_finite() {
                return Err(format!("{name} must be a finite number"));
            }
        }
        self.width = self.width.clamp(240, 1_600);
        self.height = self.height.clamp(56, 240);
        self.scale = self.scale.clamp(0.6, 1.6);
        self.offset_x = self.offset_x.clamp(-2_000, 2_000);
        self.offset_y = self.offset_y.clamp(-2_000, 2_000);
        self.margin = self.margin.min(96);
        self.corner_radius = self.corner_radius.min(64);
        self.opacity = self.opacity.clamp(0.4, 1.0);
        for channel in &mut self.accent {
            *channel = channel.clamp(0.0, 1.0);
        }
        self.visualizer = self.visualizer.clone().sanitised()?;
        Ok(self)
    }

    /// Width in physical pixels after scaling.
    #[must_use]
    pub fn pixel_width(&self) -> u32 {
        ((self.width as f32) * self.scale).round().max(1.0) as u32
    }

    /// Height in physical pixels after scaling.
    #[must_use]
    pub fn pixel_height(&self) -> u32 {
        ((self.height as f32) * self.scale).round().max(1.0) as u32
    }

    /// Corner radius in physical pixels after scaling.
    #[must_use]
    pub fn pixel_radius(&self) -> u32 {
        ((self.corner_radius as f32) * self.scale).round().max(0.0) as u32
    }
}

fn embedded_visualizer() -> VisualizerSettings {
    let mut visualizer = VisualizerSettings::for_style(VisualizerStyle::ClassicBars);
    visualizer.bar_count = 48;
    visualizer.bar_width = 0.62;
    visualizer.bar_spacing = 0.38;
    visualizer.corner_radius = 0.3;
    visualizer.background_alpha = 0.0;
    visualizer.glow = 0.25;
    visualizer.position = dd_renderer::VisualizerPosition::Center;
    visualizer.scale = 1.0;
    visualizer.motion = 0.6;
    visualizer.peak_hold_ms = 450.0;
    visualizer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_embedded() {
        let settings = DockSettings::default();
        let clean = settings.clone().sanitised().expect("default is valid");
        assert_eq!(clean, settings);
        assert_eq!(clean.edge, DockEdge::Bottom);
        assert_eq!(clean.visualizer.background_alpha, 0.0);
        assert!(clean.show_visualizer);
    }

    #[test]
    fn non_finite_values_are_rejected() {
        let settings = DockSettings {
            scale: f32::NAN,
            ..DockSettings::default()
        };
        assert!(settings.sanitised().is_err());
        let settings = DockSettings {
            accent: [0.1, f32::INFINITY, 0.2],
            ..DockSettings::default()
        };
        assert!(settings.sanitised().is_err());
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let settings = DockSettings {
            width: 10,
            height: 10,
            scale: 9.0,
            opacity: 0.0,
            margin: 500,
            corner_radius: 500,
            offset_x: 99_999,
            accent: [-1.0, 2.0, 0.5],
            ..DockSettings::default()
        }
        .sanitised()
        .expect("clamped");
        assert_eq!(settings.width, 240);
        assert_eq!(settings.height, 56);
        assert_eq!(settings.scale, 1.6);
        assert_eq!(settings.opacity, 0.4);
        assert_eq!(settings.margin, 96);
        assert_eq!(settings.corner_radius, 64);
        assert_eq!(settings.offset_x, 2_000);
        assert_eq!(settings.accent, [0.0, 1.0, 0.5]);
    }

    #[test]
    fn pixel_sizes_follow_scale() {
        let settings = DockSettings {
            width: 560,
            height: 92,
            scale: 1.5,
            corner_radius: 20,
            ..DockSettings::default()
        };
        assert_eq!(settings.pixel_width(), 840);
        assert_eq!(settings.pixel_height(), 138);
        assert_eq!(settings.pixel_radius(), 30);
    }

    #[test]
    fn settings_round_trip_through_json() {
        let settings = DockSettings {
            edge: DockEdge::Left,
            show_visualizer: false,
            ..DockSettings::default()
        };
        let json = serde_json::to_string(&settings).expect("serialise");
        let back: DockSettings = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(settings, back);
    }

    #[test]
    fn every_edge_has_a_unique_label() {
        let mut labels: Vec<&str> = DockEdge::ALL.iter().map(|edge| edge.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), 4);
        assert!(DockEdge::Bottom.is_horizontal());
        assert!(!DockEdge::Right.is_horizontal());
    }
}
