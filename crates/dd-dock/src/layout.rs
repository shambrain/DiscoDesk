//! Where the dock sits, in physical pixels.
//!
//! Pure arithmetic over the monitor rectangle. The window procedure and the GPU surface
//! both consume the result, so this is the single definition of "bottom of the primary
//! display".

use crate::settings::DockSettings;

/// A monitor's rectangle in physical virtual-screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorArea {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl MonitorArea {
    /// The right edge (exclusive).
    #[must_use]
    pub const fn right(&self) -> i32 {
        self.left.saturating_add(self.width as i32)
    }

    /// The bottom edge (exclusive).
    #[must_use]
    pub const fn bottom(&self) -> i32 {
        self.top.saturating_add(self.height as i32)
    }
}

/// A dock rectangle in physical pixels, relative to the virtual screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockLayout {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl DockLayout {
    /// Computes the dock rectangle for `settings` on `monitor`.
    ///
    /// The dock is centred on its edge, then nudged by the offsets and clamped so that a
    /// reasonable part of it always stays on the monitor: an offset of 2000 px cannot
    /// make the dock disappear off-screen and leave the user with no way to see it.
    #[must_use]
    pub fn compute(monitor: MonitorArea, settings: &DockSettings) -> Self {
        let width = settings.pixel_width().min(monitor.width.max(1));
        let height = settings.pixel_height().min(monitor.height.max(1));
        let margin = settings.margin.min(monitor.height.min(monitor.width) / 4);
        let horizontal = settings.edge.is_horizontal();

        let (mut x, mut y) = if horizontal {
            (
                monitor.left + (monitor.width as i32 - width as i32) / 2,
                match settings.edge {
                    crate::settings::DockEdge::Bottom => {
                        monitor.bottom() - height as i32 - margin as i32
                    }
                    _ => monitor.top + margin as i32,
                },
            )
        } else {
            (
                match settings.edge {
                    crate::settings::DockEdge::Left => monitor.left + margin as i32,
                    _ => monitor.right() - width as i32 - margin as i32,
                },
                monitor.top + (monitor.height as i32 - height as i32) / 2,
            )
        };

        x = x.saturating_add(settings.offset_x);
        y = y.saturating_add(settings.offset_y);

        // Keep at least half of the dock on the monitor in the sliding axis, and the whole
        // dock in the cross axis. This is a clamp, not a wrap: an offset is a nudge.
        let keep = if horizontal {
            (width as i32 / 2).max(24)
        } else {
            (height as i32 / 2).max(24)
        };
        if horizontal {
            x = x.clamp(monitor.left - width as i32 + keep, monitor.right() - keep);
            y = y.clamp(monitor.top, monitor.bottom() - height as i32);
        } else {
            y = y.clamp(monitor.top - height as i32 + keep, monitor.bottom() - keep);
            x = x.clamp(monitor.left, monitor.right() - width as i32);
        }

        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether this rectangle overlaps `monitor` at all.
    #[must_use]
    pub fn intersects(&self, monitor: MonitorArea) -> bool {
        self.x < monitor.right()
            && self.x + self.width as i32 > monitor.left
            && self.y < monitor.bottom()
            && self.y + self.height as i32 > monitor.top
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DockEdge;

    fn monitor() -> MonitorArea {
        MonitorArea {
            left: 0,
            top: 0,
            width: 3440,
            height: 1440,
        }
    }

    fn settings(edge: DockEdge) -> DockSettings {
        DockSettings {
            edge,
            width: 560,
            height: 92,
            scale: 1.0,
            margin: 14,
            corner_radius: 24,
            ..DockSettings::default()
        }
    }

    #[test]
    fn bottom_is_centred_and_above_the_edge() {
        let layout = DockLayout::compute(monitor(), &settings(DockEdge::Bottom));
        assert_eq!(layout.width, 560);
        assert_eq!(layout.height, 92);
        assert_eq!(layout.x, (3440 - 560) / 2);
        assert_eq!(layout.y, 1440 - 92 - 14);
    }

    #[test]
    fn top_is_centred_and_below_the_edge() {
        let layout = DockLayout::compute(monitor(), &settings(DockEdge::Top));
        assert_eq!(layout.y, 14);
        assert_eq!(layout.x, (3440 - 560) / 2);
    }

    #[test]
    fn left_and_right_are_vertically_centred() {
        let left = DockLayout::compute(monitor(), &settings(DockEdge::Left));
        assert_eq!(left.x, 14);
        assert_eq!(left.y, (1440 - 92) / 2);
        let right = DockLayout::compute(monitor(), &settings(DockEdge::Right));
        assert_eq!(right.x, 3440 - 560 - 14);
        assert_eq!(right.y, (1440 - 92) / 2);
    }

    #[test]
    fn offsets_nudge_the_dock() {
        let mut dock = settings(DockEdge::Bottom);
        dock.offset_x = 100;
        dock.offset_y = -20;
        let layout = DockLayout::compute(monitor(), &dock);
        assert_eq!(layout.x, (3440 - 560) / 2 + 100);
        assert_eq!(layout.y, 1440 - 92 - 14 - 20);
    }

    #[test]
    fn a_huge_offset_cannot_push_the_dock_off_screen() {
        let mut dock = settings(DockEdge::Bottom);
        dock.offset_x = 2_000;
        let layout = DockLayout::compute(monitor(), &dock);
        assert!(layout.intersects(monitor()));
        assert!(layout.x + layout.width as i32 > monitor().left);
        dock.offset_x = -2_000;
        let layout = DockLayout::compute(monitor(), &dock);
        assert!(layout.intersects(monitor()));
    }

    #[test]
    fn scale_and_dpi_are_applied_before_layout() {
        let dock = DockSettings {
            scale: 1.5,
            ..settings(DockEdge::Bottom)
        };
        let layout = DockLayout::compute(monitor(), &dock);
        assert_eq!(layout.width, 840);
        assert_eq!(layout.height, 138);
    }

    #[test]
    fn a_secondary_monitor_uses_its_own_origin() {
        let second = MonitorArea {
            left: 3440,
            top: 0,
            width: 1920,
            height: 1080,
        };
        let layout = DockLayout::compute(second, &settings(DockEdge::Bottom));
        assert_eq!(layout.x, 3440 + (1920 - 560) / 2);
        assert_eq!(layout.y, 1080 - 92 - 14);
    }

    #[test]
    fn a_dock_wider_than_the_monitor_is_clipped_to_it() {
        let small = MonitorArea {
            left: 0,
            top: 0,
            width: 400,
            height: 300,
        };
        let layout = DockLayout::compute(small, &settings(DockEdge::Bottom));
        assert_eq!(layout.width, 400);
        assert_eq!(layout.x, 0);
    }
}
