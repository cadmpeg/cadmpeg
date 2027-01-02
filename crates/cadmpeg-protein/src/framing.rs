// SPDX-License-Identifier: Apache-2.0
//! Paged logical-record framing.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::layout::{continuation_page, instance_stream_header, record_start_page, terminal_page};
use crate::{CONTINUATION_MARKER, PAGE_SIZE, RECORD_MARKER, STREAM_HEADER_LEN, TERMINAL_MARKER};

const MIN_STREAM_LEN: usize = STREAM_HEADER_LEN + PAGE_SIZE;
const FIRST_PAGE_PAYLOAD: usize = PAGE_SIZE - 4;
const CONTINUATION_BODY_LEN: usize = PAGE_SIZE - continuation_page::BODY;

/// One exact logical record recovered from the `InstanceProperties` page
/// framing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordFrame {
    logical_offset: usize,
    bytes: Vec<u8>,
}

impl RecordFrame {
    /// Returns the record offset in the dechunked logical stream.
    pub const fn logical_offset(&self) -> usize {
        self.logical_offset
    }

    /// Returns the complete record bytes, including the opening marker.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Split a paged `InstanceProperties` stream into logical records.
///
/// The stream is a [`STREAM_HEADER_LEN`]-byte header followed by fixed
/// [`PAGE_SIZE`] pages. A page opening with [`TERMINAL_MARKER`] is the last
/// page of its record at any used byte count. Any other page whose bytes 4..8
/// hold [`RECORD_MARKER`] opens a record and [`CONTINUATION_MARKER`] extends
/// it. The last page closes the record and carries the used byte count as a `u16` at
/// offset 4. Every record is returned with the opening marker restored so
/// record offsets match the on-page layout.
pub fn record_frames(bytes: &[u8]) -> Result<Vec<RecordFrame>, CodecError> {
    let Some(pages) = bytes
        .get(STREAM_HEADER_LEN..)
        .filter(|pages| pages.len() >= PAGE_SIZE)
    else {
        return Err(CodecError::Malformed(
            "Protein page stream is shorter than its header and one page".into(),
        ));
    };
    if View::u16_le_at(bytes, instance_stream_header::DECLARED_SIZE).map(usize::from)
        != Some(PAGE_SIZE)
    {
        return Err(CodecError::Malformed(
            "Protein declared page size is invalid".into(),
        ));
    }
    if !pages.len().is_multiple_of(PAGE_SIZE) {
        return Err(CodecError::Malformed(
            "Protein page stream has a partial trailing page".into(),
        ));
    }
    let mut records = Vec::new();
    let mut current: Option<RecordFrame> = None;
    let mut logical_offset = 0usize;
    for page in pages.chunks_exact(PAGE_SIZE) {
        let (payload, terminal) = if page.get(terminal_page::MARKER..terminal_page::USED)
            == Some(TERMINAL_MARKER)
        {
            let used =
                usize::from(View::u16_le_at(page, terminal_page::USED).ok_or_else(|| {
                    CodecError::Malformed("Protein terminal used-byte count is truncated".into())
                })?);
            let payload = page
                .get(terminal_page::BODY..)
                .and_then(|body| body.get(..used))
                .ok_or_else(|| {
                    CodecError::Malformed("Protein terminal payload is truncated".into())
                })?;
            if View::u16_le_at(page, terminal_page::RECORD_START) == Some(1) {
                close_open_record(&mut current, &mut logical_offset, &mut records)?;
            }
            (payload, true)
        } else if page.get(record_start_page::MARKER..record_start_page::BODY)
            == Some(RECORD_MARKER)
        {
            close_open_record(&mut current, &mut logical_offset, &mut records)?;
            let payload = page.get(record_start_page::BODY..).ok_or_else(|| {
                CodecError::Malformed("Protein record-start payload is truncated".into())
            })?;
            (payload, false)
        } else if page.get(continuation_page::MARKER..continuation_page::BODY)
            == Some(CONTINUATION_MARKER)
        {
            if current.is_none() {
                return Err(CodecError::Malformed(
                    "Protein continuation page has no open record".into(),
                ));
            }
            let payload = page.get(continuation_page::BODY..).ok_or_else(|| {
                CodecError::Malformed("Protein continuation payload is truncated".into())
            })?;
            (payload, false)
        } else {
            return Err(CodecError::Malformed(
                "Protein page marker is unknown".into(),
            ));
        };
        if current.is_none() {
            current = Some(RecordFrame {
                logical_offset,
                bytes: RECORD_MARKER.to_vec(),
            });
        }
        let frame = current
            .as_mut()
            .ok_or_else(|| CodecError::Malformed("Protein page has no record owner".into()))?;
        frame.bytes.extend_from_slice(payload);
        if terminal {
            let frame = current.take().ok_or_else(|| {
                CodecError::Malformed("Protein terminal page has no record owner".into())
            })?;
            logical_offset = logical_offset
                .checked_add(frame.bytes.len())
                .ok_or_else(|| {
                    CodecError::Malformed("Protein terminal logical offset overflow".into())
                })?;
            records.push(frame);
        }
    }
    if let Some(record) = current {
        records.push(record);
    }
    Ok(records)
}

fn close_open_record(
    current: &mut Option<RecordFrame>,
    logical_offset: &mut usize,
    records: &mut Vec<RecordFrame>,
) -> Result<(), CodecError> {
    if let Some(record) = current.take() {
        *logical_offset = logical_offset
            .checked_add(record.bytes.len())
            .ok_or_else(|| {
                CodecError::Malformed("Protein record-start logical offset overflow".into())
            })?;
        records.push(record);
    }
    Ok(())
}

/// Frames one complete logical record (including its opening marker) into
/// paged `InstanceProperties` / `DefinitionIteratorProperties` storage.
pub fn page_logical(logical: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut bytes = u32::try_from(PAGE_SIZE)
        .map_err(|_| CodecError::malformed("Protein page size exceeds u32"))?
        .to_le_bytes()
        .to_vec();
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let first = logical.len().min(FIRST_PAGE_PAYLOAD);
    let (head, mut rest) = logical.split_at(first);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(head);
    if let Some(pad) = MIN_STREAM_LEN.checked_sub(bytes.len()) {
        bytes
            .try_reserve_exact(pad)
            .map_err(|_| CodecError::Malformed("Protein page stream allocation failed".into()))?;
        for _ in 0..pad {
            bytes.push(0);
        }
    }
    while rest.len() > CONTINUATION_BODY_LEN {
        let (body, tail) = rest.split_at(CONTINUATION_BODY_LEN);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(CONTINUATION_MARKER);
        bytes.extend_from_slice(body);
        rest = tail;
    }
    if !rest.is_empty() {
        bytes.extend_from_slice(TERMINAL_MARKER);
        let length = u16::try_from(rest.len())
            .map_err(|_| CodecError::Malformed("Protein tail page exceeds u16::MAX".into()))?;
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(rest);
        let payload_len = bytes.len().checked_sub(STREAM_HEADER_LEN).ok_or_else(|| {
            CodecError::Malformed("Protein page stream is shorter than its header".into())
        })?;
        let padded_len = payload_len
            .checked_next_multiple_of(PAGE_SIZE)
            .ok_or_else(|| {
                CodecError::Malformed("Protein page stream length overflows usize".into())
            })?;
        let end = STREAM_HEADER_LEN.checked_add(padded_len).ok_or_else(|| {
            CodecError::Malformed("Protein page stream length overflows usize".into())
        })?;
        if let Some(pad) = end.checked_sub(bytes.len()) {
            bytes.try_reserve_exact(pad).map_err(|_| {
                CodecError::Malformed("Protein page stream tail allocation failed".into())
            })?;
            for _ in 0..pad {
                bytes.push(0);
            }
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    fn paged(pages: &[(i32, u16, u16, u8)]) -> Vec<u8> {
        let mut bytes = vec![0_u8; crate::STREAM_HEADER_LEN];
        let offset = crate::layout::instance_stream_header::DECLARED_SIZE;
        bytes[offset..offset + 4].copy_from_slice(
            &u32::try_from(crate::PAGE_SIZE)
                .expect("page size")
                .to_le_bytes(),
        );
        for (next, used, start, fill) in pages {
            let mut page = vec![0_u8; crate::PAGE_SIZE];
            page[..4].copy_from_slice(&next.to_le_bytes());
            page[4..6].copy_from_slice(&used.to_le_bytes());
            page[6..8].copy_from_slice(&start.to_le_bytes());
            let body = crate::layout::terminal_page::BODY;
            page[body..body + usize::from(*used)].fill(*fill);
            bytes.extend_from_slice(&page);
        }
        bytes
    }

    #[test]
    fn a_full_last_page_closes_its_record() {
        let record = |fills: &[(u8, usize)]| {
            let mut bytes = crate::RECORD_MARKER.to_vec();
            for (fill, count) in fills {
                bytes.extend(std::iter::repeat_n(*fill, *count));
            }
            bytes
        };

        let frames = super::record_frames(&paged(&[
            (1, 128, 1, b'a'),
            (-1, 128, 0, b'b'),
            (-1, 5, 1, b'c'),
        ]))
        .expect("valid pages");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].bytes(), record(&[(b'a', 128), (b'b', 128)]));
        assert_eq!(frames[1].bytes(), record(&[(b'c', 5)]));
        assert_eq!(frames[1].logical_offset(), frames[0].bytes().len());

        let frames = super::record_frames(&paged(&[(-1, 128, 1, b'a'), (-1, 7, 1, b'b')]))
            .expect("valid pages");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].bytes(), record(&[(b'a', 128)]));
        assert_eq!(frames[1].bytes(), record(&[(b'b', 7)]));

