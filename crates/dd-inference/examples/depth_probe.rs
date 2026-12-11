//! Runs Depth Anything V2 Small on a real image and reports what actually happened.
//!
//! ```text
//! cargo run -p dd-inference --features directml --release --example depth_probe -- \
//!     <model.onnx> <image> [--cpu] [--runs 5] [--out depth.png]
//! ```
//!
//! It prints the requested provider, the provider ONNX Runtime reports placing nodes on
//! (from the runtime's own log), cold and warm inference timings, the output range, and
//! writes the depth plane as a greyscale PNG. It does not touch the engine, the renderer or
//! the user's desktop.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use dd_analysis::DepthEstimator;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1).peekable();
    let mut model: Option<PathBuf> = None;
    let mut image: Option<PathBuf> = None;
    let mut runs = 3_usize;
    let mut cpu = false;
    let mut output: Option<PathBuf> = None;
    let mut all_logs = false;
    let mut downscale: Option<u32> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cpu" => cpu = true,
            "--runs" => runs = args.next().ok_or("--runs needs a number")?.parse()?,
            "--out" => output = Some(PathBuf::from(args.next().ok_or("--out needs a path")?)),
            "--logs" => all_logs = true,
            "--downscale" => {
                downscale = Some(args.next().ok_or("--downscale needs a width")?.parse()?)
            }
            other if model.is_none() => model = Some(PathBuf::from(other)),
            other if image.is_none() => image = Some(PathBuf::from(other)),
            other => return Err(format!("unexpected argument {other}").into()),
        }
    }
    let model =
        model.ok_or("usage: depth_probe <model.onnx> <image> [--cpu] [--runs N] [--out d.png]")?;
    let image = image.ok_or("an image path is required")?;

    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    dd_inference::init(Some(Arc::clone(&logs)))?;

    let source = image::open(&image)?.to_rgb8();
    let (mut width, mut height) = (source.width(), source.height());
    let mut rgb = source.as_raw().clone();
    if let Some(target) = downscale {
        let scaled_height = ((height as f32 * target as f32 / width as f32).round() as u32).max(1);
        let resized = image::imageops::resize(
            &source,
            target,
            scaled_height,
            image::imageops::FilterType::Triangle,
        );
        width = resized.width();
        height = resized.height();
        rgb = resized.into_raw();
    }
    println!("image:     {} ({}x{})", image.display(), width, height);
    println!("model:     {}", model.display());
    println!(
        "providers: {:?}, directml compiled: {}",
        dd_inference::candidates(),
        dd_inference::directml_compiled()
    );

    println!(
        "dml api:   {}",
        if ort::ep::directml::api().is_some() {
            "present in this ONNX Runtime build"
        } else {
            "absent from this ONNX Runtime build"
        }
    );
    let wanted = if cpu {
        dd_inference::Provider::Cpu
    } else if dd_inference::directml_compiled() {
        dd_inference::Provider::DirectMl
    } else {
        dd_inference::Provider::Cpu
    };

    let estimator = match dd_inference::DepthAnything::open(&model, wanted, "4472b736") {
        Ok(estimator) => {
            println!("session:   created with {}", estimator.provider().name());
            estimator
        }
        Err(err) => {
            println!("session:   {} failed: {err}", wanted.name());
            println!("session:   falling back to CPU");
            dd_inference::DepthAnything::open(&model, dd_inference::Provider::Cpu, "4472b736")?
        }
    };

    let cold = Instant::now();
    let first = estimator.estimate(&rgb, width, height)?;
    let cold_elapsed = cold.elapsed();
    println!(
        "cold run:  {:.1} ms (reported {} us)",
        cold_elapsed.as_secs_f64() * 1000.0,
        estimator.last_inference_micros()
    );

    let mut warm = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        let plane = estimator.estimate(&rgb, width, height)?;
        warm.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(plane.data.len(), first.data.len());
    }
    warm.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mean = warm.iter().sum::<f64>() / warm.len() as f64;
    println!(
        "warm runs: {mean:.1} ms mean over {runs} (min {:.1}, max {:.1})",
        warm.first().copied().unwrap_or(0.0),
        warm.last().copied().unwrap_or(0.0)
    );
    let min = first.data.iter().copied().min().unwrap_or(0);
    let max = first.data.iter().copied().max().unwrap_or(0);
    println!(
        "output:    {}x{} min={min} max={max} mean={:.1}",
        first.width,
        first.height,
        first.data.iter().map(|v| f64::from(*v)).sum::<f64>() / first.data.len() as f64
    );

    let placement: Vec<String> = logs
        .lock()
        .map(|lines| {
            lines
                .iter()
                .filter(|line| {
                    line.contains("DirectML")
                        || line.contains("CPUExecutionProvider")
                        || line.contains("placement")
                        || line.contains("ExecutionProvider")
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    println!("placement log lines: {}", placement.len());
    for line in placement.iter().take(12) {
        println!("  {line}");
    }
    if placement.is_empty() {
        println!("  (no placement lines were logged; the provider above is the requested one)");
    }
    if all_logs {
        let lines = logs.lock().map(|lines| lines.clone()).unwrap_or_default();
        println!("all log lines: {}", lines.len());
        for line in lines {
            println!("  {line}");
        }
    }

    if let Some(path) = output {
        let grey = image::GrayImage::from_raw(first.width, first.height, first.data.clone())
            .ok_or("the depth plane does not match its dimensions")?;
        grey.save(&path)?;
        println!("wrote:     {}", path.display());
    }
    Ok(())
}
