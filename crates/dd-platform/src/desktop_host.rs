//! Native desktop wallpaper hosting on Windows.
//!
//! # What this module does
//!
//! Creates a child window inside the shell's desktop window hierarchy so a renderer
//! can present *behind* the desktop icons. It owns window creation, placement,
//! message pumping and teardown; it owns no GPU state and no wallpaper data.
//!
//! # Why this is a compatibility risk, and how it is treated
//!
//! Microsoft documents `IDesktopWallpaper` for *reading and setting* the wallpaper
//! image. It documents **no API for rendering into the desktop**. The `Progman` /
//! `WorkerW` / `SHELLDLL_DefView` hierarchy that every Windows wallpaper engine uses
//! is observable shell behaviour, not a contract. `docs/research/
//! WINDOWS_DESKTOP_HOSTING_RESEARCH.md` records the sources; `docs/ADR/0015`
//! records why this approach is still the only real option.
//!
//! Consequences, encoded in the API below:
//!
//! * Discovery can fail. Every step returns `Option`/`Result`; nothing is assumed.
//! * The host is attached to a window Explorer owns. When Explorer restarts, the
//!   parent is destroyed and our window with it. [`HostEvents`] reports that so the
//!   caller can rebuild.
//! * Windows may show its own wallpaper behind us at any time (for example after an
//!   Explorer restart); that is the desired fallback, not a bug.
//! * `SendMessageTimeoutW(Progman, 0x052C, ...)` asks the shell to create the
//!   spare `WorkerW`. It is undocumented; on failure we fall back to the window that
//!   already contains the desktop icons.
//!
//! # Input
//!
//! The host window is a `WS_CHILD` window *below* the icon list view, so it never
//! receives a click that belongs to the desktop: the shell's list view is above it
//! and takes the input. The window is not active, not topmost, and not a popup, so it
//! cannot cover normal application windows.

#![cfg(windows)]

use std::mem::size_of;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowExW,
    FindWindowW, GetClientRect, HWND_BOTTOM, IsWindow, MSG, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, RegisterClassW, SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SendMessageTimeoutW, SetWindowPos, TranslateMessage, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT, WM_SETTINGCHANGE,
    WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

/// The undocumented message that asks Explorer to create the spare `WorkerW`.
///
/// `0x052C` with two zero parameters is what every Windows wallpaper engine uses.
/// Microsoft does not document it. If it stops working, [`desktop_window`] falls
/// back to the window that already owns the desktop icons.
const SPAWN_WORKERW_MESSAGE: u32 = 0x052C;

/// Window class used for host windows.
const HOST_CLASS: PCWSTR = w!("DiscoDeskWallpaperHost");

/// Events the window procedure observed, readable by the host loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostEvents {
    /// A display topology or resolution change was reported.
    pub display_changed: bool,
    /// A system setting changed (wallpaper, theme, DPI).
    pub settings_changed: bool,
}

impl HostEvents {
    /// Whether anything changed.
    #[must_use]
    pub const fn any(self) -> bool {
        self.display_changed || self.settings_changed
    }
}

const FLAG_DISPLAY: u32 = 1 << 0;
const FLAG_SETTINGS: u32 = 1 << 1;

static EVENT_FLAGS: AtomicU32 = AtomicU32::new(0);

/// Colour painted before the renderer's first frame, as `0x00BBGGRR`.
///
/// Black by default so a host window never flashes white over the user's wallpaper.
/// The diagnostic probe sets a distinctive colour to prove placement in a screenshot.
static PAINT_COLOUR: AtomicU32 = AtomicU32::new(0x0000_0000);

/// Reads and clears the events recorded since the previous call.
///
/// The host loop calls this once per iteration; the window procedure only sets bits.
#[must_use]
pub fn take_events() -> HostEvents {
    let flags = EVENT_FLAGS.swap(0, Ordering::AcqRel);
    HostEvents {
        display_changed: flags & FLAG_DISPLAY != 0,
        settings_changed: flags & FLAG_SETTINGS != 0,
    }
}

