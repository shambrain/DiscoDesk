//! Resumable, verified, atomic model acquisition.
//!
//! # Guarantees
//!
//! * Nothing is written to the final path until the whole file hashes to the pinned digest.
//! * A partial download is kept as `<file>.part` and resumed from its exact length.
//! * A partial whose bytes do not complete into the pinned digest is discarded and refetched
//!   once from zero, so a corrupt resume heals instead of failing forever.
//! * A cancelled download keeps its partial and reports [`ModelError::Cancelled`].
//! * A file larger than the pinned size is refused while streaming, not after.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::error::ModelError;
use crate::manifest::{FileEntry, ModelEntry, Variant};
use crate::store::{ModelStore, hex, sha256_file};

/// How many times a corrupt resume is retried from zero.
const MAX_ATTEMPTS: u32 = 2;

/// Result of one transport attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fetched {
    /// Bytes written into the sink by this attempt.
    pub written: u64,
}

/// A byte source for the downloader.
///
/// The trait exists so tests never touch the network and so a platform transport can be
/// swapped without changing the install logic.
pub trait Fetcher {
    /// Streams `url` into `sink`, starting at `offset`.
    ///
    /// Implementations must write at most the remaining bytes and must return
    /// [`ModelError::Fetch`] for a transport or status failure. Returning
    /// [`ModelError::RangeNotSatisfied`] asks the downloader to restart from zero.
    ///
    /// # Errors
    ///
    /// As described above.
    fn fetch(&self, url: &str, offset: u64, sink: &mut dyn Write) -> Result<Fetched, ModelError>;
}

/// Progress for one variant install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// Index of the file being written.
    pub file_index: usize,
    /// Number of files in the variant.
    pub file_count: usize,
    /// Manifest file name.
    pub file: String,
    /// Bytes of this file already on disk.
    pub file_bytes: u64,
    /// Expected bytes of this file.
    pub file_total: u64,
    /// Bytes of the whole variant already on disk.
    pub done_bytes: u64,
    /// Bytes the whole variant needs.
    pub total_bytes: u64,
}

/// Installs one variant into a store.
#[derive(Debug)]
pub struct Downloader<F: Fetcher> {
    store: ModelStore,
    fetcher: F,
}

impl<F: Fetcher> Downloader<F> {
    /// Creates a downloader for a store.
    pub fn new(store: ModelStore, fetcher: F) -> Self {
        Self { store, fetcher }
    }

    /// The store this downloader writes to.
    #[must_use]
    pub fn store(&self) -> &ModelStore {
        &self.store
    }

    /// Makes sure a variant is installed, downloading only what is missing.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::UnknownVariant`] for a bad variant id, [`ModelError::Cancelled`]
    /// when `cancel` is set, [`ModelError::Fetch`] for transport failures and
    /// [`ModelError::SizeMismatch`] / [`ModelError::ChecksumMismatch`] when the bytes are not
    /// the pinned artifact.
    pub fn install(
        &self,
        model: &ModelEntry,
        variant_id: &str,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), ModelError> {
        let variant = model
            .variant(variant_id)
            .ok_or_else(|| ModelError::UnknownVariant {
                model: model.id.clone(),
                variant: variant_id.to_owned(),
            })?;
        self.install_variant(model, variant, cancel, progress)
    }

    /// Installs the variant the manifest marks as default.
    ///
    /// # Errors
    ///
    /// As [`Self::install`].
    pub fn install_default(
        &self,
        model: &ModelEntry,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), ModelError> {
        let variant = model.default_variant()?;
        self.install_variant(model, variant, cancel, progress)
    }

