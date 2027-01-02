// SPDX-License-Identifier: Apache-2.0
//! Declared auxiliary XT extents in the weldment carrier.

use super::{stream_header, ExtractedStream, ExtractedStreams, StreamHeader};
use crate::layout::{parasolid_terminal as terminal, weldment_xt_entry_prefix as prefix};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use std::ops::Range;

pub(super) fn extract(
    payload: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<ExtractedStreams, CodecError> {
    let mut streams = Vec::new();
    let mut unread = Vec::<Range<usize>>::new();
    let mut damaged = None;
    let mut cursor: usize = 0;
    while let Some(start) = cursor
        .checked_add(prefix::LEN)
        .filter(|end| *end <= payload.len())
    {
        let word = cursor
            .checked_add(prefix::LEADING_WORD)
            .and_then(|at| View::u32_le_at(payload, at));
        if word != Some(prefix::LEADING_WORD_VALUE)
            || !payload
                .get(start..)
                .is_some_and(|tail| tail.starts_with(b"PS\0\0"))
        {
            let Some(next) = cursor.checked_add(1) else {
                break;
            };
            cursor = next;
            continue;
        }
        let (end, header) = match entry(payload, cursor, start) {
            Ok(found) => found,
            Err(error) => {
                damaged.get_or_insert(error);
                if let Some(span) = unread.last_mut() {
                    span.end = span.end.min(cursor);
                }
                unread.push(cursor..payload.len());
                let Some(next) = cursor.checked_add(1) else {
                    break;
                };
                cursor = next;
                continue;
            }
        };
        if let Some(span) = unread.last_mut() {
            span.end = span.end.min(cursor);
        }
        let Some(bytes) = payload.get(start..end) else {
            return Err(CodecError::malformed(
                "SLDPRT weldment XT extent exceeds its carrier",
            ));
        };
        streams.push(ExtractedStream {
            carrier: super::StreamCarrier::Unwritable,
            offset: start,
            payload: ctx.retained_copy(bytes, "retain bounded weldment Parasolid stream")?,
            header,
        });
        cursor = end;
    }
    if let Some(error) = damaged.filter(|_| streams.is_empty()) {
        return Err(error);
    }
    Ok(ExtractedStreams {
        unread,
        ..ExtractedStreams::complete(streams)
    })
}

/// The end and header of the stream that the entry at `cursor` declares.
fn entry(payload: &[u8], cursor: usize, start: usize) -> Result<(usize, StreamHeader), CodecError> {
    let length = cursor
        .checked_add(prefix::STREAM_LEN)
        .and_then(|at| View::u32_le_at(payload, at))
        .and_then(|length| usize::try_from(length).ok())
        .filter(|length| *length > 0)
        .ok_or_else(|| CodecError::malformed("SLDPRT weldment XT length is not positive"))?;
    let end = start
        .checked_add(length)
        .filter(|end| *end <= payload.len())
        .ok_or_else(|| CodecError::malformed("SLDPRT weldment XT extent exceeds its carrier"))?;
    let bytes = payload
        .get(start..end)
        .ok_or_else(|| CodecError::malformed("SLDPRT weldment XT extent exceeds its carrier"))?;
    let header = stream_header(bytes)?
        .ok_or_else(|| CodecError::malformed("SLDPRT weldment XT extent has no complete header"))?;
    let terminal_at = length
        .checked_sub(terminal::LEN)
        .filter(|offset| *offset >= header.body_offset)
        .ok_or_else(|| CodecError::malformed("SLDPRT weldment XT extent cuts its header"))?;
    if terminal_at
        .checked_add(terminal::NODE_TYPE)
        .and_then(|at| View::u16_be_at(bytes, at))
        != Some(terminal::NODE_TYPE_VALUE)
        || terminal_at
            .checked_add(terminal::NULL_INDEX_WIRE)
            .and_then(|at| View::u16_be_at(bytes, at))
            != Some(terminal::NULL_INDEX_WIRE_VALUE)
    {
        return Err(CodecError::malformed(
            "SLDPRT weldment XT extent lacks the terminal wire suffix",
        ));
    }
    Ok((end, header))
}
