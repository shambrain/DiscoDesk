//! Object scene data handed to the renderer.
//!
//! The renderer needs three things the analysis already produced:
//!
//! * a **background plate** — the wallpaper with extracted objects removed and their holes
//!   filled, so a moved object does not leave a duplicate behind;
//! * a **label plane** at the detail resolution, sampled with nearest filtering;
//! * one **motion record** per extracted object, bounded to [`MAX_RENDER_OBJECTS`].
//!
//! This module is deliberately data-only. It performs no analysis and no inference; it is the
//! validated boundary between `dd-analysis` output and the GPU.

use crate::renderer::SourceImage;

/// The largest number of independently moving objects one frame may carry.
///
/// The segmenter produces at most twelve proposals and only a handful are eligible; eight
/// keeps the uniform block small and the fragment loop bounded. Objects beyond the cap are
/// drawn as part of the background plate, which is static, not silently given the wrong
/// transform.
pub const MAX_RENDER_OBJECTS: usize = 8;

/// Which compositing layer an object belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderLayer {
    /// Strongest eligible parallax.
    Foreground,
    /// Smaller, slower movement.
    Middle,
    /// Very restrained drift.
    Background,
}

impl RenderLayer {
    /// The share of the parallax budget this layer may use.
    #[must_use]
    pub const fn scale(self) -> f32 {
        match self {
            Self::Foreground => 1.0,
            Self::Middle => 0.45,
            Self::Background => 0.18,
        }
    }
}

/// One object the shader may displace.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderObject {
    /// The label index painted into the label plane.
    pub label_index: u8,
    /// The compositing layer.
    pub layer: RenderLayer,
    /// Median relative depth, `1..=255`.
    pub depth: u8,
    /// Whether the scene allows it to move.
    pub enabled: bool,
    /// Whether the user (or the scene) protected it.
    pub protected: bool,
    /// Per-object multiplier, `0..=1`.
    pub intensity: f32,
}

/// A single-channel label plane at the detail resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelPlane {
    /// Width in samples.
    pub width: u32,
    /// Height in samples.
    pub height: u32,
    /// Row-major 8-bit label indices.
    pub data: Vec<u8>,
}

impl LabelPlane {
    /// Whether the buffer matches the declared size.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.data.len() == (self.width as usize) * (self.height as usize)
    }
}

/// Everything a scene adds to a wallpaper upload.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneUpload {
    /// The reconstructed background, at source resolution. `None` keeps the original image as
    /// the base and disables object compositing.
    pub background: Option<SourceImage>,
    /// The detail label plane.
    pub labels: Option<LabelPlane>,
    /// Objects to displace, in back-to-front order.
    pub objects: Vec<RenderObject>,
}

impl SceneUpload {
    /// A scene with no extracted objects: the renderer falls back to the whole-image path.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            background: None,
            labels: None,
            objects: Vec::new(),
        }
    }

    /// Whether the upload can composite objects at all.
    #[must_use]
    pub fn is_usable(&self) -> bool {
        self.background
            .as_ref()
            .is_some_and(SourceImage::is_consistent)
            && self.labels.as_ref().is_some_and(LabelPlane::is_consistent)
            && !self.objects.is_empty()
    }

    /// The objects actually sent to the shader, capped and validated.
    #[must_use]
    pub fn render_objects(&self) -> Vec<RenderObject> {
        self.objects
            .iter()
            .filter(|object| object.label_index != 0)
            .take(MAX_RENDER_OBJECTS)
            .copied()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32) -> SourceImage {
        SourceImage {
            width,
            height,
            rgba: vec![0; (width * height * 4) as usize],
        }
    }

    fn labels(width: u32, height: u32) -> LabelPlane {
        LabelPlane {
            width,
            height,
            data: vec![1; (width * height) as usize],
        }
    }

    fn object(label_index: u8) -> RenderObject {
        RenderObject {
            label_index,
            layer: RenderLayer::Foreground,
            depth: 200,
            enabled: true,
            protected: false,
            intensity: 1.0,
        }
    }

    #[test]
    fn a_scene_needs_a_background_a_label_plane_and_an_object() {
        let mut scene = SceneUpload::empty();
        assert!(!scene.is_usable());
        scene.background = Some(image(2, 2));
        scene.labels = Some(labels(2, 2));
        assert!(!scene.is_usable(), "an object is still missing");
        scene.objects.push(object(1));
        assert!(scene.is_usable());
    }

    #[test]
    fn an_inconsistent_label_plane_is_not_usable() {
        let mut scene = SceneUpload {
            background: Some(image(2, 2)),
            labels: Some(LabelPlane {
                width: 2,
                height: 2,
                data: vec![1; 3],
            }),
            objects: vec![object(1)],
        };
        assert!(!scene.is_usable());
        scene.labels = Some(labels(2, 2));
        assert!(scene.is_usable());
    }

    #[test]
    fn the_object_cap_is_enforced_and_zero_labels_are_dropped() {
        let mut scene = SceneUpload {
            background: Some(image(2, 2)),
            labels: Some(labels(2, 2)),
            objects: (0..12).map(|index| object(index as u8 + 1)).collect(),
        };
        scene.objects.insert(0, object(0));
        let objects = scene.render_objects();
        assert_eq!(objects.len(), MAX_RENDER_OBJECTS);
        assert!(objects.iter().all(|object| object.label_index != 0));
    }

    #[test]
    fn layer_scales_are_ordered_foreground_to_background() {
        assert!(RenderLayer::Foreground.scale() > RenderLayer::Middle.scale());
        assert!(RenderLayer::Middle.scale() > RenderLayer::Background.scale());
        assert!(RenderLayer::Background.scale() > 0.0);
    }
}
