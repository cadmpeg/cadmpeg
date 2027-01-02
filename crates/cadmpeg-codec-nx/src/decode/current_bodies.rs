// SPDX-License-Identifier: Apache-2.0
//! The current bodies that the body records of the model object section name,
//! and the colors that its body and face records state.
//!
//! The segment index gives each body image an identity. Each body record of
//! the model section names one such identity and states whether the part
//! exports the body. Every rule here is strict: a record or an index that
//! leaves the known grammar states nothing, and the caller selects the bodies
//! by its other evidence.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::topology::Color;

use crate::layout::segment_shared_wrapper as shared;
use crate::om::color::{color_tables, model_section_span, segments, PaletteIndex, Segment};
use crate::om::registry::{registry_token_at, RegistryToken};

const PARTITION_SEGMENT: u32 = 16;

const RECORD_PREFIX: &[u8] = &[0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04];
const RECORD_CLASS: &[u8] = &[0x01, 0x93, 0x8e];
const FACE_RECORD_PREFIX: &[u8] = &[0x47, 0x03, 0x04, 0x01, 0xc0, 0x44, 0x04];
const FACE_RECORD_CLASS: &[u8] = &[0x93, 0x8c];
/// The color field of a face that has the color of its body.
const BODY_COLOR: &[u8] = &[0xc0, 0x7f, 0xff];
/// The bytes that can hold a blank byte, four tokens of up to five bytes, and
/// the class.
const RECORD_WINDOW: usize = 1 + 4 * 5 + RECORD_CLASS.len();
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

/// The registry token that starts `bytes`, and the bytes after it.
fn token(bytes: &[u8]) -> Option<(RegistryToken, &[u8])> {
    let token = registry_token_at(bytes, 0)?;
    Some((token, bytes.get(token.width()..)?))
}

struct BodyRecord {
    blank: u8,
    color: RegistryToken,
    disposition: RegistryToken,
    segment: u32,
    kind: u8,
}

/// The body record whose prefix `bytes` follows, or `None` when another
/// record kind shares the prefix.
fn body_record(bytes: &[u8]) -> Option<BodyRecord> {
    let (&blank, rest) = bytes.split_first()?;
    let (color, rest) = token(rest)?;
    let (disposition, rest) = token(rest)?;
    let (name, rest) = token(rest)?;
    let kind = *rest.strip_prefix(RECORD_CLASS)?.first()?;
    Some(BodyRecord {
        blank,
        color,
        disposition,
        segment: name.value().checked_sub(1)?,
        kind,
    })
}

/// The palette index that a color token states, or `None` for a token without a
/// palette color.
fn color_index(token: RegistryToken) -> Option<PaletteIndex> {
    PaletteIndex::new(u16::try_from(token.value().checked_sub(1)?).ok()?)
}

/// The color field of a face record.
#[derive(Clone, Copy)]
enum FaceColor {
    OfTheBody,
    Own(Option<PaletteIndex>),
}

struct FaceRecord {
    segment: u32,
    node_id: u32,
    color: FaceColor,
}

/// The face record whose prefix `bytes` follows, or `None` when another record
/// kind shares the prefix.
fn face_record(bytes: &[u8]) -> Option<FaceRecord> {
    let (_blank, rest) = bytes.split_first()?;
    let (color, rest) = match rest.strip_prefix(BODY_COLOR) {
        Some(rest) => (FaceColor::OfTheBody, rest),
        None => {
            let (color, rest) = token(rest)?;
            (FaceColor::Own(color_index(color)), rest)
        }
    };
    let (_disposition, rest) = token(rest)?;
    let (body_name, rest) = token(rest)?;
    let (face_name, rest) = token(rest)?;
    rest.starts_with(FACE_RECORD_CLASS).then_some(())?;
    Some(FaceRecord {
        segment: body_name.value().checked_sub(1)?,
        node_id: face_name.value().checked_sub(1)?,
        color,
    })
}

/// Whether `bytes`, which the reader of the record does not read, hold `class`
/// behind fields of another token form.
fn unread_record(bytes: &[u8], class: &[u8]) -> bool {
    let window = bytes.get(..RECORD_WINDOW).unwrap_or(bytes);
    memchr::memmem::find(window, class).is_some()
}

