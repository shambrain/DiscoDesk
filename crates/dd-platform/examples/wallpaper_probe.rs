//! Prints the desktop wallpaper the shell is actually showing.
//!
//! Read-only: it queries and reports, and never changes the desktop.
//!
//! ```powershell
//! cargo run -p dd-platform --example wallpaper_probe
//! ```

use dd_platform::{WallpaperKind, default_source};

fn main() {
    let source = match default_source() {
        Ok(source) => source,
        Err(err) => {
            eprintln!("wallpaper discovery unavailable: {err}");
            std::process::exit(2);
        }
    };

    println!("backend : {}", source.backend());

    match source.snapshot() {
        Ok(snapshot) => {
            println!("slideshow: {:?}", snapshot.slideshow);
            println!("digest   : {}", snapshot.digest);
            println!("monitors : {}", snapshot.monitors.len());

            for monitor in &snapshot.monitors {
                println!(
                    "  {:<40} {}x{} at ({}, {}) kind={:?}",
                    monitor.monitor_id,
                    monitor.bounds.width(),
                    monitor.bounds.height(),
                    monitor.bounds.left,
                    monitor.bounds.top,
                    monitor.kind
                );
                match &monitor.wallpaper_path {
                    Some(path) => println!("    path: {path}"),
                    None => println!("    path: (no image; solid colour or none)"),
                }
            }

            let sources = snapshot.distinct_sources();
            println!("\ndistinct sources: {}", sources.len());
            for (path, monitors) in &sources {
                println!("  {path}");
                println!("    monitors: {}", monitors.join(", "));
            }

            if snapshot.is_image_less() {
                println!("\nThe desktop is not showing an image.");
            }
            let unresolved = snapshot
                .monitors
                .iter()
                .filter(|monitor| monitor.kind == WallpaperKind::Unresolved)
                .count();
            if unresolved > 0 {
                println!("\n{unresolved} monitor(s) reported an unresolved source.");
            }
        }
        Err(err) => {
            eprintln!("discovery failed: {err}");
            std::process::exit(1);
        }
    }
}
