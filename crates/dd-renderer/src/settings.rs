//! Renderer settings, their limits, and the derived motion budget.
//!
//! # Why every control is bounded
//!
//! This is a desktop wallpaper the user looks at for hours. The settings exist to
//! keep the result calm, so each one has a hard range, NaN is refused, and
//! `reduced_motion` can only ever *subtract* motion. A settings value can never
//! produce a violent result, whichever combination arrives from the UI or from a
//! package file.
//!
//! # Session versus persistence
//!
//! These values are runtime state at Gate 2; nothing is written to disk yet, so a
//! restart returns to the defaults. Persistence belongs with the preset and
//! package work in a later gate.

use serde::{Deserialize, Serialize};

/// Render quality, which controls the preview texture size and the frame budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Quality {
    /// Smallest preview, lowest cost. Useful on a laptop on battery.
    Low,
    /// The default: a crisp preview without dominating the GPU.
    Balanced,
    /// Full-size preview for a visual review.
    High,
}

impl Quality {
    /// The preview size this quality asks for, as a long edge in pixels.
    #[must_use]
    pub const fn long_edge(self) -> u32 {
        match self {
            Self::Low => 640,
            Self::Balanced => 1280,
            Self::High => 1920,
        }
    }
}

/// Everything the Studio can change about how the wallpaper moves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderSettings {
    /// Master switch for motion. `false` renders a still frame.
    pub motion_enabled: bool,
    /// Reduce motion: removes parallax, breathing and particles entirely.
    pub reduced_motion: bool,
    /// Overall reaction to audio, 0..=1.
    pub intensity: f32,
    /// How far the depth map may shift the image, 0..=1.
    pub parallax: f32,
    /// Slow scale/offset drift, 0..=1.
    pub breathing: f32,
    /// Particle density, 0..=1.
    pub particles: f32,
    /// Preview frames per second. One of 15, 24, 30, 60.
    pub frame_rate_limit: u32,
    /// Preview quality.
    pub quality: Quality,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            motion_enabled: true,
            reduced_motion: false,
            // Deliberately conservative: a wallpaper that visibly pulses is a
            // failed wallpaper, and these are the values a fresh install gets.
            intensity: 0.45,
            parallax: 0.35,
            breathing: 0.30,
            particles: 0.25,
            frame_rate_limit: 60,
            quality: Quality::Balanced,
        }
    }
}

/// The frame-rate values a settings change may select.
pub const FRAME_RATE_CHOICES: [u32; 4] = [15, 24, 30, 60];

/// The motion actually applied, after every switch and clamp.
///
/// Separate from [`RenderSettings`] so the mapping and the shader can depend on a
/// value that is already guaranteed to be in range and already zeroed by
/// `reduced_motion`. Nothing downstream has to re-check a switch.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MotionBudget {
    /// Parallax displacement, in fractions of the image. 0..=0.02.
    pub parallax: f32,
    /// Breathing amplitude, in fractions of the image. 0..=0.01.
    pub breathing: f32,
    /// Particle amount, 0..=1.
    pub particles: f32,
    /// Audio gain, 0..=1.
    pub audio_gain: f32,
    /// Whether anything moves at all.
    pub any_motion: bool,
}

impl RenderSettings {
    /// Clamps every value into its supported range and rejects what cannot be
    /// represented.
    ///
    /// # Errors
    ///
    /// Returns a message when a numeric field is NaN or infinite, because a NaN
    /// uniform would poison the shader's maths rather than visibly fail.
    pub fn sanitised(mut self) -> Result<Self, String> {
        for (name, value) in [
            ("intensity", self.intensity),
            ("parallax", self.parallax),
            ("breathing", self.breathing),
            ("particles", self.particles),
        ] {
            if !value.is_finite() {
                return Err(format!("{name} must be a finite number, got {value}"));
            }
        }
        self.intensity = self.intensity.clamp(0.0, 1.0);
        self.parallax = self.parallax.clamp(0.0, 1.0);
        self.breathing = self.breathing.clamp(0.0, 1.0);
        self.particles = self.particles.clamp(0.0, 1.0);
        if !FRAME_RATE_CHOICES.contains(&self.frame_rate_limit) {
            self.frame_rate_limit = Self::default().frame_rate_limit;
        }
        Ok(self)
    }

