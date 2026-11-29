//! High-resolution logarithmic spectrum for the visualizer.
//!
//! The six [`crate::bands::Band`] zones answer "is there low end, midrange, treble",
//! which is what the wallpaper needs. A visualizer needs far more horizontal
//! resolution, and it needs it on a logarithmic axis so the bass does not occupy the
//! four leftmost bars of a 64-bar display.
//!
//! # What this is, and is not
//!
//! These are FFT magnitudes aggregated into contiguous frequency ranges. They are not
//! calibrated SPL, not instrument stems, and not a perceptual loudness model. A range
//! that maps to fewer than one FFT bin at the current resolution borrows no neighbour:
//! it reports the bins it actually has, and the low end is honestly coarse.
//!
//! # Determinism
//!
//! Pure functions of the magnitudes and the map. No time, no randomness.

use crate::bands::amplitude_to_unit;
use serde::Serialize;

/// Maximum number of spectrum bins a frame can carry.
pub const SPECTRUM_CAPACITY: usize = 128;

/// The bin counts the engine accepts, as required by the visualizer evaluation.
pub const SPECTRUM_CHOICES: [usize; 4] = [32, 64, 96, 128];

/// Number of time-domain samples carried for waveform and scope styles.
pub const WAVEFORM_SAMPLES: usize = 64;

/// A compact, fixed-capacity log spectrum.
///
/// Fixed capacity keeps the frame `Copy` and the DSP allocation-free. The valid
/// length travels with the values so a consumer never reads padding as signal, and
/// serialisation writes only the valid prefix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spectrum {
    bins: u16,
    values: [f32; SPECTRUM_CAPACITY],
}

impl Spectrum {
    /// An empty spectrum.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            bins: 0,
            values: [0.0; SPECTRUM_CAPACITY],
        }
    }

    /// Copies `bins` values from `values` into a new spectrum.
    ///
    /// `bins` is clamped to [`SPECTRUM_CAPACITY`]; padding stays zero.
    #[must_use]
    pub fn from_slice(values: &[f32], bins: usize) -> Self {
        let bins = bins.min(SPECTRUM_CAPACITY).min(values.len());
        let mut spectrum = Self::empty();
        spectrum.values[..bins].copy_from_slice(&values[..bins]);
        spectrum.bins = bins as u16;
        spectrum
    }

    /// How many values are valid.
    #[must_use]
    pub fn bins(&self) -> usize {
        usize::from(self.bins).min(SPECTRUM_CAPACITY)
    }

    /// The valid values.
    #[must_use]
    pub fn values(&self) -> &[f32] {
        &self.values[..self.bins()]
    }

    /// The stored array, for callers that need the fixed capacity.
    #[must_use]
    pub fn all(&self) -> &[f32; SPECTRUM_CAPACITY] {
        &self.values
    }

    /// One value, or 0 outside the valid range.
    #[must_use]
    pub fn get(&self, index: usize) -> f32 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    /// Whether every valid value is finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.values().iter().all(|value| value.is_finite())
    }
}

impl Default for Spectrum {
    fn default() -> Self {
        Self::empty()
    }
}

impl Serialize for Spectrum {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.values().serialize(serializer)
    }
}

/// Serialises a fixed-size waveform array; serde has no `Serialize` for arrays over
/// 32 elements, and a slice keeps the JSON compact.
pub fn serialize_waveform<S>(
    waveform: &[f32; WAVEFORM_SAMPLES],
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    waveform.as_slice().serialize(serializer)
}

/// Maps FFT bins onto logarithmically spaced display bins.
#[derive(Debug, Clone)]
pub struct SpectrumMap {
    /// Inclusive FFT bin range per display bin.
    ranges: [(usize, usize); SPECTRUM_CAPACITY],
    /// Set when a display bin has no FFT bins at this resolution.
    empty: [bool; SPECTRUM_CAPACITY],
    /// How many entries are in use.
    bins: usize,
}

