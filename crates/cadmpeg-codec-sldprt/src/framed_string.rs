// SPDX-License-Identifier: Apache-2.0
//! The framed counted `CString` (MFC archive form), read in one place.
//!
//! The framed string form is the marker `ff fe ff`, a short, `u16` or `u32`
//! count frame, and the counted UTF-16LE code units. A count byte below `ff`
//! is the unit count; `ff` selects a little-endian `u16` count, and `ffff`
//! selects a little-endian `u32` count. [`text_range`] finds the code units,
//! [`text_at`] decodes them without a charge, and [`read_framed_string`] and
//! [`string_at`] decode them in a decode context. The decoders reject unpaired
//! surrogates.

use std::ops::Range;

use cadmpeg_core::decode::{bounded_len, u64_from_index, utf16le, DecodeContext, ParseError, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FramedString {
    pub(crate) value: String,
    pub(crate) offset: usize,
}

pub(crate) const MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
const WIDE_COUNT: u8 = 0xff;
const FAR_COUNT: u16 = 0xffff;

pub(crate) fn encode_units(units: &[u16]) -> Option<Vec<u8>> {
    let mut encoded = MARKER.to_vec();
    let len = units.len();
    if let Some(count) = u8::try_from(len).ok().filter(|&count| count < WIDE_COUNT) {
        encoded.push(count);
    } else if let Some(count) = u16::try_from(len).ok().filter(|&count| count < FAR_COUNT) {
        encoded.push(WIDE_COUNT);
        encoded.extend_from_slice(&count.to_le_bytes());
    } else {
        let count = u32::try_from(len).ok()?;
        encoded.push(WIDE_COUNT);
        encoded.extend_from_slice(&FAR_COUNT.to_le_bytes());
        encoded.extend_from_slice(&count.to_le_bytes());
    }
    encoded.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    Some(encoded)
}

pub(crate) fn text_range(bytes: &[u8], at: usize) -> Option<Range<usize>> {
    if !bytes.get(at..)?.starts_with(&MARKER) {
        return None;
    }
    let mut view = View::over_retained(bytes);
    view.seek(at.checked_add(MARKER.len())?)?;
    let units = bounded_len(unit_count(&mut view).ok()?, 2, view.remaining())?;
    let start = view.position();
    Some(start..start.checked_add(units.checked_mul(2)?)?)
}

pub(crate) fn text_at(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let range = text_range(bytes, at)?;
    let end = range.end;
    Some((utf16le(bytes.get(range)?)?, end))
}

/// Reads the packed colour and material-name byte range of a `moVisualProperties_c` body:
/// packed colour (`u32`), two `u32` words, a leading `CString`, then the material `CString`.
pub(crate) fn visual_head(bytes: &[u8], at: usize) -> Option<(u32, Range<usize>, usize)> {
    let packed_color = View::u32_le_at(bytes, at)?;
    let leading = text_range(bytes, at.checked_add(12)?)?;
    let name = text_range(bytes, leading.end)?;
    let end = name.end;
    Some((packed_color, name, end))
}

pub(crate) fn string_at(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: usize,
) -> Result<Option<(String, usize)>, CodecError> {
    let mut view = View::over_retained(bytes);
    if view.seek(at).is_none() {
        return Ok(None);
    }
    let text = readable(read_framed_string(ctx, &mut view))?.flatten();
    Ok(text.map(|text| (text.value, view.position())))
}

pub(crate) fn read_framed_string(
    ctx: &DecodeContext<'_>,
    view: &mut View<'_>,
) -> Result<Option<FramedString>, CodecError> {
    let start = view.position();
    let Some(marker) = view.take(MARKER.len()) else {
        return Ok(None);
    };
    if marker != MARKER {
        if view.seek(start).is_none() {
            return Err(CodecError::malformed(
                "SLDPRT framed string rollback misses its entry position",
            ));
        }
        return Ok(None);
    }
    let read = read_after_marker(ctx, view, start);
    if read.is_err() && view.seek(start).is_none() {
        return Err(CodecError::malformed(
            "SLDPRT framed string rollback misses its entry position",
        ));
    }
    read.map(Some)
}

fn unit_count(view: &mut View<'_>) -> Result<u64, ParseError> {
    let first = view.req_u8()?;
    if first != WIDE_COUNT {
        return Ok(u64::from(first));
    }
    let second = view.req_u16_le()?;
    if second != FAR_COUNT {
        return Ok(u64::from(second));
    }
    Ok(u64::from(view.req_u32_le()?))
}

fn read_after_marker(
    ctx: &DecodeContext<'_>,
    view: &mut View<'_>,
    start: usize,
) -> Result<FramedString, CodecError> {
    let units = bounded_len(unit_count(view)?, 2, view.remaining()).ok_or_else(|| {
        CodecError::malformed("SLDPRT framed string count exceeds its unread bytes")
    })?;
    let byte_len = units.checked_mul(2).ok_or_else(|| {
        CodecError::malformed("SLDPRT framed string length overflows its byte window")
    })?;
    let raw = view.req_take(byte_len)?;
    let value = cadmpeg_core::decode::utf16le_text(raw, units, false)?;
    ctx.retain_bytes(u64_from_index(value.len()), "retain SLDPRT framed string")?;
    Ok(FramedString {
        value,
        offset: start,
    })
}

#[cfg(test)]
mod tests {
    use super::{read_framed_string, text_at, text_range, FAR_COUNT, MARKER, WIDE_COUNT};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    fn decode(
        bytes: &[u8],
    ) -> (
        Result<Option<super::FramedString>, cadmpeg_core::CodecError>,
        usize,
    ) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, mut view) =
            DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("root context");
        let result = read_framed_string(&ctx, &mut view);
        (result, view.position())
    }

    fn encode_units(units: &[u16]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn framed_short(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut bytes = MARKER.to_vec();
        bytes.push(u8::try_from(units.len()).expect("short fixture fits its frame"));
        bytes.extend(encode_units(&units));
        bytes
    }

    fn framed_wide(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut bytes = MARKER.to_vec();
        bytes.push(WIDE_COUNT);
        bytes.extend_from_slice(
            &u16::try_from(units.len())
                .expect("wide fixture fits its frame")
                .to_le_bytes(),
        );
        bytes.extend(encode_units(&units));
        bytes
    }

    fn framed_far(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut bytes = MARKER.to_vec();
        bytes.push(WIDE_COUNT);
        bytes.extend_from_slice(&FAR_COUNT.to_le_bytes());
        bytes.extend_from_slice(
            &u32::try_from(units.len())
                .expect("far fixture fits its frame")
                .to_le_bytes(),
        );
        bytes.extend(encode_units(&units));
        bytes
    }

    #[test]
    fn short_form_decodes_the_borrowed_code_units() {
        for text in ["", "A", "Hi!", "A\u{1F600}B"] {
            let bytes = framed_short(text);
            let (result, end) = decode(&bytes);
            let framed = result.expect("valid short frame").expect("marker present");
            assert_eq!(framed.value, text);
            assert_eq!(text_at(&bytes, 0), Some((text.to_owned(), bytes.len())));
            assert_eq!(framed.offset, 0);
            assert_eq!(end, bytes.len());
        }
    }

    #[test]
    fn wide_form_accepts_boundary_and_large_counts() {
        for units in [0xff, 300] {
            let text: String = std::iter::repeat_n('x', units).collect();
            let bytes = framed_wide(&text);
            let (result, end) = decode(&bytes);
            let framed = result.expect("valid wide frame").expect("marker present");
            assert_eq!(framed.value, text);
            assert_eq!(text_range(&bytes, 0), Some(6..bytes.len()));
            assert_eq!(framed.offset, 0);
            assert_eq!(end, bytes.len());
        }
    }

    #[test]
    fn far_form_accepts_the_u32_frame() {
        let bytes = framed_far("abc");
        let (result, end) = decode(&bytes);
        let framed = result.expect("valid far frame").expect("marker present");
        assert_eq!(framed.value, "abc");
        assert_eq!(text_range(&bytes, 0), Some(10..bytes.len()));
        assert_eq!(framed.offset, 0);
        assert_eq!(end, bytes.len());
    }

    #[test]
    fn absent_marker_returns_none_without_moving() {
        for bytes in [vec![], vec![0xff, 0xfe], vec![0x00, 0x01, 0x02, 0x03]] {
            let (result, position) = decode(&bytes);
            assert!(result.expect("absent marker is not a failure").is_none());
            assert_eq!(text_range(&bytes, 0), None);
            assert_eq!(position, 0);
        }
    }

    #[test]
    fn offset_names_the_marker_position() {
        let mut bytes = vec![0x11, 0x22, 0x33, 0x44, 0x55];
        bytes.extend(framed_short("key"));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, mut view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("root context");
        view.skip(5).expect("prefix length");
        let framed = read_framed_string(&ctx, &mut view)
            .expect("valid prefixed frame")
            .expect("marker present");
        assert_eq!(framed.value, "key");
        assert_eq!(framed.offset, 5);
        assert_eq!(view.position(), bytes.len());
    }

    #[test]
    fn truncated_frames_roll_back_to_the_marker() {
        let valid = framed_short("AB");
        let mut cases = vec![
            MARKER.to_vec(),
            vec![0xff, 0xfe, 0xff, WIDE_COUNT],
            vec![0xff, 0xfe, 0xff, WIDE_COUNT, 0x02],
            vec![0xff, 0xfe, 0xff, 0x05, 0x41, 0x00],
            vec![0xff, 0xfe, 0xff, WIDE_COUNT, 0xff, 0xff],
            vec![
                0xff, 0xfe, 0xff, WIDE_COUNT, 0xff, 0xff, 0x03, 0x00, 0x00, 0x00, 0x41, 0x00,
            ],
            {
                let mut oversized = MARKER.to_vec();
                oversized.push(WIDE_COUNT);
                oversized.extend_from_slice(&FAR_COUNT.to_le_bytes());
                oversized.extend_from_slice(&u32::MAX.to_le_bytes());
                oversized
            },
        ];
        cases.push(valid[..valid.len() - 1].to_vec());
        for bytes in cases {
            let (result, position) = decode(&bytes);
            assert!(result.is_err(), "truncated frame is a failed read");
            assert_eq!(text_range(&bytes, 0), None);
            assert_eq!(position, 0);
        }
        let mut prefixed = vec![0x11, 0x22];
        prefixed.extend([0xff, 0xfe, 0xff, 0x04, 0x41, 0x00]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, mut view) =
            DecodeContext::from_root_bytes(&prefixed, &arena, &policy).expect("root context");
        view.skip(2).expect("prefix length");
        assert!(read_framed_string(&ctx, &mut view).is_err());
        assert_eq!(view.position(), 2);
    }

    #[test]
    fn invalid_surrogates_are_rejected() {
        for units in [
            vec![0xd800],
            vec![0xdc00],
            vec![0xd800, 0x0041],
            vec![0x0041, 0xdc00],
        ] {
            let mut bytes = MARKER.to_vec();
            bytes.push(u8::try_from(units.len()).expect("surrogate fixture fits its frame"));
            bytes.extend(encode_units(&units));
            let (result, position) = decode(&bytes);
            assert!(
                matches!(result, Err(cadmpeg_core::CodecError::Malformed(_))),
                "unpaired surrogates are rejected"
            );
            assert_eq!(text_at(&bytes, 0), None);
            assert_eq!(position, 0);
        }
    }
}