    /// The motion this configuration permits.
    ///
    /// The maximum parallax is 2% of the image and the maximum breathing is 1%.
    /// Those caps are what keep a 4K wallpaper from sliding around: they are small
    /// on purpose and are the numbers that were visually reviewed.
    #[must_use]
    pub fn motion_budget(&self) -> MotionBudget {
        if !self.motion_enabled {
            return MotionBudget::default();
        }
        if self.reduced_motion {
            // Reduced motion keeps a whisper of audio-driven light but no
            // displacement: a user asking for less motion still sees the audio
            // is connected.
            return MotionBudget {
                parallax: 0.0,
                breathing: 0.0,
                particles: 0.0,
                audio_gain: 0.12 * self.intensity,
                any_motion: false,
            };
        }
        MotionBudget {
            parallax: 0.020 * self.parallax * self.intensity,
            breathing: 0.010 * self.breathing * self.intensity,
            // Particles, like every other effect, are off at zero intensity.
            particles: self.particles * self.intensity,
            audio_gain: self.intensity,
            any_motion: true,
        }
    }

    /// Minimum interval between rendered frames for the current limit.
    #[must_use]
    pub fn frame_interval(&self) -> std::time::Duration {
        let limit = if self.frame_rate_limit == 0 {
            Self::default().frame_rate_limit
        } else {
            self.frame_rate_limit
        };
        std::time::Duration::from_micros(1_000_000 / u64::from(limit))
    }

    /// The preview size for the given source aspect ratio.
    ///
    /// The long edge comes from the quality level and the short edge follows the
    /// image, so the preview never letterboxes and never stretches. Both edges are
    /// even and within the texture limits the renderer declares.
    #[must_use]
    pub fn preview_size(&self, source_width: u32, source_height: u32) -> (u32, u32) {
        let source_width = source_width.max(1);
        let source_height = source_height.max(1);
        let long_edge = self.quality.long_edge();
        // Rounded, not truncated: truncation loses a pixel and makes a 3440x1440
        // source produced 534 high instead of the 536 the aspect implies.
        let scaled = |of: u32, by: u32| {
            ((f64::from(long_edge) * f64::from(of) / f64::from(by)).round()) as u32
        };
        let (width, height) = if source_width >= source_height {
            (long_edge, scaled(source_height, source_width))
        } else {
            (scaled(source_width, source_height), long_edge)
        };
        (even_clamp(width), even_clamp(height))
    }
}

