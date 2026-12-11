//! DiscoDesk local model assets: registry, verification and secure acquisition.
//!
//! # Scope
//!
//! This crate owns *which* model files DiscoDesk may use, where they come from, and whether
//! the bytes on disk are the pinned ones. It owns no inference: `dd-inference` (or the
//! analysis adapter that wraps ONNX Runtime) consumes an installed variant through this
//! crate's paths and never downloads anything itself.
//!
//! # What is guaranteed
//!
//! * A manifest entry names an immutable upstream revision and a SHA-256 per file; an
//!   unpinned URL is rejected before it can be fetched.
//! * Only weights licensed for commercial redistribution appear in the shipped manifest.
//! * Downloads are resumable, cancellable, size-bounded and atomic.
//! * A file is never visible under its final name until it has hashed correctly.
//!
//! ```no_run
//! use dd_models::{Downloader, HttpFetcher, Manifest, ModelStore};
//! use std::sync::atomic::AtomicBool;
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let manifest = Manifest::builtin()?;
//! let model = manifest.require_model("depth-anything-v2-small")?;
//! let store = ModelStore::default_location().ok_or("no local data directory")?;
//! let fetcher = HttpFetcher::new()?;
//! let downloader = Downloader::new(store, fetcher);
//! downloader.install_default(model, &AtomicBool::new(false), &mut |_progress| {})?;
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod download;
pub mod error;
#[cfg(feature = "http")]
pub mod http;
pub mod manifest;
pub mod store;

pub use download::{Downloader, Fetched, Fetcher, FileFetcher, Progress};
pub use error::ModelError;
#[cfg(feature = "http")]
pub use http::HttpFetcher;
pub use manifest::{
    FileEntry, InputSpec, LicenseInfo, MANIFEST_SCHEMA_VERSION, Manifest, ModelEntry, ModelRole,
    OutputSpec, Variant,
};
pub use store::{FileState, FileStatus, ModelStore, VariantState, VariantStatus, sha256_file};
