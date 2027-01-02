// SPDX-License-Identifier: Apache-2.0
//! The `PLMBriefcase` member of an export with authoring data: a `V5_CFV4`
//! container whose directory names the stored documents.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::CodecError;

use crate::xml_util::increment_u64;

const MAGIC: &[u8] = b"V5_CFV4\0";
const DIRECTORY_MAGIC: &[u8] = b"CATIA_V5 CB0001\0";
/// The record size that the directory states for every entry.
const RECORD_SIZE: u32 = 0x6a;
/// Offsets in a directory record, from the end of its name.
const RECORD_TYPE: usize = 8;
const RECORD_LENGTH: usize = 14;
const RECORD_EXTENT_COUNT: usize = 82;
const RECORD_EXTENT_OFFSET: usize = 86;
const RECORD_EXTENT_LENGTH: usize = 90;
const STREAM_RECORD: u16 = 2;
const CHUNK_MARKER: u8 = b'Z';
// resource-cap: MAX_NAME_BYTES = 1
const MAX_NAME_BYTES: usize = 512;

/// One stored document of a briefcase.
#[derive(Debug, Clone)]
pub(super) struct Stream<'a> {
    pub(super) name: String,
    stored: View<'a>,
}

/// A stream that the directory names but whose bytes it does not place.
#[derive(Debug, Default)]
pub(super) struct Directory<'a> {
    pub(super) streams: Vec<Stream<'a>>,
    pub(super) unplaced: u64,
}

/// Reads the stream directory, or `None` when `member` is not a briefcase.
pub(super) fn read_directory<'a>(
    ctx: &DecodeContext<'a>,
    member: View<'a>,
) -> Result<Option<Directory<'a>>, CodecError> {
    let bytes = member.window();
    if !bytes.starts_with(MAGIC) {
        return Ok(None);
    }
    let Some((dir_start, dir_end)) = View::u32_be_at(bytes, 8)
        .zip(View::u32_be_at(bytes, 12))
        .and_then(|(offset, length)| {
            let start = usize::try_from(offset).ok()?;
            if start < 16 {
                return None;
            }
            let end = start.checked_add(usize::try_from(length).ok()?)?;
            (end <= bytes.len()).then_some((start, end))
        })
    else {
        return Ok(None);
    };
    let Some(directory) = bytes
        .get(dir_start..dir_end)
        .filter(|directory| directory.starts_with(DIRECTORY_MAGIC))
    else {
        return Ok(None);
    };
    let work = WorkBudget::new(directory.len().max(1));
    let mut out = Directory::default();
    let mut at = DIRECTORY_MAGIC.len();
    while at < directory.len() {
        if !work.charge() {
            increment_u64(&mut out.unplaced);
            break;
        }
        let Some((name, end)) = record_name(directory, at) else {
            let Some(next) = at.checked_add(1) else {
                break;
            };
            at = next;
            continue;
        };
        at = end
            .checked_add(4)
            .and_then(|pos| pos.checked_add(usize::try_from(RECORD_SIZE).ok()?))
            .unwrap_or(directory.len());
        let word = |offset: usize| {
            end.checked_add(offset)
                .and_then(|position| View::u32_be_at(directory, position))
        };
        let kind = end
            .checked_add(RECORD_TYPE)
            .and_then(|position| View::u16_be_at(directory, position));
        if kind != Some(STREAM_RECORD) {
            continue;
        }
        let stored = word(RECORD_EXTENT_COUNT)
            .filter(|count| *count == 1)
            .and(word(RECORD_LENGTH))
            .zip(word(RECORD_EXTENT_LENGTH))
            .filter(|(logical, stored)| logical == stored)
            .and_then(|(_, length)| {
                let start = usize::try_from(word(RECORD_EXTENT_OFFSET)?).ok()?;
                let len = usize::try_from(length).ok()?;
                let end_off = start.checked_add(len)?;
                let overlaps_dir = (start < dir_end && end_off > dir_start)
                    || (len == 0 && start >= dir_start && start < dir_end);
                if start < 16 || end_off > bytes.len() || overlaps_dir {
                    return None;
                }
                member.child_len(member.start().checked_add(start)?, len)
            });
        match stored {
            Some(stored) => {
                ctx.charge_entities(1, "3DXML briefcase stream")?;
                out.streams.push(Stream { name, stored });
            }
            None => increment_u64(&mut out.unplaced),
        }
    }
    Ok(Some(out))
}

/// The name of the record that starts at `at`, and the offset after it: a
/// big-endian byte length, that many bytes of UTF-16BE text that end in a NUL,
/// and the record size.
fn record_name(directory: &[u8], at: usize) -> Option<(String, usize)> {
    let length = usize::from(View::u16_be_at(directory, at)?);
    if !(4..=MAX_NAME_BYTES).contains(&length) || length % 2 != 0 {
        return None;
    }
    let start = at.checked_add(2)?;
    let end = start.checked_add(length)?;
    let (text, terminator) = directory
        .get(start..end)?
        .split_at_checked(length.checked_sub(2)?)?;
    let printable = text
        .chunks_exact(2)
        .all(|unit| matches!(unit, &[0, 0x20..=0x7e]));
    if terminator != [0, 0] || !printable || View::u32_be_at(directory, end)? != RECORD_SIZE {
        return None;
    }
    let name = text
        .chunks_exact(2)
        .filter_map(|unit| unit.get(1).copied().map(char::from))
        .collect();
    Some((name, end))
}

impl<'a> Stream<'a> {
    /// The document the stream holds. A compressed stream is a run of chunks,
    /// each a `Z`, the big-endian expanded length, a `Z` and one zlib member.
    /// Other streams hold the document as it is.
    pub(super) fn document(&self, ctx: &DecodeContext<'a>) -> Result<View<'a>, CodecError> {
        let stored = self.stored.window();
        if stored.first() != Some(&CHUNK_MARKER) || stored.get(5) != Some(&CHUNK_MARKER) {
            return Ok(self.stored);
        }
        let mut chunks = Vec::new();
        let mut at = 0_usize;
        while at < stored.len() {
            let malformed = || {
                CodecError::malformed(format_args!(
                    "briefcase stream `{}` has a broken chunk",
                    self.name
                ))
            };
            if stored.get(at) != Some(&CHUNK_MARKER) {
                return Err(malformed());
            }
            let length = at
                .checked_add(1)
                .and_then(|position| View::u32_be_at(stored, position))
                .ok_or_else(malformed)?;
            if stored.get(at.checked_add(5).ok_or_else(malformed)?) != Some(&CHUNK_MARKER) {
                return Err(malformed());
            }
            let payload = at.checked_add(6).ok_or_else(malformed)?;
            let source = self
                .stored
                .start()
                .checked_add(payload)
                .and_then(|start| self.stored.child(start, self.stored.end()))
                .ok_or_else(malformed)?;
            let (chunk, consumed) = inflate_zlib_member(ctx, source, ExpandSpec::Unknown)?;
            if u64_from_index(chunk.window().len()) != u64::from(length) {
                return Err(malformed());
            }
            chunks.push(chunk);
            at = payload.checked_add(consumed).ok_or_else(malformed)?;
        }
        if let [chunk] = chunks.as_slice() {
            return Ok(*chunk);
        }
        ctx.concat_views(&chunks)
    }
}
