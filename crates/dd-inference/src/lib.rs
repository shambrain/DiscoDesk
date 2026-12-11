//! DiscoDesk local inference adapters.
//!
//! This crate is the only place that links ONNX Runtime. It exposes provider discovery and
//! a Depth Anything V2 Small adapter that implements [`dd_analysis::DepthEstimator`], so the
//! analysis pipeline consumes a model plane through the same seam as the deterministic
//! heuristic. It does not download models (that is `dd-models`), does not run in the render
//! loop, and never claims GPU execution without evidence.
//!
//! ONNX Runtime allows one environment per process. [`init`] builds it once, optionally with
//! a logger whose messages the caller can keep (the probe uses that to read ONNX Runtime's
//! own execution-provider placement log).

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod depth;
pub mod error;
pub mod provider;

pub use depth::{DepthAnything, INPUT_SIDE};
pub use error::InferenceError;
pub use provider::{Provider, candidates, directml_compiled};

use std::sync::{Arc, Mutex, OnceLock};

/// One logger callback: `(level, category, id, code location, message)`.
pub type LogSink = Arc<Mutex<Vec<String>>>;

static ENVIRONMENT: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

/// Initialises ONNX Runtime for this process.
///
/// Calling it again is a no-op; the first call decides whether a logger is installed.
///
/// # Errors
///
/// Returns [`InferenceError::Environment`] when the runtime rejects the configuration.
pub fn init(capture_logs: Option<LogSink>) -> Result<(), InferenceError> {
    let built = ENVIRONMENT.get_or_init(|| {
        let mut builder = ort::init().with_name("discodesk");
        if let Some(sink) = capture_logs {
            builder = builder.with_logger(Arc::new(
                move |level: ort::logging::LogLevel,
                      category: &str,
                      _id: &str,
                      _location: &str,
                      message: &str| {
                    if let Ok(mut lines) = sink.lock() {
                        lines.push(format!("{level:?} {category}: {message}"));
                    }
                },
            ));
        }
        builder.build().map_err(|err| err.to_string())
    });
    match built {
        Ok(_) => Ok(()),
        Err(message) => Err(InferenceError::Environment(message.clone())),
    }
}

/// The process-wide environment, initialising it without a logger if necessary.
pub(crate) fn environment() -> Result<&'static ort::environment::Environment, InferenceError> {
    init(None)?;
    match ENVIRONMENT.get() {
        Some(Ok(environment)) => Ok(environment),
        Some(Err(message)) => Err(InferenceError::Environment(message.clone())),
        None => Err(InferenceError::Environment(
            "ONNX Runtime is not initialised".to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialising_twice_is_harmless() {
        init(None).expect("first init");
        init(None).expect("second init");
        assert!(environment().is_ok());
    }

    #[test]
    fn directml_is_only_claimed_when_compiled() {
        if directml_compiled() {
            assert!(candidates().contains(&Provider::DirectMl));
        } else {
            assert!(!candidates().contains(&Provider::DirectMl));
        }
        assert_eq!(candidates().last().copied(), Some(Provider::Cpu));
    }
}
