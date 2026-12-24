// SPDX-License-Identifier: Apache-2.0
//! What the header of a PNG or JPEG image states about its size.

use crate::decode::View;

/// The width and height in the `IHDR` chunk of a PNG image, in pixels.
pub fn png_size(image: &[u8]) -> Option<[u32; 2]> {
    let mut header =
        View::over_retained(image.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice())?);
    Some([header.u32_be()?, header.u32_be()?])
}

/// The frame header of a JPEG image (ITU-T T.81, B.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegFrame {
    /// Samples in a line.
    pub width: u16,
    /// Lines of the image.
    pub height: u16,
    /// Bits of a sample.
    pub precision: u8,
    /// Components of the frame.
    pub components: u8,
}

impl JpegFrame {
    /// Whether `marker` starts a frame-header segment.
    pub const fn is_marker(marker: u8) -> bool {
        matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf)
    }

    /// The frame that the parameters `segment` of a frame-header segment state,
    /// where they have a size and the length that their component count gives.
    pub fn from_segment(segment: &[u8]) -> Option<Self> {
        let mut fields = View::over_retained(segment);
        let precision = fields.u8()?;
        let height = fields.u16_be()?;
        let width = fields.u16_be()?;
        let components = fields.u8()?;
        (width != 0
            && height != 0
            && components != 0
            && segment.len() == 6 + 3 * usize::from(components))
        .then_some(Self {
            width,
            height,
            precision,
            components,
        })
    }

    /// The first frame header of a JPEG image, which precedes its first scan.
    pub fn read(image: &[u8]) -> Option<Self> {
        let mut segments = View::over_retained(image.strip_prefix(&[0xff, 0xd8])?);
        loop {
            if segments.u8()? != 0xff {
                return None;
            }
            let mut marker = segments.u8()?;
            while marker == 0xff {
                marker = segments.u8()?;
            }
            match marker {
                0x01 | 0xd0..=0xd7 => continue,
                0xd9 | 0xda => return None,
                _ => {}
            }
            let length = usize::from(segments.u16_be()?).checked_sub(2)?;
            let segment = segments.take(length)?;
            if Self::is_marker(marker) {
                return Self::from_segment(segment);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{png_size, JpegFrame};

    /// A JPEG head of an application segment and a frame of `components`
    /// components, with `gap` between them.
    fn jpeg(gap: &[u8], length: u16, components: u8) -> Vec<u8> {
        let mut image = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2];
        image.extend_from_slice(gap);
        image.extend_from_slice(&[0xff, 0xc0]);
        image.extend_from_slice(&length.to_be_bytes());
        image.extend_from_slice(&[8, 0, 185, 0, 247, components]);
        image.extend_from_slice(&[0; 9]);
        image
    }

    #[test]
    fn a_jpeg_states_its_first_frame() {
        let frame = JpegFrame {
            width: 247,
            height: 185,
            precision: 8,
            components: 3,
        };
        assert_eq!(JpegFrame::read(&jpeg(&[], 17, 3)), Some(frame));
        assert_eq!(JpegFrame::read(&jpeg(&[0xff, 0xff], 17, 3)), Some(frame));
        assert_eq!(
            JpegFrame::read(&jpeg(&[0xff, 0x01, 0xff, 0xd0], 17, 3)),
            Some(frame)
        );
    }

    #[test]
    fn a_jpeg_that_breaks_its_segments_states_no_frame() {
        // A byte that is no marker prefix, a scan before the frame, a segment
        // length that the component count does not give, and no component.
        assert_eq!(JpegFrame::read(&jpeg(&[0], 17, 3)), None);
        assert_eq!(JpegFrame::read(&jpeg(&[0xff, 0xda, 0, 2], 17, 3)), None);
        assert_eq!(JpegFrame::read(&jpeg(&[], 16, 3)), None);
        assert_eq!(JpegFrame::read(&jpeg(&[], 8, 0)), None);
        assert_eq!(JpegFrame::read(b"\xff\xd8\xff"), None);
        assert_eq!(JpegFrame::read(b"BM"), None);
    }

    #[test]
    fn a_png_states_its_size_in_the_first_chunk() {
        let mut image = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        image.extend_from_slice(&[0, 0, 1, 4, 0, 0, 0, 5]);
        assert_eq!(png_size(&image), Some([260, 5]));
        assert_eq!(png_size(&image[..23]), None);
        image[11] = 14;
        assert_eq!(png_size(&image), None);
    }
}
