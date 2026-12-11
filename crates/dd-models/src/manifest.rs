//! The versioned model manifest: what may be downloaded, from where, and why.
//!
//! # Identity
//!
//! A model is identified by three facts that must all agree: its manifest id, the
//! immutable upstream revision, and the SHA-256 of every file. A URL that does not carry
//! the revision is rejected at parse time, so a manifest cannot silently float on `main`
//! or `latest`.
//!
//! # Licensing
//!
//! The manifest carries the *weight* licence separately from the upstream code licence.
//! Only models whose weights permit commercial redistribution appear here; the validation
//! refuses a model that says otherwise.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::error::ModelError;

/// The manifest schema this build understands.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// What a model is for, so callers can pick by role instead of by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModelRole {
    /// Relative depth estimation.
    Depth,
    /// Class-agnostic object mask proposals.
    Segmentation,
    /// Soft alpha matting.
    Matting,
}

/// Code and weight licensing, recorded together but never conflated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LicenseInfo {
    /// The upstream source-code licence.
    pub code: String,
    /// The licence of the checkpoint or weights themselves.
    pub weights: String,
    /// Whether a commercial product may use the weights.
    pub commercial_use: bool,
    /// Whether the weights may be redistributed (bundled or re-hosted).
    pub redistribution: bool,
    /// Attribution text to reproduce in notices.
    pub attribution: String,
}

/// The tensor contract of a model input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputSpec {
    /// Input tensor name.
    pub name: String,
    /// Fixed input shape, or the nominal shape when it is dynamic.
    pub shape: Vec<u32>,
    /// Normalisation description, for operators that have to reproduce it.
    pub normalisation: String,
    /// Resize policy.
    pub resize: String,
}

/// The semantic meaning of a model output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutputSpec {
    /// Output tensor name.
    pub name: String,
    /// What the numbers mean, including what they do **not** mean.
    pub semantics: String,
}

/// One immutable file of one model variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileEntry {
    /// File name inside the model directory; never contains a separator.
    pub name: String,
    /// Absolute HTTPS URL pinned to the model revision.
    pub url: String,
    /// Lowercase hex SHA-256 of the file bytes.
    pub sha256: String,
    /// Exact byte length.
    pub size_bytes: u64,
}

/// A selectable form of a model (precision, split, quantisation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Variant {
    /// Stable variant id, e.g. `fp32`, `fp16`, `int8`.
    pub id: String,
    /// Human label for the model manager.
    pub label: String,
    /// When not to pick it, or what is still unmeasured.
    pub note: String,
    /// Every file required for this variant.
    pub files: Vec<FileEntry>,
}

impl Variant {
    /// Total download size of the variant.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.size_bytes).sum()
    }
}

/// One model in the registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelEntry {
    /// Stable model id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// What it does for a wallpaper.
    pub purpose: String,
    /// Role used by the analysis pipeline.
    pub role: ModelRole,
    /// Whether analysis needs it (as opposed to an optional quality tier).
    pub required: bool,
    /// Variant used unless the user picks another.
    pub default_variant: String,
    /// Upstream project.
    pub upstream: String,
    /// Upstream repository whose revision the URLs pin.
    pub repository: String,
    /// Immutable 40-hex revision.
    pub revision: String,
    /// Licensing facts.
    pub license: LicenseInfo,
    /// Input contract.
    pub input: InputSpec,
    /// Output semantics.
    pub output: OutputSpec,
    /// Available variants, default included.
    pub variants: Vec<Variant>,
}

impl ModelEntry {
    /// The variant with this id.
    #[must_use]
    pub fn variant(&self, id: &str) -> Option<&Variant> {
        self.variants.iter().find(|variant| variant.id == id)
    }

    /// The variant new installations use.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::UnknownVariant`] if the manifest names one that is absent;
    /// [`Manifest::validate`] prevents that, so this only fails on a hand-built entry.
    pub fn default_variant(&self) -> Result<&Variant, ModelError> {
        self.variant(&self.default_variant)
            .ok_or_else(|| ModelError::UnknownVariant {
                model: self.id.clone(),
                variant: self.default_variant.clone(),
            })
    }
}

/// The whole registry document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Schema version of this document.
    pub schema_version: u32,
    /// Date the manifest last changed, for support diagnostics.
    pub updated: String,
    /// Every shipped or selectable model.
    pub models: Vec<ModelEntry>,
}

