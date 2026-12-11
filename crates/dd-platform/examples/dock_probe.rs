//! Creates a dock window and paints it a distinctive colour.
//!
//! This is the placement and shape diagnostic: it proves the window is a rounded popup at
//! the bottom of the primary display, above normal windows, and does not steal focus.
//!
//! ```powershell
//! cargo run -p dd-platform --example dock_probe -- 10
//! ```

use std::time::{Duration, Instant};

use dd_platform::desktop_host::{enable_per_monitor_dpi, primary_monitor_rect};
use dd_platform::dock_window::{DockRect, DockWindow};

fn main() {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);

    if !enable_per_monitor_dpi() {
        eprintln!("warning: the process could not become per-monitor DPI aware");
    }
    let Some(monitor) = primary_monitor_rect() else {
        eprintln!("no monitor was reported");
        std::process::exit(2);
    };
    println!(
        "monitor: {}x{} at ({}, {})",
        monitor.width, monitor.height, monitor.left, monitor.top
    );

    let width = 560_u32;
    let height = 92_u32;
    let margin = 14_i32;
    let rect = DockRect {
        x: monitor.left + (monitor.width as i32 - width as i32) / 2,
        y: monitor.top + monitor.height as i32 - height as i32 - margin,
        width,
        height,
    };
    // Magenta: no shell surface uses it, so the shape is unmistakable in a screenshot.
    let dock = match DockWindow::create_with_background(rect, 24, 0x00FF_00FF) {
        Ok(dock) => dock,
        Err(err) => {
            eprintln!("dock window failed: {err}");
            std::process::exit(1);
        }
    };
    let (client_width, client_height) = dock.client_size();
    println!(
        "dock window: {client_width}x{client_height} at ({}, {}) alive={}",
        rect.x,
        rect.y,
        dock.is_alive()
    );

    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline && dock.is_alive() {
        DockWindow::pump_messages();
        DockWindow::wait_for_messages(50);
    }
    drop(dock);
    println!("dock window destroyed");
}
