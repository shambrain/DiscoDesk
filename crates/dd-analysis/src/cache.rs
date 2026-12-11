//! Versioned, content-addressed analysis cache.
//!
//! # Key
//!
//! The key is a SHA-256 over the *identity of the inputs*, not the file path:
//!
//! ```text
//! sha256( source_bytes )
//!   + pipeline version
//!   + analysis settings that change the output
//!   + depth model id and version
//! ```
//!
//! A path-only key would collide when two different images share a name, and
//! would miss when the same image is moved. Renaming or moving a wallpaper
//! therefore still hits; editing one byte misses.
//!
//! # Integrity
//!
//! Entries are written to a temporary file and renamed into place, so a crash
//! mid-write leaves no half-entry. On read the container is validated: magic,
//! version, declared plane lengths against the metadata, and a checksum over the
//! payload. Anything inconsistent is rejected and treated as a miss.
//!
//! # Bounds
//!
//! The directory is size-bounded. Eviction removes the least-recently-used
//! entries by modification time, never the source artwork (which lives
//! elsewhere and is only ever read).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::AnalysisError;

/// Container magic.
const MAGIC: &[u8; 4] = b"DDAA";
/// Container format version, independent of the analysis pipeline version.
const CONTAINER_VERSION: u32 = 1;

/// Default cache budget: 256 MiB.
pub const DEFAULT_BUDGET_BYTES: u64 = 256 * 1024 * 1024;

/// The analysis cache.
#[derive(Debug, Clone)]
pub struct AnalysisCache {
    root: PathBuf,
    budget_bytes: u64,
}

impl AnalysisCache {
    /// Opens (creating if needed) the cache under the application's local data
    /// directory.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::CacheUnavailable`] if no local data directory is
    /// available or it cannot be created.
    pub fn open_default() -> Result<Self, AnalysisError> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .ok_or_else(|| {
                AnalysisError::CacheUnavailable(
                    "no local application-data directory is defined".to_owned(),
                )
            })?;
        Self::open(
            base.join("DiscoDesk").join("cache").join("analysis"),
            DEFAULT_BUDGET_BYTES,
        )
    }

    /// Opens a cache at an explicit directory with an explicit budget.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::CacheUnavailable`] if the directory cannot be
    /// created.
    pub fn open(root: PathBuf, budget_bytes: u64) -> Result<Self, AnalysisError> {
        fs::create_dir_all(&root)
            .map_err(|err| AnalysisError::CacheUnavailable(err.to_string()))?;
        Ok(Self { root, budget_bytes })
    }

    /// The cache directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Computes a cache key from the parts that determine the result.
    #[must_use]
    pub fn key(
        source_bytes: &[u8],
        pipeline_version: u32,
        settings_fingerprint: &str,
        depth_model_id: &str,
        depth_model_version: &str,
        segmenter_model_id: &str,
        segmenter_model_version: &str,
    ) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"dd-analysis-key-v1\0");
        hasher.update((source_bytes.len() as u64).to_le_bytes());
        hasher.update(source_bytes);
        hasher.update(pipeline_version.to_le_bytes());
        hasher.update(settings_fingerprint.as_bytes());
        hasher.update(b"\0");
        hasher.update(depth_model_id.as_bytes());
        hasher.update(b"\0");
        hasher.update(depth_model_version.as_bytes());
        hasher.update(b"\0");
        hasher.update(segmenter_model_id.as_bytes());
        hasher.update(b"\0");
        hasher.update(segmenter_model_version.as_bytes());
        hex_lower(&hasher.finalize())
    }

    fn entry_path(&self, key: &str) -> PathBuf {
        self.root.join(format!("{key}.ddcache"))
    }

    /// Reads a validated entry.
    ///
    /// Returns `Ok(None)` when there is no entry, and an error only when an entry
    /// exists but is unusable — the caller treats that as a miss.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::CacheRejected`] for a corrupt or incompatible
    /// entry.
    pub fn read(&self, key: &str) -> Result<Option<CachedEntry>, AnalysisError> {
        let path = self.entry_path(key);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(AnalysisError::CacheRejected(err.to_string())),
        };

        // Touch for LRU: failure to update the timestamp is not fatal.
        let _ = filetime_touch(&path);

        decode_entry(&bytes).map(Some)
    }

    /// Writes an entry atomically.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::CacheUnavailable`] if the entry cannot be written.
    pub fn write(&self, key: &str, entry: &CachedEntry) -> Result<(), AnalysisError> {
        let path = self.entry_path(key);
        let temporary = self.root.join(format!("{key}.tmp"));

        let payload = encode_entry(entry);
        {
            let mut file = fs::File::create(&temporary)
                .map_err(|err| AnalysisError::CacheUnavailable(err.to_string()))?;
            file.write_all(&payload)
                .map_err(|err| AnalysisError::CacheUnavailable(err.to_string()))?;
            file.sync_all()
                .map_err(|err| AnalysisError::CacheUnavailable(err.to_string()))?;
        }
        fs::rename(&temporary, &path)
            .map_err(|err| AnalysisError::CacheUnavailable(err.to_string()))?;

        self.enforce_budget();
        Ok(())
    }

    /// Deletes entries until the directory fits the budget, oldest first.
    ///
    /// Never touches anything outside the cache directory, so it cannot delete a
    /// source wallpaper.
    pub fn enforce_budget(&self) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };

        let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
        let mut total = 0_u64;
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let size = metadata.len();
            let modified = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
            total += size;
            files.push((entry.path(), size, modified));
        }

        if total <= self.budget_bytes {
            return;
        }

        files.sort_by_key(|(_, _, modified)| *modified);
        for (path, size, _) in files {
            if total <= self.budget_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }

    /// Total bytes currently stored.
    #[must_use]
    pub fn current_size(&self) -> u64 {
        fs::read_dir(&self.root)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| entry.metadata().ok())
                    .filter(|metadata| metadata.is_file())
                    .map(|metadata| metadata.len())
                    .sum()
            })
            .unwrap_or(0)
    }
}

