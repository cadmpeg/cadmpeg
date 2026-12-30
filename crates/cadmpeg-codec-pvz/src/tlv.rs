// SPDX-License-Identifier: Apache-2.0
//! TLV framing of an expanded OL stream (§4.4) and the stream index record
//! every stream opens with (§4.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;

use crate::layout::{tlv_header, token};
use crate::read::{at, record};

/// Tag of the stream index record (§4.5): the identity of the edge
/// tessellation stream.
const STREAM_INDEX_TAG: u32 = token::STREAM_EDGE_TESSELLATION;
const STREAM_INDEX_LEN: usize = 4;
const STREAM_INDEX_MASK: u32 = 0xff;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Record<'a> {
    pub(crate) tag: u32,
    pub(crate) payload: View<'a>,
}

impl Record<'_> {
    pub(crate) fn is_terminator(&self) -> bool {
        self.tag == 0 && self.payload.window().is_empty()
    }
}

pub(crate) fn next<'a>(stream: &mut View<'a>) -> Result<Option<Record<'a>>, CodecError> {
    if stream.is_empty() {
        return Ok(None);
    }
    let header = record(stream, tlv_header::LEN)?;
    let tag = at(header, tlv_header::TAG)?.req_u32_le()?;
    let length = at(header, tlv_header::LENGTH)?.req_u32_le()?;
    let payload = stream.req_take_child(index_from_u32(length))?;
    Ok(Some(Record { tag, payload }))
}

pub(crate) fn stream_index(stream: &mut View<'_>, stream_id: u32) -> Result<u32, CodecError> {
    let first = next(stream)?.filter(|first| {
        first.tag == STREAM_INDEX_TAG && first.payload.window().len() == STREAM_INDEX_LEN
    });
    let Some(first) = first else {
        return Err(CodecError::malformed(format_args!(
            "OL stream {stream_id:#010x} does not open with its stream index record"
        )));
    };
    let mut payload = first.payload;
    let value = payload.req_u32_le()?;
    let expected = stream_id & STREAM_INDEX_MASK;
    if value != expected {
        return Err(CodecError::malformed(format_args!(
            "OL stream {stream_id:#010x} states stream index {value}, not {expected}"
        )));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;
    use cadmpeg_core::CodecError;

    use super::{stream_index, STREAM_INDEX_TAG};
    use crate::test_support::ol::tlv;

    #[test]
    fn the_stream_index_record_names_its_stream() {
        let stream = tlv(STREAM_INDEX_TAG, &2_u32.to_le_bytes());
        let refused = |bytes: &[u8], id: u32| {
            matches!(
                stream_index(&mut View::over_retained(bytes), id),
                Err(CodecError::Malformed(_))
            )
        };
        assert!(refused(&stream, 0x0100_0001));
        assert_eq!(
            stream_index(&mut View::over_retained(&stream), 0x0100_0002).unwrap(),
            2
        );
        let exact = tlv(STREAM_INDEX_TAG, &3_u32.to_le_bytes());
        assert_eq!(
            stream_index(&mut View::over_retained(&exact), 0x0100_0003).unwrap(),
            3
        );
        assert!(refused(&tlv(5, &[0; 4]), 0x0100_0000));
        assert!(refused(&[], 0x0100_0000));
    }
}
