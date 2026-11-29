//! Native audio visualizers.
//!
//! One reusable renderer, sixteen styles, one audio feature frame. The wallpaper, the
//! Studio preview and (later) DiscoDock consume the same [`crate::visualizer::VisualizerInput`];
//! none of them captures audio or runs its own DSP.
//!
//! # What this is
//!
//! Procedural WGSL drawing driven by a spectrum, a waveform and a few levels. Every
//! style has its own geometry and motion, not the same bars in sixteen palettes.
//!
//! # What this is not
//!
//! Not a stem visualiser, not a beat detector, not a loudness meter in calibrated units.
//! The spectrum is normalised FFT energy per logarithmic range; the labels in the UI say
//! so.
//!
//! # Honesty about stereo
//!
//! The capture path currently analyses the mono system mix. [`VisualizerInput`] carries
//! `channels` so a stereo source can be advertised later; until then the two-channel
//! styles (`StereoScope`, `PhaseScope`) are told there is one channel and draw a single
//! trace instead of inventing a second one.

mod renderer;

pub use renderer::{VisualizerRenderer, VisualizerState, VisualizerUniforms};

use serde::{Deserialize, Serialize};

use crate::settings::Quality;

/// How many styles exist.
pub const VISUALIZER_STYLE_COUNT: usize = 16;

/// Maximum display bars a style can use.
pub const MAX_VISUALIZER_BARS: usize = 128;

/// Spectrum bins the input can carry.
pub const VISUALIZER_SPECTRUM_BINS: usize = 128;

/// Waveform samples the input can carry.
pub const VISUALIZER_WAVEFORM_SAMPLES: usize = 64;

/// The styles the renderer implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualizerStyle {
    /// Vertical bars from the bottom edge.
    ClassicBars,
    /// A dot matrix where each cell lights above its level.
    PeakMatrix,
    /// A smooth plasma polyline through the spectrum.
    PlasmaThread,
    /// A pulsing orb with radial spectrum spikes.
    PulseOrb,
    /// A time-domain oscilloscope trace.
    Waveform,
    /// The spectrum wrapped around a circle.
    CircularSpectrum,
    /// A filled ribbon between the spectrum and its mirror.
    SpectrumRibbon,
    /// A filled mountain silhouette under the spectrum.
    MountainArea,
    /// Falling trails per bin.
    Waterfall,
    /// Bars mirrored around the horizontal centre.
    MirrorBars,
    /// Two-channel scope traces.
    StereoScope,
    /// A segmented level meter with a peak marker.
    VuMeter,
    /// An XY Lissajous phase scope.
    PhaseScope,
    /// Particles rising from each bin.
    ParticleSpectrum,
    /// Flowing aurora curtains.
    AuroraSpectrum,
    /// A quantised LED matrix of bins by level.
    LedMatrix,
}

impl VisualizerStyle {
    /// Every style, in menu order.
    pub const ALL: [Self; VISUALIZER_STYLE_COUNT] = [
        Self::ClassicBars,
        Self::PeakMatrix,
        Self::PlasmaThread,
        Self::PulseOrb,
        Self::Waveform,
        Self::CircularSpectrum,
        Self::SpectrumRibbon,
        Self::MountainArea,
        Self::Waterfall,
        Self::MirrorBars,
        Self::StereoScope,
        Self::VuMeter,
        Self::PhaseScope,
        Self::ParticleSpectrum,
        Self::AuroraSpectrum,
        Self::LedMatrix,
    ];

    /// A stable name for the UI and telemetry.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ClassicBars => "Classic Bars",
            Self::PeakMatrix => "Peak Matrix",
            Self::PlasmaThread => "Plasma Thread",
            Self::PulseOrb => "Pulse Orb",
            Self::Waveform => "Waveform",
            Self::CircularSpectrum => "Circular Spectrum",
            Self::SpectrumRibbon => "Spectrum Ribbon",
            Self::MountainArea => "Mountain",
            Self::Waterfall => "Waterfall",
            Self::MirrorBars => "Mirror Bars",
            Self::StereoScope => "Stereo Scope",
            Self::VuMeter => "VU Meter",
            Self::PhaseScope => "Phase Scope",
            Self::ParticleSpectrum => "Particle Spectrum",
            Self::AuroraSpectrum => "Aurora",
            Self::LedMatrix => "LED Matrix",
        }
    }

    /// The shader's style index.
    #[must_use]
    pub const fn index(self) -> u32 {
        match self {
            Self::ClassicBars => 0,
            Self::PeakMatrix => 1,
            Self::PlasmaThread => 2,
            Self::PulseOrb => 3,
            Self::Waveform => 4,
            Self::CircularSpectrum => 5,
            Self::SpectrumRibbon => 6,
            Self::MountainArea => 7,
            Self::Waterfall => 8,
            Self::MirrorBars => 9,
            Self::StereoScope => 10,
            Self::VuMeter => 11,
            Self::PhaseScope => 12,
            Self::ParticleSpectrum => 13,
            Self::AuroraSpectrum => 14,
            Self::LedMatrix => 15,
        }
    }

    /// Whether the style needs two channels to draw what its name promises.
    #[must_use]
    pub const fn needs_stereo(self) -> bool {
        matches!(self, Self::StereoScope | Self::PhaseScope)
    }
}

