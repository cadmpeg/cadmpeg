// SPDX-License-Identifier: Apache-2.0
//! The current bodies that the body records of the model object section name.
//!
//! The segment index gives each body image an identity. Each body record of
//! the model section names one such identity and states whether the part
//! exports the body. Every rule here is strict: a record or an index that
//! leaves the known grammar states nothing, and the caller selects the bodies
//! by its other evidence.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;

const INDEX_VERSION: u32 = 2;
const INDEX_HEADER_LEN: usize = 12;
const INDEX_ROW_LEN: usize = 20;
const INDEX_END: &[u8] = &[0xc0, 0xd1, 0xf1, 0xed];
const MODEL_SEGMENT: u32 = 1;
const PARTITION_SEGMENT: u32 = 16;

const RECORD_PREFIX: &[u8] = &[0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04];
const RECORD_CLASS: &[u8] = &[0x01, 0x93, 0x8e];
/// The bytes that can hold a blank byte, three tokens of up to five bytes, and
/// the class.
const RECORD_WINDOW: usize = 1 + 3 * 5 + RECORD_CLASS.len();
/// The value of the token `81 0f`, which marks a body that NX does not export.
const NOT_EXPORTED: u32 = 0x110;

/// Marker word of a wrapper whose body lies in the stream of another segment.
const SHARED_WRAPPER: u32 = 0x4000_0000;
const SHARED_KIND: usize = 24;
const SHARED_OWNER: usize = 29;

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    View::u32_le_at(bytes, offset)
}

fn body_segment(kind: u32) -> bool {
    matches!(kind, 10 | 12 | 13 | 14 | PARTITION_SEGMENT)
}

struct Segment {
    kind: u32,
    offset: usize,
}

/// The rows of the segment index, keyed by segment identity.
fn segments(payload: &[u8]) -> Option<BTreeMap<u32, Segment>> {
    if word(payload, 0)? != INDEX_VERSION {
        return None;
    }
    let count = usize::try_from(word(payload, 4)?).ok()?;
    let end = count
        .checked_mul(INDEX_ROW_LEN)?
        .checked_add(INDEX_HEADER_LEN)?;
    if payload.get(end..end.checked_add(INDEX_END.len())?)? != INDEX_END {
        return None;
    }
    let mut segments = BTreeMap::new();
    for row in payload
        .get(INDEX_HEADER_LEN..end)?
        .chunks_exact(INDEX_ROW_LEN)
    {
        let offset = usize::try_from(View::u64_le_at(row, 8)?).ok()?;
        let segment = Segment {
            kind: word(row, 4)?,
            offset,
        };
        if offset >= payload.len() || segments.insert(word(row, 0)?, segment).is_some() {
            return None;
        }
    }
    Some(segments)
}

/// A registry token: one byte below `80`, or a two-byte form that counts from
/// one. Returns the value and the bytes after the token.
fn token(bytes: &[u8]) -> Option<(u32, &[u8])> {
    match *bytes {
        [value @ 0..=0x7f, ref rest @ ..] => Some((u32::from(value), rest)),
        [high @ 0x80..=0x9f, low, ref rest @ ..] => {
            Some(((u32::from(high & 0x1f) << 8 | u32::from(low)) + 1, rest))
        }
        _ => None,
    }
}

struct BodyRecord {
    blank: u8,
    disposition: u32,
    segment: u32,
    kind: u8,
}

/// The body record whose prefix `bytes` follows, or `None` when another
/// record kind shares the prefix.
fn body_record(bytes: &[u8]) -> Option<BodyRecord> {
    let (&blank, rest) = bytes.split_first()?;
    let (_colour, rest) = token(rest)?;
    let (disposition, rest) = token(rest)?;
    let (name, rest) = token(rest)?;
    let kind = *rest.strip_prefix(RECORD_CLASS)?.first()?;
    Some(BodyRecord {
        blank,
        disposition,
        segment: name.checked_sub(1)?,
        kind,
    })
}