/// A monitor rectangle in physical virtual-screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl MonitorRect {
    /// The rectangle's area in pixels.
    #[must_use]
    pub const fn area(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    #[cfg(test)]
    fn to_rect(self) -> RECT {
        RECT {
            left: self.left,
            top: self.top,
            right: self.left + self.width as i32,
            bottom: self.top + self.height as i32,
        }
    }
}

/// The primary monitor's rectangle, in physical pixels.
///
/// Returns `None` if the monitor cannot be queried. The caller must already be
/// per-monitor DPI aware, otherwise the coordinates are virtualised to the DPI of
/// the process and a 4K display reports as 1080p.
#[must_use]
pub fn primary_monitor_rect() -> Option<MonitorRect> {
    monitor_rect_of(false)
}

/// The primary monitor's **work area**, i.e. its rectangle minus the taskbar.
///
/// The dock anchors to the work area, so it sits above the taskbar instead of under it.
#[must_use]
pub fn primary_monitor_work_area() -> Option<MonitorRect> {
    monitor_rect_of(true)
}

fn monitor_rect_of(work_area: bool) -> Option<MonitorRect> {
    // SAFETY: `MonitorFromWindow(None)` with MONITOR_DEFAULTTONEAREST is the
    // documented way to obtain "the monitor nearest the origin" when there is no
    // window; the returned HMONITOR is only used for the following query.
    unsafe {
        let monitor = MonitorFromWindow(HWND(std::ptr::null_mut()), MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let rect = if work_area {
            info.rcWork
        } else {
            info.rcMonitor
        };
        Some(MonitorRect {
            left: rect.left,
            top: rect.top,
            width: (rect.right - rect.left).max(0) as u32,
            height: (rect.bottom - rect.top).max(0) as u32,
        })
    }
}

/// Enables per-monitor DPI awareness for the calling process.
///
/// Must run before any window is created and before monitor rectangles are read,
/// otherwise the process is DPI-virtualised and a 200% display reports half its real
/// resolution. Failure is not fatal: the caller can still run, with the host window
/// sized from virtualised coordinates (blurrier, but functional).
///
/// Returns whether the call succeeded or the process was already aware.
pub fn enable_per_monitor_dpi() -> bool {
    // SAFETY: a documented process-wide DPI context call with a constant argument.
    // It is idempotent for our purposes: a failure means another context was set
    // earlier, which the boolean reports.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() }
}

/// Finds the shell window that sits directly behind the desktop icons.
///
/// The sequence is:
///
/// 1. Ask `Progman` to spawn the spare `WorkerW` (`0x052C`).
/// 2. Find an Explorer-owned, full-screen top-level `WorkerW` that does not host
///    `SHELLDLL_DefView` and is not layered. That is the wallpaper layer on the classic
///    layout, and the window this host uses on the measured machine.
/// 3. Otherwise look for a full-screen `WorkerW` child of `Progman`, then for the
///    top-level window that owns `SHELLDLL_DefView`.
///
/// The caller must verify the result with [`HostWindow::create`], which fails rather than
/// attaching to a window that cannot host. `Progman` and `SHELLDLL_DefView` are last
/// resorts that exist, render, and are reported as not being a dedicated wallpaper layer.
#[must_use]
pub fn desktop_window() -> Option<(HWND, bool, bool)> {
    // SAFETY: every call is a documented window query or SendMessageTimeout; every
    // handle is validated before being returned.
    unsafe {
        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;

        // The parameter pair matters, and it is not what most sample code uses. Measured
        // on Windows 10 19045.7846:
        //   (0, 0)   -> accepted, no wallpaper layer
        //   (0xD, 0) -> accepted, no wallpaper layer
        //   (0xD, 1) -> Explorer moves SHELLDLL_DefView into a new full-screen WorkerW and
        //               gives Progman a full-screen WorkerW child (raised desktop)
        // So the measured-working pair is tried first, and the others remain as
        // fallbacks for shells where a different pair is the one that works.
        for (wparam, lparam) in [(0x0D_usize, 1isize), (0x0D, 0), (0, 0)] {
            let mut result = 0usize;
            let _ = SendMessageTimeoutW(
                progman,
                SPAWN_WORKERW_MESSAGE,
                WPARAM(wparam),
                LPARAM(lparam),
                SMTO_NORMAL,
                1000,
                Some(&mut result),
            );

            // 1. A dedicated top-level wallpaper layer (classic layout).
            let mut state = DiscoveryState::default();
            let _ = EnumWindows(Some(enum_workerw), LPARAM((&raw mut state) as isize));
            if let Some(candidate) = state.candidate {
                return Some((candidate, true, false));
            }

            // 2. A full-screen WorkerW child of Progman (raised-desktop layout). A GDI
            // child placed above it can be visible between the shell's own painting and
            // the icons, so it is worth trying when the classic layer is absent.
            if let Ok(worker) = FindWindowExW(Some(progman), None, w!("WorkerW"), PCWSTR::null())
                && !worker.is_invalid()
                && window_is_large(worker)
            {
                let layered = window_is_layered(worker);
                let split = defview_parent_is_not(progman);
                return Some((progman, true, layered && split));
            }

            // 3. The top-level WorkerW that owns SHELLDLL_DefView. Only usable when it is
            //    not layered: a layered window cannot composite children.
            if let Some(owner) = find_defview_workerw()
                && !window_is_layered(owner)
            {
                return Some((owner, true, false));
            }
        }

        // 4. No dedicated layer. DefView can be the wallpaper painter on some builds.
        if let Some(defview) = find_defview() {
            return Some((defview, false, false));
        }

        // 5. Last resort: Progman.
        Some((progman, false, false))
    }
}

/// Whether a window is layered (`WS_EX_LAYERED`).
///
/// A layered window's children are not composited, which is why a host parented into a
/// layered wallpaper layer never appeared.
unsafe fn window_is_layered(window: HWND) -> bool {
    // SAFETY: a style query by handle.
    unsafe {
        let ex = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
            window,
            windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
        ) as u32;
        ex & 0x0008_0000 != 0
    }
}

