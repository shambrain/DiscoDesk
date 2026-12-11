//! Why inference could not run.
//!
//! Every variant is a refusal that the analysis pipeline can fall back from; nothing
//! here is a warning that lets an unvalidated model output reach the renderer.

/// An inference failure.
#[derive(Debug, thiserror::Error)]
pub enum InferenceError {
    /// ONNX Runtime could not be initialised or a session option was rejected.
    #[error("ONNX Runtime could not be initialised: {0}")]
    Environment(String),
    /// The model file could not be opened or is not a valid ONNX graph.
    #[error("the model at {path} could not be loaded: {source}")]
    Load {
        /// The model path.
        path: String,
        /// The runtime error.
        #[source]
        source: ort::Error,
    },
    /// The session options were rejected (for example an execution provider).
    #[error("the session could not be configured: {0}")]
    SessionConfig(String),
    /// The graph ran but a tensor could not be read or written.
    #[error("inference failed: {0}")]
    Run(#[from] ort::Error),
    /// The graph's interface is not the one this adapter implements.
    #[error("the model interface is unexpected: {0}")]
    Interface(String),
    /// The input buffer does not match the declared dimensions.
    #[error("the image buffer is {actual} bytes, expected {expected} for {width}x{height} RGB8")]
    ImageBuffer {
        /// Bytes provided.
        actual: usize,
        /// Bytes required.
        expected: usize,
        /// Width used for the expectation.
        width: u32,
        /// Height used for the expectation.
        height: u32,
    },
    /// Inference is already running on this adapter.
    #[error("the inference session is busy")]
    Busy,
}