        let frames = super::record_frames(&paged(&[(1, 128, 1, b'a'), (-1, 128, 1, b'b')]))
            .expect("valid pages");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].bytes(), record(&[(b'a', 128)]));
        assert_eq!(frames[1].bytes(), record(&[(b'b', 128)]));

        let mut oversized = paged(&[(-1, 128, 1, b'a')]);
        let used_at = crate::STREAM_HEADER_LEN + crate::layout::terminal_page::USED;
        oversized[used_at..used_at + 2].copy_from_slice(&129_u16.to_le_bytes());
        assert!(super::record_frames(&oversized).is_err());

        assert!(super::record_frames(&paged(&[
            (1, 128, 1, b'a'),
            (-1, 128, 0, b'b'),
            (3, 128, 0, b'c'),
        ]))
        .is_err());
    }

    #[test]
    fn valid_terminal_page_frames_an_empty_record() {
        let mut bytes = vec![0_u8; crate::STREAM_HEADER_LEN + crate::PAGE_SIZE];
        let offset = crate::layout::instance_stream_header::DECLARED_SIZE;
        bytes[offset..offset + 4].copy_from_slice(
            &u32::try_from(crate::PAGE_SIZE)
                .expect("page size")
                .to_le_bytes(),
        );
        bytes[crate::STREAM_HEADER_LEN..crate::STREAM_HEADER_LEN + crate::TERMINAL_MARKER.len()]
            .copy_from_slice(crate::TERMINAL_MARKER);
        let frames = super::record_frames(&bytes).expect("valid terminal page");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].bytes(), crate::RECORD_MARKER);
    }
}
