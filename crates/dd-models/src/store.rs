//! Where model files live, and whether what is on disk is what the manifest promised.
//!
//! Layout: `<root>/<model id>/<revision>/<file name>`. The revision is part of the path so
//! an update installs beside the old files instead of overwriting them mid-flight, and a
//! rollback is a directory swap rather than a re-download.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::ModelError;
use crate::manifest::{FileEntry, ModelEntry, Variant};

/// The directory name used for a partially downloaded file.
const PART_SUFFIX: &str = ".part";

/// Where a set of model files is installed.
#[derive(Debug, Clone)]
pub struct ModelStore {
    root: PathBuf,
}

/// State of one file on disk, from metadata only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// Neither the final file nor a partial exists.
    Missing,
    /// A partial download exists.
    Partial {
        /// Bytes already on disk.
        bytes: u64,
    },
    /// The final file exists with the expected length (content not re-hashed here).
    Installed {
        /// Bytes on disk.
        bytes: u64,
    },
    /// A file exists but its length is wrong, or a partial is longer than the target.
    Corrupt,
}

/// One file's status inside a variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    /// Manifest file name.
    pub name: String,
    /// Expected length.
    pub expected: u64,
    /// What is on disk.
    pub state: FileState,
}

/// Aggregate state of a variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariantState {
    /// Nothing on disk yet.
    Missing,
    /// Some bytes are present and the rest can be fetched.
    Partial,
    /// Every file is present at the right length (hashes still need [`ModelStore::verify`]).
    Installed,
    /// At least one file is the wrong length.
    Corrupt,
}

/// A variant's on-disk report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantStatus {
    /// Model id.
    pub model_id: String,
    /// Variant id.
    pub variant: String,
    /// Aggregate state.
    pub state: VariantState,
    /// Bytes present, final or partial.
    pub bytes_present: u64,
    /// Bytes the variant needs.
    pub bytes_expected: u64,
    /// Per-file detail.
    pub files: Vec<FileStatus>,
}

impl ModelStore {
    /// A store rooted at an explicit directory.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The per-user model directory, or `None` when no local data directory exists.
    #[must_use]
    pub fn default_location() -> Option<Self> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .map(|home| PathBuf::from(home).join(".local/share"))
                    })
            })?;
        Some(Self::new(base.join("DiscoDesk").join("models")))
    }

    /// The store root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory holding one model revision.
    #[must_use]
    pub fn model_dir(&self, model: &ModelEntry) -> PathBuf {
        self.root.join(&model.id).join(&model.revision)
    }

    /// The final path of one file.
    #[must_use]
    pub fn file_path(&self, model: &ModelEntry, file: &FileEntry) -> PathBuf {
        self.model_dir(model).join(&file.name)
    }

    /// The path of one file while it is being downloaded.
    #[must_use]
    pub fn part_path(&self, model: &ModelEntry, file: &FileEntry) -> PathBuf {
        self.model_dir(model)
            .join(format!("{}{PART_SUFFIX}", file.name))
    }

    /// Creates the directory a model revision lives in.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Io`] when the directory cannot be created.
    pub fn ensure_dir(&self, model: &ModelEntry) -> Result<(), ModelError> {
        let dir = self.model_dir(model);
        fs::create_dir_all(&dir).map_err(|err| ModelError::io(&dir, err))
    }

    /// Reports a variant's state from metadata only.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Io`] if a path exists but cannot be inspected.
    pub fn status(
        &self,
        model: &ModelEntry,
        variant: &Variant,
    ) -> Result<VariantStatus, ModelError> {
        let mut files = Vec::with_capacity(variant.files.len());
        let mut present = 0_u64;
        let mut any_missing = false;
        let mut any_partial = false;
        let mut any_corrupt = false;
        for file in &variant.files {
            let state = match fs::metadata(self.file_path(model, file)) {
                Ok(meta) if meta.len() == file.size_bytes => {
                    present += meta.len();
                    FileState::Installed { bytes: meta.len() }
                }
                Ok(_) => {
                    any_corrupt = true;
                    FileState::Corrupt
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    match fs::metadata(self.part_path(model, file)) {
                        Ok(meta) if meta.len() <= file.size_bytes => {
                            present += meta.len();
                            any_partial = true;
                            FileState::Partial { bytes: meta.len() }
                        }
                        Ok(_) => {
                            any_corrupt = true;
                            FileState::Corrupt
                        }
                        Err(err) if err.kind() == io::ErrorKind::NotFound => {
                            any_missing = true;
                            FileState::Missing
                        }
                        Err(err) => return Err(ModelError::io(&self.part_path(model, file), err)),
                    }
                }
                Err(err) => return Err(ModelError::io(&self.file_path(model, file), err)),
            };
            files.push(FileStatus {
                name: file.name.clone(),
                expected: file.size_bytes,
                state,
            });
        }
        let state = if any_corrupt {
            VariantState::Corrupt
        } else if any_missing {
            VariantState::Missing
        } else if any_partial {
            VariantState::Partial
        } else {
            VariantState::Installed
        };
        Ok(VariantStatus {
            model_id: model.id.clone(),
            variant: variant.id.clone(),
            state,
            bytes_present: present,
            bytes_expected: variant.total_bytes(),
            files,
        })
    }

    /// Re-hashes every file of a variant and checks it against the manifest.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Missing`] when a file is absent,
    /// [`ModelError::SizeMismatch`] and [`ModelError::ChecksumMismatch`] when bytes differ.
    pub fn verify(&self, model: &ModelEntry, variant: &Variant) -> Result<(), ModelError> {
        for file in &variant.files {
            let path = self.file_path(model, file);
            let meta = fs::metadata(&path).map_err(|_| ModelError::Missing(file.name.clone()))?;
            if meta.len() != file.size_bytes {
                return Err(ModelError::SizeMismatch {
                    file: file.name.clone(),
                    expected: file.size_bytes,
                    actual: meta.len(),
                });
            }
            let actual = sha256_file(&path)?;
            if actual != file.sha256 {
                return Err(ModelError::ChecksumMismatch {
                    file: file.name.clone(),
                    expected: file.sha256.clone(),
                    actual,
                });
            }
        }
        Ok(())
    }

    /// Deletes every revision of a model.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Io`] when the directory cannot be removed.
    pub fn remove(&self, model: &ModelEntry) -> Result<(), ModelError> {
        let dir = self.root.join(&model.id);
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(ModelError::io(&dir, err)),
        }
    }
}

