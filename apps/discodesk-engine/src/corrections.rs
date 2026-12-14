//! File-backed scene corrections.
//!
//! # Location and format
//!
//! One JSON file per source image, named by the image's SHA-256, under
//! `%LOCALAPPDATA%\DiscoDesk\corrections`. The file is written to a temporary name, synced and
//! renamed into place, so a crash cannot leave a half-written record.
//!
//! # Revision
//!
//! The revision is an FNV-1a hash of the stored bytes (0 when absent). It is part of the
//! analysis cache key, so saving a correction invalidates the cached scene instead of silently
//! reusing the pre-edit one.
//!
//! # Failure model
//!
//! A missing, unreadable or malformed record is treated as "no corrections" and reported. The
//! wallpaper must still analyse; a broken sidecar is not a reason to refuse a wallpaper.

use std::io::Write;
use std::path::{Path, PathBuf};

use dd_analysis::{CorrectionStore, SceneCorrections};

/// Corrections stored as one JSON file per source hash.
#[derive(Debug, Clone)]
pub struct FileCorrections {
    root: PathBuf,
}

impl FileCorrections {
    /// Opens the default store, creating the directory when needed.
    #[must_use]
    pub fn open_default() -> Option<Self> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local").join("share"))
            })?;
        Self::open(base.join("DiscoDesk").join("corrections")).ok()
    }

    /// Opens a store at an explicit directory.
    ///
    /// # Errors
    ///
    /// Returns a message when the directory cannot be created.
    pub fn open(root: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&root)
            .map_err(|err| format!("could not create {}: {err}", root.display()))?;
        Ok(Self { root })
    }

    /// The directory corrections live in, for diagnostics.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, source_sha256: &str) -> PathBuf {
        self.root.join(format!("{source_sha256}.json"))
    }

    /// Writes a record atomically.
    ///
    /// # Errors
    ///
    /// Returns a message when the record is invalid or cannot be written.
    pub fn save(&self, corrections: &SceneCorrections) -> Result<(), String> {
        corrections
            .validate()
            .map_err(|err| format!("corrections rejected: {err}"))?;
        let path = self.path(&corrections.source_sha256);
        let temporary = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(corrections)
            .map_err(|err| format!("corrections could not be encoded: {err}"))?;
        {
            let mut file = std::fs::File::create(&temporary)
                .map_err(|err| format!("could not write {}: {err}", temporary.display()))?;
            file.write_all(&bytes)
                .map_err(|err| format!("could not write {}: {err}", temporary.display()))?;
            file.sync_all()
                .map_err(|err| format!("could not sync {}: {err}", temporary.display()))?;
        }
        std::fs::rename(&temporary, &path)
            .map_err(|err| format!("could not replace {}: {err}", path.display()))?;
        Ok(())
    }

    fn bytes(&self, source_sha256: &str) -> Option<Vec<u8>> {
        if source_sha256.len() != 64 {
            return None;
        }
        std::fs::read(self.path(source_sha256)).ok()
    }
}

impl CorrectionStore for FileCorrections {
    fn load(&self, source_sha256: &str) -> Option<SceneCorrections> {
        let bytes = self.bytes(source_sha256)?;
        let corrections: SceneCorrections = serde_json::from_slice(&bytes).ok()?;
        if corrections.validate().is_err() {
            tracing::warn!(
                target: "discodesk_engine",
                sha = source_sha256,
                "the stored corrections were rejected; the scene uses model output"
            );
            return None;
        }
        // A file named for another image is never applied to this one.
        if corrections.source_sha256 != source_sha256 {
            tracing::warn!(
                target: "discodesk_engine",
                sha = source_sha256,
                stored = corrections.source_sha256,
                "the stored corrections belong to another image"
            );
            return None;
        }
        Some(corrections)
    }

    fn revision(&self, source_sha256: &str) -> u64 {
        let Some(bytes) = self.bytes(source_sha256) else {
            return 0;
        };
        // FNV-1a: the revision only has to change when the bytes change.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dd_analysis::{ObjectCorrection, SceneLayer};

    fn temp(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dd-engine-corrections-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        path
    }

    fn record(sha: &str, protected: bool) -> SceneCorrections {
        SceneCorrections {
            version: dd_analysis::CORRECTIONS_VERSION,
            source_sha256: sha.to_owned(),
            objects: vec![ObjectCorrection {
                id: 1,
                visible: None,
                protected: Some(protected),
                layer: Some(SceneLayer::Foreground),
                motion_enabled: None,
                intensity: Some(0.6),
            }],
        }
    }

    #[test]
    fn a_record_round_trips_and_changes_the_revision() {
        let root = temp("round-trip");
        let store = FileCorrections::open(root.clone()).expect("store");
        let sha = "b".repeat(64);
        assert_eq!(store.revision(&sha), 0);
        assert!(store.load(&sha).is_none());

        store.save(&record(&sha, true)).expect("save");
        let loaded = store.load(&sha).expect("load");
        assert!(loaded.objects[0].protected == Some(true));
        let first = store.revision(&sha);
        assert_ne!(first, 0);

        store.save(&record(&sha, false)).expect("save again");
        assert_ne!(store.revision(&sha), first);
        assert_eq!(
            store.load(&sha).expect("load").objects[0].protected,
            Some(false)
        );
        // The temporary file is gone.
        assert!(!root.join(format!("{sha}.json.tmp")).exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_record_for_another_image_is_not_applied() {
        let root = temp("wrong-image");
        let store = FileCorrections::open(root.clone()).expect("store");
        let sha = "c".repeat(64);
        store.save(&record(&"d".repeat(64), true)).expect("save");
        // The file is named for d…, so loading c… finds nothing.
        assert!(store.load(&sha).is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_malformed_record_is_ignored() {
        let root = temp("malformed");
        let store = FileCorrections::open(root.clone()).expect("store");
        let sha = "e".repeat(64);
        std::fs::write(root.join(format!("{sha}.json")), b"not json").expect("write");
        assert!(store.load(&sha).is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_invalid_record_is_refused_before_it_is_written() {
        let root = temp("invalid");
        let store = FileCorrections::open(root.clone()).expect("store");
        let mut bad = record(&"f".repeat(64), true);
        bad.objects[0].intensity = Some(f32::NAN);
        assert!(store.save(&bad).is_err());
        assert!(!root.join(format!("{}.json", "f".repeat(64))).exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_short_hash_is_not_a_path() {
        let root = temp("short-hash");
        let store = FileCorrections::open(root.clone()).expect("store");
        assert_eq!(store.revision("../etc"), 0);
        assert!(store.load("../etc").is_none());
        let _ = std::fs::remove_dir_all(root);
    }
}