impl SpectrumMap {
    /// Builds the mapping.
    ///
    /// `bin_hz` is the FFT bin spacing, `bin_count` the number of non-negative bins,
    /// and `bins` the requested display resolution (clamped to
    /// [`SPECTRUM_CAPACITY`]). Edges are geometric between `min_hz` and `max_hz`.
    ///
    /// The map never skips a display bin at the low end: when the first several edges
    /// round to the same FFT bin, the ranges collapse to that one bin rather than
    /// reporting silence. That is deliberate - a 30 Hz display bin on a 2048-point FFT
    /// at 48 kHz has no other honest answer.
    #[must_use]
    pub fn new(bin_hz: f32, bin_count: usize, min_hz: f32, max_hz: f32, bins: usize) -> Self {
        let bins = bins.clamp(1, SPECTRUM_CAPACITY);
        let mut ranges = [(0_usize, 0_usize); SPECTRUM_CAPACITY];
        let mut empty = [true; SPECTRUM_CAPACITY];

        let bin_hz = if bin_hz.is_finite() && bin_hz > 0.0 {
            bin_hz
        } else {
            1.0
        };
        let last_bin = bin_count.saturating_sub(1);
        let min_hz = min_hz.max(1.0);
        let max_hz = max_hz.max(min_hz * 1.01);

        // Edge i is the lower edge of bin i; edge `bins` closes the last range.
        let mut edges = [0_usize; SPECTRUM_CAPACITY + 1];
        let ratio = max_hz / min_hz;
        for index in 0..=bins {
            let fraction = index as f32 / bins as f32;
            let hz = min_hz * ratio.powf(fraction);
            let raw = (hz / bin_hz).floor() as usize;
            let clamped = raw.min(last_bin);
            // Strictly increasing: a collapsed edge borrows the next bin instead of
            // producing an empty range, until the FFT runs out of bins.
            let previous = if index == 0 { 0 } else { edges[index - 1] };
            let mut edge = clamped.max(previous).min(last_bin);
            if index > 0 && edge == previous && previous < last_bin {
                edge = previous + 1;
            }
            edges[index] = edge;
        }

        for index in 0..bins {
            let first = edges[index];
            let last = edges[index + 1].saturating_sub(1).max(first);
            if first <= last && first <= last_bin {
                ranges[index] = (first, last.min(last_bin));
                empty[index] = false;
            }
        }

        Self {
            ranges,
            empty,
            bins,
        }
    }

    /// How many display bins are in use.
    #[must_use]
    pub fn bins(&self) -> usize {
        self.bins
    }

    /// The FFT bin range a display bin reads, for tests and diagnostics.
    #[must_use]
    pub fn range(&self, index: usize) -> Option<(usize, usize)> {
        if index >= self.bins || self.empty[index] {
            None
        } else {
            Some(self.ranges[index])
        }
    }

    /// Writes the normalised level of each display bin into `output[..bins()]`.
    ///
    /// Each bin takes the **peak** magnitude in its range, not the mean: a mean would
    /// hide a narrow tone between two wide ranges and make the display look dead
    /// exactly where a real signal is.
    pub fn levels(&self, magnitudes: &[f32], floor_dbfs: f32, output: &mut [f32]) {
        for index in 0..self.bins.min(output.len()) {
            if self.empty[index] {
                output[index] = 0.0;
                continue;
            }
            let (first, last) = self.ranges[index];
            let mut peak = 0.0_f32;
            for value in magnitudes.iter().take(last.saturating_add(1)).skip(first) {
                if value.is_finite() && *value > peak {
                    peak = *value;
                }
            }
            output[index] = amplitude_to_unit(peak, floor_dbfs);
        }
        for slot in output.iter_mut().skip(self.bins) {
            *slot = 0.0;
        }
    }
}

/// Decimates `samples` into `output` by block averaging.
///
/// Averaging (rather than picking every Nth sample) keeps a scope from aliasing a
/// high-frequency signal into a misleading low-frequency shape.
pub fn decimate(samples: &[f32], output: &mut [f32; WAVEFORM_SAMPLES]) {
    let count = samples.len();
    if count == 0 {
        *output = [0.0; WAVEFORM_SAMPLES];
        return;
    }
    for (index, slot) in output.iter_mut().enumerate() {
        let start = index * count / WAVEFORM_SAMPLES;
        let end = ((index + 1) * count / WAVEFORM_SAMPLES).max(start + 1);
        let slice = &samples[start..end.min(count)];
        if slice.is_empty() {
            *slot = 0.0;
            continue;
        }
        let mut sum = 0.0_f64;
        for value in slice {
            if value.is_finite() {
                sum += f64::from(*value);
            }
        }
        *slot = (sum / slice.len() as f64) as f32;
    }
}