    fn install_variant(
        &self,
        model: &ModelEntry,
        variant: &Variant,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), ModelError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(ModelError::Cancelled);
        }
        self.store.ensure_dir(model)?;
        let total_bytes = variant.total_bytes();
        let mut done_bytes = 0_u64;
        for (index, file) in variant.files.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                return Err(ModelError::Cancelled);
            }
            progress(Progress {
                file_index: index,
                file_count: variant.files.len(),
                file: file.name.clone(),
                file_bytes: 0,
                file_total: file.size_bytes,
                done_bytes,
                total_bytes,
            });
            self.install_file(model, file, cancel)?;
            done_bytes += file.size_bytes;
            progress(Progress {
                file_index: index,
                file_count: variant.files.len(),
                file: file.name.clone(),
                file_bytes: file.size_bytes,
                file_total: file.size_bytes,
                done_bytes,
                total_bytes,
            });
        }
        self.store.verify(model, variant)?;
        Ok(())
    }

    fn install_file(
        &self,
        model: &ModelEntry,
        file: &FileEntry,
        cancel: &AtomicBool,
    ) -> Result<(), ModelError> {
        let final_path = self.store.file_path(model, file);
        let part_path = self.store.part_path(model, file);

        // An installed file is reused only when its bytes still hash to the pin.
        if fs::metadata(&final_path).is_ok_and(|meta| meta.len() == file.size_bytes) {
            if sha256_file(&final_path)? == file.sha256 {
                return Ok(());
            }
            fs::remove_file(&final_path).map_err(|err| ModelError::io(&final_path, err))?;
        }

        let mut offset = match fs::metadata(&part_path) {
            Ok(meta) if meta.len() <= file.size_bytes => meta.len(),
            Ok(_) => {
                fs::remove_file(&part_path).map_err(|err| ModelError::io(&part_path, err))?;
                0
            }
            Err(_) => 0,
        };

        let mut attempt = 0_u32;
        loop {
            attempt += 1;
            if cancel.load(Ordering::SeqCst) {
                return Err(ModelError::Cancelled);
            }

            let mut hasher = Sha256::new();
            if offset > 0 {
                hash_prefix(&part_path, offset, &mut hasher)?;
            }

            let mut output = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .map_err(|err| ModelError::io(&part_path, err))?;
            let limit = file.size_bytes - offset;
            let mut sink = HashingWriter {
                inner: &mut output,
                hasher,
                written: 0,
                limit,
                cancel,
            };
            let fetched = self.fetcher.fetch(&file.url, offset, &mut sink);
            let written = sink.written;
            let hasher = sink.hasher;
            output
                .sync_all()
                .map_err(|err| ModelError::io(&part_path, err))?;

            match fetched {
                Ok(Fetched { .. }) => {}
                Err(ModelError::RangeNotSatisfied) if offset > 0 => {
                    truncate(&part_path)?;
                    offset = 0;
                    if attempt < MAX_ATTEMPTS {
                        continue;
                    }
                    return Err(ModelError::RangeNotSatisfied);
                }
                Err(ModelError::Cancelled) => return Err(ModelError::Cancelled),
                Err(err) => {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(ModelError::Cancelled);
                    }
                    return Err(err);
                }
            }

            let total = offset + written;
            if total != file.size_bytes {
                if total < file.size_bytes {
                    // A short read is resumable; the caller can try again later.
                    return Err(ModelError::Fetch(format!(
                        "{} stopped at {total} of {} bytes",
                        file.name, file.size_bytes
                    )));
                }
                truncate(&part_path)?;
                return Err(ModelError::SizeMismatch {
                    file: file.name.clone(),
                    expected: file.size_bytes,
                    actual: total,
                });
            }

            let actual = hex(&hasher.finalize());
            if actual != file.sha256 {
                let resumable = offset > 0 && attempt < MAX_ATTEMPTS;
                truncate(&part_path)?;
                if resumable {
                    offset = 0;
                    continue;
                }
                return Err(ModelError::ChecksumMismatch {
                    file: file.name.clone(),
                    expected: file.sha256.clone(),
                    actual,
                });
            }

            replace(&part_path, &final_path)?;
            return Ok(());
        }
    }
}

