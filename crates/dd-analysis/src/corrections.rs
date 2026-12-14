//! Non-destructive scene corrections.
//!
//! # Why corrections are separate from the scene
//!
//! Reanalysis produces a new scene. If a user's protection, layer or visibility choice were
//! written into the model result, the next analysis would erase it. Corrections are therefore a
//! separate, versioned record keyed by the **source image hash** and the **stable object id**.
//! The analysis pipeline applies them after segmentation, and the corrections revision is part
//! of the cache key, so editing a correction invalidates the old cached scene instead of
//! silently reusing it.
//!
//! # What a correction may change
//!
//! Visibility, protection, the compositing layer, whether an object may move, and its motion
//! intensity. Protection always wins: an object the user protected never becomes movable, even
//! if the same record also asks for motion.
//!
//! A correction that names an object the new scene does not contain is reported as stale and
//! ignored. It is never transferred to a different object by position or area.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::error::AnalysisError;
use crate::scene::{MotionState, SceneLayer, SceneMeta};

/// The corrections schema version.
pub const CORRECTIONS_VERSION: u32 = 1;

/// The largest number of object corrections one source may hold.
pub const MAX_CORRECTIONS: usize = 255;

/// Loads and versions the corrections for a source image.
///
/// The pipeline depends on this trait rather than on a directory so tests can supply an
/// in-memory store and the engine can supply the file-backed one.
pub trait CorrectionStore: Send + Sync {
    /// The stored corrections, or `None` when there are none or they cannot be read.
    ///
    /// An unreadable record is treated as absent rather than fatal: the wallpaper must still
    /// analyse, and the engine reports the read failure separately.
    fn load(&self, source_sha256: &str) -> Option<SceneCorrections>;

    /// A revision that changes whenever the stored record changes. Part of the cache key, so
    /// editing a correction cannot reuse the previous scene.
    fn revision(&self, source_sha256: &str) -> u64;
}

/// One object's user overrides. Every field is optional: an absent field means "keep the
/// model's answer".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObjectCorrection {
    /// The stable scene object id this correction belongs to.
    pub id: u16,
    /// Show or hide the object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Protect the object from motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected: Option<bool>,
    /// Assign a compositing layer by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<SceneLayer>,
    /// Allow or forbid motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_enabled: Option<bool>,
    /// Per-object motion multiplier, `0..=1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intensity: Option<f32>,
}

impl ObjectCorrection {
    /// Whether this record changes anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.visible.is_none()
            && self.protected.is_none()
            && self.layer.is_none()
            && self.motion_enabled.is_none()
            && self.intensity.is_none()
    }
}

/// Every correction stored for one source image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SceneCorrections {
    /// [`CORRECTIONS_VERSION`] at write time.
    pub version: u32,
    /// Lowercase hex SHA-256 of the source image these corrections belong to.
    pub source_sha256: String,
    /// One record per corrected object.
    pub objects: Vec<ObjectCorrection>,
}

impl Default for SceneCorrections {
    fn default() -> Self {
        Self {
            version: CORRECTIONS_VERSION,
            source_sha256: String::new(),
            objects: Vec::new(),
        }
    }
}

impl SceneCorrections {
    /// An empty record for a source.
    #[must_use]
    pub fn empty(source_sha256: &str) -> Self {
        Self {
            version: CORRECTIONS_VERSION,
            source_sha256: source_sha256.to_owned(),
            objects: Vec::new(),
        }
    }

