//! Desktop hierarchy diagnostic with the combined `0x052C` sequence.
//!
//! Records, for every desktop-relevant window: handle, class, owning process and thread,
//! parent, rectangle, visibility, window and extended styles, top-level Z-order index,
//! DWM cloaking, whether it contains `SHELLDLL_DefView`, and whether Explorer owns it.
//!
//! ```powershell
//! cargo run -p dd-platform --example desktop_tree                  # read-only dump
//! cargo run -p dd-platform --example desktop_tree -- --sequence    # (0xD,1) then (0,0)
//! ```
//!
//! `--sequence` sends each message once, re-enumerating after each, with no flooding. It
//! is the experiment the upstream WallpaperPlatform implementation describes.

use std::mem::size_of;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetParent,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    SMTO_NORMAL, SendMessageTimeoutW, WNDENUMPROC,
};
use windows::core::BOOL;

const PROGMAN: &str = "Progman";
const WORKERW: &str = "WorkerW";
const DEFVIEW: &str = "SHELLDLL_DefView";

static EXPLORER_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sequence = args.iter().any(|argument| argument == "--sequence");

    let Some(progman) = find_progman() else {
        eprintln!("Progman not found; is Explorer running?");
        std::process::exit(2);
    };
    let mut explorer_pid = 0u32;
    // SAFETY: a query by handle.
    unsafe {
        let _ = GetWindowThreadProcessId(progman, Some(&mut explorer_pid));
    }
    EXPLORER_PID.store(explorer_pid, std::sync::atomic::Ordering::Relaxed);
    println!("Progman: {progman:?} (Explorer pid {explorer_pid})");

    if sequence {
        println!("\n=== before any message ===");
        dump_all();
        send_once(progman, 0x0D, 1, "(0xD, 1)");
        std::thread::sleep(std::time::Duration::from_millis(800));
        println!("\n=== after (0xD, 1) ===");
        dump_all();
        send_once(progman, 0, 0, "(0, 0)");
        std::thread::sleep(std::time::Duration::from_millis(800));
        println!("\n=== after (0, 0) ===");
        dump_all();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        println!("\n=== 1.5 s after (0, 0) ===");
        dump_all();
    } else {
        dump_all();
    }
}

fn send_once(progman: HWND, wparam: usize, lparam: isize, label: &str) {
    let mut result = 0usize;
    // SAFETY: a bounded send to the validated Progman handle, as the upstream
    // implementation does. The message is undocumented; the return value is recorded
    // rather than interpreted.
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
    println!("sent {label}: lr={} result={result}", sent.0);
}

fn find_progman() -> Option<HWND> {
    let mut state = FindState::default();
    // SAFETY: the callback only reads window attributes.
    unsafe {
        let _ = EnumWindows(Some(enum_find_class), LPARAM((&raw mut state) as isize));
    }
    state.candidate
}

#[derive(Default)]
struct FindState {
    candidate: Option<HWND>,
}

unsafe extern "system" fn enum_find_class(window: HWND, parameter: LPARAM) -> BOOL {
    // SAFETY: `parameter` points at the caller's stack `FindState`.
    unsafe {
        let state = &mut *(parameter.0 as *mut FindState);
        if class_of(window) == PROGMAN {
            state.candidate = Some(window);
            return BOOL(0);
        }
        BOOL(1)
    }
}
fn dump_all() {
    // SAFETY: attribute reads only.
    unsafe {
        let mut index = 0usize;
        let _ = EnumWindows(Some(print_top_level), LPARAM((&raw mut index) as isize));
    }
}

unsafe extern "system" fn print_top_level(window: HWND, parameter: LPARAM) -> BOOL {
    // SAFETY: `parameter` points at the caller's Z-order counter.
    unsafe {
        let index = &mut *(parameter.0 as *mut usize);
        let class = class_of(window);
        if matches!(
            class.as_str(),
            PROGMAN
                | WORKERW
                | "Shell_TrayWnd"
                | "DiscoDeskWallpaperHost"
                | "DiscoDeskTopLevelProbe"
        ) {
            print_row(*index, window, &class, 0);
            if class == WORKERW || class == PROGMAN {
                let _ = EnumChildWindows(Some(window), Some(print_child), LPARAM(0));
            }
        }
        *index += 1;
        BOOL(1)
    }
}

unsafe extern "system" fn print_child(window: HWND, depth: LPARAM) -> BOOL {
    // SAFETY: attribute reads only.
    unsafe {
        let level = depth.0 as usize + 1;
        let class = class_of(window);
        print_row(0, window, &class, level);
        if level < 2 {
            let _ = EnumChildWindows(Some(window), Some(print_child), LPARAM(level as isize));
        }
        BOOL(1)
    }
}

unsafe fn print_row(index: usize, window: HWND, class: &str, depth: usize) {
    // SAFETY: attribute queries only; all out-parameters are stack locals.
    unsafe {
        let mut rect = RECT::default();
        let _ = GetWindowRect(window, &raw mut rect);
        let visible = IsWindowVisible(window).as_bool();
        let parent = GetParent(window).unwrap_or_default();
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(window, Some(&mut pid));
        let style = GetWindowLongPtrW(window, GWL_STYLE);
        let ex = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let mut cloaked = 0u32;
        let cloaked_hr = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        let defview = contains_defview(window);
        let title = title_of(window);

        let owner_pid = EXPLORER_PID.load(std::sync::atomic::Ordering::Relaxed);
        println!(
            "{}idx={index:<4} hwnd={:<10} {class:<24} pid={pid:<6} tid={tid:<6} explorer={} parent={:<10} vis={visible:<5} rect=({},{})-({},{}) style=0x{:08X} ex=0x{:08X} topmost={} noredir={} cloaked={}{} {}",
            "  ".repeat(depth),
            format!("{:?}", window.0 as usize),
            pid == owner_pid,
            format!("{:?}", parent.0 as usize),
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            style as u32,
            ex as u32,
            (ex as u32 & 0x8) != 0,
            (ex as u32 & 0x0020_0000) != 0,
            if cloaked_hr.is_ok() {
                cloaked
            } else {
                u32::MAX
            },
            if defview { "  CONTAINS_DEFVIEW" } else { "" },
            title
        );
    }
}

unsafe fn contains_defview(window: HWND) -> bool {
    let mut state = ContainsState::default();
    // SAFETY: the callback only reads attributes.
    unsafe {
        let _ = EnumChildWindows(
            Some(window),
            Some(find_defview_child),
            LPARAM((&raw mut state) as isize),
        );
    }
    state.found
}

#[derive(Default)]
struct ContainsState {
    found: bool,
}

unsafe extern "system" fn find_defview_child(window: HWND, parameter: LPARAM) -> BOOL {
    // SAFETY: `parameter` points at a stack `ContainsState`.
    unsafe {
        let state = &mut *(parameter.0 as *mut ContainsState);
        if class_of(window) == DEFVIEW {
            state.found = true;
            return BOOL(0);
        }
        BOOL(1)
    }
}

unsafe fn class_of(window: HWND) -> String {
    // SAFETY: a stack buffer sized to the documented class-name limit.
    unsafe {
        let mut buffer = [0u16; 256];
        let length = GetClassNameW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..length.max(0) as usize])
    }
}

unsafe fn title_of(window: HWND) -> String {
    // SAFETY: a stack buffer; the returned length is bounded by the buffer.
    unsafe {
        let mut buffer = [0u16; 128];
        let length = GetWindowTextW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..length.max(0) as usize])
    }
}

// Silence the unused import on non-Windows builds of the example set.
#[allow(dead_code)]
fn _window_enum_proc(_: WNDENUMPROC) {}
