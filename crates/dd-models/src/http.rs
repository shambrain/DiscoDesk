//! The HTTPS transport for model files.
//!
//! Separate from the install logic so tests never touch the network and so a platform
//! transport can replace it without changing verification. Redirects are followed (the
//! pinned Hugging Face `resolve/<revision>` URLs redirect to a CDN); a ranged request must
//! come back as `206`, otherwise the downloader restarts from zero rather than appending to
//! bytes that came from the start of the file.

use std::io::{Read, Write};
use std::time::Duration;

use crate::download::{Fetched, Fetcher};
use crate::error::ModelError;

/// The largest single read request made to the transport.
const CHUNK: usize = 64 * 1024;

/// An HTTPS fetcher with explicit stall timeouts.
#[derive(Debug, Clone)]
pub struct HttpFetcher {
    agent: ureq::Agent,
}

impl HttpFetcher {
    /// Builds a fetcher with a 30 s connect budget and a 60 s per-read stall budget.
    ///
    /// There is deliberately no global timeout: a 95 MiB model on a slow link is legitimate,
    /// while a connection that stops producing bytes is not.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Fetch`] if the agent configuration is rejected.
    pub fn new() -> Result<Self, ModelError> {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .build();
        Ok(Self {
            agent: ureq::Agent::new_with_config(config),
        })
    }
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, url: &str, offset: u64, sink: &mut dyn Write) -> Result<Fetched, ModelError> {
        let mut request = self.agent.get(url);
        if offset > 0 {
            request = request.header("Range", format!("bytes={offset}-"));
        }
        let mut response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::StatusCode(416)) if offset > 0 => {
                return Err(ModelError::RangeNotSatisfied);
            }
            Err(err) => return Err(ModelError::Fetch(err.to_string())),
        };

        let status = response.status().as_u16();
        if offset > 0 && status != 206 {
            // 200 means the server ignored the range and is sending the whole file.
            return Err(ModelError::RangeNotSatisfied);
        }
        if !(200..300).contains(&status) {
            return Err(ModelError::Fetch(format!("HTTP {status} for {url}")));
        }

        let mut reader = response.body_mut().as_reader();
        let mut buffer = vec![0_u8; CHUNK];
        let mut written = 0_u64;
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|err| ModelError::Fetch(err.to_string()))?;
            if read == 0 {
                break;
            }
            sink.write_all(&buffer[..read]).map_err(|err| {
                if err.kind() == std::io::ErrorKind::Interrupted {
                    ModelError::Cancelled
                } else {
                    ModelError::Fetch(err.to_string())
                }
            })?;
            written += read as u64;
        }
        Ok(Fetched { written })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ranged request must come back as the requested tail, not the whole file.
    ///
    /// Ignored by default; `cargo test -p dd-models -- --ignored`.
    #[test]
    #[ignore = "requires network access"]
    fn a_ranged_request_returns_only_the_tail() {
        let fetcher = HttpFetcher::new().expect("agent");
        let url = "https://huggingface.co/onnx-community/depth-anything-v2-small/resolve/4472b7362082ad9968fee890ca0f1e5aca36b93d/config.json";
        let mut whole = Vec::new();
        let first = fetcher.fetch(url, 0, &mut whole).expect("whole");
        let mut tail = Vec::new();
        let second = fetcher.fetch(url, 10, &mut tail).expect("tail");
        assert_eq!(first.written, whole.len() as u64);
        assert_eq!(second.written, (whole.len() - 10) as u64);
        assert_eq!(tail, whole[10..]);
    }

    /// Downloads a 38-byte file from the pinned Depth Anything revision.
    ///
    /// Ignored by default: it is a network test, run deliberately with
    /// `cargo test -p dd-models -- --ignored`.
    #[test]
    #[ignore = "requires network access"]
    fn a_pinned_small_file_arrives_intact() {
        let fetcher = HttpFetcher::new().expect("agent");
        let mut bytes = Vec::new();
        let fetched = fetcher
            .fetch(
                "https://huggingface.co/onnx-community/depth-anything-v2-small/resolve/4472b7362082ad9968fee890ca0f1e5aca36b93d/config.json",
                0,
                &mut bytes,
            )
            .expect("download");
        assert_eq!(fetched.written, bytes.len() as u64);
        assert!(!bytes.is_empty());
        let value: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(value["model_type"], "depth_anything");
    }
}