/// The manifest this build ships with.
const BUILTIN_MANIFEST: &str = include_str!("../manifest.json");

impl Manifest {
    /// Parses and validates the manifest embedded in this build.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Manifest`] for malformed JSON or any validation failure.
    pub fn builtin() -> Result<Self, ModelError> {
        Self::parse(BUILTIN_MANIFEST)
    }

    /// Parses and validates a manifest document.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Manifest`] for malformed JSON or any validation failure.
    pub fn parse(json: &str) -> Result<Self, ModelError> {
        let manifest: Self =
            serde_json::from_str(json).map_err(|err| ModelError::Manifest(err.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// The model with this id.
    #[must_use]
    pub fn model(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|model| model.id == id)
    }

    /// The model with this id, or a refusal.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::UnknownModel`] when the id is not in the manifest.
    pub fn require_model(&self, id: &str) -> Result<&ModelEntry, ModelError> {
        self.model(id)
            .ok_or_else(|| ModelError::UnknownModel(id.to_owned()))
    }

    /// Models the analysis pipeline needs.
    pub fn required(&self) -> impl Iterator<Item = &ModelEntry> {
        self.models.iter().filter(|model| model.required)
    }

    /// Rejects a manifest whose assets could not be trusted or shipped.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Manifest`] naming the first rule that failed. Validation is
    /// deliberately strict: a model entry that names an unpinned URL, a non-hex digest, a
    /// zero-length file or non-redistributable weights must fail the build, not surface as
    /// a runtime download problem.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(ModelError::Manifest(format!(
                "schema version {} is not {MANIFEST_SCHEMA_VERSION}",
                self.schema_version
            )));
        }
        if self.models.is_empty() {
            return Err(ModelError::Manifest(
                "the manifest has no models".to_owned(),
            ));
        }
        let mut seen_models = HashSet::new();
        for model in &self.models {
            if !is_slug(&model.id) {
                return Err(ModelError::Manifest(format!(
                    "model id {} is not a lowercase slug",
                    model.id
                )));
            }
            if !seen_models.insert(model.id.as_str()) {
                return Err(ModelError::Manifest(format!(
                    "duplicate model id {}",
                    model.id
                )));
            }
            if model.license.weights.trim().is_empty() {
                return Err(ModelError::Manifest(format!(
                    "model {} does not state a weight licence",
                    model.id
                )));
            }
            if !model.license.commercial_use || !model.license.redistribution {
                return Err(ModelError::Manifest(format!(
                    "model {} is not licensed for commercial redistribution",
                    model.id
                )));
            }
            if !is_revision(&model.revision) {
                return Err(ModelError::Manifest(format!(
                    "model {} revision {} is not a 40-hex commit",
                    model.id, model.revision
                )));
            }
            if model.variants.is_empty() {
                return Err(ModelError::Manifest(format!(
                    "model {} has no variants",
                    model.id
                )));
            }
            let mut seen_variants = HashSet::new();
            for variant in &model.variants {
                if !is_slug(&variant.id) || !seen_variants.insert(variant.id.as_str()) {
                    return Err(ModelError::Manifest(format!(
                        "model {} has an invalid or duplicate variant id {}",
                        model.id, variant.id
                    )));
                }
                if variant.files.is_empty() {
                    return Err(ModelError::Manifest(format!(
                        "model {} variant {} has no files",
                        model.id, variant.id
                    )));
                }
                let mut seen_files = HashSet::new();
                for file in &variant.files {
                    validate_file(&model.id, &model.revision, file)?;
                    if !seen_files.insert(file.name.as_str()) {
                        return Err(ModelError::Manifest(format!(
                            "model {} variant {} repeats file {}",
                            model.id, variant.id, file.name
                        )));
                    }
                }
            }
            if model.variant(&model.default_variant).is_none() {
                return Err(ModelError::Manifest(format!(
                    "model {} names a default variant that does not exist: {}",
                    model.id, model.default_variant
                )));
            }
        }
        Ok(())
    }
}

