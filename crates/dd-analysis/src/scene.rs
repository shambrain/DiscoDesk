//! The scene representation: object proposals turned into a versioned, cacheable scene.
//!
//! # What a scene is, and is not
//!
//! A scene is the analysis layer's answer to "what could move, and what must not". It holds a
//! small, stable list of objects plus one label plane (object id per map pixel). A mask is a
//! **class-agnostic proposal**: it has confidence, area, a box, a mean relative depth and a
//! protection flag, but no semantic class. `label` is `"object"` until a classifier exists;
//! inventing "car" from a shape would be a claim the model cannot support.
//!
//! The scene is deliberately separate from [`crate::VisualMaps`]: the renderer samples the
//! seven visual planes and is not changed by object segmentation. The label plane travels
//! beside them in the analysis result and the cache.
//!
//! # Versioning and user edits
//!
//! [`SCENE_VERSION`] is part of the analysis pipeline version, so a change in semantics
//! invalidates cached scenes. A record's `source` distinguishes a model proposal from a later
//! user correction; user data is never written into the model-derived result.

use serde::{Deserialize, Serialize};

use crate::error::AnalysisError;
use crate::maps::MapPlane;

/// The scene schema version. Part of the cache identity through `PIPELINE_VERSION`.
pub const SCENE_VERSION: u32 = 1;

/// The largest number of objects a scene may hold (ids are `u8`, 0 means "no object").
pub const MAX_SCENE_OBJECTS: usize = 255;

/// Where an object came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneSource {
    /// A segmentation model proposed it.
    Model,
    /// A person corrected or added it.
    User,
    /// No scene was produced.
    None,
}

/// One object in the scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneObject {
    /// Stable id inside this scene, `1..=255`. Zero is the background.
    pub id: u8,
    /// A class-agnostic label; `"object"` until a classifier exists.
    pub label: String,
    /// The model's predicted quality of the mask, `0..=100`. Not a probability of correctness.
    pub confidence: u8,
    /// Left, top, right, bottom in map coordinates (right/bottom exclusive).
    pub bbox: [u32; 4],
    /// Fraction of the map covered, `0..=1`.
    pub area_fraction: f32,
    /// Mean relative depth over the mask, `0..=255` (255 = nearer), sampled from the depth plane.
    pub mean_depth: u8,
    /// Whether the protection plane marks most of the mask as detail that must not move.
    pub protected: bool,
    /// Model proposal or user correction.
    pub source: SceneSource,
}

/// Scene metadata. Travels in [`crate::AnalysisMeta`] and over IPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneMeta {
    /// [`SCENE_VERSION`] at analysis time.
    pub version: u32,
    /// Where the objects came from.
    pub source: SceneSource,
    /// The segmentation model id, empty when no model ran.
    pub model_id: String,
    /// The segmentation checkpoint revision or version, empty when no model ran.
    pub model_version: String,
    /// Objects in painting order: id `n` owns the pixels no later object claimed.
    pub objects: Vec<SceneObject>,
}

impl SceneMeta {
    /// An empty scene for a result produced without segmentation.
    #[must_use]
    pub fn empty(source: SceneSource, model_id: &str, model_version: &str) -> Self {
        Self {
            version: SCENE_VERSION,
            source,
            model_id: model_id.to_owned(),
            model_version: model_version.to_owned(),
            objects: Vec::new(),
        }
    }

    /// A blank label plane matching the map size.
    #[must_use]
    pub fn empty_labels(width: u32, height: u32) -> MapPlane {
        MapPlane {
            width,
            height,
            data: vec![0; (width * height) as usize],
        }
    }
}

/// A class-agnostic object proposal from a segmentation model.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectMask {
    /// Binary mask at the analysis map size, row-major, 0 or 1.
    pub mask: Vec<u8>,
    /// Predicted mask quality, `0..=100`.
    pub confidence: u8,
}

/// Produces class-agnostic object proposals for an image.
///
/// The input is the full decoded image because a proposal model can see small objects that a
/// 320-wide map cannot; the output mask is at the map size so it can be cached and sampled.
pub trait ObjectSegmenter: Send + Sync {
    /// A stable identifier recorded in the scene and the cache key.
    fn model_id(&self) -> &str;

    /// The checkpoint revision or implementation version.
    fn model_version(&self) -> &str;