/// What a body record states about its body.
#[derive(Clone, Copy)]
struct BodyState {
    exported: bool,
    /// The reading rests on a value whose meaning is an assumption.
    assumed: bool,
    color: Option<PaletteIndex>,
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
        color: color_index(record.color),
    })
}

/// The bytes of the one model section.
fn model_section<'a>(payload: &'a [u8], segments: &BTreeMap<u32, Segment>) -> Option<&'a [u8]> {
    model_section_span(payload, segments).map(|(_, bytes)| bytes)
}

/// The identity of each segment that a body record of the model section names,
/// and the state of its body.
fn named_segments(
    section: &[u8],
    segments: &BTreeMap<u32, Segment>,
) -> Option<BTreeMap<u32, BodyState>> {
    let mut named = BTreeMap::new();
    for start in memchr::memmem::find_iter(section, RECORD_PREFIX) {
        let fields = section.get(start.checked_add(RECORD_PREFIX.len())?..)?;
        let Some(record) = body_record(fields) else {
            if unread_record(fields, RECORD_CLASS) {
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

/// Whether the part states that it has no body: its segment index has no body
/// segment, and its model section has no body record.
pub(super) fn states_no_body(payload: &[u8]) -> bool {
    let Some(segments) = segments(payload) else {
        return false;
    };
    !segments.values().any(|segment| body_segment(segment.kind))
        && model_section(payload, &segments)
            .and_then(|section| named_segments(section, &segments))
            .is_some_and(|named| named.is_empty())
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

/// The ordinal of the stream that each segment holds.
struct SegmentStreams {
    /// The offsets of the segments, ascending.
    segments: Vec<usize>,
    /// The ordinals of the streams by offset.
    streams: BTreeMap<usize, usize>,
}

impl SegmentStreams {
    fn new(segments: &BTreeMap<u32, Segment>, streams: &[(usize, usize)]) -> Self {
        let mut offsets: Vec<usize> = segments.values().map(|segment| segment.offset).collect();
        offsets.sort_unstable();
        Self {
            segments: offsets,
            streams: streams
                .iter()
                .map(|(ordinal, offset)| (*offset, *ordinal))
                .collect(),
        }
    }

    fn of(&self, segment: &Segment) -> Option<usize> {
        let start = segment.offset;
        let next = self.segments.partition_point(|offset| *offset <= start);
        let (offset, ordinal) = self.streams.range(start..).next()?;
        self.segments
            .get(next)
            .is_none_or(|end| offset < end)
            .then_some(*ordinal)
    }
}

/// The colors that the records of the model section state for the bodies that
/// the part exports, by the ordinal of the body stream.
#[derive(Debug, Default, PartialEq)]
pub(super) struct StatedColors {
    /// The color of the bodies of a stream.
    pub(super) bodies: BTreeMap<usize, Color>,
    /// The color of a face, by its node ID, or `None` where the face has the
    /// color of the bodies of the stream.
    pub(super) faces: BTreeMap<(usize, u32), Option<Color>>,
    /// The number of records whose color is not decoded.
    pub(super) unresolved: usize,
}

/// The number of body and face records in `section`.
fn colored_records(section: &[u8]) -> usize {
    [
        (RECORD_PREFIX, RECORD_CLASS),
        (FACE_RECORD_PREFIX, FACE_RECORD_CLASS),
    ]
    .into_iter()
    .flat_map(|(prefix, class)| {
        memchr::memmem::find_iter(section, prefix).filter(move |start| {
            (*start)
                .checked_add(prefix.len())
                .and_then(|offset| section.get(offset..))
                .is_some_and(|fields| unread_record(fields, class))
        })
    })
    .count()
}

fn add_count(count: &mut usize) {
    if let Some(next) = count.checked_add(1_usize) {
        *count = next;
    }
}

/// The colors of the exported bodies and their faces. `streams` gives the
/// ordinal and the payload-relative offset of each body stream. The bodies of
/// a shared stream project as the regions of one body. When their colors
/// differ, each face without a color of its own gets the color of its body.
pub(super) fn stated_colors(payload: &[u8], streams: &[(usize, usize)]) -> StatedColors {
    let mut colors = StatedColors::default();
    let segments = segments(payload).unwrap_or_default();
    let Some(section) = model_section(payload, &segments) else {
        colors.unresolved = colored_records(payload);
        return colors;
    };
    let palettes = color_tables(section);
    let ([palette], Some(named)) = (palettes.as_slice(), named_segments(section, &segments)) else {
        colors.unresolved = colored_records(section);
        return colors;
    };
    let segment_streams = SegmentStreams::new(&segments, streams);
    let mut exported = BTreeMap::new();
    let mut by_stream = BTreeMap::<usize, Vec<Option<Color>>>::new();
    for (id, state) in named.iter().filter(|(_, state)| state.exported) {
        let Some(stream) = segments
            .get(id)
            .and_then(|segment| stream_owner(payload, *id, segment))
            .and_then(|owner| segment_streams.of(segments.get(&owner)?))
        else {
            add_count(&mut colors.unresolved);
            continue;
        };
        let color = state.color.and_then(|index| palette.color(index));
        if color.is_none() {
            add_count(&mut colors.unresolved);
        }
        exported.insert(*id, (stream, color));
        by_stream.entry(stream).or_default().push(color);
    }
    for (stream, stated) in by_stream {
        if let Some((Some(color), rest)) = stated.split_first() {
            if rest.iter().all(|other| *other == Some(*color)) {
                colors.bodies.insert(stream, *color);
            }
        }
    }
    for start in memchr::memmem::find_iter(section, FACE_RECORD_PREFIX) {
        let Some(fields) = start
            .checked_add(FACE_RECORD_PREFIX.len())
            .and_then(|offset| section.get(offset..))
        else {
            continue;
        };
        let Some(face) = face_record(fields) else {
            if unread_record(fields, FACE_RECORD_CLASS) {
                add_count(&mut colors.unresolved);
            }
            continue;
        };
        let Some((stream, body_color)) = exported.get(&face.segment).copied() else {
            continue;
        };
        let color = match face.color {
            FaceColor::Own(index) => {
                let color = index.and_then(|index| palette.color(index));
                if color.is_none() {
                    add_count(&mut colors.unresolved);
                    continue;
                }
                color
            }
            FaceColor::OfTheBody if colors.bodies.contains_key(&stream) => None,
            FaceColor::OfTheBody if body_color.is_none() => continue,
            FaceColor::OfTheBody => body_color,
        };
        match colors.faces.entry((stream, face.node_id)) {
            Entry::Vacant(entry) => {
                entry.insert(color);
            }
            Entry::Occupied(entry) => {
                if *entry.get() != color {
                    add_count(&mut colors.unresolved);
                }
            }
        }
    }
    colors
}

/// The material that all bodies of one stream have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StreamMaterial {
    /// The place of the material.
    pub(super) material: usize,
    /// The number of the bodies.
    pub(super) bodies: usize,
}

/// The materials of the body streams.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct MaterialStreams {
    pub(super) by_stream: BTreeMap<usize, StreamMaterial>,
    /// The number of links from a material whose body is not found or is not
    /// exported, and of exported bodies that share a stream with one of another
    /// material.
    pub(super) unresolved: usize,
}

/// What a body object of the model section states about its image.
#[derive(Clone, Copy)]
enum BodyObject {
    /// The identity of the segment that the body record names.
    Segment(u32),
    /// The part does not have the body now. Such a body has another state in the
    /// prefix of its record.
    Absent,
    Unread,
}

fn body_object(object: &[u8]) -> BodyObject {
    const STATE: usize = 2;
    let records = memchr::memmem::find_iter(object, RECORD_PREFIX)
        .filter_map(|start| body_record(object.get(start.checked_add(RECORD_PREFIX.len())?..)?));
    if let Some(record) = crate::om::unique_candidate(records) {
        return BodyObject::Segment(record.segment);
    }
    let absent = object.windows(RECORD_PREFIX.len()).any(|head| {
        let same = |(at, (byte, known)): (usize, (&u8, &u8))| at == STATE || byte == known;
        head != RECORD_PREFIX && head.iter().zip(RECORD_PREFIX).enumerate().all(same)
    });
    if absent {
        BodyObject::Absent
    } else {
        BodyObject::Unread
    }
}

/// The materials of the bodies that the part exports. `materials` gives the
/// places of the body objects of each material, `object` the bytes of an
/// object, and `streams` the ordinal and the payload-relative offset of each
/// body stream. The bodies of a shared stream project as the regions of one
/// body, so they have a material only when all of them have the same one.
pub(super) fn material_streams<'a>(
    payload: &[u8],
    streams: &[(usize, usize)],
    materials: &[Vec<usize>],
    object: impl Fn(usize) -> Option<&'a [u8]>,
) -> MaterialStreams {
    let mut found = MaterialStreams::default();
    let segments = segments(payload).unwrap_or_default();
    let named = model_section(payload, &segments)
        .and_then(|section| named_segments(section, &segments))
        .unwrap_or_default();
    let mut objects = BTreeMap::new();
    let mut by_segment = BTreeMap::<u32, Option<usize>>::new();
    for (material, places) in materials.iter().enumerate() {
        for place in places {
            let body = *objects
                .entry(*place)
                .or_insert_with(|| object(*place).map_or(BodyObject::Unread, body_object));
            match body {
                BodyObject::Segment(segment)
                    if named.get(&segment).is_some_and(|state| state.exported) =>
                {
                    cadmpeg_core::collections::insert_consistent(
                        &mut by_segment,
                        segment,
                        material,
                    );
                }
                BodyObject::Absent => {}
                BodyObject::Segment(_) | BodyObject::Unread => add_count(&mut found.unresolved),
            }
        }
    }
    let segment_streams = SegmentStreams::new(&segments, streams);
    let mut by_stream = BTreeMap::<usize, Vec<Option<usize>>>::new();
    for (id, _) in named.iter().filter(|(_, state)| state.exported) {
        let material = by_segment.get(id).copied().flatten();
        let stream = segments
            .get(id)
            .and_then(|segment| stream_owner(payload, *id, segment))
            .and_then(|owner| segment_streams.of(segments.get(&owner)?));
        match stream {
            Some(stream) => by_stream.entry(stream).or_default().push(material),
            None if by_segment.contains_key(id) => add_count(&mut found.unresolved),
            None => {}
        }
        // Two materials name the body.
        if by_segment.get(id) == Some(&None) {
            add_count(&mut found.unresolved);
        }
    }
    for (stream, stated) in by_stream {
        match stated.split_first() {
            Some((Some(material), rest)) if rest.iter().all(|other| *other == Some(*material)) => {
                let material = StreamMaterial {
                    material: *material,
                    bodies: stated.len(),
                };
                found.by_stream.insert(stream, material);
            }
            _ => {
                for _ in stated.iter().flatten() {
                    add_count(&mut found.unresolved);
                }
            }
        }
    }
    found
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
    let named = named_segments(model_section(payload, &segments)?, &segments)?;
    let mut owners = BTreeMap::<u32, bool>::new();
    let mut unnamed_images: usize = 0;
    for (id, segment) in &segments {
        if !body_segment(segment.kind) {
            continue;
        }
        let exported = named.get(id).is_some_and(|state| state.exported);
        if !named.contains_key(id) {
            unnamed_images = unnamed_images.checked_add(1_usize)?;
        }
        let owner = stream_owner(payload, *id, segment)?;
        if *owners.entry(owner).or_insert(exported) != exported {
            return None;
        }
    }
    let segment_streams = SegmentStreams::new(&segments, streams);
    let mut selected = BTreeSet::new();
    for (owner, _) in owners.iter().filter(|(_, exported)| **exported) {
        selected.insert(segment_streams.of(segments.get(owner)?)?);
    }
    (!selected.is_empty()).then(|| RecordSelection {
        streams: selected,
        assumed_records: named.values().filter(|state| state.assumed).count(),
        unnamed_images,
    })
}

#[cfg(test)]
mod tests;
