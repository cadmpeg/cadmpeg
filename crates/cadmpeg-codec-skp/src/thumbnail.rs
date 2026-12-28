// SPDX-License-Identifier: Apache-2.0
//! Preview and texture image signature recognition for `SketchUp` files.

pub(crate) const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
const JPEG_SIGNATURE: [u8; 3] = [0xFF, 0xD8, 0xFF];
const BMP_SIGNATURE: [u8; 2] = *b"BM";

// resource-cap: MAX_THUMBNAIL_BYTES = 2
pub(crate) const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;

/// Returns the IANA media type matching the leading signature bytes of a PNG,
/// JPEG, BMP, WebP, GIF, or TIFF image payload.
pub(crate) fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&PNG_SIGNATURE) {
        return Some("image/png");
    }
    if bytes.starts_with(&JPEG_SIGNATURE) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(&BMP_SIGNATURE) {
        return Some("image/bmp");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Some("image/tiff");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{sniff_image_mime, PNG_SIGNATURE};

    #[test]
    fn sniffs_supported_image_signatures() {
        assert_eq!(sniff_image_mime(&PNG_SIGNATURE), Some("image/png"));
        assert_eq!(
            sniff_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(sniff_image_mime(b"BM\x00\x00"), Some("image/bmp"));
        assert_eq!(
            sniff_image_mime(b"RIFF\x10\x00\x00\x00WEBP"),
            Some("image/webp")
        );
        assert_eq!(sniff_image_mime(b"GIF89a"), Some("image/gif"));
        assert_eq!(sniff_image_mime(b"GIF87a"), Some("image/gif"));
        assert_eq!(
            sniff_image_mime(b"II*\0\x08\x00\x00\x00"),
            Some("image/tiff")
        );
        assert_eq!(
            sniff_image_mime(b"MM\0*\x00\x00\x00\x08"),
            Some("image/tiff")
        );
        assert_eq!(sniff_image_mime(b"RIFF\x10\x00\x00\x00WAVE"), None);
        assert_eq!(sniff_image_mime(b"NOT_AN_IMAGE"), None);
    }
}
