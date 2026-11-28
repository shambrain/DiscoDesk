//! Packing of analysis maps into the two textures the shader samples.
//!
//! # Why two textures
//!
//! Seven single-channel planes need two RGBA textures. Keeping the planes separate
//! would mean seven bindings for data that is always sampled together, and packing
//! them into one texture would need eight channels.
//!
//! # Fixed channel order
//!
//! ```text
//! maps_a: R luminance | G depth    | B saliency | A protect
//! maps_b: R particle  | G highlight| B edge     | A unused (opaque)
//! ```
//!
//! The shader in `shaders/wallpaper.wgsl` reads exactly these. Changing the order
//! here without changing the shader would silently move the parallax on the wrong
//! signal, so the order is stated in both files and asserted by a test.

use crate::renderer::RenderError;

/// The two packed map textures, at analysis resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderMaps {
    /// Map width in samples.
    pub width: u32,
    /// Map height in samples.
    pub height: u32,
    /// RGBA8: luminance, depth, saliency, protect.
    pub maps_a: Vec<u8>,
    /// RGBA8: particle-safe, highlight, edge, opaque.
    pub maps_b: Vec<u8>,
}

impl RenderMaps {
    /// Packs an analysis result's maps.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::InvalidInput`] when the planes disagree on size, so a
    /// mismatched analysis can never reach the GPU as a misaligned ghost image.
    pub fn from_visual_maps(maps: &dd_analysis::VisualMaps) -> Result<Self, RenderError> {
        let width = maps.luminance.width;
        let height = maps.luminance.height;
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidInput(
                "analysis maps are empty".to_owned(),
            ));
        }
        let count = width as usize * height as usize;
        for plane in maps.planes() {
            if plane.width != width || plane.height != height || plane.data.len() != count {
                return Err(RenderError::InvalidInput(format!(
                    "plane is {}x{} with {} samples, expected {width}x{height} with {count}",
                    plane.width,
                    plane.height,
                    plane.data.len()
                )));
            }
        }

        let mut maps_a = vec![0_u8; count * 4];
        let mut maps_b = vec![0_u8; count * 4];
        for index in 0..count {
            let out = index * 4;
            maps_a[out] = maps.luminance.data[index];
            maps_a[out + 1] = maps.depth.data[index];
            maps_a[out + 2] = maps.saliency.data[index];
            maps_a[out + 3] = maps.protect.data[index];

            maps_b[out] = maps.particle_safe.data[index];
            maps_b[out + 1] = maps.highlight.data[index];
            maps_b[out + 2] = maps.edge.data[index];
            maps_b[out + 3] = 255;
        }

        Ok(Self {
            width,
            height,
            maps_a,
            maps_b,
        })
    }

    /// Bytes the two textures occupy on the GPU.
    #[must_use]
    pub fn texture_bytes(&self) -> u64 {
        (self.maps_a.len() + self.maps_b.len()) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dd_analysis::{MapPlane, VisualMaps};

    fn plane(width: u32, height: u32, value: u8) -> MapPlane {
        MapPlane {
            width,
            height,
            data: vec![value; (width * height) as usize],
        }
    }

    fn maps_with_distinct_channels() -> VisualMaps {
        VisualMaps {
            luminance: plane(4, 2, 1),
            edge: plane(4, 2, 2),
            highlight: plane(4, 2, 3),
            saliency: plane(4, 2, 4),
            depth: plane(4, 2, 5),
            particle_safe: plane(4, 2, 6),
            protect: plane(4, 2, 7),
        }
    }

    #[test]
    fn every_plane_lands_in_the_documented_channel() {
        let packed = RenderMaps::from_visual_maps(&maps_with_distinct_channels()).expect("pack");
        assert_eq!((packed.width, packed.height), (4, 2));
        assert_eq!(packed.maps_a.len(), 4 * 2 * 4);
        // maps_a: luminance, depth, saliency, protect
        assert_eq!(&packed.maps_a[0..4], &[1, 5, 4, 7]);
        // maps_b: particle-safe, highlight, edge, opaque
        assert_eq!(&packed.maps_b[0..4], &[6, 3, 2, 255]);
        assert_eq!(packed.texture_bytes(), 64);
    }

    #[test]
    fn mismatched_plane_sizes_are_refused() {
        let mut maps = maps_with_distinct_channels();
        maps.depth = plane(8, 8, 5);
        assert!(matches!(
            RenderMaps::from_visual_maps(&maps),
            Err(RenderError::InvalidInput(_))
        ));
    }

    #[test]
    fn empty_maps_are_refused() {
        let mut maps = maps_with_distinct_channels();
        for target in [
            &mut maps.luminance,
            &mut maps.edge,
            &mut maps.highlight,
            &mut maps.saliency,
            &mut maps.depth,
            &mut maps.particle_safe,
            &mut maps.protect,
        ] {
            *target = plane(0, 0, 0);
        }
        assert!(matches!(
            RenderMaps::from_visual_maps(&maps),
            Err(RenderError::InvalidInput(_))
        ));
    }

    #[test]
    fn a_real_analysis_result_packs() {
        // A 16x8 gradient through the real map builder, not a hand-made plane.
        let mut rgb = Vec::new();
        for y in 0..8_u32 {
            for x in 0..16_u32 {
                rgb.extend_from_slice(&[(x * 15) as u8, (y * 30) as u8, 80]);
            }
        }
        let maps = dd_analysis::build_maps(&rgb, 16, 8);
        let packed = RenderMaps::from_visual_maps(&maps).expect("pack");
        assert_eq!((packed.width, packed.height), (16, 8));
        // The alpha channel of maps_b is forced opaque.
        assert!(
            packed
                .maps_b
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 255)
        );
    }
}