fn hash_prefix(path: &std::path::Path, length: u64, hasher: &mut Sha256) -> Result<(), ModelError> {
    let mut file = File::open(path).map_err(|err| ModelError::io(path, err))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|err| ModelError::io(path, err))?;
    let mut remaining = length;
    let mut buffer = vec![0_u8; 64 * 1024];
    while remaining > 0 {
        let want = usize::try_from(remaining.min(buffer.len() as u64)).unwrap_or(buffer.len());
        let read = file
            .read(&mut buffer[..want])
            .map_err(|err| ModelError::io(path, err))?;
        if read == 0 {
            return Err(ModelError::Fetch(format!(
                "the partial file ended before its recorded length of {length} bytes"
            )));
        }
        hasher.update(&buffer[..read]);
        remaining -= read as u64;
    }
    Ok(())
}

fn truncate(path: &std::path::Path) -> Result<(), ModelError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ModelError::io(path, err)),
    }
}

fn replace(from: &std::path::Path, to: &std::path::Path) -> Result<(), ModelError> {
    if to.exists() {
        fs::remove_file(to).map_err(|err| ModelError::io(to, err))?;
    }
    fs::rename(from, to).map_err(|err| ModelError::io(to, err))
}

/// A sink that hashes and counts what the transport writes, and enforces the pinned size.
struct HashingWriter<'a, W: Write> {
    inner: &'a mut W,
    hasher: Sha256,
    written: u64,
    limit: u64,
    cancel: &'a AtomicBool,
}

impl<W: Write> Write for HashingWriter<'_, W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        if u64::try_from(buffer.len()).unwrap_or(u64::MAX) > self.limit - self.written {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the server sent more bytes than the manifest pins",
            ));
        }
        let written = self.inner.write(buffer)?;
        self.hasher.update(&buffer[..written]);
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// A transport backed by local files, for tests and offline mirrors.
#[derive(Debug, Default)]
pub struct FileFetcher {
    sources: BTreeMap<String, PathBuf>,
    calls: std::sync::Arc<std::sync::Mutex<Vec<(String, u64)>>>,
}