/// Where the visualizer sits in its surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualizerPosition {
    /// Centred.
    Center,
    /// Anchored to the bottom edge.
    Bottom,
    /// Anchored to the top edge.
    Top,
    /// Anchored to the left edge.
    Left,
    /// Anchored to the right edge.
    Right,
}

/// Bar direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualizerOrientation {
    /// Bars grow upward from the bottom (or downward for a top anchor).
    Vertical,
    /// Bars grow rightward from the left.
    Horizontal,
}

/// Everything a style can be configured with.
///
/// Values are clamped by [`Self::sanitised`]; non-finite numbers are rejected rather
/// than silently replaced, because a NaN uniform turns a whole visualizer black.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VisualizerSettings {
    /// Which style to draw.
    pub style: VisualizerStyle,
    /// Bars, spikes or columns, 4..=128.
    pub bar_count: u32,
    /// Bar width as a fraction of its slot, 0.1..=1.
    pub bar_width: f32,
    /// Gap as a fraction of the slot, 0..=0.6.
    pub bar_spacing: f32,
    /// Corner radius as a fraction of the bar width, 0..=0.5.
    pub corner_radius: f32,
    /// How long a peak marker stays before it falls, milliseconds.
    pub peak_hold_ms: f32,
    /// How fast the peak marker falls, units per second.
    pub peak_decay: f32,
    /// Attack time constant, milliseconds.
    pub attack_ms: f32,
    /// Release time constant, milliseconds.
    pub release_ms: f32,
    /// Input gain multiplier, 0.1..=4.
    pub sensitivity: f32,
    /// Normalise the spectrum to its own recent peak.
    pub auto_gain: bool,
    /// Lowest displayed frequency, in hertz.
    pub freq_start_hz: f32,
    /// Highest displayed frequency, in hertz.
    pub freq_end_hz: f32,
    /// Space bins logarithmically along the display axis.
    pub logarithmic: bool,
    /// Draw the second channel when the source has one.
    pub stereo: bool,
    /// Mirror the drawing around the centre.
    pub mirror: bool,
    /// Bar direction.
    pub orientation: VisualizerOrientation,
    /// Anchor inside the surface.
    pub position: VisualizerPosition,
    /// Horizontal offset, -1..=1 of the surface width.
    pub offset_x: f32,
    /// Vertical offset, -1..=1 of the surface height.
    pub offset_y: f32,
    /// Overall drawing scale, 0.2..=1.
    pub scale: f32,
    /// Main colour, sRGB `0..=1`. The shader writes into an sRGB target, so these are the
    /// values a design tool shows, not linear-light values.
    pub primary: [f32; 3],
    /// Accent colour, sRGB `0..=1`.
    pub secondary: [f32; 3],
    /// Tint toward album-art colours when the caller supplies them.
    pub album_art: bool,
    /// Background opacity, 0 = transparent, 1 = the chosen dark backdrop.
    pub background_alpha: f32,
    /// Glow amount, 0..=1.
    pub glow: f32,
    /// Edge softness, 0..=1.
    pub edge_softness: f32,
    /// Requested refresh rate.
    pub refresh_hz: u32,
    /// Render quality.
    pub quality: Quality,
    /// Motion amount, 0..=1. Zero freezes animation but not the levels.
    pub motion: f32,
    /// Draw nothing when the source is silent.
    pub hide_on_silence: bool,
}