    /// Rejects a record the pipeline cannot apply.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::DecodeFailed`] for a wrong version, a malformed hash, a
    /// duplicate or zero id, too many records, or a non-finite / out-of-range intensity.
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.version != CORRECTIONS_VERSION {
            return Err(AnalysisError::DecodeFailed(format!(
                "corrections version {} is not {CORRECTIONS_VERSION}",
                self.version
            )));
        }
        if self.source_sha256.len() != 64
            || !self
                .source_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(AnalysisError::DecodeFailed(
                "sourceSha256 must be 64 hex characters".to_owned(),
            ));
        }
        if self.objects.len() > MAX_CORRECTIONS {
            return Err(AnalysisError::DecodeFailed(format!(
                "{} corrections exceeds the {MAX_CORRECTIONS} limit",
                self.objects.len()
            )));
        }
        let mut seen = BTreeSet::new();
        for object in &self.objects {
            if object.id == 0 {
                return Err(AnalysisError::DecodeFailed(
                    "object id 0 is the background".to_owned(),
                ));
            }
            if !seen.insert(object.id) {
                return Err(AnalysisError::DecodeFailed(format!(
                    "object id {} is corrected twice",
                    object.id
                )));
            }
            if let Some(intensity) = object.intensity
                && (!intensity.is_finite() || !(0.0..=1.0).contains(&intensity))
            {
                return Err(AnalysisError::DecodeFailed(format!(
                    "object {} intensity must be within 0..=1",
                    object.id
                )));
            }
        }
        Ok(())
    }

    /// Applies the overrides to a scene in place and returns how many objects were found.
    ///
    /// Protection wins over a motion request. A manual layer on an unprotected object makes it
    /// eligible when motion was requested, because the user supplied the depth evidence the
    /// model lacked.
    pub fn apply(&self, scene: &mut SceneMeta) -> usize {
        let mut applied = 0;
        for correction in &self.objects {
            let Some(object) = scene
                .objects
                .iter_mut()
                .find(|object| object.id == correction.id)
            else {
                continue;
            };
            if let Some(visible) = correction.visible {
                object.visible = visible;
            }
            if let Some(protected) = correction.protected {
                object.protected = protected;
                if protected {
                    object.motion = MotionState::Protected;
                }
            }
            if let Some(layer) = correction.layer {
                object.layer = layer;
                object.layer_confidence = 100;
            }
            if let Some(enabled) = correction.motion_enabled {
                if !enabled {
                    object.motion = MotionState::UserDisabled;
                } else if !object.protected
                    && object.layer != SceneLayer::Uncertain
                    && object.area_fraction <= 0.45
                {
                    object.motion = MotionState::Eligible;
                }
            }
            // A manual layer plus a motion request resolves an uncertain object, but never
            // overrides protection.
            if correction.layer.is_some()
                && correction.motion_enabled == Some(true)
                && !object.protected
            {
                object.motion = MotionState::Eligible;
            }
            applied += 1;
        }
        applied
    }

    /// The stale ids: corrections whose object the scene no longer contains.
    #[must_use]
    pub fn stale_ids(&self, scene: &SceneMeta) -> Vec<u16> {
        self.objects
            .iter()
            .filter(|correction| scene.object(correction.id).is_none())
            .map(|correction| correction.id)
            .collect()
    }

    /// The intensity override for an object, if any.
    #[must_use]
    pub fn intensity(&self, id: u16) -> Option<f32> {
        self.objects
            .iter()
            .find(|correction| correction.id == id)
            .and_then(|correction| correction.intensity)
    }

    /// Whether the record has no effective overrides.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.objects.iter().all(ObjectCorrection::is_empty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maps::MapPlane;
    use crate::scene::{ObjectMask, build_scene};

    fn scene() -> SceneMeta {
        let (width, height) = (8_u32, 4_u32);
        let mut depth = MapPlane {
            width,
            height,
            data: vec![128; (width * height) as usize],
        };
        for y in 0..height {
            for x in 0..width {
                depth.data[(y * width + x) as usize] = if x < 4 { 40 } else { 220 };
            }
        }
        let mut left = vec![0_u8; (width * height) as usize];
        let mut right = vec![0_u8; (width * height) as usize];
        for y in 0..height {
            for x in 0..4 {
                left[(y * width + x) as usize] = 1;
            }
            for x in 4..8 {
                right[(y * width + x) as usize] = 1;
            }
        }
        let (scene, _) = build_scene(
            &[
                ObjectMask {
                    mask: left,
                    confidence: 90,
                },
                ObjectMask {
                    mask: right,
                    confidence: 90,
                },
            ],
            &depth,
            &MapPlane {
                width,
                height,
                data: vec![0; (width * height) as usize],
            },
            width,
            height,
            "test",
            "v1",
        );
        scene
    }

    fn sha() -> String {
        "a".repeat(64)
    }

    #[test]
    fn a_correction_can_protect_and_hide_an_object() {
        let mut scene = scene();
        let corrections = SceneCorrections {
            version: CORRECTIONS_VERSION,
            source_sha256: sha(),
            objects: vec![ObjectCorrection {
                id: 1,
                visible: Some(false),
                protected: Some(true),
                layer: None,
                motion_enabled: None,
                intensity: None,
            }],
        };
        corrections.validate().expect("valid");
        assert_eq!(corrections.apply(&mut scene), 1);
        let object = scene.object(1).expect("object");
        assert!(!object.visible);
        assert!(object.protected);
        assert_eq!(object.motion, MotionState::Protected);
    }

    #[test]
    fn protection_wins_over_a_motion_request() {
        let mut scene = scene();
        let corrections = SceneCorrections {
            version: CORRECTIONS_VERSION,
            source_sha256: sha(),
            objects: vec![ObjectCorrection {
                id: 2,
                visible: None,
                protected: Some(true),
                layer: Some(SceneLayer::Foreground),
                motion_enabled: Some(true),
                intensity: Some(0.5),
            }],
        };
        corrections.apply(&mut scene);
        let object = scene.object(2).expect("object");
        assert!(object.protected);
        assert_eq!(object.motion, MotionState::Protected, "protection wins");
        assert_eq!(object.layer, SceneLayer::Foreground);
    }

    #[test]
    fn a_manual_layer_resolves_an_uncertain_object() {
        let mut scene = scene();
        // Make the scene unable to order: a flat depth plane.
        for object in &mut scene.objects {
            object.layer = SceneLayer::Uncertain;
            object.motion = MotionState::UncertainLayer;
        }
        let corrections = SceneCorrections {
            version: CORRECTIONS_VERSION,
            source_sha256: sha(),
            objects: vec![ObjectCorrection {
                id: 1,
                visible: None,
                protected: None,
                layer: Some(SceneLayer::Middle),
                motion_enabled: Some(true),
                intensity: None,
            }],
        };
        corrections.apply(&mut scene);
        let object = scene.object(1).expect("object");
        assert_eq!(object.layer, SceneLayer::Middle);
        assert_eq!(object.layer_confidence, 100);
        assert_eq!(object.motion, MotionState::Eligible);
    }

    #[test]
    fn a_motion_off_request_is_explicit() {
        let mut scene = scene();
        let corrections = SceneCorrections {
            version: CORRECTIONS_VERSION,
            source_sha256: sha(),
            objects: vec![ObjectCorrection {
                id: 1,
                visible: None,
                protected: None,
                layer: None,
                motion_enabled: Some(false),
                intensity: None,
            }],
        };
        corrections.apply(&mut scene);
        assert_eq!(
            scene.object(1).expect("object").motion,
            MotionState::UserDisabled
        );
    }

    #[test]
    fn stale_ids_are_reported_not_transferred() {
        let scene = scene();
        let corrections = SceneCorrections {
            version: CORRECTIONS_VERSION,
            source_sha256: sha(),
            objects: vec![ObjectCorrection {
                id: 9,
                visible: Some(false),
                protected: None,
                layer: None,
                motion_enabled: None,
                intensity: None,
            }],
        };
        assert_eq!(corrections.stale_ids(&scene), vec![9]);
        let mut scene = scene;
        assert_eq!(corrections.apply(&mut scene), 0);
        // No object changed.
        assert!(scene.objects.iter().all(|object| object.visible));
    }

    #[test]
    fn a_malformed_record_is_refused() {
        let mut corrections = SceneCorrections::empty(&sha());
        corrections.version = CORRECTIONS_VERSION + 1;
        assert!(corrections.validate().is_err());

        let corrections = SceneCorrections::empty("not-a-hash");
        assert!(corrections.validate().is_err());

        let mut corrections = SceneCorrections::empty(&sha());
        corrections.objects = vec![
            ObjectCorrection {
                id: 1,
                visible: None,
                protected: None,
                layer: None,
                motion_enabled: None,
                intensity: None,
            },
            ObjectCorrection {
                id: 1,
                visible: None,
                protected: None,
                layer: None,
                motion_enabled: None,
                intensity: None,
            },
        ];
        assert!(corrections.validate().is_err());

        let mut corrections = SceneCorrections::empty(&sha());
        corrections.objects = vec![ObjectCorrection {
            id: 1,
            visible: None,
            protected: None,
            layer: None,
            motion_enabled: None,
            intensity: Some(f32::NAN),
        }];
        assert!(corrections.validate().is_err());
    }

    #[test]
    fn an_empty_record_is_reported_as_empty() {
        let mut corrections = SceneCorrections::empty(&sha());
        assert!(corrections.is_empty());
        corrections.objects.push(ObjectCorrection {
            id: 1,
            visible: None,
            protected: None,
            layer: None,
            motion_enabled: None,
            intensity: None,
        });
        assert!(corrections.is_empty());
        corrections.objects[0].visible = Some(true);
        assert!(!corrections.is_empty());
    }

    #[test]
    fn the_record_round_trips_as_json() {
        let corrections = SceneCorrections {
            version: CORRECTIONS_VERSION,
            source_sha256: sha(),
            objects: vec![ObjectCorrection {
                id: 3,
                visible: Some(true),
                protected: Some(false),
                layer: Some(SceneLayer::Background),
                motion_enabled: Some(false),
                intensity: Some(0.4),
            }],
        };
        let json = serde_json::to_string(&corrections).expect("serialize");
        let back: SceneCorrections = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, corrections);
    }
}
