//! DiscoDesk platform adapters.
//!
//! Windows desktop wallpaper discovery, the Gate 3 wallpaper host and the native
//! DiscoDock window live here. Each module fails rather than pretending: a host that
//! cannot attach reports it, and a dock that cannot be created returns a message.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod wallpaper;

#[cfg(windows)]
pub mod desktop_host;

#[cfg(windows)]
pub mod dock_window;

#[cfg(windows)]
mod windows;

pub use wallpaper::{
    MonitorBounds, MonitorWallpaper, PlatformError, SlideshowState, WallpaperKind,
    WallpaperSnapshot, WallpaperSource, default_source,
};

/// The desktop-host boundary.
///
/// Gate 3 implements the host on Windows; [`HostCapabilities::wallpaper_hosting`] is
/// `cfg!(windows)` and is reported that way to the UI. Other platforms answer `false`
/// rather than pretending.
pub mod host {
    use serde::Serialize;

    /// What the current platform can do.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct HostCapabilities {
        /// Whether this build can place a renderer surface on the desktop.
        ///
        /// Always `false` at Gate 2: the desktop host is Gate 3.
        pub wallpaper_hosting: bool,
        /// Whether distinct wallpapers per monitor can be discovered.
        pub per_monitor_discovery: bool,
        /// The platform name.
        pub os: &'static str,
    }

    /// The capabilities of this build.
    #[must_use]
    pub fn capabilities() -> HostCapabilities {
        HostCapabilities {
            // Gate 3: the Windows desktop host ships; other platforms have no adapter yet.
            wallpaper_hosting: cfg!(windows),
            per_monitor_discovery: cfg!(windows),
            os: std::env::consts::OS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosting_is_claimed_exactly_on_the_platform_that_implements_it() {
        let caps = host::capabilities();
        assert_eq!(
            caps.wallpaper_hosting,
            cfg!(windows),
            "only the Windows adapter has a desktop host"
        );
    }

    #[test]
    fn a_source_is_available_on_windows_and_explicit_elsewhere() {
        match default_source() {
            Ok(source) => assert!(!source.backend().is_empty()),
            Err(err) => assert_eq!(err, PlatformError::UnsupportedPlatform),
        }
    }
}
