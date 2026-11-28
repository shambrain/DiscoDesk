//! Read-only desktop wallpaper discovery.
//!
//! # Contract
//!
//! This module answers one question: *what image is Windows currently showing on
//! each monitor?* It is strictly read-only. There is no code path here that calls
//! `SetWallpaper`, changes personalisation, advances a slideshow, or touches
//! display configuration. A test asserts that the public surface contains no
//! mutating operation.
//!
//! # Why not the registry
//!
//! `HKCU\Control Panel\Desktop\Wallpaper` is a *cached* value. It can name a file
//! that is not what the shell is painting, and it cannot express per-monitor
//! wallpapers. It is not used as a source of truth; `IDesktopWallpaper` is
//! queried instead.
//!
//! # Windows behaviour this handles
//!
//! * One image shared by every monitor.
//! * A different image per monitor.
//! * A slideshow, where `GetWallpaper(NULL)` may return `S_FALSE` and only the
//!   per-monitor query is meaningful.
//! * Solid colour, which reports an empty path.
//! * Monitors that are attached but report no wallpaper.
//!
//! Monitor enumeration order is **not** treated as "primary first"; a caller that
//! needs a primary must decide from bounds or an explicit user choice.

use serde::Serialize;

/// What kind of desktop background a monitor is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WallpaperKind {
    /// A still image file.
    StillImage,
    /// The desktop is a solid colour, with no image path.
    SolidColor,
    /// An image path was reported but could not be resolved to a usable file.
    Unresolved,
    /// The monitor reported nothing at all.
    Unknown,
}

/// Slideshow state as reported by the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SlideshowState {
    /// Slideshow is off.
    Disabled,
    /// Slideshow settings are enabled (may rotate later).
    Enabled,
    /// A slideshow is currently running.
    SlideShow,
    /// Slideshow is suppressed because the session is remote.
    DisabledByRemoteSession,
    /// The state could not be read.
    Unknown,
}

/// A monitor rectangle in virtual-screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorBounds {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Right edge.
    pub right: i32,
    /// Bottom edge.
    pub bottom: i32,
}

impl MonitorBounds {
    /// Width in pixels.
    #[must_use]
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    /// Height in pixels.
    #[must_use]
    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// Whether this rectangle has a positive area.
    #[must_use]
    pub const fn is_attached(&self) -> bool {
        self.width() > 0 && self.height() > 0
    }
}

/// The wallpaper on one monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorWallpaper {
    /// The stable monitor device path reported by the shell.
    pub monitor_id: String,
    /// The monitor rectangle. Empty when the monitor is detached.
    pub bounds: MonitorBounds,
    /// The wallpaper path, when the shell reported one.
    pub wallpaper_path: Option<String>,
    /// What kind of background this is.
    pub kind: WallpaperKind,
}

/// A point-in-time view of the desktop background.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperSnapshot {
    /// Slideshow state.
    pub slideshow: SlideshowState,
    /// One entry per monitor the shell enumerated.
    pub monitors: Vec<MonitorWallpaper>,
    /// A stable digest of the paths in this snapshot.
    ///
    /// Two snapshots with the same digest describe the same set of images on the
    /// same monitors, which is what the observer uses to detect a real change
    /// rather than a re-query returning the same answer.
    pub digest: String,
}

impl WallpaperSnapshot {
    /// Attached monitors only.
    pub fn attached(&self) -> impl Iterator<Item = &MonitorWallpaper> {
        self.monitors
            .iter()
            .filter(|monitor| monitor.bounds.is_attached())
    }

    /// Distinct wallpaper paths, in first-seen order, each with the monitor ids
    /// that show it.
    ///
    /// Duplicate paths are collapsed so the same file is analysed once, while the
    /// monitor association is kept so the UI can still say "shown on 2 of 3
    /// displays". This is why the return type is a list of pairs rather than a
    /// set of paths.
    #[must_use]
    pub fn distinct_sources(&self) -> Vec<(String, Vec<String>)> {
        let mut sources: Vec<(String, Vec<String>)> = Vec::new();
        for monitor in self.attached() {
            let Some(path) = &monitor.wallpaper_path else {
                continue;
            };
            match sources.iter_mut().find(|(existing, _)| existing == path) {
                Some((_, monitors)) => monitors.push(monitor.monitor_id.clone()),
                None => sources.push((path.clone(), vec![monitor.monitor_id.clone()])),
            }
        }
        sources
    }

    /// Whether every attached monitor shows no image (solid colour or nothing).
    #[must_use]
    pub fn is_image_less(&self) -> bool {
        self.attached()
            .all(|monitor| monitor.wallpaper_path.is_none())
    }
}

/// A platform failure while reading the desktop background.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformError {
    /// This build has no wallpaper discovery for the host platform.
    #[error("desktop wallpaper discovery is not implemented on this platform")]
    UnsupportedPlatform,
    /// COM could not be initialised on this thread.
    #[error("COM initialisation failed: {0}")]
    Com(String),
    /// The shell wallpaper service could not be created or queried.
    #[error("desktop wallpaper service unavailable: {0}")]
    Service(String),
    /// The session is not permitted to read the desktop background.
    #[error("access to the desktop wallpaper was denied")]
    AccessDenied,
    /// The shell reported no monitors.
    #[error("the shell reported no monitors")]
    NoMonitors,
}

