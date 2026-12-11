//! Installs a pinned model variant, with progress, for local verification.
//!
//! ```text
//! cargo run -p dd-models --example install -- <model-id> <variant> <data-dir>
//! ```
//!
//! The tool prints the manifest facts first (revision, licence, size, checksum), then the
//! download progress, then re-verifies every file from disk. It never writes outside the
//! directory given on the command line, so it can be pointed at a scratch folder.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use dd_models::{Downloader, HttpFetcher, Manifest, ModelStore, VariantState};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let model_id = args
        .next()
        .unwrap_or_else(|| "depth-anything-v2-small".to_owned());
    let variant_id = args.next().unwrap_or_else(|| "fp32".to_owned());
    let root: PathBuf = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("discodesk-models"));

    let manifest = Manifest::builtin()?;
    let model = manifest.require_model(&model_id)?;
    let variant = model.variant(&variant_id).ok_or_else(|| {
        format!(
            "model {model_id} has no variant {variant_id}; available: {}",
            model
                .variants
                .iter()
                .map(|v| v.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;

    println!("model:     {} ({})", model.name, model.id);
    println!("revision:  {}", model.revision);
    println!(
        "licence:   code {}, weights {}",
        model.license.code, model.license.weights
    );
    println!("variant:   {} - {}", variant.id, variant.label);
    println!(
        "size:      {:.1} MiB in {} file(s)",
        variant.total_bytes() as f64 / (1024.0 * 1024.0),
        variant.files.len()
    );
    for file in &variant.files {
        println!(
            "  {}  {} bytes  sha256 {}",
            file.name, file.size_bytes, file.sha256
        );
    }
    println!("store:     {}", root.display());

    let store = ModelStore::new(&root);
    let before = store.status(model, variant)?;
    println!(
        "state:     {:?} ({} of {} bytes)",
        before.state, before.bytes_present, before.bytes_expected
    );

    let fetcher = HttpFetcher::new()?;
    let downloader = Downloader::new(store.clone(), fetcher);
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let mut last_report = 0_u64;
    downloader.install_default(model, &cancel, &mut |progress| {
        let percent = if progress.total_bytes == 0 {
            0_u64
        } else {
            (u128::from(progress.done_bytes) * 100 / u128::from(progress.total_bytes)) as u64
        };
        if progress.done_bytes - last_report >= 4 * 1024 * 1024 || progress.done_bytes == 0 {
            last_report = progress.done_bytes;
            println!(
                "  [{percent:>3}%] {} ({}/{} MiB)",
                progress.file,
                progress.done_bytes / (1024 * 1024),
                progress.total_bytes / (1024 * 1024)
            );
        }
    })?;

    let elapsed = started.elapsed();
    store.verify(model, variant)?;
    let status = store.status(model, variant)?;
    assert_eq!(status.state, VariantState::Installed);
    let transferred = variant.total_bytes().saturating_sub(before.bytes_present);
    println!(
        "installed and verified in {:.2}s ({} offline, {:.2} MiB/s over {} MiB)",
        elapsed.as_secs_f64(),
        before.bytes_present,
        (transferred as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64().max(0.001),
        transferred / (1024 * 1024)
    );
    Ok(())
}
