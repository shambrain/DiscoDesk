//! Runs SlimSAM-77 automatic proposals on one image and writes an overlay.
//!
//! ```text
//! cargo run -p dd-inference --features directml --release --example segment_probe -- \
//!     <vision_encoder.onnx> <prompt_encoder_mask_decoder.onnx> <image> [--cpu] [--out overlay.png]
//! ```
//!
//! Prints prompt count, encoder/decoder timings and every kept proposal (confidence, area,
//! box), then writes a tinted overlay so the masks can be inspected. It never touches the
//! engine, the desktop or the analysis cache.

use std::path::PathBuf;
use std::time::Instant;

use dd_inference::{EfficientSam, Proposal, Proposals, SlimSam};

/// Either segmenter, so the probe can run both from one binary.
enum Segmenter {
    Slim(SlimSam),
    Efficient(EfficientSam),
}

impl Segmenter {
    fn provider(&self) -> dd_inference::Provider {
        match self {
            Self::Slim(model) => model.provider(),
            Self::Efficient(model) => model.provider(),
        }
    }

    fn proposals(
        &self,
        rgb: &[u8],
        width: u32,
        height: u32,
        out_width: u32,
        out_height: u32,
    ) -> Result<Proposals, dd_inference::InferenceError> {
        match self {
            Self::Slim(model) => model.proposals(rgb, width, height, out_width, out_height),
            Self::Efficient(model) => model.proposals(rgb, width, height, out_width, out_height),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let encoder = PathBuf::from(args.next().ok_or("encoder path required")?);
    let decoder = PathBuf::from(args.next().ok_or("decoder path required")?);
    let image_path = PathBuf::from(args.next().ok_or("image path required")?);
    let mut cpu = false;
    let mut output: Option<PathBuf> = None;
    let mut model = "slimsam".to_owned();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cpu" => cpu = true,
            "--out" => output = Some(PathBuf::from(args.next().ok_or("--out needs a path")?)),
            "--model" => model = args.next().ok_or("--model needs slimsam or efficientsam")?,
            other => return Err(format!("unexpected argument {other}").into()),
        }
    }

    dd_inference::init(None)?;
    let wanted = if cpu {
        dd_inference::Provider::Cpu
    } else if dd_inference::directml_compiled() {
        dd_inference::Provider::DirectMl
    } else {
        dd_inference::Provider::Cpu
    };

    let started = Instant::now();
    let segmenter = if model == "efficientsam" {
        match EfficientSam::open(&encoder, &decoder, wanted, "d525f622") {
            Ok(found) => Segmenter::Efficient(found),
            Err(err) => {
                println!("session: {} failed: {err}", wanted.name());
                Segmenter::Efficient(EfficientSam::open(
                    &encoder,
                    &decoder,
                    dd_inference::Provider::Cpu,
                    "d525f622",
                )?)
            }
        }
    } else {
        match SlimSam::open(&encoder, &decoder, wanted, "5850ab45") {
            Ok(found) => Segmenter::Slim(found),
            Err(err) => {
                println!("session: {} failed: {err}", wanted.name());
                Segmenter::Slim(SlimSam::open(
                    &encoder,
                    &decoder,
                    dd_inference::Provider::Cpu,
                    "5850ab45",
                )?)
            }
        }
    };
    println!(
        "session:   {model} created with {} in {:.0} ms",
        segmenter.provider().name(),
        started.elapsed().as_secs_f64() * 1000.0
    );

    let source = image::open(&image_path)?.to_rgb8();
    let (width, height) = (source.width(), source.height());
    let out_width = 1024_u32;
    let out_height = ((height as f32 * out_width as f32 / width as f32).round() as u32).max(1);
    println!(
        "image:     {} ({}x{}), overlay {}x{}",
        image_path.display(),
        width,
        height,
        out_width,
        out_height
    );

    let cold = Instant::now();
    let proposals = segmenter.proposals(source.as_raw(), width, height, out_width, out_height)?;
    let cold_millis = cold.elapsed().as_secs_f64() * 1000.0;
    let warm = Instant::now();
    let second = segmenter.proposals(source.as_raw(), width, height, out_width, out_height)?;
    let warm_millis = warm.elapsed().as_secs_f64() * 1000.0;

