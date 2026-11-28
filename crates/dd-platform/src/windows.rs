//! Windows wallpaper discovery through `IDesktopWallpaper`.
//!
//! Read-only by construction: this module only calls the `Get*` methods.

use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{
    DSS_DISABLED_BY_REMOTE_SESSION, DSS_ENABLED, DSS_SLIDESHOW, DesktopWallpaper, IDesktopWallpaper,
};

use crate::wallpaper::{
    MonitorBounds, MonitorWallpaper, PlatformError, SlideshowState, WallpaperKind,
    WallpaperSnapshot, WallpaperSource, snapshot_digest,
};

/// `RPC_E_CHANGED_MODE`: COM was already initialised with a different model.
const RPC_E_CHANGED_MODE: i32 = -2_147_417_082;

/// Owns COM initialisation for the current thread.
struct ComApartment {
    owned: bool,
}

impl ComApartment {
    fn init_mta() -> Result<Self, PlatformError> {
        // SAFETY: a null reserved pointer is the documented call. `RPC_E_CHANGED_MODE`
        // means another model is already active; we then must not uninitialise.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            return Ok(Self { owned: true });
        }
        if hr.0 as i32 == RPC_E_CHANGED_MODE {
            return Ok(Self { owned: false });
        }
        Err(PlatformError::Com(format!("0x{:08x}", hr.0)))
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: balanced against a successful initialisation on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Reads the desktop background through the shell wallpaper service.
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsWallpaperSource;

impl WallpaperSource for WindowsWallpaperSource {
    fn snapshot(&self) -> Result<WallpaperSnapshot, PlatformError> {
        let _apartment = ComApartment::init_mta()?;

        // SAFETY: the CLSID is the documented shell wallpaper service and every
        // call below is a `Get*` query. COM is initialised for this thread by the
        // guard above, which outlives this block.
        unsafe {
            let service: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)
                .map_err(|err| {
                    if err.code() == windows::Win32::Foundation::E_ACCESSDENIED {
                        PlatformError::AccessDenied
                    } else {
                        PlatformError::Service(err.to_string())
                    }
                })?;

            let slideshow = match service.GetStatus() {
                Ok(state) if state == DSS_SLIDESHOW => SlideshowState::SlideShow,
                Ok(state) if state == DSS_ENABLED => SlideshowState::Enabled,
                Ok(state) if state == DSS_DISABLED_BY_REMOTE_SESSION => {
                    SlideshowState::DisabledByRemoteSession
                }
                Ok(_) => SlideshowState::Disabled,
                Err(_) => SlideshowState::Unknown,
            };

            let count = service
                .GetMonitorDevicePathCount()
                .map_err(|err| PlatformError::Service(err.to_string()))?;
            if count == 0 {
                return Err(PlatformError::NoMonitors);
            }

            let mut monitors = Vec::with_capacity(count as usize);
            for index in 0..count {
                let Some(monitor_id) = take_string(service.GetMonitorDevicePathAt(index)) else {
                    continue;
                };

                // A monitor id can exist while the monitor is detached; the
                // rectangle tells us whether there is actually a surface.
                let bounds = match service
                    .GetMonitorRECT(windows::core::PCWSTR::from_raw(wide(&monitor_id).as_ptr()))
                {
                    Ok(rect) => rect_to_bounds(rect),
                    Err(_) => MonitorBounds {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    },
                };

                let path = take_string(
                    service
                        .GetWallpaper(windows::core::PCWSTR::from_raw(wide(&monitor_id).as_ptr())),
                );
                let kind = match &path {
                    Some(value) if !value.is_empty() => WallpaperKind::StillImage,
                    _ => WallpaperKind::SolidColor,
                };

                monitors.push(MonitorWallpaper {
                    monitor_id,
                    bounds,
                    wallpaper_path: path.filter(|value| !value.is_empty()),
                    kind,
                });
            }

            if monitors.is_empty() {
                return Err(PlatformError::NoMonitors);
            }

            let digest = snapshot_digest(&monitors);
            Ok(WallpaperSnapshot {
                slideshow,
                monitors,
                digest,
            })
        }
    }

    fn backend(&self) -> &'static str {
        "windows-idesktopwallpaper"
    }
}

fn rect_to_bounds(rect: RECT) -> MonitorBounds {
    MonitorBounds {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

/// Converts a NUL-terminated wide string owned by COM into a `String` and frees it.
///
/// COM strings from these calls are allocated with `CoTaskMemAlloc`; the caller
/// owns them and must release them exactly once.
fn take_string(result: windows::core::Result<windows::core::PWSTR>) -> Option<String> {
    let pointer = result.ok()?;
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the API returned a NUL-terminated string we own; it is freed once
    // below and never used afterwards.
    let text = unsafe { pointer.to_string().ok() };
    // SAFETY: the same allocation the API handed us, freed exactly once, never
    // used afterwards.
    unsafe {
        CoTaskMemFree(Some(pointer.0.cast()));
    }
    text
}

/// NUL-terminated UTF-16 buffer for a call that takes a `PCWSTR`.
fn wide(value: &str) -> Vec<u16> {
    let mut buffer: Vec<u16> = value.encode_utf16().collect();
    buffer.push(0);
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings_are_nul_terminated() {
        let buffer = wide("DISPLAY1");
        assert_eq!(buffer.last(), Some(&0));
        assert_eq!(buffer.len(), 9);
    }

    #[test]
    fn rectangles_convert_to_bounds() {
        let bounds = rect_to_bounds(RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        });
        assert_eq!(bounds.width(), 1920);
        assert_eq!(bounds.height(), 1080);
        assert!(bounds.is_attached());
    }

    /// The public surface must stay read-only. This fails if a mutating call is
    /// ever added to the Windows backend.
    ///
    /// Only the code before the test module is scanned: the test's own list of
    /// forbidden names obviously contains them.
    #[test]
    fn the_backend_never_calls_a_mutating_wallpaper_method() {
        let source = include_str!("windows.rs");
        let code = source
            .split("#[cfg(test)]")
            .next()
            .expect("the file has a code section");
        for forbidden in [
            "SetWallpaper",
            "SetPosition",
            "SetSlideshow",
            "Enable(",
            "Advance",
        ] {
            assert!(
                !code.contains(forbidden),
                "the wallpaper backend must not call {forbidden}"
            );
        }
    }
}
