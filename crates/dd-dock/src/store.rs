//! Versioned, atomic persistence of the dock settings.
//!
//! One JSON file, written to a temporary file and renamed into place so a crash mid-write
//! cannot leave a half-written settings file. A file from a newer format version is
//! refused instead of guessed at.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::settings::{DOCK_SETTINGS_VERSION, DockSettings};

/// Why a settings file could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum DockError {
    /// The settings file is not valid JSON or does not match the schema.
    #[error("the dock settings are invalid: {0}")]
    Invalid(String),
    /// The file was written by a newer version of the application.
    #[error("the dock settings use format version {found}, newer than {supported}")]
    UnsupportedVersion {
        /// The version found in the file.
        found: u32,
        /// The newest version this build understands.
        supported: u32,
    },
    /// The file could not be read or written.
    #[error("dock settings I/O failed: {0}")]
    Io(String),
}

/// The on-disk document.
#[derive(Debug, Serialize, Deserialize)]
struct Document {
    version: u32,
    dock: DockSettings,
}

/// Loads and saves [`DockSettings`] at a path.
#[derive(Debug, Clone)]
pub struct DockStore {
    path: PathBuf,
}

impl DockStore {
    /// A store at an explicit file path.
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The default store under the application's local data directory.
    ///
    /// Returns `None` when no local data directory is defined, which is the honest answer
    /// on a stripped-down environment; the engine then runs with defaults.
    #[must_use]
    pub fn default_location() -> Option<Self> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(Self::at(base.join("DiscoDesk").join(crate::DOCK_FILE_NAME)))
    }

    /// The file this store reads and writes.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the settings, or `None` when the file does not exist yet.
    ///
    /// # Errors
    ///
    /// Returns [`DockError::Invalid`] for malformed JSON, [`DockError::UnsupportedVersion`]
    /// for a newer format, and [`DockError::Io`] when an existing file cannot be read.
    pub fn load(&self) -> Result<Option<DockSettings>, DockError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(DockError::Io(err.to_string())),
        };
        let document: Document =
            serde_json::from_str(&text).map_err(|err| DockError::Invalid(err.to_string()))?;
        if document.version > DOCK_SETTINGS_VERSION {
            return Err(DockError::UnsupportedVersion {
                found: document.version,
                supported: DOCK_SETTINGS_VERSION,
            });
        }
        // Version 1 is the only format so far; older versions are migrated here when one
        // exists. Sanitise on load so a hand-edited file cannot put a NaN on the GPU.
        document
            .dock
            .sanitised()
            .map(Some)
            .map_err(DockError::Invalid)
    }

    /// Writes the settings atomically.
    ///
    /// # Errors
    ///
    /// Returns [`DockError::Invalid`] when the settings are not finite,
    /// [`DockError::Io`] when the directory or file cannot be written.
    pub fn save(&self, settings: &DockSettings) -> Result<(), DockError> {
        let clean = settings.clone().sanitised().map_err(DockError::Invalid)?;
        let document = Document {
            version: DOCK_SETTINGS_VERSION,
            dock: clean,
        };
        let json = serde_json::to_vec_pretty(&document)
            .map_err(|err| DockError::Invalid(err.to_string()))?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|err| DockError::Io(err.to_string()))?;
        }
        // A per-process, per-write temporary name: two engine instances (or two test
        // binaries) that share a settings file must not rename each other's temporary out
        // from under the other, which surfaces as `ERROR_FILE_NOT_FOUND` from `rename`.
        static SAVE_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let sequence = SAVE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temporary = self
            .path
            .with_extension(format!("json.{}.{sequence}.tmp", std::process::id()));
        {
            let mut file =
                fs::File::create(&temporary).map_err(|err| DockError::Io(err.to_string()))?;
            file.write_all(&json)
                .map_err(|err| DockError::Io(err.to_string()))?;
            file.sync_all()
                .map_err(|err| DockError::Io(err.to_string()))?;
        }
        fs::rename(&temporary, &self.path).map_err(|err| {
            let _ = fs::remove_file(&temporary);
            DockError::Io(err.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DockEdge;

    fn directory(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("dd-dock-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp dir");
        path
    }

    #[test]
    fn a_missing_file_is_not_an_error() {
        let store = DockStore::at(directory("missing").join("dock.json"));
        assert_eq!(store.load().expect("load"), None);
    }

    #[test]
    fn settings_round_trip_and_replace_atomically() {
        let root = directory("round-trip");
        let store = DockStore::at(root.join("dock.json"));
        let first = DockSettings {
            edge: DockEdge::Top,
            width: 640,
            ..DockSettings::default()
        };
        store.save(&first).expect("save");
        assert_eq!(store.load().expect("load"), Some(first));

        let second = DockSettings {
            edge: DockEdge::Right,
            show_visualizer: false,
            ..DockSettings::default()
        };
        store.save(&second).expect("save again");
        assert_eq!(store.load().expect("load"), Some(second));
        // The temporary file must not survive a successful save.
        let leftovers: Vec<_> = fs::read_dir(&root)
            .expect("list")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn two_writers_at_once_do_not_lose_the_file() {
        let root = directory("concurrent");
        let store = DockStore::at(root.join("dock.json"));
        let mut handles = Vec::new();
        for index in 0..4_u32 {
            let store = store.clone();
            handles.push(std::thread::spawn(move || {
                let settings = DockSettings {
                    width: 480 + index * 8,
                    ..DockSettings::default()
                };
                store.save(&settings)
            }));
        }
        for handle in handles {
            handle.join().expect("writer").expect("save");
        }
        // Whatever won, the file is complete and readable.
        assert!(store.load().expect("load").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn malformed_json_is_refused() {
        let root = directory("malformed");
        let path = root.join("dock.json");
        fs::write(&path, "{ not json").expect("write");
        let store = DockStore::at(&path);
        assert!(matches!(store.load(), Err(DockError::Invalid(_))));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_newer_format_is_refused_instead_of_guessed() {
        let root = directory("newer");
        let path = root.join("dock.json");
        fs::write(
            &path,
            serde_json::json!({
                "version": DOCK_SETTINGS_VERSION + 1,
                "dock": DockSettings::default(),
            })
            .to_string(),
        )
        .expect("write");
        let store = DockStore::at(&path);
        assert!(matches!(
            store.load(),
            Err(DockError::UnsupportedVersion { .. })
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_hand_edited_nan_is_refused_on_load() {
        let root = directory("nan");
        let path = root.join("dock.json");
        let mut value = serde_json::to_value(DockSettings::default()).expect("value");
        value["opacity"] = serde_json::json!("NaN");
        fs::write(
            &path,
            serde_json::json!({ "version": 1, "dock": value }).to_string(),
        )
        .expect("write");
        let store = DockStore::at(&path);
        assert!(matches!(store.load(), Err(DockError::Invalid(_))));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saving_non_finite_settings_is_refused() {
        let root = directory("save-nan");
        let store = DockStore::at(root.join("dock.json"));
        let settings = DockSettings {
            opacity: f32::NAN,
            ..DockSettings::default()
        };
        assert!(matches!(store.save(&settings), Err(DockError::Invalid(_))));
        let _ = fs::remove_dir_all(&root);
    }
}