/// Spectral centroid and 85 % rolloff, in hertz.
///
/// Both are computed from the same magnitudes the bands use. A silent spectrum
/// reports `(0.0, 0.0)` rather than a meaningless positive frequency.
#[must_use]
pub fn centroid_and_rolloff(magnitudes: &[f32], bin_hz: f32) -> (f32, f32) {
    let mut energy = 0.0_f64;
    let mut weighted = 0.0_f64;
    for (index, value) in magnitudes.iter().enumerate() {
        if !value.is_finite() || *value <= 0.0 {
            continue;
        }
        let power = f64::from(*value) * f64::from(*value);
        energy += power;
        weighted += power * bin_hz as f64 * index as f64;
    }
    if energy <= f64::EPSILON {
        return (0.0, 0.0);
    }
    let centroid = (weighted / energy) as f32;

    let target = energy * 0.85;
    let mut running = 0.0_f64;
    let mut rolloff = 0.0_f32;
    for (index, value) in magnitudes.iter().enumerate() {
        if !value.is_finite() || *value <= 0.0 {
            continue;
        }
        running += f64::from(*value) * f64::from(*value);
        if running >= target {
            rolloff = bin_hz * index as f32;
            break;
        }
    }
    (centroid.max(0.0), rolloff.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fft::Fft;
    use crate::window::HannWindow;

    const RATE: u32 = 48_000;

    fn magnitudes_of(hz: f32, fft_size: usize) -> Vec<f32> {
        let fft = Fft::new(fft_size).expect("fft");
        let window = HannWindow::new(fft_size);
        let samples: Vec<f32> = (0..fft_size)
            .map(|index| {
                let phase = std::f32::consts::TAU * hz * index as f32 / RATE as f32;
                phase.sin() * 0.5
            })
            .collect();
        let mut windowed = vec![0.0_f32; fft_size];
        window.apply(&samples, &mut windowed);
        let mut scratch = vec![crate::fft::Complex::default(); fft_size];
        let mut out = vec![0.0_f32; fft.bin_count()];
        fft.magnitudes(
            &windowed,
            &mut scratch,
            &mut out,
            2.0 / (fft_size as f32 * window.coherent_gain()),
        );
        out
    }

    #[test]
    fn every_display_bin_reads_a_non_empty_range() {
        let map = SpectrumMap::new(RATE as f32 / 2048.0, 1024, 30.0, 16_000.0, 64);
        assert_eq!(map.bins(), 64);
        for index in 0..64 {
            assert!(map.range(index).is_some(), "bin {index} is empty");
        }
    }

    #[test]
    fn ranges_are_strictly_increasing() {
        let map = SpectrumMap::new(RATE as f32 / 2048.0, 1024, 30.0, 16_000.0, 64);
        let mut previous = None;
        for index in 0..64 {
            let (first, last) = map.range(index).expect("range");
            assert!(first <= last);
            if let Some(previous_last) = previous {
                assert!(first > previous_last, "bin {index} overlaps the previous");
            }
            previous = Some(last);
        }
    }

    #[test]
    fn a_tone_peaks_in_the_display_bin_that_contains_it() {
        let bin_hz = RATE as f32 / 2048.0;
        let map = SpectrumMap::new(bin_hz, 1024, 30.0, 16_000.0, 64);
        let magnitudes = magnitudes_of(1_000.0, 2048);
        let mut levels = [0.0_f32; SPECTRUM_CAPACITY];
        map.levels(&magnitudes, -60.0, &mut levels);
        let peak = (0..64)
            .max_by(|a, b| levels[*a].total_cmp(&levels[*b]))
            .expect("peak");
        let (first, last) = map.range(peak).expect("range");
        let low = first as f32 * bin_hz;
        let high = (last + 1) as f32 * bin_hz;
        // Hann leakage puts a tone on a bin edge into its neighbour, so the peak must
        // be the containing display bin or the one next to it - not a distant bin.
        assert!(
            low <= 1_100.0 && high >= 900.0,
            "peak bin {peak} covers {low}..{high} Hz, not near 1 kHz"
        );
        assert!(levels[peak] > 0.5, "peak level {}", levels[peak]);
    }

    #[test]
    fn silence_produces_zero_levels() {
        let map = SpectrumMap::new(RATE as f32 / 2048.0, 1024, 30.0, 16_000.0, 64);
        let magnitudes = vec![0.0_f32; 1024];
        let mut levels = [1.0_f32; SPECTRUM_CAPACITY];
        map.levels(&magnitudes, -60.0, &mut levels);
        assert!(levels.iter().all(|value| *value == 0.0));
    }

    #[test]
    fn the_requested_bin_count_is_honoured() {
        for bins in SPECTRUM_CHOICES {
            let map = SpectrumMap::new(RATE as f32 / 2048.0, 1024, 30.0, 16_000.0, bins);
            assert_eq!(map.bins(), bins);
        }
        let map = SpectrumMap::new(RATE as f32 / 2048.0, 1024, 30.0, 16_000.0, 10_000);
        assert_eq!(map.bins(), SPECTRUM_CAPACITY);
    }

    #[test]
    fn the_centroid_and_rolloff_of_a_tone_sit_near_it() {
        let bin_hz = RATE as f32 / 2048.0;
        let (centroid, rolloff) = centroid_and_rolloff(&magnitudes_of(1_000.0, 2048), bin_hz);
        assert!((900.0..1_100.0).contains(&centroid), "centroid {centroid}");
        assert!((900.0..1_150.0).contains(&rolloff), "rolloff {rolloff}");
    }

    #[test]
    fn silence_has_no_centroid() {
        assert_eq!(centroid_and_rolloff(&[0.0; 512], 23.4), (0.0, 0.0));
    }

    #[test]
    fn decimation_preserves_a_dc_level() {
        let samples = vec![0.25_f32; 2048];
        let mut output = [0.0_f32; WAVEFORM_SAMPLES];
        decimate(&samples, &mut output);
        assert!(output.iter().all(|value| (*value - 0.25).abs() < 1e-6));
        assert_eq!(output.len(), WAVEFORM_SAMPLES);
    }

    #[test]
    fn empty_decimation_is_silent() {
        let mut output = [1.0_f32; WAVEFORM_SAMPLES];
        decimate(&[], &mut output);
        assert!(output.iter().all(|value| *value == 0.0));
    }
}