/// Whether `SHELLDLL_DefView` is a child of something other than `parent`.
fn defview_parent_is_not(parent: HWND) -> bool {
    match find_defview() {
        // SAFETY: `GetParent` is a documented query by handle; no pointers are
        // dereferenced and the handle came from a validated enumeration.
        Some(defview) => unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetParent(defview)
                .map(|owner| owner != parent)
                .unwrap_or(false)
        },
        None => false,
    }
}

/// Whether a window is at least 640x480, i.e. plausibly a wallpaper surface.
unsafe fn window_is_large(window: HWND) -> bool {
    // SAFETY: a query by handle writing into a stack RECT.
    unsafe {
        let mut rect = RECT::default();
        if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(window, &raw mut rect).is_err() {
            return false;
        }
        (rect.right - rect.left).max(0) >= 640 && (rect.bottom - rect.top).max(0) >= 480
    }
}
#[derive(Default)]
struct DiscoveryState {
    candidate: Option<HWND>,
}

/// Finds the top-level `WorkerW` whose child is `SHELLDLL_DefView`.
fn find_defview_workerw() -> Option<HWND> {
    let mut state = DiscoveryState::default();
    // SAFETY: the callback only reads window attributes.
    unsafe {
        let _ = EnumWindows(
            Some(enum_defview_workerw),
            LPARAM((&raw mut state) as isize),
        );
    }
    state.candidate
}

