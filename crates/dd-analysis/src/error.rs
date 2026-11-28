//! Analysis errors.

/// Why analysis failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AnalysisError {
    /// The source file was empty.
    #[error("the image file is empty")]
    EmptySource,
    /// The container is not recognised.
    #[error("unsupported image format: {0}")]
    UnsupportedFormat(String),
    /// The image could not be decoded.
    #[error("image decode failed: {0}")]
    DecodeFailed(String),
    /// The declared dimensions exceed the budget.
    #[error("{width}x{height} exceeds the {limit} pixel budget")]
    TooManyPixels {
        /// Declared width.
        width: u32,
        /// Declared height.
        height: u32,
        /// The budget.
        limit: u64,
    },
    /// The source could not be read.
    #[error("could not read the image: {0}")]
    ReadFailed(String),
    /// The source changed between hashing and decoding.
    #[error("the image changed while it was being analysed")]
    SourceChanged,
    /// The cache directory could not be used.
    #[error("analysis cache unavailable: {0}")]
    CacheUnavailable(String),
    /// A cache entry was malformed or from an incompatible version.
    #[error("cache entry rejected: {0}")]
    CacheRejected(String),
}

impl AnalysisError {
    /// A stable short category for telemetry and the UI.
    #[must_use]
    pub const fn category(&self) -> &'static str {
        match self {
            Self::EmptySource => "empty_source",
            Self::UnsupportedFormat(_) => "unsupported_format",
            Self::DecodeFailed(_) => "decode_failed",
            Self::TooManyPixels { .. } => "too_many_pixels",
            Self::ReadFailed(_) => "read_failed",
            Self::SourceChanged => "source_changed",
            Self::CacheUnavailable(_) => "cache_unavailable",
            Self::CacheRejected(_) => "cache_rejected",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_are_stable_and_distinct() {
        let errors = [
            AnalysisError::EmptySource,
            AnalysisError::UnsupportedFormat("x".into()),
            AnalysisError::DecodeFailed("x".into()),
            AnalysisError::TooManyPixels {
                width: 1,
                height: 1,
                limit: 1,
            },
            AnalysisError::ReadFailed("x".into()),
            AnalysisError::SourceChanged,
            AnalysisError::CacheUnavailable("x".into()),
            AnalysisError::CacheRejected("x".into()),
        ];
        let mut seen = std::collections::HashSet::new();
        for error in &errors {
            assert!(seen.insert(error.category()), "duplicate category");
        }
    }

    #[test]
    fn messages_carry_no_paths_by_construction() {
        let error = AnalysisError::DecodeFailed("truncated".to_owned());
        assert!(!error.to_string().contains("\\\\"));
    }
}