impl Default for VisualizerSettings {
    fn default() -> Self {
        Self {
            style: VisualizerStyle::ClassicBars,
            bar_count: 64,
            bar_width: 0.72,
            bar_spacing: 0.28,
            corner_radius: 0.25,
            peak_hold_ms: 700.0,
            peak_decay: 0.9,
            attack_ms: 12.0,
            release_ms: 180.0,
            sensitivity: 1.0,
            auto_gain: true,
            freq_start_hz: 30.0,
            freq_end_hz: 16_000.0,
            logarithmic: true,
            stereo: true,
            mirror: false,
            orientation: VisualizerOrientation::Vertical,
            position: VisualizerPosition::Bottom,
            offset_x: 0.0,
            offset_y: 0.0,
            scale: 0.9,
            primary: [0.03, 0.85, 0.91],
            secondary: [0.66, 0.32, 0.84],
            album_art: false,
            background_alpha: 0.35,
            glow: 0.35,
            edge_softness: 0.35,
            refresh_hz: 60,
            quality: Quality::Balanced,
            motion: 0.7,
            hide_on_silence: false,
        }
    }
}

impl VisualizerSettings {
    /// The starter settings for a style.
    ///
    /// Styles that read better with fewer bars (orbs, meters, scopes) get their own
    /// counts and colours; the rest share the defaults.
    #[must_use]
    pub fn for_style(style: VisualizerStyle) -> Self {
        let mut settings = Self {
            style,
            ..Self::default()
        };
        match style {
            VisualizerStyle::ClassicBars | VisualizerStyle::MirrorBars => {
                settings.secondary = [1.00, 0.52, 0.22];
            }
            VisualizerStyle::PeakMatrix | VisualizerStyle::LedMatrix => {
                settings.bar_count = 24;
                settings.corner_radius = 0.0;
                settings.primary = [0.03, 0.85, 0.91];
                settings.secondary = [1.00, 0.52, 0.22];
                settings.glow = 0.5;
            }
            VisualizerStyle::PlasmaThread | VisualizerStyle::SpectrumRibbon => {
                settings.bar_count = 96;
                settings.primary = [0.66, 0.32, 0.84];
                settings.secondary = [0.03, 0.85, 0.91];
                settings.glow = 0.6;
            }
            VisualizerStyle::PulseOrb | VisualizerStyle::CircularSpectrum => {
                settings.bar_count = 72;
                settings.primary = [1.00, 0.52, 0.22];
                settings.secondary = [0.03, 0.85, 0.91];
                settings.position = VisualizerPosition::Center;
            }
            VisualizerStyle::Waveform
            | VisualizerStyle::StereoScope
            | VisualizerStyle::PhaseScope => {
                settings.bar_count = 64;
                settings.position = VisualizerPosition::Center;
                settings.primary = [0.03, 0.85, 0.91];
                settings.secondary = [0.95, 0.31, 0.48];
                settings.glow = 0.45;
            }
            VisualizerStyle::MountainArea | VisualizerStyle::AuroraSpectrum => {
                settings.bar_count = 80;
                settings.primary = [0.03, 0.85, 0.91];
                settings.secondary = [0.66, 0.32, 0.84];
                settings.glow = 0.55;
            }
            VisualizerStyle::Waterfall => {
                settings.bar_count = 72;
                settings.primary = [0.03, 0.85, 0.91];
                settings.secondary = [1.00, 0.52, 0.22];
                settings.background_alpha = 0.6;
            }
            VisualizerStyle::VuMeter => {
                settings.bar_count = 32;
                settings.corner_radius = 0.1;
                settings.primary = [0.25, 0.95, 0.45];
                settings.secondary = [0.95, 0.30, 0.25];
                settings.position = VisualizerPosition::Bottom;
                settings.mirror = true;
            }
            VisualizerStyle::ParticleSpectrum => {
                settings.bar_count = 48;
                settings.primary = [1.00, 0.52, 0.22];
                settings.secondary = [0.66, 0.32, 0.84];
                settings.glow = 0.7;
            }
        }
        settings
    }