unsafe extern "system" fn enum_defview_workerw(
    window: HWND,
    parameter: LPARAM,
) -> windows::core::BOOL {
    // SAFETY: `parameter` is the `DiscoveryState` from `find_defview_workerw`; it
    // outlives the enumeration and is only touched on this thread.
    unsafe {
        let state = &mut *(parameter.0 as *mut DiscoveryState);
        if state.candidate.is_some() {
            return windows::core::BOOL(0);
        }
        if class_of(window) != "WorkerW" {
            return windows::core::BOOL(1);
        }
        if let Ok(defview) =
            FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), PCWSTR::null())
            && !defview.is_invalid()
        {
            state.candidate = Some(window);
            return windows::core::BOOL(0);
        }
        windows::core::BOOL(1)
    }
}

/// Finds `SHELLDLL_DefView` anywhere in the desktop subtree.
fn find_defview() -> Option<HWND> {
    let mut state = DiscoveryState::default();
    // SAFETY: the callback only reads window attributes.
    unsafe {
        let _ = EnumWindows(Some(enum_defview), LPARAM((&raw mut state) as isize));
    }
    state.candidate
}

unsafe extern "system" fn enum_defview(window: HWND, parameter: LPARAM) -> windows::core::BOOL {
    // SAFETY: `parameter` is the `DiscoveryState` passed by `find_defview`; it outlives
    // the enumeration and is only touched on this thread.
    unsafe {
        let state = &mut *(parameter.0 as *mut DiscoveryState);
        if state.candidate.is_some() {
            return windows::core::BOOL(0);
        }
        if let Ok(defview) =
            FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), PCWSTR::null())
            && !defview.is_invalid()
        {
            state.candidate = Some(defview);
            return windows::core::BOOL(0);
        }
        windows::core::BOOL(1)
    }
}

/// A `WorkerW` qualifies only if Explorer owns it, it covers the primary monitor and
/// it does not host the desktop icons.
///
/// Every Chromium-based application creates top-level `WorkerW` windows for its
/// message-only plumbing; they are tiny and owned by another process. Picking one of
/// those is how a host window ends up invisible inside an unrelated application.
unsafe extern "system" fn enum_workerw(window: HWND, parameter: LPARAM) -> windows::core::BOOL {
    // SAFETY: `parameter` is the `DiscoveryState` passed by `desktop_window`; it
    // outlives the enumeration and is only touched on this thread.
    unsafe {
        let state = &mut *(parameter.0 as *mut DiscoveryState);
        if state.candidate.is_some() {
            return windows::core::BOOL(0);
        }
        let class = class_of(window);
        if class != "WorkerW" {
            return windows::core::BOOL(1);
        }

        let progman = match FindWindowW(w!("Progman"), PCWSTR::null()) {
            Ok(progman) => progman,
            Err(_) => return windows::core::BOOL(1),
        };
        let mut progman_pid = 0u32;
        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            progman,
            Some(&mut progman_pid),
        );
        let mut pid = 0u32;
        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            window,
            Some(&mut pid),
        );
        if pid == 0 || pid != progman_pid {
            return windows::core::BOOL(1);
        }

        // It must actually be a wallpaper surface, not a zero-sized placeholder.
        let mut rect = RECT::default();
        if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(window, &raw mut rect).is_err() {
            return windows::core::BOOL(1);
        }
        let width = (rect.right - rect.left).max(0);
        let height = (rect.bottom - rect.top).max(0);
        if width < 640 || height < 480 {
            return windows::core::BOOL(1);
        }

        // A layered window cannot composite children, so it is useless as a parent even
        // though it is a full-screen wallpaper surface.
        if window_is_layered(window) {
            return windows::core::BOOL(1);
        }

        // And it must not be the window that holds the icons.
        if FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok() {
            return windows::core::BOOL(1);
        }

        state.candidate = Some(window);
        windows::core::BOOL(0)
    }
}

unsafe fn class_of(window: HWND) -> String {
    // SAFETY: a stack buffer sized to the documented class-name limit.
    unsafe {
        let mut buffer = [0u16; 256];
        let length = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..length.max(0) as usize])
    }
}

