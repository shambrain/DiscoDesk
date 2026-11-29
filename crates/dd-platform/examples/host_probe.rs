//! Creates a desktop host window and paints it a distinctive colour.
//!
//! This is the placement diagnostic: it proves, with a screenshot, that a window
//! created through `dd_platform::desktop_host` really is behind the desktop icons and
//! below normal application windows. It changes no Windows setting and destroys the
//! window when it exits.
//!
//! ```powershell
//! cargo run -p dd-platform --example host_probe -- 15
//! ```

use std::time::{Duration, Instant};

use dd_platform::desktop_host::{HostWindow, enable_per_monitor_dpi, primary_monitor_rect};

fn main() {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);

    if !enable_per_monitor_dpi() {
        eprintln!("warning: the process could not become per-monitor DPI aware");
    }

    let rect = match primary_monitor_rect() {
        Some(rect) => rect,
        None => {
            eprintln!("no monitor was reported");
            std::process::exit(2);
        }
    };
    println!(
        "monitor: {}x{} at ({}, {})",
        rect.width, rect.height, rect.left, rect.top
    );

    let at_top = std::env::args().any(|argument| argument == "--top");
    if let Some((parent, dedicated, layered)) = dd_platform::desktop_host::desktop_window() {
        println!(
            "discovery: parent={:#x} dedicated={dedicated} layeredWallpaper={layered}",
            parent.0 as isize
        );
    }
    // Magenta: no wallpaper or shell surface uses it, so it is unmistakable in a
    // screenshot.
    let created = if at_top {
        HostWindow::create_at_top_for_diagnosis(rect, 0x00FF_00FF)
    } else {
        HostWindow::create_with_background(rect, 0x00FF_00FF)
    };
    let host = match created {
        Ok(host) => host,
        Err(err) => {
            eprintln!("host window failed: {err}");
            std::process::exit(1);
        }
    };
    let (width, height) = host.client_size();
    println!(
        "host window: {}x{} alive={} parent={:#x} dedicated={}",
        width,
        height,
        host.is_alive(),
        host.raw_parent(),
        host.is_dedicated_layer()
    );

    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline && host.is_alive() {
        HostWindow::pump_messages();
        HostWindow::wait_for_messages(50);
    }

    drop(host);
    println!("host window destroyed");
}