    /// Segments the image and returns masks at `map_width` x `map_height`.
    ///
    /// # Errors
    ///
    /// Returns [`AnalysisError::DecodeFailed`] when the buffer is inconsistent or the model
    /// fails; the pipeline turns that into a warning and an empty scene.
    fn segment(
        &self,
        rgb: &[u8],
        width: u32,
        height: u32,
        map_width: u32,
        map_height: u32,
    ) -> Result<Vec<ObjectMask>, AnalysisError>;
}

/// Builds the scene metadata and label plane from proposals.
///
/// Proposals are painted in the order given; a later proposal does not overwrite an earlier
/// one, so the first (highest-confidence) proposal owns contested pixels. Mean depth and
/// protection are sampled from the analysis planes over each mask, which is what the motion
/// layer will use to decide how far an object may move.
#[must_use]
pub fn build_scene(
    masks: &[ObjectMask],
    depth: &MapPlane,
    protect: &MapPlane,
    map_width: u32,
    map_height: u32,
    model_id: &str,
    model_version: &str,
) -> (SceneMeta, MapPlane) {
    let count = (map_width * map_height) as usize;
    let mut labels = vec![0_u8; count];
    let mut objects = Vec::new();
    for (index, proposal) in masks.iter().take(MAX_SCENE_OBJECTS).enumerate() {
        if proposal.mask.len() != count {
            continue;
        }
        let id = (index + 1) as u8;
        let mut area = 0_u32;
        let mut left = map_width;
        let mut top = map_height;
        let mut right = 0_u32;
        let mut bottom = 0_u32;
        let mut depth_sum = 0_u64;
        let mut protect_sum = 0_u64;
        for y in 0..map_height {
            for x in 0..map_width {
                let position = (y * map_width + x) as usize;
                if proposal.mask[position] == 0 {
                    continue;
                }
                // First writer wins: higher-confidence proposals come first.
                if labels[position] == 0 {
                    labels[position] = id;
                }
                area += 1;
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
                depth_sum += u64::from(depth.data.get(position).copied().unwrap_or(0));
                protect_sum += u64::from(protect.data.get(position).copied().unwrap_or(0));
            }
        }
        if area == 0 {
            continue;
        }
        objects.push(SceneObject {
            id,
            label: "object".to_owned(),
            confidence: proposal.confidence,
            bbox: [left, top, right, bottom],
            area_fraction: area as f32 / count.max(1) as f32,
            mean_depth: (depth_sum / u64::from(area)) as u8,
            protected: protect_sum / u64::from(area) > 128,
            source: SceneSource::Model,
        });
    }
    (
        SceneMeta {
            version: SCENE_VERSION,
            source: if objects.is_empty() {
                SceneSource::None
            } else {
                SceneSource::Model
            },
            model_id: model_id.to_owned(),
            model_version: model_version.to_owned(),
            objects,
        },
        MapPlane {
            width: map_width,
            height: map_height,
            data: labels,
        },
    )
}

/// Encodes the label plane as an RGBA PNG for the Studio.
///
/// Background is the brand near-black; each object id gets one of six brand tints, cycling.
/// This is a preview of the cached label plane, not a rendered wallpaper frame.
///
/// # Errors
///
/// Returns [`AnalysisError::CacheUnavailable`] when the plane size and data disagree or PNG
/// encoding fails.
pub fn labels_png(labels: &MapPlane) -> Result<Vec<u8>, AnalysisError> {
    let expected = (labels.width as usize) * (labels.height as usize);
    if labels.data.len() != expected || expected == 0 {
        return Err(AnalysisError::CacheUnavailable(
            "the label plane does not match its dimensions".to_owned(),
        ));
    }
    let mut rgba = Vec::with_capacity(expected * 4);
    for id in &labels.data {
        let [r, g, b] = if *id == 0 {
            [8_u8, 8_u8, 12_u8]
        } else {
            const TINTS: [[u8; 3]; 6] = [
                [8, 216, 232],
                [168, 82, 215],
                [242, 80, 122],
                [254, 132, 57],
                [61, 220, 151],
                [244, 244, 247],
            ];
            TINTS[usize::from(*id - 1) % TINTS.len()]
        };
        rgba.extend_from_slice(&[r, g, b, 255]);
    }
    let image = image::RgbaImage::from_raw(labels.width, labels.height, rgba).ok_or_else(|| {
        AnalysisError::CacheUnavailable("the label image is inconsistent".to_owned())
    })?;
    let mut out = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|err| AnalysisError::CacheUnavailable(format!("the label PNG: {err}")))?;
    Ok(out)
}