/// A host window parented into the desktop hierarchy.
#[derive(Debug)]
pub struct HostWindow {
    hwnd: HWND,
    parent: HWND,
    rect: MonitorRect,
    dedicated_layer: bool,
}

impl HostWindow {
    /// Creates and shows a host window covering `rect`.
    ///
    /// `rect` is in physical virtual-screen coordinates (see [`primary_monitor_rect`]).
    ///
    /// # Errors
    ///
    /// Returns a message when no desktop window can be found, the window class
    /// cannot be registered, or window creation fails. There is no partially working
    /// state: either the returned window exists and is visible, or nothing does.
    pub fn create(rect: MonitorRect) -> Result<Self, String> {
        Self::create_with_background(rect, 0x0000_0000)
    }

    /// Creates a host window placed at the **top** of the parent's children.
    ///
    /// Diagnostic only: a top-placed host covers the desktop icons, which is not what
    /// the product does. It exists to separate "the window is not painting" from "the
    /// window is behind something opaque" when diagnosing a shell build.
    ///
    /// # Errors
    ///
    /// As [`Self::create`].
    pub fn create_at_top_for_diagnosis(rect: MonitorRect, background: u32) -> Result<Self, String> {
        PAINT_COLOUR.store(background, Ordering::SeqCst);
        let mut host = Self::create_with_background(rect, background)?;
        // SAFETY: `host` owns a live window; raising it is a documented z-order call.
        unsafe {
            SetWindowPos(
                host.hwnd,
                Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .map_err(|err| format!("the host window could not be raised: {err}"))?;
        }
        host.rect = rect;
        Ok(host)
    }

    /// As [`Self::create`], painting `background` (`0x00BBGGRR`) until the first frame.
    ///
    /// # Errors
    ///
    /// As [`Self::create`].
    pub fn create_with_background(rect: MonitorRect, background: u32) -> Result<Self, String> {
        PAINT_COLOUR.store(background, Ordering::SeqCst);
        if rect.width == 0 || rect.height == 0 {
            return Err("the monitor rectangle is empty".to_owned());
        }
        let (parent, dedicated_layer, place_on_top) = desktop_window().ok_or_else(|| {
            "no desktop window could be found; the shell may not be running".to_owned()
        })?;

        // SAFETY: window creation with a static class name and a plain instance
        // handle. The returned HWND is checked before use and owned by this type.
        unsafe {
            let instance = GetModuleHandleW(PCWSTR::null())
                .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;

            let class = WNDCLASSW {
                lpfnWndProc: Some(host_window_proc),
                hInstance: instance.into(),
                lpszClassName: HOST_CLASS,
                ..WNDCLASSW::default()
            };
            // A duplicate registration is not an error: another host window already
            // registered it in this process.
            let _ = RegisterClassW(&raw const class);

            // Position in the parent's client coordinates.
            let mut origin = windows::Win32::Foundation::POINT {
                x: rect.left,
                y: rect.top,
            };
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(parent, &raw mut origin);

            let hwnd = CreateWindowExW(
                // Inert to input: the host is a picture, not a control. The icon view
                // is above it anyway, but making the window transparent to hit-testing
                // means even a shell change that reorders siblings cannot make the
                // wallpaper swallow a desktop click.
                WS_EX_NOACTIVATE,
                HOST_CLASS,
                w!("DiscoDesk Wallpaper"),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                origin.x,
                origin.y,
                rect.width as i32,
                rect.height as i32,
                Some(parent),
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|err| format!("the wallpaper host window could not be created: {err}"))?;

            if hwnd.is_invalid() || !IsWindow(Some(hwnd)).as_bool() {
                return Err("the wallpaper host window handle is not a window".to_owned());
            }

            // New children are created on top, so the position has to be stated. A child of
            // the classic wallpaper layer goes to the bottom: that window is already below
            // the top-level icon layer, and the bottom keeps the host behind everything the
            // parent paints. When the host is placed inside `Progman` above a layered
            // sibling, it goes to the top instead; the icons then live in a separate window
            // above both.
            let insert_after = if place_on_top {
                windows::Win32::UI::WindowsAndMessaging::HWND_TOP
            } else {
                HWND_BOTTOM
            };
            SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .map_err(|err| format!("the wallpaper host could not be layered: {err}"))?;

            // Force one paint so the background colour is on screen before the first
            // GPU frame instead of whatever the window happened to contain.
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
            let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);

            Ok(Self {
                hwnd,
                parent,
                rect,
                dedicated_layer,
            })
        }
    }

