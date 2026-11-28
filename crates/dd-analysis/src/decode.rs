//! Safe image decoding.
//!
//! # Guard order
//!
//! The size guard runs **before** the pixel buffer is allocated: the header is
//! read first, the declared dimensions are checked against a pixel budget, and
//! only then is the image decoded. A 40 000 x 40 000 PNG is rejected from its
//! header rather than after reserving 6 GB.
//!
//! # Colour
//!
//! Everything is converted to 8-bit sRGB `RGB8` for analysis and upload. The
//! renderer samples that as an sRGB texture, so the colour pipeline is
//! "decode to sRGB, upload as sRGB, let the GPU linearise". No colour management
//! beyond sRGB is claimed: an image with a non-sRGB ICC profile is decoded as its
//! raw values, which can shift appearance. That limitation is recorded in
//! `docs/IMAGE_PIPELINE.md` rather than hidden.
//!
//! # EXIF orientation
//!
//! Orientation is applied at decode time so analysis and rendering see the image
//! the same way up. The source file is never rewritten.

use image::{ImageDecoder, ImageReader, metadata::Orientation};

use crate::error::AnalysisError;

/// Maximum decoded pixels accepted from a source image.
///
/// 80 megapixels is above any consumer display (8K is 33 MP) and bounds a decode
/// to roughly 320 MB of RGB8, which is large but survivable. Anything bigger is
/// refused with a specific error instead of being attempted.
pub const MAX_SOURCE_PIXELS: u64 = 80_000_000;

/// A decoded source image, in sRGB RGB8.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major RGB8 samples, `width * height * 3` bytes.
    pub rgb: Vec<u8>,
    /// The format the decoder reported.
    pub format: String,
    /// The EXIF orientation that was applied, 1..=8.
    pub orientation: u16,
}

impl DecodedImage {
    /// Whether the decoded buffer length matches the declared dimensions.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        self.rgb.len() == self.width as usize * self.height as usize * 3
    }
}

/// Validates header dimensions against the pixel budget.
///
/// Kept separate from decoding so the guard itself is unit-testable without
/// synthesising an 80-megapixel file: the guard must run before any allocation,
/// which is a property of *where* it is called and of what it returns.
///
/// # Errors
///
/// Returns [`AnalysisError::DecodeFailed`] for a zero dimension and
/// [`AnalysisError::TooManyPixels`] above [`MAX_SOURCE_PIXELS`].
pub fn check_pixel_budget(width: u32, height: u32) -> Result<(), AnalysisError> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err(AnalysisError::DecodeFailed(
            "the image declares a zero dimension".to_owned(),
        ));
    }
    if pixels > MAX_SOURCE_PIXELS {
        return Err(AnalysisError::TooManyPixels {
            width,
            height,
            limit: MAX_SOURCE_PIXELS,
        });
    }
    Ok(())
}

