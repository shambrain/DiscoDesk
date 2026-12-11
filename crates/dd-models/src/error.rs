//! Why a model asset could not be trusted, fetched or installed.
//!
//! Every variant is a refusal, not a warning: a model whose bytes do not match the
//! pinned checksum is never handed to the runtime.

use std::io;

/// A model registry, download or verification failure.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// The manifest is structurally wrong or names an unpinnable asset.
    #[error("the model manifest is invalid: {0}")]
    Manifest(String),
    /// The requested model id is not in this manifest.
    #[error("model {0} is not in the manifest")]
    UnknownModel(String),
    /// The model exists but the variant does not.
    #[error("model {model} has no variant {variant}")]
    UnknownVariant {
        /// The model id.
        model: String,
        /// The variant id that was requested.
        variant: String,
    },
    /// A file could not be read or written.
    #[error("could not access {path}: {source}")]
    Io {
        /// The path involved.
        path: String,
        /// The operating-system error.
        #[source]
        source: io::Error,
    },
    /// The server answered a ranged request with the start of the file, or refused the
    /// range. The downloader restarts from zero instead of appending misaligned bytes.
    #[error("the server did not honour the requested byte range")]
    RangeNotSatisfied,
    /// A file the manifest promised is not on disk.
    #[error("model file {0} is missing")]
    Missing(String),
    /// The transport failed, or the server answered unexpectedly.
    #[error("the download failed: {0}")]
    Fetch(String),
    /// The caller asked to stop.
    #[error("the download was cancelled")]
    Cancelled,
    /// The received length does not match the manifest.
    #[error("{file} is {actual} bytes, expected {expected}")]
    SizeMismatch {
        /// The file name in the manifest.
        file: String,
        /// Expected length.
        expected: u64,
        /// Actual length.
        actual: u64,
    },
    /// The bytes do not hash to the pinned digest.
    #[error("{file} has SHA-256 {actual}, expected {expected}")]
    ChecksumMismatch {
        /// The file name in the manifest.
        file: String,
        /// The pinned digest.
        expected: String,
        /// The digest of the bytes on disk.
        actual: String,
    },
}

impl ModelError {
    /// Wraps an I/O error with the path it concerned.
    pub(crate) fn io(path: &std::path::Path, source: io::Error) -> Self {
        Self::Io {
            path: path.display().to_string(),
            source,
        }
    }
}