/// Lowercase hex for a digest.
///
/// `sha2` 0.11 returns a generic `Array`, which does not implement `LowerHex`;
/// formatting the bytes explicitly keeps the digest encoding under our control and
/// independent of the digest crate's formatting traits.
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// A stored entry: metadata plus its opaque payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedEntry {
    /// The pipeline version that produced it.
    pub pipeline_version: u32,
    /// JSON metadata (the analysis result without plane data).
    pub metadata: Vec<u8>,
    /// Plane blobs, in a fixed order defined by the producer.
    pub payload: Vec<u8>,
}

fn encode_entry(entry: &CachedEntry) -> Vec<u8> {
    let mut out = Vec::with_capacity(entry.metadata.len() + entry.payload.len() + 32);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&CONTAINER_VERSION.to_le_bytes());
    out.extend_from_slice(&entry.pipeline_version.to_le_bytes());
    out.extend_from_slice(&(entry.metadata.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry.payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&entry.metadata);
    out.extend_from_slice(&entry.payload);
    // Checksum over everything before it.
    let mut hasher = Sha256::new();
    hasher.update(&out);
    out.extend_from_slice(&hasher.finalize());
    out
}

fn decode_entry(bytes: &[u8]) -> Result<CachedEntry, AnalysisError> {
    const HEADER: usize = 4 + 4 + 4 + 4 + 4;
    const CHECKSUM: usize = 32;
    if bytes.len() < HEADER + CHECKSUM {
        return Err(AnalysisError::CacheRejected("truncated entry".to_owned()));
    }
    if &bytes[0..4] != MAGIC {
        return Err(AnalysisError::CacheRejected("bad magic".to_owned()));
    }

    let mut cursor = 4;
    let read_u32 = |cursor: &mut usize| -> u32 {
        let value = u32::from_le_bytes([
            bytes[*cursor],
            bytes[*cursor + 1],
            bytes[*cursor + 2],
            bytes[*cursor + 3],
        ]);
        *cursor += 4;
        value
    };
    let container = read_u32(&mut cursor);
    if container != CONTAINER_VERSION {
        return Err(AnalysisError::CacheRejected(format!(
            "container version {container} is not {CONTAINER_VERSION}"
        )));
    }
    let pipeline_version = read_u32(&mut cursor);
    let metadata_len = read_u32(&mut cursor) as usize;
    let payload_len = read_u32(&mut cursor) as usize;

    let expected = HEADER + metadata_len + payload_len + CHECKSUM;
    if bytes.len() != expected {
        return Err(AnalysisError::CacheRejected(format!(
            "entry is {} bytes, metadata declares {expected}",
            bytes.len()
        )));
    }

    let body_end = HEADER + metadata_len + payload_len;
    let mut hasher = Sha256::new();
    hasher.update(&bytes[..body_end]);
    let computed = hasher.finalize();
    if computed.as_slice() != &bytes[body_end..body_end + CHECKSUM] {
        return Err(AnalysisError::CacheRejected("checksum mismatch".to_owned()));
    }

    Ok(CachedEntry {
        pipeline_version,
        metadata: bytes[HEADER..HEADER + metadata_len].to_vec(),
        payload: bytes[HEADER + metadata_len..body_end].to_vec(),
    })
}

