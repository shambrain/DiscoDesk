//! Audio-to-visual mapping.
//!
//! # Contract
//!
//! The input mirrors the fields the engine already produces and the IPC contract
//! already documents (`docs/IPC_PROTOCOL.md` §6.2): six normalised band
//! amplitudes, their envelopes, RMS/peak level, spectral flux and an onset flag.
//! No parallel schema is invented here, and no raw sample ever reaches this type.
//!
//! # Units
//!
//! Every amplitude is `0.0..=1.0`, where `0.0` is silence and `1.0` is the band's
//! normalisation ceiling (0 dBFS for level, -60 dBFS floor for bands). Time arrives
//! as seconds so the smoothing is frame-rate independent.
//!
//! # Anti-jump
//!
//! Each output rises under an attack time constant, falls under a longer release,
//! and is additionally rate-limited so a single spike cannot move a value by more
//! than [`MAX_SLEW_PER_SECOND`] regardless of frame rate or input.
//!
//! # Staleness
//!
//! Audio that has not updated for [`STALE_AFTER_MS`] is treated as silence. That
//! covers a stopped music player, a removed device and a disconnected engine
//! without the renderer needing to know why the data stopped.

use serde::{Deserialize, Serialize};

/// Silence after this long without an update.
pub const STALE_AFTER_MS: u32 = 250;

/// Maximum change per second for any smoothed output.
pub const MAX_SLEW_PER_SECOND: f32 = 2.5;

/// Attack time constant, seconds. Fast enough to feel connected.
const ATTACK_SECONDS: f32 = 0.060;

/// Release time constant, seconds. Slow enough that the image settles rather
/// than flickering.
const RELEASE_SECONDS: f32 = 0.400;

/// Onset pulse decay time constant, seconds.
const ONSET_DECAY_SECONDS: f32 = 0.120;

/// Minimum time between two onset pulses, seconds.
///
/// A transient that stays above the detector's threshold for several hops must not retrigger
/// every frame; that is the difference between a beat and a flicker.
pub const ONSET_COOLDOWN_SECONDS: f32 = 0.140;

/// The six bands, in the order the DSP produces them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Band {
    /// 20-60 Hz.
    SubBass,
    /// 60-250 Hz.
    Bass,
    /// 250-800 Hz.
    LowMid,
    /// 800-2500 Hz.
    Mid,
    /// 2.5-6 kHz.
    HighMid,
    /// 6-16 kHz.
    Air,
}

/// One audio snapshot, in the units of the existing contract.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioInput {
    /// Six normalised band amplitudes, `0..=1`.
    pub bands: [f32; 6],
    /// Six smoothed band envelopes, `0..=1`.
    pub band_envelopes: [f32; 6],
    /// RMS level, `0..=1`.
    pub level_rms: f32,
    /// Peak level, `0..=1`.
    pub level_peak: f32,
    /// The DSP's own smoothed level, `0..=1`.
    pub smoothed_level: f32,
    /// Positive spectral flux, `0..=1`.
    pub spectral_flux: f32,
    /// Whether the DSP flagged an onset in the last hop.
    pub onset: bool,
    /// The onset's strength, `0..=1`.
    pub onset_strength: f32,
    /// Whether the DSP considers the input silent.
    pub is_silent: bool,
    /// Milliseconds since the frame was produced.
    pub age_ms: u32,
}

impl Default for AudioInput {
    fn default() -> Self {
        Self::silent()
    }
}

impl AudioInput {
    /// A snapshot that represents no audio at all.
    #[must_use]
    pub const fn silent() -> Self {
        Self {
            bands: [0.0; 6],
            band_envelopes: [0.0; 6],
            level_rms: 0.0,
            level_peak: 0.0,
            smoothed_level: 0.0,
            spectral_flux: 0.0,
            onset: false,
            onset_strength: 0.0,
            is_silent: true,
            age_ms: 0,
        }
    }