    /// Clamps every value into its supported range.
    ///
    /// # Errors
    ///
    /// Returns a message naming the first non-finite field. NaN and infinity are
    /// rejected instead of clamped: a NaN uniform is not a value the user chose.
    pub fn sanitised(mut self) -> Result<Self, String> {
        for (name, value) in [
            ("barWidth", self.bar_width),
            ("barSpacing", self.bar_spacing),
            ("cornerRadius", self.corner_radius),
            ("peakHoldMs", self.peak_hold_ms),
            ("peakDecay", self.peak_decay),
            ("attackMs", self.attack_ms),
            ("releaseMs", self.release_ms),
            ("sensitivity", self.sensitivity),
            ("freqStartHz", self.freq_start_hz),
            ("freqEndHz", self.freq_end_hz),
            ("offsetX", self.offset_x),
            ("offsetY", self.offset_y),
            ("scale", self.scale),
            ("backgroundAlpha", self.background_alpha),
            ("glow", self.glow),
            ("edgeSoftness", self.edge_softness),
            ("motion", self.motion),
        ] {
            if !value.is_finite() {
                return Err(format!("{name} must be a finite number"));
            }
        }
        for (name, colour) in [("primary", self.primary), ("secondary", self.secondary)] {
            if !colour.iter().all(|value| value.is_finite()) {
                return Err(format!("{name} must be finite RGB values"));
            }
        }

        self.bar_count = self.bar_count.clamp(4, MAX_VISUALIZER_BARS as u32);
        self.bar_width = self.bar_width.clamp(0.1, 1.0);
        self.bar_spacing = self.bar_spacing.clamp(0.0, 0.6);
        self.corner_radius = self.corner_radius.clamp(0.0, 0.5);
        self.peak_hold_ms = self.peak_hold_ms.clamp(0.0, 5_000.0);
        self.peak_decay = self.peak_decay.clamp(0.05, 20.0);
        self.attack_ms = self.attack_ms.clamp(0.0, 1_000.0);
        self.release_ms = self.release_ms.clamp(1.0, 4_000.0);
        self.sensitivity = self.sensitivity.clamp(0.1, 4.0);
        self.freq_start_hz = self.freq_start_hz.clamp(20.0, 2_000.0);
        self.freq_end_hz = self.freq_end_hz.clamp(self.freq_start_hz + 100.0, 24_000.0);
        self.offset_x = self.offset_x.clamp(-1.0, 1.0);
        self.offset_y = self.offset_y.clamp(-1.0, 1.0);
        self.scale = self.scale.clamp(0.2, 1.0);
        for colour in [&mut self.primary, &mut self.secondary] {
            for channel in colour.iter_mut() {
                *channel = channel.clamp(0.0, 1.0);
            }
        }
        self.background_alpha = self.background_alpha.clamp(0.0, 1.0);
        self.glow = self.glow.clamp(0.0, 1.0);
        self.edge_softness = self.edge_softness.clamp(0.0, 1.0);
        self.motion = self.motion.clamp(0.0, 1.0);
        if !matches!(self.refresh_hz, 15 | 24 | 30 | 60) {
            self.refresh_hz = 60;
        }
        Ok(self)
    }

    /// The frame interval implied by `refresh_hz`.
    #[must_use]
    pub fn frame_interval(&self) -> std::time::Duration {
        let hz = u64::from(self.refresh_hz.max(1));
        std::time::Duration::from_micros(1_000_000 / hz)
    }
}

/// One audio frame in the units the visualizer draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisualizerInput {
    /// Log-spaced spectrum, `0..=1`.
    pub spectrum: [f32; VISUALIZER_SPECTRUM_BINS],
    /// How many spectrum entries are valid.
    pub spectrum_bins: u16,
    /// Time-domain samples, `-1..=1`.
    pub waveform: [f32; VISUALIZER_WAVEFORM_SAMPLES],
    /// RMS level, `0..=1`.
    pub level_rms: f32,
    /// Peak level, `0..=1`.
    pub level_peak: f32,
    /// Six broad bands, `0..=1`.
    pub bands: [f32; 6],
    /// Onset strength, `0..=1`.
    pub onset: f32,
    /// Stereo channel count the capture path analysed: 1 for the mono mix, 2 when a
    /// stereo source is available, 0 when there is no audio at all.
    pub channels: u16,
    /// Whether the frame is silent.
    pub silent: bool,
}

impl Default for VisualizerInput {
    fn default() -> Self {
        Self::silent()
    }
}

impl VisualizerInput {
    /// A frame with no signal.
    #[must_use]
    pub const fn silent() -> Self {
        Self {
            spectrum: [0.0; VISUALIZER_SPECTRUM_BINS],
            spectrum_bins: 0,
            waveform: [0.0; VISUALIZER_WAVEFORM_SAMPLES],
            level_rms: 0.0,
            level_peak: 0.0,
            bands: [0.0; 6],
            onset: 0.0,
            channels: 0,
            silent: true,
        }
    }

    /// The valid spectrum bins.
    #[must_use]
    pub fn spectrum_len(&self) -> usize {
        usize::from(self.spectrum_bins).min(VISUALIZER_SPECTRUM_BINS)
    }