impl FileFetcher {
    /// Maps URLs to local files.
    #[must_use]
    pub fn new(sources: impl IntoIterator<Item = (String, PathBuf)>) -> Self {
        Self {
            sources: sources.into_iter().collect(),
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    /// The (url, offset) pairs that were requested, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<(String, u64)> {
        self.calls
            .lock()
            .map(|calls| calls.clone())
            .unwrap_or_default()
    }
}

impl Fetcher for FileFetcher {
    fn fetch(&self, url: &str, offset: u64, sink: &mut dyn Write) -> Result<Fetched, ModelError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push((url.to_owned(), offset));
        }
        let path = self
            .sources
            .get(url)
            .ok_or_else(|| ModelError::Fetch(format!("no local source for {url}")))?;
        let mut file = File::open(path).map_err(|err| ModelError::io(path, err))?;
        let length = file
            .metadata()
            .map_err(|err| ModelError::io(path, err))?
            .len();
        if offset > length {
            return Err(ModelError::RangeNotSatisfied);
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|err| ModelError::io(path, err))?;
        let mut buffer = vec![0_u8; 64 * 1024];
        let mut written = 0_u64;
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|err| ModelError::io(path, err))?;
            if read == 0 {
                break;
            }
            sink.write_all(&buffer[..read]).map_err(|err| {
                if err.kind() == io::ErrorKind::Interrupted {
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
    use crate::manifest::{Manifest, Variant};
    use crate::store::VariantState;

    fn temp_root(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("dd-models-download-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp root");
        path
    }

    fn tiny(model: &ModelEntry) -> (ModelEntry, Variant, Vec<u8>) {
        let bytes: Vec<u8> = (0..=255_u8).cycle().take(4096).collect();
        let digest = hex(&Sha256::digest(&bytes));
        let mut model = model.clone();
        let variant = Variant {
            id: "test".to_owned(),
            label: "test".to_owned(),
            note: String::new(),
            files: vec![FileEntry {
                name: "tiny.onnx".to_owned(),
                url: format!(
                    "https://example.invalid/resolve/{}/tiny.onnx",
                    model.revision
                ),
                sha256: digest,
                size_bytes: bytes.len() as u64,
            }],
        };
        model.variants = vec![variant.clone()];
        model.default_variant = "test".to_owned();
        (model, variant, bytes)
    }

    fn depth_model() -> ModelEntry {
        Manifest::builtin()
            .expect("manifest")
            .require_model("depth-anything-v2-small")
            .expect("depth")
            .clone()
    }

    #[test]
    fn a_fresh_install_writes_the_pinned_bytes_into_the_final_path() {
        let root = temp_root("fresh");
        let (model, variant, bytes) = tiny(&depth_model());
        let remote = root.join("remote.bin");
        fs::write(&remote, &bytes).expect("remote");
        let store = ModelStore::new(root.join("store"));
        let fetcher = FileFetcher::new([(variant.files[0].url.clone(), remote)]);
        let downloader = Downloader::new(store.clone(), fetcher);
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        downloader
            .install(&model, "test", &cancel, &mut |progress| seen.push(progress))
            .expect("install");
        let path = store.file_path(&model, &variant.files[0]);
        assert_eq!(fs::read(&path).expect("read"), bytes);
        assert_eq!(
            store.status(&model, &variant).expect("status").state,
            VariantState::Installed
        );
        assert!(!seen.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_partial_download_resumes_from_its_exact_length() {
        let root = temp_root("resume");
        let (model, variant, bytes) = tiny(&depth_model());
        let remote = root.join("remote.bin");
        fs::write(&remote, &bytes).expect("remote");
        let store = ModelStore::new(root.join("store"));
        store.ensure_dir(&model).expect("dir");
        let part = store.part_path(&model, &variant.files[0]);
        fs::write(&part, &bytes[..1024]).expect("partial");

        let fetcher = FileFetcher::new([(variant.files[0].url.clone(), remote)]);
        let downloader = Downloader::new(store.clone(), fetcher);
        let cancel = AtomicBool::new(false);
        downloader
            .install(&model, "test", &cancel, &mut |_| {})
            .expect("install");

        let path = store.file_path(&model, &variant.files[0]);
        assert_eq!(fs::read(&path).expect("read"), bytes);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_corrupt_partial_is_discarded_and_refetched_from_zero() {
        let root = temp_root("corrupt");
        let (model, variant, bytes) = tiny(&depth_model());
        let remote = root.join("remote.bin");
        fs::write(&remote, &bytes).expect("remote");
        let store = ModelStore::new(root.join("store"));
        store.ensure_dir(&model).expect("dir");
        let part = store.part_path(&model, &variant.files[0]);
        fs::write(&part, vec![0xAB_u8; 1024]).expect("corrupt partial");

        let fetcher = FileFetcher::new([(variant.files[0].url.clone(), remote)]);
        let calls = fetcher.calls.clone();
        let downloader = Downloader::new(store.clone(), fetcher);
        let cancel = AtomicBool::new(false);
        downloader
            .install(&model, "test", &cancel, &mut |_| {})
            .expect("install heals");

        let offsets: Vec<u64> = calls
            .lock()
            .expect("calls")
            .iter()
            .map(|(_, off)| *off)
            .collect();
        assert_eq!(offsets, vec![1024, 0], "resume, then restart from zero");
        let path = store.file_path(&model, &variant.files[0]);
        assert_eq!(fs::read(&path).expect("read"), bytes);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelling_before_start_keeps_nothing_and_did_not_call_the_transport() {
        let root = temp_root("cancel");
        let (model, variant, bytes) = tiny(&depth_model());
        let remote = root.join("remote.bin");
        fs::write(&remote, &bytes).expect("remote");
        let store = ModelStore::new(root.join("store"));
        let fetcher = FileFetcher::new([(variant.files[0].url.clone(), remote)]);
        let calls = fetcher.calls.clone();
        let downloader = Downloader::new(store.clone(), fetcher);
        let cancel = AtomicBool::new(true);
        let error = downloader
            .install(&model, "test", &cancel, &mut |_| {})
            .expect_err("cancelled");
        assert!(matches!(error, ModelError::Cancelled));
        assert!(calls.lock().expect("calls").is_empty());
        assert!(!store.file_path(&model, &variant.files[0]).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_already_installed_file_is_not_fetched_again() {
        let root = temp_root("reuse");
        let (model, variant, bytes) = tiny(&depth_model());
        let remote = root.join("remote.bin");
        fs::write(&remote, &bytes).expect("remote");
        let store = ModelStore::new(root.join("store"));
        let fetcher = FileFetcher::new([(variant.files[0].url.clone(), remote.clone())]);
        let calls = fetcher.calls.clone();
        let downloader = Downloader::new(store.clone(), fetcher);
        let cancel = AtomicBool::new(false);
        downloader
            .install(&model, "test", &cancel, &mut |_| {})
            .expect("first");
        let after_first = calls.lock().expect("calls").len();
        downloader
            .install(&model, "test", &cancel, &mut |_| {})
            .expect("second");
        assert_eq!(calls.lock().expect("calls").len(), after_first);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_wrong_digest_leaves_no_installed_file() {
        let root = temp_root("digest");
        let (mut model, mut variant, bytes) = tiny(&depth_model());
        variant.files[0].sha256 = "0".repeat(64);
        model.variants = vec![variant.clone()];
        let remote = root.join("remote.bin");
        fs::write(&remote, &bytes).expect("remote");
        let store = ModelStore::new(root.join("store"));
        let downloader = Downloader::new(
            store.clone(),
            FileFetcher::new([(variant.files[0].url.clone(), remote)]),
        );
        let cancel = AtomicBool::new(false);
        let error = downloader
            .install(&model, "test", &cancel, &mut |_| {})
            .expect_err("checksum");
        assert!(
            matches!(error, ModelError::ChecksumMismatch { .. }),
            "{error:?}"
        );
        assert!(!store.file_path(&model, &variant.files[0]).exists());
        assert!(!store.part_path(&model, &variant.files[0]).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unknown_variant_is_refused() {
        let root = temp_root("variant");
        let (model, _, _) = tiny(&depth_model());
        let store = ModelStore::new(root.join("store"));
        let downloader = Downloader::new(store, FileFetcher::default());
        let cancel = AtomicBool::new(false);
        let error = downloader
            .install(&model, "nope", &cancel, &mut |_| {})
            .expect_err("variant");
        assert!(matches!(error, ModelError::UnknownVariant { .. }));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_partial_longer_than_the_target_is_treated_as_corrupt() {
        let root = temp_root("long");
        let (model, variant, bytes) = tiny(&depth_model());
        let remote = root.join("remote.bin");
        fs::write(&remote, &bytes).expect("remote");
        let store = ModelStore::new(root.join("store"));
        store.ensure_dir(&model).expect("dir");
        let part = store.part_path(&model, &variant.files[0]);
        fs::write(&part, vec![0_u8; bytes.len() + 10]).expect("long partial");
        let fetcher = FileFetcher::new([(variant.files[0].url.clone(), remote)]);
        let calls = fetcher.calls.clone();
        let downloader = Downloader::new(store.clone(), fetcher);
        let cancel = AtomicBool::new(false);
        downloader
            .install(&model, "test", &cancel, &mut |_| {})
            .expect("install");
        assert_eq!(
            *calls.lock().expect("calls").first().expect("call"),
            (variant.files[0].url.clone(), 0)
        );
        let _ = fs::remove_dir_all(&root);
    }
}