/// Standard base64 with padding, for embedding the preview in JSON.
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let value = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(ALPHABET[((value >> 18) & 63) as usize]));
        out.push(char::from(ALPHABET[((value >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[((value >> 6) & 63) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[(value & 63) as usize])
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(width: u32, height: u32, value: u8) -> MapPlane {
        MapPlane {
            width,
            height,
            data: vec![value; (width * height) as usize],
        }
    }

    #[test]
    fn a_mask_becomes_an_object_with_a_box_and_depth() {
        let (width, height) = (8_u32, 4_u32);
        let mut mask = vec![0_u8; (width * height) as usize];
        for y in 1..3 {
            for x in 2..6 {
                mask[(y * width + x) as usize] = 1;
            }
        }
        let (meta, labels) = build_scene(
            &[ObjectMask {
                mask,
                confidence: 77,
            }],
            &plane(width, height, 200),
            &plane(width, height, 10),
            width,
            height,
            "test-model",
            "rev1",
        );
        assert_eq!(meta.source, SceneSource::Model);
        assert_eq!(meta.objects.len(), 1);
        let object = &meta.objects[0];
        assert_eq!(object.id, 1);
        assert_eq!(object.label, "object");
        assert_eq!(object.confidence, 77);
        assert_eq!(object.bbox, [2, 1, 6, 3]);
        assert!((object.area_fraction - 0.25).abs() < 1e-6);
        assert_eq!(object.mean_depth, 200);
        assert!(!object.protected);
        assert_eq!(labels.data.iter().filter(|v| **v == 1).count(), 8);
    }

    #[test]
    fn a_high_protection_mean_marks_the_object_protected() {
        let (width, height) = (4_u32, 4_u32);
        let (meta, _) = build_scene(
            &[ObjectMask {
                mask: vec![1; 16],
                confidence: 90,
            }],
            &plane(width, height, 100),
            &plane(width, height, 220),
            width,
            height,
            "m",
            "v",
        );
        assert!(meta.objects[0].protected);
    }

    #[test]
    fn the_first_proposal_owns_contested_pixels() {
        let (width, height) = (4_u32, 1_u32);
        let (meta, labels) = build_scene(
            &[
                ObjectMask {
                    mask: vec![1, 1, 0, 0],
                    confidence: 90,
                },
                ObjectMask {
                    mask: vec![0, 1, 1, 0],
                    confidence: 50,
                },
            ],
            &plane(width, height, 10),
            &plane(width, height, 0),
            width,
            height,
            "m",
            "v",
        );
        assert_eq!(meta.objects.len(), 2);
        assert_eq!(labels.data, vec![1, 1, 2, 0]);
    }

    #[test]
    fn a_mask_of_the_wrong_size_is_ignored_instead_of_panicking() {
        let (meta, labels) = build_scene(
            &[ObjectMask {
                mask: vec![1, 1],
                confidence: 90,
            }],
            &plane(4, 4, 10),
            &plane(4, 4, 0),
            4,
            4,
            "m",
            "v",
        );
        assert!(meta.objects.is_empty());
        assert_eq!(meta.source, SceneSource::None);
        assert!(labels.data.iter().all(|value| *value == 0));
    }

    #[test]
    fn an_empty_scene_still_has_a_plane_of_the_right_size() {
        let labels = SceneMeta::empty_labels(6, 2);
        assert_eq!(labels.data.len(), 12);
        assert!(labels.data.iter().all(|value| *value == 0));
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn the_label_preview_is_a_png_of_the_map_size() {
        let labels = MapPlane {
            width: 4,
            height: 2,
            data: vec![0, 1, 2, 0, 1, 1, 2, 2],
        };
        let png = labels_png(&labels).expect("png");
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    }

    #[test]
    fn an_inconsistent_plane_is_refused_instead_of_encoded() {
        let labels = MapPlane {
            width: 4,
            height: 4,
            data: vec![0; 3],
        };
        assert!(labels_png(&labels).is_err());
    }
}