    println!(
        "model:     {} @ {}",
        proposals.model_id, proposals.model_version
    );
    println!(
        "cold:      {cold_millis:.1} ms total (encoder {} ms, decoder {} ms)",
        proposals.encoder_micros as f64 / 1000.0,
        proposals.decoder_micros as f64 / 1000.0
    );
    println!(
        "warm:      {warm_millis:.1} ms total (encoder {} ms, decoder {} ms)",
        second.encoder_micros as f64 / 1000.0,
        second.decoder_micros as f64 / 1000.0
    );
    println!(
        "prompts:   {}  kept {}/{} proposals",
        proposals.prompts,
        proposals.proposals.len(),
        second.proposals.len()
    );
    for (index, proposal) in proposals.proposals.iter().enumerate() {
        println!(
            "  #{} conf={} area={:.1}% bbox={:?}",
            index + 1,
            proposal.confidence,
            proposal.area_fraction * 100.0,
            proposal.bbox
        );
    }

    if let Some(path) = output {
        overlay(&source, &proposals.proposals, out_width, out_height).save(&path)?;
        println!("wrote:     {}", path.display());
    }
    Ok(())
}

/// Tints each proposal and draws its box on a downscaled copy of the source.
fn overlay(
    source: &image::RgbImage,
    proposals: &[Proposal],
    width: u32,
    height: u32,
) -> image::RgbaImage {
    let base =
        image::imageops::resize(source, width, height, image::imageops::FilterType::Triangle);
    let mut canvas = image::RgbaImage::from_fn(width, height, |x, y| {
        let pixel = base.get_pixel(x, y);
        image::Rgba([pixel[0], pixel[1], pixel[2], 255])
    });
    const TINTS: [[u8; 3]; 6] = [
        [8, 216, 232],
        [168, 82, 215],
        [242, 80, 122],
        [254, 132, 57],
        [61, 220, 151],
        [244, 244, 247],
    ];
    for (index, proposal) in proposals.iter().enumerate() {
        let tint = TINTS[index % TINTS.len()];
        for y in 0..height.min(proposal.height) {
            for x in 0..width.min(proposal.width) {
                if proposal.mask[(y * proposal.width + x) as usize] == 0 {
                    continue;
                }
                let pixel = canvas.get_pixel_mut(x, y);
                for channel in 0..3 {
                    pixel[channel] =
                        ((u16::from(pixel[channel]) * 3 + u16::from(tint[channel]) * 2) / 5) as u8;
                }
            }
        }
        let [left, top, right, bottom] = proposal.bbox;
        for x in left..right.min(width) {
            for y in [top, bottom.saturating_sub(1)] {
                if y < height {
                    canvas.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
                }
            }
        }
        for y in top..bottom.min(height) {
            for x in [left, right.saturating_sub(1)] {
                if x < width {
                    canvas.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
                }
            }
        }
        let label = format!("{}", index + 1);
        let anchor_x = (left + 2).min(width.saturating_sub(1));
        let anchor_y = (top + 2).min(height.saturating_sub(1));
        for (offset, ch) in label.bytes().enumerate() {
            let x = anchor_x + offset as u32 * 6;
            if x + 4 < width && anchor_y + 8 < height {
                put_glyph(&mut canvas, x, anchor_y, ch);
            }
        }
    }
    canvas
}

/// A five-by-seven bitmap for the digits 1..=9 and 0, so labels need no font.
fn put_glyph(canvas: &mut image::RgbaImage, x: u32, y: u32, ch: u8) {
    let glyph: [u8; 7] = match ch {
        b'1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        b'2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        b'3' => [
            0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
        ],
        b'4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        b'5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        b'6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        b'7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        b'8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        b'9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        _ => [0; 7],
    };
    for (row, bits) in glyph.into_iter().enumerate() {
        for column in 0..5_u32 {
            if bits & (1 << (4 - column)) != 0 {
                canvas.put_pixel(x + column, y + row as u32, image::Rgba([0, 0, 0, 255]));
            }
        }
    }
}