/// Decodes `bytes` after validating the declared size.
///
/// # Errors
///
/// Returns [`AnalysisError::EmptySource`] for an empty buffer,
/// [`AnalysisError::UnsupportedFormat`] when the container is not recognised,
/// [`AnalysisError::TooManyPixels`] when the header exceeds
/// [`MAX_SOURCE_PIXELS`], and [`AnalysisError::DecodeFailed`] for a corrupt or
/// truncated file.
pub fn decode(bytes: &[u8]) -> Result<DecodedImage, AnalysisError> {
    if bytes.is_empty() {
        return Err(AnalysisError::EmptySource);
    }

    let format = image::guess_format(bytes)
        .map_err(|err| AnalysisError::UnsupportedFormat(err.to_string()))?;

    // Header-only pass: dimensions and pixel budget before any allocation.
    // The reader is consumed by `into_decoder`, so the second pass below builds
    // its own reader from the same bytes.
    let (width, height, orientation) = {
        let reader = ImageReader::with_format(std::io::Cursor::new(bytes), format);
        let mut decoder = reader
            .into_decoder()
            .map_err(|err| AnalysisError::DecodeFailed(err.to_string()))?;
        let (width, height) = decoder.dimensions();
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        (width, height, orientation)
    };

    check_pixel_budget(width, height)?;

    let decoder = ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_decoder()
        .map_err(|err| AnalysisError::DecodeFailed(err.to_string()))?;
    let mut dynamic = image::DynamicImage::from_decoder(decoder)
        .map_err(|err| AnalysisError::DecodeFailed(err.to_string()))?;

    // Apply EXIF orientation without touching the source: this mutates the
    // decoded buffer in memory, never the file.
    dynamic.apply_orientation(orientation);
    let rgb = dynamic.to_rgb8();

    Ok(DecodedImage {
        width: rgb.width(),
        height: rgb.height(),
        rgb: rgb.into_raw(),
        format: format
            .extensions_str()
            .first()
            .copied()
            .unwrap_or("unknown")
            .to_string(),
        orientation: u16::from(orientation.to_exif()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};
    use std::io::Cursor;

    fn encode_png(width: u32, height: u32, colour: [u8; 3]) -> Vec<u8> {
        let buffer = RgbImage::from_pixel(width, height, image::Rgb(colour));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(buffer)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("png encode");
        out
    }

    #[test]
    fn decodes_a_small_png() {
        let bytes = encode_png(16, 8, [10, 20, 30]);
        let decoded = decode(&bytes).expect("valid png");
        assert_eq!(decoded.width, 16);
        assert_eq!(decoded.height, 8);
        assert!(decoded.is_consistent());
        assert_eq!(decoded.rgb.len(), 16 * 8 * 3);
        assert_eq!(&decoded.rgb[0..3], &[10, 20, 30]);
        assert_eq!(decoded.format, "png");
        assert_eq!(decoded.orientation, 1);
    }

    #[test]
    fn rejects_an_empty_buffer() {
        assert_eq!(decode(&[]).unwrap_err(), AnalysisError::EmptySource);
    }

    #[test]
    fn rejects_unrecognised_data() {
        let err = decode(b"this is not an image at all").unwrap_err();
        assert!(
            matches!(err, AnalysisError::UnsupportedFormat(_)),
            "{err:?}"
        );
    }

    #[test]
    fn rejects_a_truncated_file() {
        let bytes = encode_png(64, 64, [1, 2, 3]);
        let truncated = &bytes[..bytes.len() / 2];
        let err = decode(truncated).unwrap_err();
        assert!(matches!(err, AnalysisError::DecodeFailed(_)), "{err:?}");
    }

    #[test]
    fn the_pixel_budget_is_a_documented_constant() {
        assert_eq!(MAX_SOURCE_PIXELS, 80_000_000);
    }

    #[test]
    fn the_budget_accepts_the_boundary_and_rejects_beyond_it() {
        // 8000 x 10000 is exactly 80 MP and must be allowed.
        assert!(check_pixel_budget(8000, 10000).is_ok());
        let error = check_pixel_budget(9000, 9000).expect_err("81 MP");
        match error {
            AnalysisError::TooManyPixels {
                width,
                height,
                limit,
            } => {
                assert_eq!((width, height, limit), (9000, 9000, MAX_SOURCE_PIXELS));
            }
            other => panic!("expected TooManyPixels, got {other:?}"),
        }
    }

    #[test]
    fn a_zero_dimension_is_rejected_by_the_budget_check() {
        assert!(matches!(
            check_pixel_budget(0, 100),
            Err(AnalysisError::DecodeFailed(_))
        ));
    }

    #[test]
    fn zero_dimensions_are_impossible_to_construct_from_a_valid_png() {
        let bytes = encode_png(1, 1, [0, 0, 0]);
        let decoded = decode(&bytes).expect("valid");
        assert!(decoded.width > 0 && decoded.height > 0);
        assert!(decoded.is_consistent());
    }
}