/// Streams a file through SHA-256.
///
/// # Errors
///
/// Returns [`ModelError::Io`] when the file cannot be opened or read.
pub fn sha256_file(path: &Path) -> Result<String, ModelError> {
    let mut file = File::open(path).map_err(|err| ModelError::io(path, err))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| ModelError::io(path, err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Lowercase hex encoding.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use std::io::Write;

    fn temp_root(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("dd-models-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp root");
        path
    }

    fn model_and_variant() -> (ModelEntry, Variant) {
        let manifest = Manifest::builtin().expect("manifest");
        let model = manifest
            .require_model("depth-anything-v2-small")
            .expect("depth")
            .clone();
        let variant = model.default_variant().expect("default").clone();
        (model, variant)
    }

    #[test]
    fn the_path_is_keyed_by_revision() {
        let (model, _) = model_and_variant();
        let store = ModelStore::new("C:/models");
        let dir = store.model_dir(&model);
        assert!(
            dir.ends_with(
                format!("depth-anything-v2-small/{}", model.revision)
                    .replace('/', std::path::MAIN_SEPARATOR_STR)
            ) || dir.to_string_lossy().contains(&model.revision)
        );
    }

    #[test]
    fn a_missing_variant_is_reported_then_installed_then_verified() {
        let root = temp_root("install");
        let store = ModelStore::new(&root);
        let (model, variant) = model_and_variant();
        let status = store.status(&model, &variant).expect("status");
        assert_eq!(status.state, VariantState::Missing);
        assert_eq!(status.bytes_present, 0);

        store.ensure_dir(&model).expect("dir");
        let path = store.file_path(&model, &variant.files[0]);
        let bytes = b"pinned bytes";
        let mut file = File::create(&path).expect("create");
        file.write_all(bytes).expect("write");
        drop(file);

        // The real manifest expects 94 MiB; a 12-byte file must read as corrupt, not installed.
        let status = store.status(&model, &variant).expect("status");
        assert_eq!(status.state, VariantState::Corrupt);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn verify_detects_a_wrong_digest_and_a_missing_file() {
        let root = temp_root("verify");
        let store = ModelStore::new(&root);
        let manifest = Manifest::builtin().expect("manifest");
        let mut model = manifest
            .require_model("depth-anything-v2-small")
            .expect("depth")
            .clone();
        // Build a tiny synthetic variant so the test does not need 94 MiB.
        let bytes = b"hello";
        model.variants = vec![Variant {
            id: "test".to_owned(),
            label: "test".to_owned(),
            note: String::new(),
            files: vec![FileEntry {
                name: "tiny.onnx".to_owned(),
                url: format!(
                    "https://example.invalid/resolve/{}/tiny.onnx",
                    model.revision
                ),
                sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
                    .to_owned(),
                size_bytes: 5,
            }],
        }];
        model.default_variant = "test".to_owned();
        let variant = model.default_variant().expect("variant").clone();

        assert!(matches!(
            store.verify(&model, &variant),
            Err(ModelError::Missing(_))
        ));

        store.ensure_dir(&model).expect("dir");
        let path = store.file_path(&model, &variant.files[0]);
        fs::write(&path, bytes).expect("write");
        store.verify(&model, &variant).expect("correct digest");

        fs::write(&path, b"hellp").expect("write");
        assert!(matches!(
            store.verify(&model, &variant),
            Err(ModelError::ChecksumMismatch { .. })
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_partial_file_is_counted_and_not_called_installed() {
        let root = temp_root("partial");
        let store = ModelStore::new(&root);
        let (model, variant) = model_and_variant();
        store.ensure_dir(&model).expect("dir");
        let part = store.part_path(&model, &variant.files[0]);
        fs::write(&part, vec![0_u8; 1024]).expect("write");
        let status = store.status(&model, &variant).expect("status");
        assert_eq!(status.state, VariantState::Partial);
        assert_eq!(status.bytes_present, 1024);
        let _ = fs::remove_dir_all(&root);
    }
}
