//! The native DiscoDock window.
//!
//! A top-level popup that the engine owns, placed by [`dd_dock::DockLayout`] and rendered
//! by the engine's wgpu surface. This module owns the HWND, its rounded region and its
//! message pump; it owns no GPU state and no settings.
//!
//! # Why a popup and not a child of the desktop
//!
//! The dock must sit *above* normal application windows and receive its own input later
//! (playback controls), which a wallpaper-layer child cannot do. It is not a taskbar
//! replacement: `WS_EX_TOOLWINDOW` keeps it out of the taskbar and Alt-Tab, and
//! `WS_EX_NOACTIVATE` means showing it never steals focus from the user's work.
//!
//! # Input
//!
//! Until the media controls land, the window answers `HTTRANSPARENT`, so clicks pass
//! through to whatever is underneath. That is deliberate: a dock that silently swallows
//! desktop clicks before it can do anything useful would be a regression, not a feature.

#![cfg(windows)]

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    PAINTSTRUCT, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, HWND_TOPMOST,
    IsWindow, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, TranslateMessage, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

/// Window class used for the dock.
const DOCK_CLASS: PCWSTR = w!("DiscoDeskDock");

/// The colour painted before the first GPU frame, as `0x00BBGGRR`.
///
/// Dark, so the dock never flashes white. The diagnostic probe sets a distinctive colour
/// to prove placement in a screenshot.
static PAINT_COLOUR: AtomicU32 = AtomicU32::new(0x0010_0B0B);

/// A dock rectangle in physical virtual-screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockRect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl DockRect {
    /// An empty rectangle, used as the initial value.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        }
    }
}

/// A live dock window.
#[derive(Debug)]
pub struct DockWindow {
    hwnd: HWND,
    rect: DockRect,
    radius: u32,
}

impl DockWindow {
    /// Creates, shapes and shows a dock window.
    ///
    /// `radius` is the corner radius in physical pixels; `0` leaves the window square.
    ///
    /// # Errors
    ///
    /// Returns a message when the class cannot be registered or the window cannot be
    /// created. There is no partially working state.
    pub fn create(rect: DockRect, radius: u32) -> Result<Self, String> {
        Self::create_with_background(rect, radius, 0x0010_0B0B)
    }

    /// As [`Self::create`], painting `background` (`0x00BBGGRR`) until the first frame.
    ///
    /// # Errors
    ///
    /// As [`Self::create`].
    pub fn create_with_background(
        rect: DockRect,
        radius: u32,
        background: u32,
    ) -> Result<Self, String> {
        PAINT_COLOUR.store(background, Ordering::SeqCst);
        if rect.width == 0 || rect.height == 0 {
            return Err("the dock rectangle is empty".to_owned());
        }
        // SAFETY: window creation with a static class name and a module instance. The
        // returned handle is checked before use and owned by this type.
        unsafe {
            let instance = GetModuleHandleW(PCWSTR::null())
                .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(dock_window_proc),
                hInstance: instance.into(),
                lpszClassName: DOCK_CLASS,
                ..WNDCLASSW::default()
            };
            let _ = RegisterClassW(&raw const class);

            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                DOCK_CLASS,
                w!("DiscoDock"),
                WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS,
                rect.x,
                rect.y,
                rect.width as i32,
                rect.height as i32,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|err| format!("the dock window could not be created: {err}"))?;