    /// The host window handle, as a raw `isize` for APIs outside this crate.
    #[must_use]
    pub fn raw_handle(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// The parent window handle, as a raw `isize` for diagnostics.
    ///
    /// Which window the host ended up under decides whether the shell can composite it,
    /// so diagnostics need to report the actual parent rather than the intent.
    #[must_use]
    pub fn raw_parent(&self) -> isize {
        self.parent.0 as isize
    }

    /// Whether the window is on a dedicated wallpaper layer (`WorkerW`), rather than a
    /// child of `Progman` used as a fallback.
    ///
    /// When false, the window exists and renders, but the shell is not compositing it
    /// as a wallpaper: the status must say so rather than claiming the desktop is
    /// animated.
    #[must_use]
    pub const fn is_dedicated_layer(&self) -> bool {
        self.dedicated_layer
    }

    /// The rectangle the window currently covers.
    #[must_use]
    pub const fn rect(&self) -> MonitorRect {
        self.rect
    }

    /// Whether the window still exists.
    ///
    /// Becomes false after an Explorer restart, which destroys the parent and every
    /// child with it. The host loop uses this to rebuild.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        // SAFETY: a query by handle; no pointers.
        unsafe { IsWindow(Some(self.hwnd)).as_bool() }
    }

    /// Whether the parent is still the desktop window it was created under.
    #[must_use]
    pub fn parent_alive(&self) -> bool {
        // SAFETY: a query by handle; no pointers.
        unsafe { IsWindow(Some(self.parent)).as_bool() }
    }

    /// Moves and resizes the window to `rect`.
    ///
    /// # Errors
    ///
    /// Returns a message if the window no longer exists.
    pub fn set_rect(&mut self, rect: MonitorRect) -> Result<(), String> {
        if rect.width == 0 || rect.height == 0 {
            return Err("the monitor rectangle is empty".to_owned());
        }
        if !self.is_alive() {
            return Err("the wallpaper host window no longer exists".to_owned());
        }
        // SAFETY: the window handle was verified above; ScreenToClient writes into a
        // stack POINT we own.
        unsafe {
            let mut origin = windows::Win32::Foundation::POINT {
                x: rect.left,
                y: rect.top,
            };
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.parent, &raw mut origin);
            SetWindowPos(
                self.hwnd,
                None,
                origin.x,
                origin.y,
                rect.width as i32,
                rect.height as i32,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .map_err(|err| format!("the wallpaper host window could not be resized: {err}"))?;
        }
        self.rect = rect;
        Ok(())
    }

    /// The window's client area, in physical pixels.
    ///
    /// This is what the swap chain must match, not [`Self::rect`], because a window
    /// can be clamped by the parent.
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