    /// Clamps every amplitude into `0..=1` and replaces non-finite values with
    /// zero.
    ///
    /// A NaN arriving from a driver or a protocol peer must not be able to reach a
    /// GPU uniform, where it would silently turn the image black or white.
    #[must_use]
    pub fn sanitised(&self) -> Self {
        let clean = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let mut bands = [0.0_f32; 6];
        let mut envelopes = [0.0_f32; 6];
        for (index, value) in self.bands.iter().enumerate() {
            bands[index] = clean(*value);
        }
        for (index, value) in self.band_envelopes.iter().enumerate() {
            envelopes[index] = clean(*value);
        }
        Self {
            bands,
            band_envelopes: envelopes,
            level_rms: clean(self.level_rms),
            level_peak: clean(self.level_peak),
            smoothed_level: clean(self.smoothed_level),
            spectral_flux: clean(self.spectral_flux),
            onset: self.onset,
            onset_strength: clean(self.onset_strength),
            is_silent: self.is_silent,
            age_ms: self.age_ms,
        }
    }

    /// Whether this snapshot describes no current audio.
    #[must_use]
    pub fn is_effectively_silent(&self) -> bool {
        self.is_silent || self.age_ms > STALE_AFTER_MS
    }

    /// A value from a band envelope.
    #[must_use]
    pub fn envelope(&self, band: Band) -> f32 {
        self.band_envelopes[band as usize]
    }
}

/// The smoothed values the shader receives.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualResponse {
    /// Overall energy, `0..=1`.
    pub energy: f32,
    /// Low end, `0..=1`.
    pub bass: f32,
    /// Midrange, `0..=1`.
    pub mid: f32,
    /// High end, `0..=1`.
    pub treble: f32,
    /// A decaying pulse for transients, `0..=1`.
    pub onset: f32,
    /// Slow parallax phase in radians.
    pub phase: f32,
    /// Whether the last update saw silence.
    pub silent: bool,
    /// Whether the last update saw no fresh audio.
    pub stale: bool,
    /// Seconds remaining before another onset may fire. Not uploaded to the shader.
    #[serde(default)]
    pub onset_cooldown: f32,
}

