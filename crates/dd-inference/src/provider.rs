//! Which execution provider a session was created with.
//!
//! The candidates are not the same as proof of where the graph ran: registering DirectML
//! is a request, and ONNX Runtime may place some or all nodes on the CPU. The adapter
//! reports the provider it requested and the probe records the runtime's own placement
//! log, so a claim of GPU execution has evidence behind it.

/// An ONNX Runtime execution provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// DirectML (DirectX 12) on Windows.
    DirectMl,
    /// The portable CPU provider.
    Cpu,
}

impl Provider {
    /// The name ONNX Runtime uses in logs and diagnostics.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::DirectMl => "DirectMLExecutionProvider",
            Self::Cpu => "CPUExecutionProvider",
        }
    }
}

/// Whether this build can even ask for DirectML.
///
/// The feature is separate from the platform: a Windows build without the feature (and any
/// non-Windows build) can only use the CPU provider.
#[must_use]
pub const fn directml_compiled() -> bool {
    cfg!(all(windows, feature = "directml"))
}

/// The providers this build may request, most capable first.
#[must_use]
pub fn candidates() -> Vec<Provider> {
    let mut providers = Vec::with_capacity(2);
    if directml_compiled() {
        providers.push(Provider::DirectMl);
    }
    providers.push(Provider::Cpu);
    providers
}