fn validate_file(model_id: &str, revision: &str, file: &FileEntry) -> Result<(), ModelError> {
    if file.name.is_empty()
        || file.name.contains(['/', '\\'])
        || file.name == "."
        || file.name == ".."
    {
        return Err(ModelError::Manifest(format!(
            "model {model_id} has an unsafe file name: {}",
            file.name
        )));
    }
    if !file.url.starts_with("https://") {
        return Err(ModelError::Manifest(format!(
            "model {model_id} file {} is not HTTPS",
            file.name
        )));
    }
    let pinned = format!("/resolve/{revision}/");
    if !file.url.contains(&pinned) {
        return Err(ModelError::Manifest(format!(
            "model {model_id} file {} does not pin revision {revision}",
            file.name
        )));
    }
    if !is_sha256(&file.sha256) {
        return Err(ModelError::Manifest(format!(
            "model {model_id} file {} has an invalid SHA-256",
            file.name
        )));
    }
    if file.size_bytes == 0 {
        return Err(ModelError::Manifest(format!(
            "model {model_id} file {} declares no size",
            file.name
        )));
    }
    Ok(())
}

/// Lowercase ASCII slug: `depth-anything-v2-small`, `fp32`.
fn is_slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.contains("--")
}

/// A 40-character lowercase hexadecimal commit.
fn is_revision(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// A 64-character lowercase hexadecimal digest.
pub(crate) fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_manifest_is_valid() {
        let manifest = Manifest::builtin().expect("builtin manifest");
        assert!(manifest.models.len() >= 2);
        assert_eq!(manifest.schema_version, MANIFEST_SCHEMA_VERSION);
        for model in &manifest.models {
            assert!(model.license.commercial_use);
            assert!(model.license.redistribution);
            for variant in &model.variants {
                assert!(variant.total_bytes() > 0);
                for file in &variant.files {
                    assert!(file.url.contains(&model.revision));
                    assert_eq!(file.sha256.len(), 64);
                }
            }
        }
    }

    #[test]
    fn the_required_roles_are_present_and_licensed() {
        let manifest = Manifest::builtin().expect("builtin");
        let depth = manifest
            .require_model("depth-anything-v2-small")
            .expect("depth");
        assert_eq!(depth.role, ModelRole::Depth);
        assert_eq!(depth.license.weights, "Apache-2.0");
        let seg = manifest.require_model("slimsam-77-uniform").expect("seg");
        assert_eq!(seg.role, ModelRole::Segmentation);
        assert!(manifest.required().count() >= 2);
    }

    #[test]
    fn an_unpinned_url_is_refused() {
        let mut manifest = Manifest::builtin().expect("builtin");
        manifest.models[0].variants[0].files[0].url =
            "https://huggingface.co/example/model/resolve/main/onnx/model.onnx".to_owned();
        let error = manifest.validate().expect_err("must refuse");
        assert!(error.to_string().contains("revision"), "{error}");
    }

    #[test]
    fn a_non_redistributable_weight_licence_is_refused() {
        let mut manifest = Manifest::builtin().expect("builtin");
        manifest.models[0].license.redistribution = false;
        let error = manifest.validate().expect_err("must refuse");
        assert!(error.to_string().contains("redistribution"), "{error}");
    }

    #[test]
    fn a_bad_digest_is_refused() {
        let mut manifest = Manifest::builtin().expect("builtin");
        manifest.models[0].variants[0].files[0].sha256 = "abc".to_owned();
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn a_traversing_file_name_is_refused() {
        let mut manifest = Manifest::builtin().expect("builtin");
        manifest.models[0].variants[0].files[0].name = "../escape.onnx".to_owned();
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn a_missing_default_variant_is_refused() {
        let mut manifest = Manifest::builtin().expect("builtin");
        manifest.models[0].default_variant = "lowpower".to_owned();
        let error = manifest.validate().expect_err("must refuse");
        assert!(error.to_string().contains("default variant"), "{error}");
    }

    #[test]
    fn unknown_lookup_is_an_error_not_a_panic() {
        let manifest = Manifest::builtin().expect("builtin");
        assert!(manifest.require_model("no-such-model").is_err());
        let model = manifest
            .require_model("depth-anything-v2-small")
            .expect("depth");
        assert!(model.variant("fp32").is_some());
        assert!(model.variant("nope").is_none());
    }

    #[test]
    fn a_duplicate_model_is_refused() {
        let mut manifest = Manifest::builtin().expect("builtin");
        let clone = manifest.models[0].clone();
        manifest.models.push(clone);
        assert!(manifest.validate().is_err());
    }
}
