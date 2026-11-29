//! DiscoDesk platform adapters.
//!
//! Gate 2 adds read-only desktop wallpaper discovery here. Desktop *hosting*
//! (placing a renderer surface behind the icons) is Gate 3 and is deliberately
//! absent: a module that cannot do its job must not exist as a stub.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod wallpaper;

#[cfg(windows)]
pub mod desktop_host;

#[cfg(windows)]
mod windows;

pub use wallpaper::{
    MonitorBounds, MonitorWallpaper, PlatformError, SlideshowState, WallpaperKind,
    WallpaperSnapshot, WallpaperSource, default_source,
};

/// The desktop-host boundary.
///
/// Gate 2 does not implement a host. This trait is declared so the renderer's
/// output is expressed in terms a future host can consume, without pretending a
/// host exists: [`HostCapabilities::wallpaper_hosting`] is `false` on every
/// platform today and is reported that way to the UI.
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
            wallpaper_hosting: false,
            per_monitor_discovery: cfg!(windows),
            os: std::env::consts::OS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosting_is_reported_as_unavailable_at_gate_2() {
        let caps = host::capabilities();
        assert!(
            !caps.wallpaper_hosting,
            "Gate 2 must not claim desktop wallpaper hosting"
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