/// Whether `bytes`, which `body_record` does not read, hold the class of a body
/// record behind fields of another token form.
fn unread_body_record(bytes: &[u8]) -> bool {
    let window = bytes.get(..RECORD_WINDOW).unwrap_or(bytes);
    memchr::memmem::find(window, RECORD_CLASS).is_some()
}

/// Whether the part exports the body, or `None` for a state outside the known
/// ones.
fn exported(record: &BodyRecord) -> Option<bool> {
    let shown = match record.blank {
        0 => true,
        4 => false,
        _ => return None,
    };
    let kept = match record.disposition {
        0..=0x7f => true,
        NOT_EXPORTED => false,
        _ => return None,
    };
    // Two is a solid and three a sheet. Four has no faces.
    let faces = match record.kind {
        2 | 3 => true,
        4 => false,
        _ => return None,
    };
    Some(shown && kept && faces)
}

/// The identity of each segment that a body record names, and whether the part
/// exports it.
fn named_segments(
    payload: &[u8],
    segments: &BTreeMap<u32, Segment>,
) -> Option<BTreeMap<u32, bool>> {
    let mut models = segments
        .values()
        .filter(|segment| segment.kind == MODEL_SEGMENT);
    let (Some(model), None) = (models.next(), models.next()) else {
        return None;
    };
    let end = segments
        .values()
        .map(|segment| segment.offset)
        .filter(|offset| *offset > model.offset)
        .min()
        .unwrap_or(payload.len());
    let section = payload.get(model.offset..end)?;
    let mut named = BTreeMap::new();
    for start in memchr::memmem::find_iter(section, RECORD_PREFIX) {
        let fields = section.get(start + RECORD_PREFIX.len()..)?;
        let Some(record) = body_record(fields) else {
            if unread_body_record(fields) {
                return None;
            }
            continue;
        };
        if !segments
            .get(&record.segment)
            .is_some_and(|segment| body_segment(segment.kind))
            || named.insert(record.segment, exported(&record)?).is_some()
        {
            return None;
        }
    }
    Some(named)
}

/// The segment that owns the stream of a body segment.
fn stream_owner(payload: &[u8], id: u32, segment: &Segment) -> Option<u32> {
    let wrapper = payload.get(segment.offset..)?;
    if word(wrapper, 0)? != SHARED_WRAPPER {
        return Some(id);
    }
    // Kind one shares a plain stream, kind two a partition.
    matches!(word(wrapper, SHARED_KIND)?, 1 | 2)
        .then(|| word(wrapper, SHARED_OWNER))
        .flatten()
}

/// The ordinals of the streams whose bodies the part exports. `streams` gives
/// the ordinal and the payload-relative offset of each body stream. Returns
/// `None` when the records do not state a complete selection, also when a part
/// exports only some bodies of one stream: the bodies of a shared stream
/// project as the regions of one body.
pub(super) fn exported_streams(
    payload: &[u8],
    streams: &[(usize, usize)],
) -> Option<BTreeSet<usize>> {
    let segments = segments(payload)?;
    let named = named_segments(payload, &segments)?;
    let mut owners = BTreeMap::<u32, bool>::new();
    for (id, segment) in &segments {
        if !body_segment(segment.kind) {
            continue;
        }
        let exported = named.get(id).copied().unwrap_or(false);
        let owner = stream_owner(payload, *id, segment)?;
        if *owners.entry(owner).or_insert(exported) != exported {
            return None;
        }
    }
    let mut selected = BTreeSet::new();
    for (owner, _) in owners.iter().filter(|(_, exported)| **exported) {
        let start = segments.get(owner)?.offset;
        let end = segments
            .values()
            .map(|segment| segment.offset)
            .filter(|offset| *offset > start)
            .min()
            .unwrap_or(payload.len());
        let (stream, _) = streams
            .iter()
            .find(|(_, offset)| (start..end).contains(offset))?;
        selected.insert(*stream);
    }
    (!selected.is_empty()).then_some(selected)
}

#[cfg(test)]
mod tests;
