//! DiscoDesk dock state: settings, layout and persistence.
//!
//! This crate owns no window, no GPU surface and no audio. It answers three
//! questions the engine needs before it creates anything:
//!
//! * what the dock should look like ([`DockSettings`]),
//! * where it goes on a monitor ([`DockLayout::compute`]),
//! * and what the user chose last time ([`DockStore`]).
//!
//! Keeping this pure is what lets the layout maths be tested without a desktop, and
//! lets the same settings be validated before they reach a window procedure.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

pub mod layout;
pub mod settings;
pub mod store;

pub use layout::{DockLayout, MonitorArea};
pub use settings::{DOCK_SETTINGS_VERSION, DockEdge, DockSettings};
pub use store::{DockError, DockStore};

/// The file name used inside the application's data directory.
pub const DOCK_FILE_NAME: &str = "dock.json";
