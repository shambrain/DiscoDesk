//! Placement experiment: a **top-level** window anchored directly behind `Progman`.
//!
//! This exists because the child-window approach does not composite on every shell
//! build. It answers one question with a screenshot: does the desktop show a
//! top-level window that is inserted below `Progman` in Z-order, with the icons still
//! above it?
//!
//! ```powershell
//! cargo run -p dd-platform --example toplevel_probe -- 15
//! ```

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, MSG,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, RegisterClassW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, TranslateMessage, WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

fn main() {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);

    // SAFETY: process-wide DPI context before any window exists, so the desktop
    // coordinates are physical and the probe covers the whole monitor.
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }

    // SAFETY: a normal window class registration and window creation; every handle is
    // checked. The window is destroyed before exit.
    unsafe {
        let instance = GetModuleHandleW(PCWSTR::null()).expect("module handle");
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: instance.into(),
            lpszClassName: w!("DiscoDeskTopLevelProbe"),
            ..WNDCLASSW::default()
        };
        let _ = RegisterClassW(&raw const class);

        let width = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
        );
        let height = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        );

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("DiscoDeskTopLevelProbe"),
            w!("DiscoDesk probe"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("top-level window");

        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();
        // Insert *below* Progman: the second argument is the window to insert after in
        // Z-order, and "after" means below it.
        let at_bottom = std::env::args().any(|argument| argument == "--bottom");
        let insert_after = if at_bottom || progman.is_invalid() {
            windows::Win32::UI::WindowsAndMessaging::HWND_BOTTOM
        } else {
            progman
        };
        let placed = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .is_ok();
        println!("top-level window {hwnd:?} {width}x{height} placed_below_progman={placed}");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        while std::time::Instant::now() < deadline {
            let mut message = MSG::default();
            while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
            let _ = MsgWaitForMultipleObjectsEx(
                None,
                50,
                windows::Win32::UI::WindowsAndMessaging::QS_ALLINPUT,
                windows::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE,
            );
        }
        let _ = DestroyWindow(hwnd);
        println!("destroyed");
    }
}

unsafe extern "system" fn proc_(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            // SAFETY: documented paint pair; the brush is deleted before returning.
            unsafe {
                let mut paint = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
                let dc = BeginPaint(window, &raw mut paint);
                if !dc.is_invalid() {
                    let brush = CreateSolidBrush(COLORREF(0x00FF_00FF));
                    if !brush.is_invalid() {
                        FillRect(dc, &raw const paint.rcPaint, brush);
                        let _ = DeleteObject(brush.into());
                    }
                    let _ = EndPaint(window, &raw const paint);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => LRESULT(windows::Win32::UI::WindowsAndMessaging::HTTRANSPARENT as isize),
        _ => {
            // SAFETY: forwarding an unhandled message to the default procedure.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
    }
}