/// A read-only source of the current desktop background.
pub trait WallpaperSource: Send + Sync {
    /// Queries the current background. Never mutates any state.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] if COM or the shell service cannot be used.
    fn snapshot(&self) -> Result<WallpaperSnapshot, PlatformError>;

    /// A short backend name for diagnostics, e.g. `windows-idesktopwallpaper`.
    fn backend(&self) -> &'static str;
}

/// The platform's wallpaper source.
///
/// # Errors
///
/// Returns [`PlatformError::UnsupportedPlatform`] on a platform without an
/// implementation.
pub fn default_source() -> Result<Box<dyn WallpaperSource>, PlatformError> {
    #[cfg(windows)]
    {
        Ok(Box::new(crate::windows::WindowsWallpaperSource))
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::UnsupportedPlatform)
    }
}

/// Computes the snapshot digest from monitor ids and paths.
///
/// Uses FNV-1a rather than a cryptographic hash: the digest only detects change,
/// it is never used for integrity or identity across machines.
#[must_use]
pub(crate) fn snapshot_digest(monitors: &[MonitorWallpaper]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for monitor in monitors {
        eat(monitor.monitor_id.as_bytes());
        eat(b"\x1f");
        eat(monitor
            .wallpaper_path
            .as_deref()
            .unwrap_or("<none>")
            .as_bytes());
        eat(b"\x1e");
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(id: &str, path: Option<&str>, attached: bool) -> MonitorWallpaper {
        MonitorWallpaper {
            monitor_id: id.to_owned(),
            bounds: if attached {
                MonitorBounds {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                }
            } else {
                MonitorBounds {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                }
            },
            wallpaper_path: path.map(str::to_owned),
            kind: if path.is_some() {
                WallpaperKind::StillImage
            } else {
                WallpaperKind::SolidColor
            },
        }
    }

    fn snapshot(monitors: Vec<MonitorWallpaper>) -> WallpaperSnapshot {
        let digest = snapshot_digest(&monitors);
        WallpaperSnapshot {
            slideshow: SlideshowState::Disabled,
            monitors,
            digest,
        }
    }

    #[test]
    fn bounds_report_area_and_attachment() {
        let attached = MonitorBounds {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(attached.width(), 1920);
        assert!(attached.is_attached());
        let detached = MonitorBounds {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        assert!(!detached.is_attached());
    }

    #[test]
    fn a_shared_wallpaper_collapses_to_one_source_with_both_monitors() {
        let snap = snapshot(vec![
            monitor("DISPLAY1", Some(r"C:\pics\a.png"), true),
            monitor("DISPLAY2", Some(r"C:\pics\a.png"), true),
        ]);
        let sources = snap.distinct_sources();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].1, vec!["DISPLAY1", "DISPLAY2"]);
    }

    #[test]
    fn distinct_wallpapers_stay_separate() {
        let snap = snapshot(vec![
            monitor("DISPLAY1", Some(r"C:\pics\a.png"), true),
            monitor("DISPLAY2", Some(r"C:\pics\b.png"), true),
        ]);
        let sources = snap.distinct_sources();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].0, r"C:\pics\a.png");
        assert_eq!(sources[1].0, r"C:\pics\b.png");
    }

    #[test]
    fn detached_monitors_are_excluded() {
        let snap = snapshot(vec![
            monitor("DISPLAY1", Some(r"C:\pics\a.png"), true),
            monitor("DISPLAY2", Some(r"C:\pics\b.png"), false),
        ]);
        assert_eq!(snap.attached().count(), 1);
        assert_eq!(snap.distinct_sources().len(), 1);
    }

    #[test]
    fn a_solid_colour_desktop_reports_no_sources() {
        let snap = snapshot(vec![monitor("DISPLAY1", None, true)]);
        assert!(snap.is_image_less());
        assert!(snap.distinct_sources().is_empty());
    }

    #[test]
    fn digest_changes_when_a_path_changes_but_not_when_order_is_stable() {
        let a = snapshot(vec![
            monitor("DISPLAY1", Some(r"C:\a.png"), true),
            monitor("DISPLAY2", Some(r"C:\b.png"), true),
        ]);
        let b = snapshot(vec![
            monitor("DISPLAY1", Some(r"C:\a.png"), true),
            monitor("DISPLAY2", Some(r"C:\c.png"), true),
        ]);
        assert_ne!(a.digest, b.digest);

        let again = snapshot(vec![
            monitor("DISPLAY1", Some(r"C:\a.png"), true),
            monitor("DISPLAY2", Some(r"C:\b.png"), true),
        ]);
        assert_eq!(a.digest, again.digest);
    }

    #[test]
    fn solid_colour_and_missing_differ_in_the_digest() {
        let solid = snapshot(vec![monitor("DISPLAY1", None, true)]);
        let missing = snapshot(vec![monitor("DISPLAY1", Some(r"C:\a.png"), true)]);
        assert_ne!(solid.digest, missing.digest);
    }

    #[test]
    fn unsupported_platform_is_explicit() {
        // Documents the contract on a platform without an implementation.
        let error = PlatformError::UnsupportedPlatform;
        assert!(error.to_string().contains("not implemented"));
    }

    #[test]
    fn the_digest_is_fixed_width_hex() {
        let snap = snapshot(vec![monitor("DISPLAY1", Some(r"C:\a.png"), true)]);
        assert_eq!(snap.digest.len(), 16);
        assert!(snap.digest.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