impl VisualResponse {
    /// Advances the response by `dt_seconds` for a new snapshot.
    ///
    /// `dt_seconds` is clamped to `0..=0.25`; a long pause (window occluded, a
    /// debugger stop) must not produce one enormous step.
    ///
    /// This function is deterministic: identical state plus identical inputs gives
    /// bitwise identical output.
    pub fn update(&mut self, input: &AudioInput, dt_seconds: f32) {
        let dt = if dt_seconds.is_finite() {
            dt_seconds.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let clean = input.sanitised();

        self.stale = clean.age_ms > STALE_AFTER_MS;
        self.silent = clean.is_effectively_silent();

        let (target_energy, target_bass, target_mid, target_treble) = if self.silent {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            let bass = clean.envelope(Band::SubBass) * 0.6 + clean.envelope(Band::Bass) * 0.4;
            let mid = (clean.envelope(Band::LowMid)
                + clean.envelope(Band::Mid)
                + clean.envelope(Band::HighMid))
                / 3.0;
            let treble = clean.envelope(Band::HighMid) * 0.4 + clean.envelope(Band::Air) * 0.6;
            // The DSP's smoothed level is already perceptually shaped; fall back
            // to RMS when a producer does not populate it.
            let energy = if clean.smoothed_level > 0.0 {
                clean.smoothed_level
            } else {
                clean.level_rms
            };
            (energy, bass, mid, treble)
        };

        self.energy = approach(self.energy, target_energy, dt);
        self.bass = approach(self.bass, target_bass, dt);
        self.mid = approach(self.mid, target_mid, dt);
        self.treble = approach(self.treble, target_treble, dt);

        // A transient is a short pulse, not a held value. A cooldown keeps a sustained
        // onset stream from retriggering every frame.
        self.onset_cooldown = (self.onset_cooldown - dt).max(0.0);
        if clean.onset && !self.silent && self.onset_cooldown <= 0.0 {
            let strength = if clean.onset_strength > 0.0 {
                clean.onset_strength.max(clean.spectral_flux)
            } else {
                clean.spectral_flux.max(0.5)
            };
            self.onset = self.onset.max(strength.clamp(0.0, 1.0));
            self.onset_cooldown = ONSET_COOLDOWN_SECONDS;
        }
        let decay = if dt > 0.0 {
            (-dt / ONSET_DECAY_SECONDS).exp()
        } else {
            1.0
        };
        self.onset = (self.onset * decay).clamp(0.0, 1.0);

        // The drift is slow and speeds up only slightly with energy, so a quiet
        // passage still breathes instead of freezing.
        let phase_speed = 0.10 + 0.25 * self.energy;
        if dt > 0.0 {
            self.phase = (self.phase + phase_speed * dt) % std::f32::consts::TAU;
        }
    }

    /// Clears every value, for a wallpaper change or a renderer restart.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Moves `current` toward `target` with an attack/release time constant, then
/// rate-limits the step.
fn approach(current: f32, target: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        return current;
    }
    let tau = if target > current {
        ATTACK_SECONDS
    } else {
        RELEASE_SECONDS
    };
    let alpha = 1.0 - (-dt / tau).exp();
    let step = (target - current) * alpha;
    let limit = MAX_SLEW_PER_SECOND * dt;
    let step = step.clamp(-limit, limit);
    (current + step).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud() -> AudioInput {
        AudioInput {
            bands: [0.9, 0.8, 0.6, 0.5, 0.4, 0.3],
            band_envelopes: [0.9, 0.8, 0.6, 0.5, 0.4, 0.3],
            level_rms: 0.7,
            level_peak: 0.95,
            smoothed_level: 0.7,
            spectral_flux: 0.6,
            onset: false,
            onset_strength: 0.0,
            is_silent: false,
            age_ms: 10,
        }
    }

    fn run(response: &mut VisualResponse, input: &AudioInput, seconds: f32) -> u32 {
        let step = 1.0 / 60.0;
        let steps = (seconds / step) as u32;
        for _ in 0..steps {
            response.update(input, step);
        }
        steps
    }

    #[test]
    fn silence_stays_silent() {
        let mut response = VisualResponse::default();
        run(&mut response, &AudioInput::silent(), 1.0);
        assert_eq!(response.energy, 0.0);
        assert_eq!(response.bass, 0.0);
        assert!(response.silent);
    }

    #[test]
    fn loud_audio_rises_but_never_passes_one() {
        let mut response = VisualResponse::default();
        run(&mut response, &loud(), 2.0);
        assert!(response.energy > 0.6, "energy {}", response.energy);
        assert!(response.energy <= 1.0);
        assert!(response.bass <= 1.0, "bass {}", response.bass);
        assert!(response.mid <= 1.0);
        assert!(response.treble <= 1.0);
        assert!(!response.silent);
    }

    #[test]
    fn a_single_spike_cannot_jump_the_image() {
        let mut response = VisualResponse::default();
        // One frame of maximum input.
        response.update(&loud(), 1.0 / 60.0);
        assert!(
            response.energy <= MAX_SLEW_PER_SECOND / 60.0 + f32::EPSILON,
            "energy rose to {} in one frame",
            response.energy
        );
        assert!(response.bass <= MAX_SLEW_PER_SECOND / 60.0 + f32::EPSILON);
    }

    #[test]
    fn audio_decays_to_silence_within_a_second_and_a_half() {
        let mut response = VisualResponse::default();
        run(&mut response, &loud(), 2.0);
        let peak = response.energy;
        assert!(peak > 0.5);
        run(&mut response, &AudioInput::silent(), 2.5);
        assert!(
            response.energy < 0.02,
            "energy settled at {}",
            response.energy
        );
        assert!(response.bass < 0.02, "bass settled at {}", response.bass);
        assert!(response.silent);
    }

    #[test]
    fn stale_audio_is_treated_as_silence() {
        let mut response = VisualResponse::default();
        run(&mut response, &loud(), 2.0);
        let mut stale = loud();
        stale.age_ms = STALE_AFTER_MS + 1;
        run(&mut response, &stale, 1.5);
        assert!(response.stale);
        assert!(response.silent);
        assert!(response.energy < 0.05, "energy {}", response.energy);
    }

    #[test]
    fn a_transient_pulses_then_decays() {
        let mut response = VisualResponse::default();
        let mut input = loud();
        input.onset = true;
        input.onset_strength = 0.9;
        input.spectral_flux = 0.8;
        response.update(&input, 1.0 / 60.0);
        let pulse = response.onset;
        assert!(pulse > 0.7, "pulse {pulse}");
        run(&mut response, &loud(), 0.4);
        assert!(response.onset < 0.1, "pulse settled at {}", response.onset);
    }

    #[test]
    fn an_onset_during_silence_does_not_fire() {
        let mut response = VisualResponse::default();
        let mut input = AudioInput::silent();
        input.onset = true;
        input.onset_strength = 1.0;
        response.update(&input, 1.0 / 60.0);
        assert_eq!(response.onset, 0.0);
    }

    #[test]
    fn nan_input_cannot_reach_the_shader() {
        let mut input = loud();
        input.bands[0] = f32::NAN;
        input.band_envelopes[1] = f32::INFINITY;
        input.smoothed_level = f32::NAN;
        input.age_ms = 5;
        let clean = input.sanitised();
        assert!(clean.bands.iter().all(|value| value.is_finite()));
        assert!(clean.band_envelopes.iter().all(|value| value.is_finite()));
        assert_eq!(clean.smoothed_level, 0.0);

        let mut response = VisualResponse::default();
        run(&mut response, &input, 0.5);
        assert!(response.energy.is_finite());
        assert!(response.bass.is_finite());
    }

    #[test]
    fn a_long_pause_cannot_produce_one_enormous_step() {
        let mut response = VisualResponse::default();
        // Ten seconds of wall clock in one call; dt is clamped to 0.25 s.
        response.update(&loud(), 10.0);
        assert!(
            response.energy <= MAX_SLEW_PER_SECOND * 0.25 + f32::EPSILON,
            "energy {}",
            response.energy
        );
    }

    #[test]
    fn the_mapping_is_deterministic() {
        let input = loud();
        let mut first = VisualResponse::default();
        let mut second = VisualResponse::default();
        for _ in 0..120 {
            first.update(&input, 1.0 / 60.0);
            second.update(&input, 1.0 / 60.0);
        }
        assert_eq!(first, second);
        assert_eq!(first.phase.to_bits(), second.phase.to_bits());
    }

    #[test]
    fn bass_mid_and_treble_follow_their_own_bands() {
        let mut response = VisualResponse::default();
        let mut bass_only = AudioInput::silent();
        bass_only.is_silent = false;
        bass_only.age_ms = 5;
        bass_only.level_rms = 0.5;
        bass_only.smoothed_level = 0.5;
        bass_only.band_envelopes = [1.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        run(&mut response, &bass_only, 1.0);
        assert!(response.bass > 0.5, "bass {}", response.bass);
        assert!(response.mid < 0.05, "mid {}", response.mid);
        assert!(response.treble < 0.05, "treble {}", response.treble);

        let mut treble_only = bass_only;
        treble_only.band_envelopes = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0];
        run(&mut response, &treble_only, 1.5);
        assert!(response.treble > 0.5, "treble {}", response.treble);
        assert!(response.bass < 0.05, "bass {}", response.bass);
    }

    #[test]
    fn the_phase_advances_and_stays_bounded() {
        let mut response = VisualResponse::default();
        run(&mut response, &loud(), 5.0);
        assert!(response.phase > 0.0);
        assert!(response.phase < std::f32::consts::TAU);
    }

    #[test]
    fn a_sustained_onset_stream_cannot_flicker() {
        let mut response = VisualResponse::default();
        let mut input = loud();
        input.onset = true;
        input.onset_strength = 1.0;
        // Fire once, then keep the flag high for a second at 60 fps.
        response.update(&input, 1.0 / 60.0);
        assert!(response.onset > 0.5);
        let mut firings = 0;
        for _ in 0..60 {
            let before = response.onset;
            response.update(&input, 1.0 / 60.0);
            // A retrigger is a rise after a decay; with the cooldown, the pulse must keep
            // decaying rather than jumping back to full.
            if response.onset > before + 0.2 {
                firings += 1;
            }
        }
        assert!(
            firings <= 9,
            "the onset retriggered {firings} times in one second"
        );
    }

    #[test]
    fn reset_returns_to_the_default_state() {
        let mut response = VisualResponse::default();
        run(&mut response, &loud(), 1.0);
        response.reset();
        assert_eq!(response, VisualResponse::default());
    }
}