    /// Processes all pending messages for this thread.
    ///
    /// Returns `false` only if a quit message was received. Child windows never post
    /// `WM_QUIT`, so in practice this returns `true` until the thread is asked to
    /// stop.
    pub fn pump_messages() -> bool {
        // SAFETY: the canonical PeekMessage/TranslateMessage/DispatchMessage loop.
        // `MSG` is stack-allocated and owned here.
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
    ///
    /// This is the non-busy wait the host loop uses between frames: it sleeps until
    /// input arrives or the frame deadline passes, instead of spinning.
    pub fn wait_for_messages(timeout_ms: u32) {
        // SAFETY: waiting with no handles and only the input queue, as documented.
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(
                None,
                timeout_ms,
                windows::Win32::UI::WindowsAndMessaging::QS_ALLINPUT,
                windows::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE,
            );
        }
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        // SAFETY: destroying a window we created. Repeated calls are guarded by the
        // validity check; the handle is never used afterwards.
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// The window procedure for host windows.
///
/// It intentionally handles almost nothing: the window is a rendering target. It
/// records lifecycle events in [`EVENT_FLAGS`] and refuses to paint behind the GPU.
unsafe extern "system" fn host_window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            // A paint is requested before the first frame or after a resize. Paint
            // black rather than leaving undefined pixels; the renderer replaces it.
            // SAFETY: the documented BeginPaint/EndPaint pair, with a stack struct.
            unsafe {
                let mut paint = PAINTSTRUCT::default();
                let device_context = BeginPaint(window, &raw mut paint);
                if !device_context.is_invalid() {
                    let brush = windows::Win32::Graphics::Gdi::CreateSolidBrush(
                        windows::Win32::Foundation::COLORREF(PAINT_COLOUR.load(Ordering::Relaxed)),
                    );
                    if !brush.is_invalid() {
                        FillRect(device_context, &raw const paint.rcPaint, brush);
                        let _ = windows::Win32::Graphics::Gdi::DeleteObject(brush.into());
                    }
                    let _ = EndPaint(window, &raw const paint);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => LRESULT(windows::Win32::UI::WindowsAndMessaging::HTTRANSPARENT as isize),
        WM_DISPLAYCHANGE => {
            EVENT_FLAGS.fetch_or(FLAG_DISPLAY, Ordering::AcqRel);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            EVENT_FLAGS.fetch_or(FLAG_SETTINGS, Ordering::AcqRel);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            EVENT_FLAGS.fetch_or(FLAG_DISPLAY, Ordering::AcqRel);
            LRESULT(0)
        }
        WM_DESTROY => {
            EVENT_FLAGS.fetch_or(FLAG_DISPLAY, Ordering::AcqRel);
            LRESULT(0)
        }
        _ => {
            // SAFETY: forwarding an unhandled message to the default procedure is
            // the documented contract for a window procedure.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_rect_area_is_exact() {
        let rect = MonitorRect {
            left: -1920,
            top: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(rect.area(), 1920 * 1080);
        assert_eq!(rect.to_rect().left, -1920);
        assert_eq!(rect.to_rect().right, 0);
    }

    #[test]
    fn events_report_and_clear() {
        EVENT_FLAGS.store(0, Ordering::SeqCst);
        EVENT_FLAGS.fetch_or(FLAG_DISPLAY, Ordering::SeqCst);
        let events = take_events();
        assert!(events.display_changed);
        assert!(!events.settings_changed);
        assert!(events.any());
        // Cleared on read.
        assert!(!take_events().any());
    }

    #[test]
    fn an_empty_rectangle_is_refused_before_touching_the_shell() {
        let error = HostWindow::create(MonitorRect {
            left: 0,
            top: 0,
            width: 0,
            height: 1080,
        })
        .expect_err("empty rect");
        assert!(error.contains("empty"), "{error}");
    }

    /// Creates and destroys a real host window. Ignored by default: it briefly places
    /// a black window behind the desktop icons, which a normal test run must not do.
    #[test]
    #[ignore = "creates a real desktop host window"]
    fn a_host_window_can_be_created_and_destroyed() {
        assert!(
            enable_per_monitor_dpi(),
            "the process should become DPI aware"
        );
        let rect = primary_monitor_rect().expect("a primary monitor");
        assert!(rect.width > 0 && rect.height > 0);
        let host = HostWindow::create(rect).expect("host window");
        assert!(host.is_alive());
        assert!(host.parent_alive());
        let (width, height) = host.client_size();
        assert!(width > 0 && height > 0, "client size {width}x{height}");
        assert!(
            width <= rect.width,
            "the child cannot be wider than the monitor"
        );
        drop(host);
    }
}
