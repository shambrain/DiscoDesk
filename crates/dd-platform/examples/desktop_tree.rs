//! Prints the desktop window hierarchy so the host can be placed against what the
//! shell actually creates on this machine, rather than against folklore.
//!
//! ```powershell
//! cargo run -p dd-platform --example desktop_tree
//! cargo run -p dd-platform --example desktop_tree -- --spawn
//! ```
//!
//! `--spawn` sends the undocumented `0x052C` message to `Progman` first, which is
//! what a wallpaper host does before attaching.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetParent, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, SMTO_NORMAL, SendMessageTimeoutW,
};
use windows::core::{BOOL, PCWSTR, w};

fn main() {
    let spawn = std::env::args().any(|argument| argument == "--spawn");

    if spawn {
        // SAFETY: documented window query; the handle is checked by FindWindowW.
        let progman = unsafe {
            windows::Win32::UI::WindowsAndMessaging::FindWindowW(w!("Progman"), PCWSTR::null())
        };
        match progman {
            Ok(progman) => {
                for (wparam, lparam) in [(0usize, 0isize), (0xD, 0), (0xD, 1)] {
                    let mut result = 0usize;
                    // SAFETY: the undocumented shell message, best effort.
                    let sent = unsafe {
                        SendMessageTimeoutW(
                            progman,
                            0x052C,
                            windows::Win32::Foundation::WPARAM(wparam),
                            LPARAM(lparam),
                            SMTO_NORMAL,
                            1000,
                            Some(&mut result),
                        )
                    };
                    println!(
                        "0x052C wParam={wparam} lParam={lparam} lr={} result={result}",
                        sent.0
                    );
                    std::thread::sleep(std::time::Duration::from_millis(400));
                }
            }
            Err(err) => println!("Progman not found: {err}"),
        }
    }

    // SAFETY: enumeration callbacks only read window attributes.
    unsafe {
        let _ = EnumWindows(Some(print_top_level), LPARAM(0));
    }
}

unsafe extern "system" fn print_top_level(window: HWND, _parameter: LPARAM) -> BOOL {
    // SAFETY: reading attributes of a window handle supplied by the enumeration.
    unsafe {
        let class = class_name(window);
        if !matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Button" | "DiscoDeskWallpaperHost"
        ) {
            // Only the desktop hierarchy is interesting here.
            if class != "SHELLDLL_DefView" {
                return BOOL(1);
            }
        }
        print_window(window, 0, &class);
        let _ = EnumChildWindows(Some(window), Some(print_child), LPARAM(1));
    }
    BOOL(1)
}

unsafe extern "system" fn print_child(window: HWND, depth: LPARAM) -> BOOL {
    // SAFETY: as above.
    unsafe {
        let class = class_name(window);
        let level = depth.0 as usize;
        print_window(window, level, &class);
        if level < 3 {
            let _ = EnumChildWindows(
                Some(window),
                Some(print_child),
                LPARAM((level + 1) as isize),
            );
        }
    }
    BOOL(1)
}

unsafe fn print_window(window: HWND, depth: usize, class: &str) {
    // SAFETY: attribute queries only.
    unsafe {
        let mut rect = Default::default();
        let _ = GetWindowRect(window, &mut rect);
        let visible = IsWindowVisible(window).as_bool();
        let parent = GetParent(window).unwrap_or_default();
        let title = title(window);
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(window, Some(&mut pid));
        println!(
            "{:indent$}{class:<28} hwnd={:>8} parent={:>8} pid={pid:<6} visible={visible:<5} rect=({},{})-({},{}) {title}",
            "",
            window.0 as usize,
            parent.0 as usize,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            indent = depth * 2
        );
    }
}

unsafe fn class_name(window: HWND) -> String {
    // SAFETY: a stack buffer of the documented maximum class length plus one.
    unsafe {
        let mut buffer = [0u16; 256];
        let length = GetClassNameW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..length.max(0) as usize])
    }
}

unsafe fn title(window: HWND) -> String {
    // SAFETY: a stack buffer; the returned length is bounded by the buffer.
    unsafe {
        let mut buffer = [0u16; 128];
        let length = GetWindowTextW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..length.max(0) as usize])
    }
}
