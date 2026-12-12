//! Measures how much the wallpaper shader changes when audio is present.
//!
//! The desktop host feeds the same `WallpaperPipeline` and the same `Uniforms` as the
//! offscreen renderer, so this probe answers a narrow question with numbers: does a
//! loud, bass-heavy response actually change the pixels, and by how much?
//!
//! ```powershell
//! cargo run -p dd-renderer --example audio_response_probe --release -- <image> [protect]
//! ```
//!
//! `protect` is the constant protect mask value, `0..=1`. It exists because the shader
//! deliberately suppresses every effect over protected detail; a probe on a detailed
//! image with a high protect value *should* report almost no change.

use dd_renderer::settings::{MotionBudget, RenderSettings};
use dd_renderer::{RenderMaps, Renderer, SourceImage, VisualResponse};

fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| "usage: audio_response_probe <image> [protect]".to_owned())?;
    let protect: f32 = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0);

    let decoded = image::open(&path)
        .map_err(|err| format!("decode {path}: {err}"))?
        .to_rgb8();
    let (width, height) = (decoded.width(), decoded.height());
    let image =
        SourceImage::from_rgb8(width, height, decoded.as_raw()).map_err(|err| err.to_string())?;

    // Maps at the source size, neutral except for the protect channel.
    let protect_byte = (protect.clamp(0.0, 1.0) * 255.0) as u8;
    let mut maps_a = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..width * height {
        maps_a.extend_from_slice(&[128, 128, 128, protect_byte]);
    }
    let mut maps_b = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..width * height {
        maps_b.extend_from_slice(&[255, 0, 0, 255]);
    }
    let maps = RenderMaps {
        width,
        height,
        maps_a,
        maps_b,
    };

    let mut renderer = Renderer::new().map_err(|err| err.to_string())?;
    renderer
        .set_wallpaper(&image, &maps, None)
        .map_err(|err| err.to_string())?;

    let settings = RenderSettings::default();
    let budget = MotionBudget {
        parallax: 0.007,
        breathing: 0.0,
        particles: 0.0,
        audio_gain: 1.0,
        layer_gain: [1.0, 0.45, 0.18],
        any_motion: true,
    };
    let silent = VisualResponse::default();
    let loud = VisualResponse {
        energy: 1.0,
        bass: 1.0,
        mid: 1.0,
        treble: 1.0,
        onset: 1.0,
        phase: 0.0,
        silent: false,
        stale: false,
        onset_cooldown: 0.0,
    };

    let quiet = renderer
        .render((1280, 720), &settings, budget, &silent, 0.0, 0.0)
        .map_err(|err| err.to_string())?;
    let loud_frame = renderer
        .render((1280, 720), &settings, budget, &loud, 0.0, 0.0)
        .map_err(|err| err.to_string())?;

    let quiet_mean = mean(&quiet.rgba);
    let loud_mean = mean(&loud_frame.rgba);
    let max_delta = quiet
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(loud_frame.rgba.as_chunks::<4>().0)
        .map(|(a, b)| {
            (i32::from(a[0]) - i32::from(b[0]))
                .abs()
                .max((i32::from(a[1]) - i32::from(b[1])).abs())
                .max((i32::from(a[2]) - i32::from(b[2])).abs())
        })
        .max()
        .unwrap_or(0);

    println!("image {width}x{height}, protect {protect:.2}");
    println!("silent mean {quiet_mean:.2}");
    println!("loud   mean {loud_mean:.2}");
    println!(
        "delta {:+.2} ({:+.2}%), largest channel change {}",
        loud_mean - quiet_mean,
        (loud_mean - quiet_mean) / quiet_mean * 100.0,
        max_delta
    );
    Ok(())
}

fn mean(rgba: &[u8]) -> f64 {
    let mut sum = 0.0;
    let mut count = 0.0;
    for pixel in rgba.as_chunks::<4>().0 {
        sum += f64::from(pixel[0]) + f64::from(pixel[1]) + f64::from(pixel[2]);
        count += 3.0;
    }
    if count == 0.0 { 0.0 } else { sum / count }
}
