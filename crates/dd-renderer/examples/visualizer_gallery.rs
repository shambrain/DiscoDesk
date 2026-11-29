//! Renders every visualizer style to PNG files for a visual review.
//!
//! ```powershell
//! cargo run -p dd-renderer --release --example visualizer_gallery -- $env:TEMP\dd-visualizers
//! ```
//!
//! The input is synthesised (a tilted spectrum, a sine waveform and levels), so the
//! gallery shows the drawing, not a particular song. It is not part of the product: the
//! Studio and DiscoDock call [`dd_renderer::VisualizerRenderer`] directly.

use std::path::PathBuf;

use dd_renderer::{
    Renderer, VisualizerInput, VisualizerRenderer, VisualizerSettings, VisualizerStyle,
};

fn main() -> Result<(), String> {
    let directory = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(|| "usage: visualizer_gallery <output directory>".to_owned())?;
    std::fs::create_dir_all(&directory)
        .map_err(|err| format!("could not create {}: {err}", directory.display()))?;

    let renderer = Renderer::new().map_err(|err| err.to_string())?;
    let mut visualizer = VisualizerRenderer::new(&renderer).map_err(|err| err.to_string())?;

    let input = sample_input();
    let mut failures = 0_u32;
    for style in VisualizerStyle::ALL {
        let settings = VisualizerSettings {
            motion: 1.0,
            auto_gain: false,
            hide_on_silence: false,
            ..VisualizerSettings::for_style(style)
        };
        visualizer.reset();
        // Two frames: the first fills the smoothing state.
        visualizer
            .render((960, 540), &settings, &input, 1.0, 0.05)
            .map_err(|err| format!("{style:?} first frame: {err}"))?;
        let frame = visualizer
            .render((960, 540), &settings, &input, 1.4, 0.05)
            .map_err(|err| format!("{style:?} second frame: {err}"))?;

        let mean = mean_luminance(&frame.rgba);
        if mean < 1.0 {
            eprintln!("{}: frame is effectively black ({mean:.2})", style.label());
            failures += 1;
        }
        let path = directory.join(format!("{:02}-{}.png", style.index(), slug(style.label())));
        image::save_buffer(
            &path,
            &frame.rgba,
            frame.width,
            frame.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|err| format!("could not write {}: {err}", path.display()))?;
        println!("{:<20} mean {mean:6.2}  {}", style.label(), path.display());
    }

    if failures > 0 {
        return Err(format!("{failures} style(s) rendered black"));
    }
    Ok(())
}

fn sample_input() -> VisualizerInput {
    let mut input = VisualizerInput::silent();
    input.spectrum_bins = 64;
    for (index, slot) in input.spectrum.iter_mut().enumerate().take(64) {
        // A music-like slope with a couple of peaks, so bars are not a triangle.
        let x = index as f32 / 63.0;
        let slope = 0.85 - 0.45 * x;
        let bump =
            0.25 * (-((x - 0.18) * 9.0).powi(2)).exp() + 0.2 * (-((x - 0.55) * 12.0).powi(2)).exp();
        *slot = (slope + bump).clamp(0.0, 1.0);
    }
    for (index, slot) in input.waveform.iter_mut().enumerate() {
        let t = index as f32 / 64.0;
        *slot = (t * std::f32::consts::TAU * 3.0).sin() * 0.6
            + (t * std::f32::consts::TAU * 7.0).sin() * 0.2;
    }
    input.bands = [0.82, 0.7, 0.55, 0.45, 0.32, 0.22];
    input.level_rms = 0.62;
    input.level_peak = 0.9;
    input.onset = 0.4;
    input.channels = 1;
    input.silent = false;
    input
}

fn mean_luminance(rgba: &[u8]) -> f32 {
    let mut sum = 0.0_f64;
    let mut count = 0_u64;
    for pixel in rgba.as_chunks::<4>().0 {
        sum += 0.2126 * f64::from(pixel[0])
            + 0.7152 * f64::from(pixel[1])
            + 0.0722 * f64::from(pixel[2]);
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f64) as f32
    }
}

fn slug(label: &str) -> String {
    label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}
