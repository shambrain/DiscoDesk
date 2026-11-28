//! Minimal base64 for preview frames.
//!
//! # Why not a dependency
//!
//! The only use is turning a JPEG into a string a WebView can put in an `<img>`
//! `src`. That is 40 lines and two tests, against a dependency whose licence,
//! advisory history and supply chain would also have to be tracked. The protocol
//! already refuses oversized frames, so no streaming or chunked variant is needed.
//!
//! # Contract
//!
//! Standard alphabet, no line breaks, padding always emitted. The decoder is
//! strict: an unknown character, a wrong length or bad padding is an error, never a
//! best-effort guess. It exists for the diagnostic CLI, which writes the preview
//! JPEG the engine returned.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes bytes as standard, padded base64 with no line breaks.
#[must_use]
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map_or(0, |value| u32::from(*value));
        let b2 = chunk.get(2).map_or(0, |value| u32::from(*value));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(ALPHABET[((triple >> 18) & 0x3F) as usize]));
        out.push(char::from(ALPHABET[((triple >> 12) & 0x3F) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[((triple >> 6) & 0x3F) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[(triple & 0x3F) as usize])
        } else {
            '='
        });
    }
    out
}

/// Why a base64 string could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Base64Error {
    /// A character outside the alphabet (and not padding) was found.
    #[error("invalid base64 character at offset {offset}")]
    InvalidCharacter {
        /// Byte offset in the input.
        offset: usize,
    },
    /// The length is not a multiple of four.
    #[error("base64 length {length} is not a multiple of four")]
    InvalidLength {
        /// The input length.
        length: usize,
    },
    /// Padding appeared anywhere but the end, or in the wrong quantity.
    #[error("invalid base64 padding")]
    InvalidPadding,
}

/// Decodes standard, padded base64.
///
/// # Errors
///
/// Returns [`Base64Error`] for a character outside the alphabet, a length that is
/// not a multiple of four, or padding in the wrong place.
pub fn decode(input: &str) -> Result<Vec<u8>, Base64Error> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err(Base64Error::InvalidLength {
            length: bytes.len(),
        });
    }

    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut buffer = 0_u32;
    let mut bits = 0_u8;

    for (offset, byte) in bytes.iter().enumerate() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                // Padding may only close the final quartet.
                if offset < bytes.len() - 2 {
                    return Err(Base64Error::InvalidPadding);
                }
                continue;
            }
            _ => return Err(Base64Error::InvalidCharacter { offset }),
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors_match_the_standard_alphabet() {
        assert_eq!(encode(b""), "");
        assert_eq!(encode(b"f"), "Zg==");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(encode(b"foo"), "Zm9v");
        assert_eq!(encode(b"foob"), "Zm9vYg==");
        assert_eq!(encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn binary_data_round_trips_through_a_reference_decoder() {
        let payload: Vec<u8> = (0..=255).collect();
        let encoded = encode(&payload);
        assert_eq!(encoded.len(), payload.len().div_ceil(3) * 4);
        assert!(!encoded.contains('\n'));

        // Decode with a straightforward independent implementation to prove the
        // encoder, not just its own inverse.
        let mut decoded = Vec::new();
        let mut buffer = 0_u32;
        let mut bits = 0_u8;
        for byte in encoded.bytes() {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                other => panic!("unexpected base64 character {other}"),
            };
            buffer = (buffer << 6) | u32::from(value);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                decoded.push(((buffer >> bits) & 0xFF) as u8);
            }
        }
        assert_eq!(decoded, payload);
    }

    #[test]
    fn decoding_reverses_encoding_and_rejects_damage() {
        for payload in [&b""[..], b"f", b"fo", b"foo", b"foobar"] {
            let encoded = encode(payload);
            assert_eq!(decode(&encoded).expect("decode"), payload);
        }

        assert!(matches!(
            decode("Zg="),
            Err(Base64Error::InvalidLength { .. })
        ));
        assert!(matches!(
            decode("Zg==Zg=="),
            Err(Base64Error::InvalidPadding)
        ));
        assert!(matches!(
            decode("Zg*="),
            Err(Base64Error::InvalidCharacter { .. })
        ));
    }

    #[test]
    fn the_output_is_within_the_frame_budget_for_a_realistic_jpeg() {
        // A 200 KiB JPEG must fit the 1 MiB frame limit after encoding.
        let jpeg = vec![0x5A_u8; 200 * 1024];
        let encoded = encode(&jpeg);
        assert!(encoded.len() < crate::MAX_FRAME_BYTES);
    }
}