    /// Clamps every value into `0..=1` (or `-1..=1` for the waveform) and rejects a
    /// frame that is not finite.
    ///
    /// # Errors
    ///
    /// Returns a message when a value is NaN or infinite.
    pub fn sanitised(&self) -> Result<Self, String> {
        let mut clean = *self;
        for (name, value) in [
            ("levelRms", self.level_rms),
            ("levelPeak", self.level_peak),
            ("onset", self.onset),
        ] {
            if !value.is_finite() {
                return Err(format!("{name} must be finite"));
            }
        }
        clean.spectrum_bins = self.spectrum_bins.min(VISUALIZER_SPECTRUM_BINS as u16);
        let bins = clean.spectrum_len();
        for slot in clean.spectrum[..bins].iter_mut() {
            if !slot.is_finite() {
                return Err("spectrum contains a non-finite value".to_owned());
            }
            *slot = slot.clamp(0.0, 1.0);
        }
        for slot in clean.waveform.iter_mut() {
            if !slot.is_finite() {
                return Err("waveform contains a non-finite value".to_owned());
            }
            *slot = slot.clamp(-1.0, 1.0);
        }
        for slot in clean.bands.iter_mut() {
            if !slot.is_finite() {
                return Err("bands contain a non-finite value".to_owned());
            }
            *slot = slot.clamp(0.0, 1.0);
        }
        clean.level_rms = self.level_rms.clamp(0.0, 1.0);
        clean.level_peak = self.level_peak.clamp(0.0, 1.0);
        clean.onset = self.onset.clamp(0.0, 1.0);
        clean.channels = self.channels.min(2);
        Ok(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_exactly_sixteen_distinct_styles() {
        let mut labels: Vec<&str> = VisualizerStyle::ALL.iter().map(|s| s.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), VISUALIZER_STYLE_COUNT);
        for (index, style) in VisualizerStyle::ALL.iter().enumerate() {
            assert_eq!(style.index(), index as u32, "{style:?} index");
        }
    }

    #[test]
    fn every_starter_preset_is_valid() {
        for style in VisualizerStyle::ALL {
            let settings = VisualizerSettings::for_style(style);
            let clean = settings.clone().sanitised().expect("preset is valid");
            assert_eq!(clean, settings, "{style:?} preset was changed by sanitise");
        }
    }

    #[test]
    fn non_finite_settings_are_rejected() {
        let settings = VisualizerSettings {
            glow: f32::NAN,
            ..VisualizerSettings::default()
        };
        let error = settings.sanitised().expect_err("NaN glow");
        assert!(error.contains("glow"), "{error}");
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let settings = VisualizerSettings {
            bar_count: 10_000,
            bar_width: 9.0,
            scale: 0.0,
            sensitivity: 0.0,
            freq_start_hz: 10.0,
            freq_end_hz: 10.0,
            refresh_hz: 17,
            primary: [-1.0, 2.0, 0.5],
            ..VisualizerSettings::default()
        }
        .sanitised()
        .expect("clamped");
        assert_eq!(settings.bar_count, MAX_VISUALIZER_BARS as u32);
        assert_eq!(settings.bar_width, 1.0);
        assert_eq!(settings.scale, 0.2);
        assert_eq!(settings.sensitivity, 0.1);
        assert!(settings.freq_end_hz > settings.freq_start_hz);
        assert_eq!(settings.refresh_hz, 60);
        assert_eq!(settings.primary, [0.0, 1.0, 0.5]);
    }

    #[test]
    fn settings_round_trip_through_json() {
        let settings = VisualizerSettings::for_style(VisualizerStyle::Waterfall);
        let json = serde_json::to_string(&settings).expect("serialise");
        let back: VisualizerSettings = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(settings, back);
    }

    #[test]
    fn a_frame_with_a_nan_is_refused() {
        let mut input = VisualizerInput::silent();
        input.spectrum_bins = 64;
        input.spectrum[3] = f32::NAN;
        assert!(input.sanitised().is_err());
    }

    #[test]
    fn a_frame_is_clamped_to_unit_range() {
        let mut input = VisualizerInput::silent();
        input.spectrum_bins = 8;
        input.spectrum[0] = 4.0;
        input.waveform[0] = -3.0;
        input.level_rms = 2.0;
        let clean = input.sanitised().expect("clamped");
        assert_eq!(clean.spectrum[0], 1.0);
        assert_eq!(clean.waveform[0], -1.0);
        assert_eq!(clean.level_rms, 1.0);
    }

    #[test]
    fn only_the_two_channel_styles_need_stereo() {
        for style in VisualizerStyle::ALL {
            assert_eq!(
                style.needs_stereo(),
                matches!(
                    style,
                    VisualizerStyle::StereoScope | VisualizerStyle::PhaseScope
                )
            );
        }
    }
}