            if hwnd.is_invalid() || !IsWindow(Some(hwnd)).as_bool() {
                return Err("the dock window handle is not a window".to_owned());
            }
            let mut window = Self { hwnd, rect, radius };
            window.apply_region();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
            let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
            Ok(window)
        }
    }

    /// The window handle, as a raw `isize` for the renderer.
    #[must_use]
    pub fn raw_handle(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// The rectangle the window currently covers.
    #[must_use]
    pub const fn rect(&self) -> DockRect {
        self.rect
    }

    /// Whether the window still exists.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        // SAFETY: a query by handle; no pointers.
        unsafe { IsWindow(Some(self.hwnd)).as_bool() }
    }

    /// The client area, which is what the swap chain must match.
    #[must_use]
    pub fn client_size(&self) -> (u32, u32) {
        // SAFETY: a query by handle writing into a stack RECT we own.
        unsafe {
            let mut rect = RECT::default();
            if GetClientRect(self.hwnd, &raw mut rect).is_ok() {
                (
                    (rect.right - rect.left).max(0) as u32,
                    (rect.bottom - rect.top).max(0) as u32,
                )
            } else {
                (0, 0)
            }
        }
    }

    /// Moves, resizes and reshapes the dock.
    ///
    /// # Errors
    ///
    /// Returns a message when the window no longer exists.
    pub fn set_rect(&mut self, rect: DockRect, radius: u32) -> Result<(), String> {
        if rect.width == 0 || rect.height == 0 {
            return Err("the dock rectangle is empty".to_owned());
        }
        if !self.is_alive() {
            return Err("the dock window no longer exists".to_owned());
        }
        // SAFETY: the handle was verified above; the calls are documented position and
        // region operations.
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                rect.x,
                rect.y,
                rect.width as i32,
                rect.height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .map_err(|err| format!("the dock window could not be moved: {err}"))?;
        }
        self.rect = rect;
        self.radius = radius;
        self.apply_region();
        Ok(())
    }

    /// Applies the rounded region. On success Windows owns the region handle.
    fn apply_region(&mut self) {
        if self.radius == 0 {
            // A square dock: remove any previous region.
            // SAFETY: passing a null region clears it, as documented.
            unsafe {
                let _ = SetWindowRgn(self.hwnd, None, true);
            }
            return;
        }
        // SAFETY: the region is created from plain integers; `SetWindowRgn` takes
        // ownership on success, so it must not be deleted here.
        unsafe {
            let diameter = self.radius.saturating_mul(2) as i32;
            let region = CreateRoundRectRgn(
                0,
                0,
                self.rect.width as i32 + 1,
                self.rect.height as i32 + 1,
                diameter,
                diameter,
            );
            if !region.is_invalid() {
                let _ = SetWindowRgn(self.hwnd, Some(region), true);
            }
        }
    }

    /// Processes all pending messages for this thread.
    ///
    /// Returns `false` only if a quit message was received.
    pub fn pump_messages() -> bool {
        // SAFETY: the canonical PeekMessage/TranslateMessage/DispatchMessage loop.
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
                if message.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
                    return false;
                }
            }
        }
        true
    }

    /// Waits up to `timeout_ms` for a message or timeout.
    pub fn wait_for_messages(timeout_ms: u32) {
        // SAFETY: waiting with no handles and only the input queue, as documented.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjectsEx(
                None,
                timeout_ms,
                windows::Win32::UI::WindowsAndMessaging::QS_ALLINPUT,
                windows::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE,
            );
        }
    }
}

impl Drop for DockWindow {
    fn drop(&mut self) {
        // SAFETY: destroying a window we created; guarded by the validity check.
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// The dock's window procedure.
///
/// It paints the pre-first-frame colour, reports a display change, and is otherwise
/// transparent to input and to layout: the engine owns the geometry.
unsafe extern "system" fn dock_window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            // SAFETY: the documented BeginPaint/EndPaint pair with stack structs.
            unsafe {
                let mut paint = PAINTSTRUCT::default();
                let device_context = BeginPaint(window, &raw mut paint);
                if !device_context.is_invalid() {
                    let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(
                        PAINT_COLOUR.load(Ordering::Relaxed),
                    ));
                    if !brush.is_invalid() {
                        FillRect(device_context, &raw const paint.rcPaint, brush);
                        let _ = DeleteObject(brush.into());
                    }
                    let _ = EndPaint(window, &raw const paint);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        // Click-through until the media controls exist: a dock must not eat desktop clicks.
        WM_NCHITTEST => LRESULT(windows::Win32::UI::WindowsAndMessaging::HTTRANSPARENT as isize),
        WM_DPICHANGED | WM_DESTROY => LRESULT(0),
        _ => {
            // SAFETY: forwarding an unhandled message to the default procedure.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_rectangle_is_refused_before_touching_the_shell() {
        let error = DockWindow::create(DockRect::empty(), 12).expect_err("empty");
        assert!(error.contains("empty"), "{error}");
    }

    /// Creates and destroys a real dock window. Ignored by default: it briefly puts a
    /// window on the developer's desktop.
    #[test]
    #[ignore = "creates a real dock window"]
    fn a_dock_window_can_be_created_and_destroyed() {
        let rect = DockRect {
            x: 100,
            y: 100,
            width: 560,
            height: 92,
        };
        let dock = DockWindow::create(rect, 24).expect("dock window");
        assert!(dock.is_alive());
        let (width, height) = dock.client_size();
        assert_eq!(width, 560);
        assert_eq!(height, 92);
        drop(dock);
    }
}