/// Even (JPEG chroma subsampling) and within `MIN_EDGE..=MAX_EDGE`.
fn even_clamp(value: u32) -> u32 {
    const MIN_EDGE: u32 = 180;
    const MAX_EDGE: u32 = 3840;
    let clamped = value.clamp(MIN_EDGE, MAX_EDGE);
    clamped & !1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_conservative_and_valid() {
        let settings = RenderSettings::default().sanitised().expect("defaults");
        assert_eq!(settings, RenderSettings::default());
        let budget = settings.motion_budget();
        assert!(budget.parallax <= 0.02, "parallax cap");
        assert!(budget.breathing <= 0.01, "breathing cap");
        assert!(budget.audio_gain <= 1.0);
        assert!(budget.any_motion);
    }

    #[test]
    fn nan_and_infinity_are_refused_rather_than_clamped() {
        let nan = RenderSettings {
            intensity: f32::NAN,
            ..RenderSettings::default()
        };
        assert!(nan.sanitised().is_err());

        let infinite = RenderSettings {
            parallax: f32::INFINITY,
            ..RenderSettings::default()
        };
        assert!(infinite.sanitised().is_err());
    }

    #[test]
    fn out_of_range_values_are_clamped_not_rejected() {
        let settings = RenderSettings {
            intensity: 9.0,
            parallax: -3.0,
            breathing: 2.5,
            particles: 40.0,
            ..RenderSettings::default()
        }
        .sanitised()
        .expect("finite");
        assert_eq!(settings.intensity, 1.0);
        assert_eq!(settings.parallax, 0.0);
        assert_eq!(settings.breathing, 1.0);
        assert_eq!(settings.particles, 1.0);
    }

    #[test]
    fn an_unsupported_frame_rate_falls_back_to_the_default() {
        let settings = RenderSettings {
            frame_rate_limit: 137,
            ..RenderSettings::default()
        }
        .sanitised()
        .expect("finite");
        assert_eq!(settings.frame_rate_limit, 60);
        assert_eq!(
            settings.frame_interval(),
            std::time::Duration::from_micros(16_666)
        );
    }

    #[test]
    fn a_zero_frame_rate_does_not_divide_by_zero() {
        let settings = RenderSettings {
            frame_rate_limit: 0,
            ..RenderSettings::default()
        };
        assert!(settings.frame_interval() > std::time::Duration::ZERO);
    }

    #[test]
    fn motion_disabled_produces_no_motion_at_all() {
        let budget = RenderSettings {
            motion_enabled: false,
            ..RenderSettings::default()
        }
        .motion_budget();
        assert_eq!(budget, MotionBudget::default());
        assert!(!budget.any_motion);
        assert_eq!(budget.parallax, 0.0);
        assert_eq!(budget.particles, 0.0);
        assert_eq!(budget.audio_gain, 0.0);
    }

    #[test]
    fn reduced_motion_removes_displacement_but_keeps_a_hint_of_light() {
        let budget = RenderSettings {
            reduced_motion: true,
            intensity: 1.0,
            parallax: 1.0,
            breathing: 1.0,
            particles: 1.0,
            ..RenderSettings::default()
        }
        .motion_budget();
        assert_eq!(budget.parallax, 0.0);
        assert_eq!(budget.breathing, 0.0);
        assert_eq!(budget.particles, 0.0);
        assert!(!budget.any_motion);
        assert!(budget.audio_gain > 0.0 && budget.audio_gain <= 0.2);
    }

    #[test]
    fn zero_intensity_is_a_still_image_even_with_motion_enabled() {
        let budget = RenderSettings {
            intensity: 0.0,
            ..RenderSettings::default()
        }
        .motion_budget();
        assert_eq!(budget.parallax, 0.0);
        assert_eq!(budget.breathing, 0.0);
        assert_eq!(budget.audio_gain, 0.0);
        assert_eq!(budget.particles, 0.0);
    }

    #[test]
    fn preview_sizes_are_even_and_follow_the_source_aspect() {
        let settings = RenderSettings::default();
        assert_eq!(settings.preview_size(3840, 2160), (1280, 720));
        assert_eq!(settings.preview_size(2160, 3840), (720, 1280));
        assert_eq!(settings.preview_size(3440, 1440), (1280, 536));
        for (width, height) in [(3840, 2160), (1080, 1920), (100, 100)] {
            let (w, h) = settings.preview_size(width, height);
            assert_eq!(w % 2, 0, "{w} is not even");
            assert_eq!(h % 2, 0, "{h} is not even");
            assert!((180..=3840).contains(&w) && (180..=3840).contains(&h));
        }
    }

    #[test]
    fn an_extreme_panorama_stays_within_the_limits() {
        let settings = RenderSettings {
            quality: Quality::High,
            ..RenderSettings::default()
        };
        // The long edge is the quality level; the short edge has a floor so a
        // 30:1 panorama still produces a renderable frame. The shader still covers
        // (crops) rather than stretching, so the floor cannot distort the image.
        let (width, height) = settings.preview_size(12_000, 400);
        assert_eq!(width, 1920);
        assert_eq!(height, 180);
    }

    #[test]
    fn quality_levels_change_the_long_edge() {
        assert_eq!(Quality::Low.long_edge(), 640);
        assert_eq!(Quality::Balanced.long_edge(), 1280);
        assert_eq!(Quality::High.long_edge(), 1920);
    }
}