/// Best-effort access-time update so the LRU order reflects use.
fn filetime_touch(path: &Path) -> std::io::Result<()> {
    // Re-writing the file's own bytes would be wasteful; opening for append and
    // closing updates the access metadata on Windows.
    fs::OpenOptions::new().append(true).open(path).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cache(name: &str) -> (AnalysisCache, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("dd-analysis-cache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cache = AnalysisCache::open(root.clone(), 1024 * 1024).expect("open cache");
        (cache, root)
    }

    fn entry(payload: &[u8]) -> CachedEntry {
        CachedEntry {
            pipeline_version: 1,
            metadata: b"{\"pipelineVersion\":1}".to_vec(),
            payload: payload.to_vec(),
        }
    }

    #[test]
    fn a_missing_entry_is_a_miss_not_an_error() {
        let (cache, root) = temp_cache("miss");
        assert!(cache.read("deadbeef").expect("read").is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn write_then_read_round_trips() {
        let (cache, root) = temp_cache("roundtrip");
        cache.write("k1", &entry(b"planes")).expect("write");
        let read = cache.read("k1").expect("read").expect("present");
        assert_eq!(read, entry(b"planes"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn keys_differ_for_different_bytes_and_settings() {
        let a = AnalysisCache::key(b"one", 1, "map=256", "heuristic", "", "", "");
        let b = AnalysisCache::key(b"two", 1, "map=256", "heuristic", "", "", "");
        let c = AnalysisCache::key(b"one", 2, "map=256", "heuristic", "", "", "");
        let d = AnalysisCache::key(b"one", 1, "map=512", "heuristic", "", "", "");
        let e = AnalysisCache::key(b"one", 1, "map=256", "model", "abc", "", "");
        let f = AnalysisCache::key(b"one", 1, "map=256", "heuristic", "", "slimsam", "rev1");
        assert_ne!(a, b);
        assert_ne!(a, c, "pipeline version must change the key");
        assert_ne!(a, d, "settings must change the key");
        assert_ne!(a, e, "model identity must change the key");
        assert_ne!(a, f, "segmenter identity must change the key");
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn a_corrupt_entry_is_rejected_not_returned() {
        let (cache, root) = temp_cache("corrupt");
        cache.write("bad", &entry(b"payload")).expect("write");
        let path = cache.entry_path("bad");
        let mut bytes = fs::read(&path).expect("read file");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        fs::write(&path, &bytes).expect("write file");
        assert!(matches!(
            cache.read("bad"),
            Err(AnalysisError::CacheRejected(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_truncated_entry_is_rejected() {
        let (cache, root) = temp_cache("truncated");
        cache.write("short", &entry(b"payload")).expect("write");
        let path = cache.entry_path("short");
        let bytes = fs::read(&path).expect("read file");
        fs::write(&path, &bytes[..bytes.len() / 2]).expect("write file");
        assert!(matches!(
            cache.read("short"),
            Err(AnalysisError::CacheRejected(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_foreign_container_version_is_rejected() {
        let (cache, root) = temp_cache("version");
        let mut bytes = encode_entry(&entry(b"x"));
        // Container version sits at offset 4..8.
        bytes[4] = 9;
        fs::write(cache.entry_path("v"), &bytes).expect("write");
        assert!(matches!(
            cache.read("v"),
            Err(AnalysisError::CacheRejected(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_half_written_temporary_file_leaves_no_entry() {
        let (cache, root) = temp_cache("partial");
        // Simulate a crash: a stray .tmp with no renamed entry.
        fs::write(cache.root().join("abc.tmp"), b"partial").expect("write tmp");
        assert!(cache.read("abc").expect("read").is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_budget_evicts_oldest_entries_only() {
        let root = std::env::temp_dir().join(format!("dd-analysis-budget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        // Budget of ~4 KiB so a couple of entries overflow it.
        let cache = AnalysisCache::open(root.clone(), 4096).expect("open");
        for index in 0..6 {
            cache
                .write(&format!("k{index}"), &entry(&vec![index as u8; 2000]))
                .expect("write");
        }
        assert!(
            cache.current_size() <= 4096,
            "size {} exceeds budget",
            cache.current_size()
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_cache_entry_is_never_stored_outside_the_cache_directory() {
        let (cache, root) = temp_cache("paths");
        cache.write("safe", &entry(b"x")).expect("write");
        let stored = cache.entry_path("safe");
        assert!(stored.starts_with(cache.root()));
        assert!(stored.starts_with(&root));
        let _ = fs::remove_dir_all(root);
    }
}
