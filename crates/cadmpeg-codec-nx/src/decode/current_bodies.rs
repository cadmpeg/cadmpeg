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

use crate::layout::segment_shared_wrapper as shared;
use crate::layout::segment_table_end as table_end;
use crate::layout::segment_table_header as table_header;
use crate::layout::segment_table_row as table_row;
use crate::om::registry::{registry_token_at, RegistryToken};

const MODEL_SEGMENT: u32 = 1;
const PARTITION_SEGMENT: u32 = 16;

const RECORD_PREFIX: &[u8] = &[0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04];
const RECORD_CLASS: &[u8] = &[0x01, 0x93, 0x8e];
/// The bytes that can hold a blank byte, three tokens of up to five bytes, and
/// the class.
const RECORD_WINDOW: usize = 1 + 3 * 5 + RECORD_CLASS.len();
/// The direct token that marks a body that the part exports.
const EXPORTED: u32 = 2;
/// The value of the compact token `81 0f`, which marks a body that the part
/// does not export.
const NOT_EXPORTED: u32 = 0x110;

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
    if word(payload, table_header::VERSION)? != table_header::VERSION_VALUE {
        return None;
    }
    let count = usize::try_from(word(payload, table_header::ROW_COUNT)?).ok()?;
    let end = count
        .checked_mul(table_row::LEN)?
        .checked_add(table_header::LEN)?;
    if !payload.get(end..)?.starts_with(&table_end::MAGIC_VALUE) {
        return None;
    }
    let mut segments = BTreeMap::new();
    for row in payload
        .get(table_header::LEN..end)?
        .chunks_exact(table_row::LEN)
    {
        let offset = usize::try_from(View::u64_le_at(row, table_row::OFFSET)?).ok()?;
        let segment = Segment {
            kind: word(row, table_row::SEGMENT_TYPE)?,
            offset,
        };
        if offset >= payload.len()
            || segments
                .insert(word(row, table_row::SEGMENT_ID)?, segment)
                .is_some()
        {
            return None;
        }
    }
    Some(segments)
}

/// The registry token that starts `bytes`, and the bytes after it.
fn token(bytes: &[u8]) -> Option<(RegistryToken, &[u8])> {
    let token = registry_token_at(bytes, 0)?;
    Some((token, bytes.get(token.width()..)?))
}

struct BodyRecord {
    blank: u8,
    disposition: RegistryToken,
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
        segment: name.value().checked_sub(1)?,
        kind,
    })
}

/// Whether `bytes`, which `body_record` does not read, hold the class of a body
/// record behind fields of another token form.
fn unread_body_record(bytes: &[u8]) -> bool {
    let window = bytes.get(..RECORD_WINDOW).unwrap_or(bytes);
    memchr::memmem::find(window, RECORD_CLASS).is_some()
}

/// What a body record states about its body.
#[derive(Clone, Copy)]
struct BodyState {
    exported: bool,
    /// The reading rests on a value whose meaning is an assumption.
    assumed: bool,
}

/// The state that a record gives its body, or `None` for a value without a
/// reading.
fn body_state(record: &BodyRecord) -> Option<BodyState> {
    let (shown, shown_assumed) = match record.blank {
        0 => (true, false),
        4 => (false, true),
        _ => return None,
    };
    // The token form is significant: a wider token of an equal value has no
    // reading.
    let (kept, kept_assumed) = match (record.disposition.width(), record.disposition.value()) {
        (1, value) => (true, value != EXPORTED),
        (2, NOT_EXPORTED) => (false, false),
        _ => return None,
    };
    // Two is a solid and three a sheet. Four has no faces.
    let (faces, faces_assumed) = match record.kind {
        2 | 3 => (true, false),
        4 => (false, true),
        _ => return None,
    };
    Some(BodyState {
        exported: shown && kept && faces,
        assumed: shown_assumed || kept_assumed || faces_assumed,
    })
}

/// The identity of each segment that a body record names, and the state of its
/// body.
fn named_segments(
    payload: &[u8],
    segments: &BTreeMap<u32, Segment>,
) -> Option<BTreeMap<u32, BodyState>> {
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
            || named.insert(record.segment, body_state(&record)?).is_some()
        {
            return None;
        }
    }
    Some(named)
}

/// The segment that owns the stream of a body segment.
fn stream_owner(payload: &[u8], id: u32, segment: &Segment) -> Option<u32> {
    let wrapper = payload.get(segment.offset..)?;
    if word(wrapper, shared::MARKER)? != shared::MARKER_VALUE {
        return Some(id);
    }
    // Kind one shares a plain stream, kind two a partition.
    matches!(word(wrapper, shared::SHARE_KIND)?, 1 | 2)
        .then(|| word(wrapper, shared::OWNER_SEGMENT_ID))
        .flatten()
}

/// The bodies that the records of the model section select.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct RecordSelection {
    /// The ordinals of the streams whose bodies the part exports.
    pub(super) streams: BTreeSet<usize>,
    /// The number of records with a value whose reading is an assumption.
    pub(super) assumed_records: usize,
    /// The number of body images that no record names. They are taken as
    /// historical or tool bodies.
    pub(super) unnamed_images: usize,
}

/// The selection of the bodies that the part exports. `streams` gives
/// the ordinal and the payload-relative offset of each body stream. Returns
/// `None` when the records do not state a complete selection, also when a part
/// exports only some bodies of one stream: the bodies of a shared stream
/// project as the regions of one body.
pub(super) fn exported_streams(
    payload: &[u8],
    streams: &[(usize, usize)],
) -> Option<RecordSelection> {
    let segments = segments(payload)?;
    let named = named_segments(payload, &segments)?;
    let mut owners = BTreeMap::<u32, bool>::new();
    let mut unnamed_images = 0;
    for (id, segment) in &segments {
        if !body_segment(segment.kind) {
            continue;
        }
        let exported = named.get(id).is_some_and(|state| state.exported);
        unnamed_images += usize::from(!named.contains_key(id));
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
    (!selected.is_empty()).then(|| RecordSelection {
        streams: selected,
        assumed_records: named.values().filter(|state| state.assumed).count(),
        unnamed_images,
    })
}

#[cfg(test)]
mod tests;
