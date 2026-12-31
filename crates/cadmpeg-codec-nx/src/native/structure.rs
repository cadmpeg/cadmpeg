// SPDX-License-Identifier: Apache-2.0
//! Typed records from the bounded fast-load assembly structure stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde::{Deserialize, Serialize};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::unknown::part::Cause;

use crate::container::Container;
use crate::layout::fastload_structure_envelope as envelope;
use crate::native::om::object_uuid::ObjectUuidValue;
use crate::om::compact::CompactIndexAtom;

pub(crate) mod occurrences;
mod uuid_group_members;
use occurrences::FastLoadOccurrences;
use uuid_group_members::UuidGroupMembers;

const ENTRY_NAME: &str = "/Root/FastLoad/Structure";
const ROSTER_ANCHOR: &[u8] = &[1, 2, 0x42, 0, 1, 2, 4];
const MODEL_FRAME: &[u8] = &[4, 7, b'M', b'O', b'D', b'E', b'L', 0];
const DUPLICATE_STRUCTURE_ENTRY: &str =
    "More than one /Root/FastLoad/Structure entry is present, so no component roster was read.";
const MISSING_STRUCTURE_PAYLOAD: &str =
    "The /Root/FastLoad/Structure entry has no payload, so no component roster was read.";
const STRUCTURE_ENVELOPE: &str = "The /Root/FastLoad/Structure envelope is not the twelve-byte frame, so no component roster was read.";
const INCOMPLETE_COMPONENT_ROSTER: &str = "The /Root/FastLoad/Structure entry has no single complete component roster, so no component roster was read.";
const UNDECODED_COMPONENT_ROSTER: &str = "The /Root/FastLoad/Structure entry uses a form this decoder does not model, so no component roster was read.";

type RosterRead = (
    Vec<FastLoadComponentPrototype>,
    Vec<FastLoadComponentUuid>,
    FastLoadOccurrences,
    Option<(Cause, &'static str)>,
);

fn unread_roster(cause: Cause, why: &'static str) -> RosterRead {
    (
        Vec::new(),
        Vec::new(),
        FastLoadOccurrences::default(),
        Some((cause, why)),
    )
}

/// One reusable component prototype named by the fast-load structure roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FastLoadComponentPrototype {
    /// Globally unique prototype identity.
    pub(super) id: String,
    /// Zero-based position in the serialized prototype table.
    ordinal: u32,
    /// Serialized component name.
    pub(super) name: String,
    /// Directory entry containing the roster.
    source_entry: String,
    /// Absolute file offset of the name tag.
    pub(super) source_offset: u64,
}

/// One UUID identity in the fast-load component roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FastLoadComponentUuid {
    /// Globally unique native UUID-record identity.
    pub(super) id: String,
    /// Zero-based position in the serialized UUID table.
    ordinal: u32,
    /// Canonical lowercase UUID text or persistent NX identifier.
    pub(super) uuid: RosterIdentity,
    /// Directory entry containing the UUID table.
    source_entry: String,
    /// Absolute file offset of the UUID tag.
    pub(super) source_offset: u64,
}

/// Text of one roster identity-table entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(super) enum RosterIdentity {
    /// Canonical lowercase UUID.
    Uuid(crate::canonical_uuid::CanonicalUuid<String>),
    /// Persistent NX identifier: printable ASCII text with a `.` separator.
    Persistent(String),
}

impl RosterIdentity {
    pub(super) fn as_str(&self) -> &str {
        match self {
            Self::Uuid(uuid) => uuid.as_str(),
            Self::Persistent(text) => text,
        }
    }

    fn canonical_uuid(&self) -> Option<&crate::canonical_uuid::CanonicalUuid<String>> {
        match self {
            Self::Uuid(uuid) => Some(uuid),
            Self::Persistent(_) => None,
        }
    }
}

impl TryFrom<String> for RosterIdentity {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if crate::canonical_uuid::CanonicalUuid::new(value.as_str()).is_ok() {
            return crate::canonical_uuid::CanonicalUuid::new(value).map(Self::Uuid);
        }
        if value.contains('.') && value.bytes().all(|byte| (0x20..0x7f).contains(&byte)) {
            return Ok(Self::Persistent(value));
        }
        Err("uuid: must be canonical lowercase UUID text or a persistent NX identifier")
    }
}

impl From<RosterIdentity> for String {
    fn from(value: RosterIdentity) -> Self {
        match value {
            RosterIdentity::Uuid(uuid) => uuid.as_str().to_owned(),
            RosterIdentity::Persistent(text) => text,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, start = 0, error = "occurrence_lane_form: expected 0 or 1")]
enum OccurrenceLaneForm {
    Base,
    Extended,
}

/// Lane-state bytes after the occurrence lane form: one or more `00` or `01`
/// bytes. The base state is the single byte `00`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "NativeBytes", into = "NativeBytes")]
struct OccurrenceLaneFlags(Vec<u8>);

impl OccurrenceLaneFlags {
    fn is_base(&self) -> bool {
        self.0 == [0]
    }

    #[cfg(test)]
    fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Default for OccurrenceLaneFlags {
    fn default() -> Self {
        Self(vec![0])
    }
}

impl TryFrom<NativeBytes> for OccurrenceLaneFlags {
    type Error = &'static str;

    fn try_from(value: NativeBytes) -> Result<Self, Self::Error> {
        Self::try_from(value.into_inner())
    }
}

impl TryFrom<Vec<u8>> for OccurrenceLaneFlags {
    type Error = &'static str;

    fn try_from(value: Vec<u8>) -> Result<Self, Self::Error> {
        if value.is_empty() || value.iter().any(|flag| *flag > 1) {
            return Err("occurrence_lane_flags: expected one or more 0 or 1 bytes");
        }
        Ok(Self(value))
    }
}

impl From<OccurrenceLaneFlags> for NativeBytes {
    fn from(value: OccurrenceLaneFlags) -> Self {
        NativeBytes::from(value.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, error = "marker: expected 49, 57, or 58")]
enum OccurrenceMarker {
    #[wire(code = 49)]
    One,
    #[wire(code = 57)]
    Nine,
    #[wire(code = 58)]
    Colon,
}

/// One-based slot in a count-minus-one roster table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
struct RosterIndex {
    wire: u8,
    ordinal: usize,
}

impl TryFrom<u8> for RosterIndex {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        if !(1..=254).contains(&value) {
            return Err("prototype_index/uuid_index: expected 1 through 254");
        }
        let ordinal = usize::from(value)
            .checked_sub(1)
            .ok_or("prototype_index/uuid_index: expected 1 through 254")?;
        Ok(Self {
            wire: value,
            ordinal,
        })
    }
}

impl From<RosterIndex> for u8 {
    fn from(value: RosterIndex) -> Self {
        value.wire
    }
}

impl RosterIndex {
    fn ordinal(self) -> usize {
        self.ordinal
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FastLoadComponentOccurrence {
    pub(super) id: String,
    ordinal: u32,
    marker: OccurrenceMarker,
    marker_source_offset: u64,
    prototype_index: RosterIndex,
    pub(super) component_uuid: String,
    /// Absolute file offset of the UUID-table index.
    uuid_source_offset: u64,
    source_entry: String,
    pub(super) source_offset: u64,
}

impl FastLoadComponentOccurrence {
    fn prototype(&self) -> String {
        format!("nx:fast-load:prototype#{}", self.prototype_index.ordinal())
    }

    pub(super) fn prototype_index(&self) -> usize {
        self.prototype_index.ordinal()
    }
}

#[derive(Serialize, Deserialize)]
pub(in crate::native) struct FastLoadComponentOccurrenceWire {
    id: String,
    ordinal: u32,
    occurrence_lane_form: OccurrenceLaneForm,
    #[serde(default, skip_serializing_if = "OccurrenceLaneFlags::is_base")]
    occurrence_lane_flags: OccurrenceLaneFlags,
    marker: OccurrenceMarker,
    marker_source_offset: u64,
    prototype: String,
    prototype_index: RosterIndex,
    component_uuid: String,
    uuid_source_offset: u64,
    source_entry: String,
    source_offset: u64,
}
impl TryFrom<FastLoadComponentOccurrenceWire> for FastLoadComponentOccurrence {
    type Error = &'static str;
    fn try_from(wire: FastLoadComponentOccurrenceWire) -> Result<Self, Self::Error> {
        let occurrence = Self {
            id: wire.id,
            ordinal: wire.ordinal,
            marker: wire.marker,
            marker_source_offset: wire.marker_source_offset,
            prototype_index: wire.prototype_index,
            component_uuid: wire.component_uuid,
            uuid_source_offset: wire.uuid_source_offset,
            source_entry: wire.source_entry,
            source_offset: wire.source_offset,
        };
        if wire.prototype != occurrence.prototype() {
            return Err("FastLoadComponentOccurrence.prototype disagrees with prototype_index");
        }
        Ok(occurrence)
    }
}
impl
    From<(
        &FastLoadComponentOccurrence,
        OccurrenceLaneForm,
        &OccurrenceLaneFlags,
    )> for FastLoadComponentOccurrenceWire
{
    fn from(
        (value, occurrence_lane_form, occurrence_lane_flags): (
            &FastLoadComponentOccurrence,
            OccurrenceLaneForm,
            &OccurrenceLaneFlags,
        ),
    ) -> Self {
        Self {
            id: value.id.clone(),
            ordinal: value.ordinal,
            occurrence_lane_form,
            occurrence_lane_flags: occurrence_lane_flags.clone(),
            marker: value.marker,
            marker_source_offset: value.marker_source_offset,
            prototype: value.prototype(),
            prototype_index: value.prototype_index,
            component_uuid: value.component_uuid.clone(),
            uuid_source_offset: value.uuid_source_offset,
            source_entry: value.source_entry.clone(),
            source_offset: value.source_offset,
        }
    }
}

/// Equal-cardinality component uses and OM UUID values sharing one UUID.
///
/// The two ordered lists intentionally do not assert an instance-level pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FastLoadComponentObjectGroup {
    /// Globally unique group identity.
    pub(super) id: String,
    /// Referenced [`FastLoadComponentUuid::id`].
    component_uuid: String,
    /// Canonical lowercase UUID shared by every member.
    uuid: crate::canonical_uuid::CanonicalUuid<String>,
    /// Independent ordered occurrence and OM UUID-value lists of equal cardinality.
    #[serde(flatten)]
    members: UuidGroupMembers,
    /// Directory entry containing the component roster.
    source_entry: String,
    /// Absolute file offset of the roster UUID tag.
    pub(super) source_offset: u64,
}

/// Join fast-load occurrences and OM UUID frames only at the UUID group level.
pub(super) fn fast_load_component_object_groups(
    uuids: &[FastLoadComponentUuid],
    occurrences: &[FastLoadComponentOccurrence],
    object_uuid_values: &[ObjectUuidValue],
) -> Result<Vec<FastLoadComponentObjectGroup>, cadmpeg_core::CodecError> {
    let mut uses_by_component: std::collections::HashMap<&str, Vec<&str>> =
        std::collections::HashMap::new();
    for occurrence in occurrences {
        uses_by_component
            .entry(occurrence.component_uuid.as_str())
            .or_default()
            .push(occurrence.id.as_str());
    }
    let mut values_by_uuid: std::collections::HashMap<&str, Vec<&str>> =
        std::collections::HashMap::new();
    for value in object_uuid_values {
        values_by_uuid
            .entry(value.uuid.as_str())
            .or_default()
            .push(value.id.as_str());
    }
    let mut groups = Vec::new();
    for uuid in uuids {
        let Some(canonical) = uuid.uuid.canonical_uuid() else {
            continue;
        };
        let uses = uses_by_component
            .get(uuid.id.as_str())
            .map(|ids| ids.iter().copied().map(str::to_owned).collect())
            .unwrap_or_default();
        let values = values_by_uuid
            .get(canonical.as_str())
            .map(|ids| ids.iter().copied().map(str::to_owned).collect())
            .unwrap_or_default();
        let Ok(members) = UuidGroupMembers::from_admitted_lists(uses, values) else {
            continue;
        };
        let uuid_text = canonical.as_str().to_owned();
        groups.push(FastLoadComponentObjectGroup {
            id: format!("nx:fast-load:object-group#{}", uuid.ordinal),
            component_uuid: uuid.id.clone(),
            uuid: crate::canonical_uuid::CanonicalUuid::new(uuid_text)
                .map_err(cadmpeg_core::CodecError::malformed)?,
            members,
            source_entry: uuid.source_entry.clone(),
            source_offset: uuid.source_offset,
        });
    }
    Ok(groups)
}

fn roster_offset(entry_offset: u64, local_offset: usize) -> Result<u64, CodecError> {
    crate::om::checked_relocate(entry_offset, envelope::LEN)
        .and_then(|offset| crate::om::checked_relocate(offset, local_offset))
        .ok_or_else(|| CodecError::malformed("NX fast-load roster source offset overflows"))
}

struct Candidate {
    start: usize,
    end: usize,
    prototype_count: usize,
    prototypes_offset: usize,
    occurrence_lane_form: OccurrenceLaneForm,
    occurrence_lane_flags: Vec<u8>,
    occurrence_markers_offset: usize,
    occurrences_offset: usize,
    occurrence_count: usize,
    uuid_count: usize,
    uuids_offset: usize,
    uuid_indices_offset: usize,
}

fn select_roster_candidate(candidates: impl IntoIterator<Item = Candidate>) -> Option<Candidate> {
    let mut selected: Option<Candidate> = None;
    let mut furthest_end = 0usize;
    for candidate in candidates {
        furthest_end = furthest_end.max(candidate.end);
        if selected.as_ref().is_none_or(|best| {
            candidate.start < best.start
                || (candidate.start == best.start && candidate.end > best.end)
        }) {
            selected = Some(candidate);
        }
    }
    selected.filter(|candidate| candidate.end == furthest_end)
}

pub(super) fn fast_load_component_roster(
    container: &Container<'_>,
) -> Result<RosterRead, cadmpeg_core::CodecError> {
    let mut entries = container
        .entries
        .iter()
        .filter(|entry| entry.name == ENTRY_NAME && entry.file_span().is_some());
    let Some(entry) = entries.next() else {
        return Ok((Vec::new(), Vec::new(), FastLoadOccurrences::default(), None));
    };
    if entries.next().is_some() {
        return Ok(unread_roster(Cause::Unreadable, DUPLICATE_STRUCTURE_ENTRY));
    }
    let Some((entry_offset, bytes)) = entry.payload_in(&container.data) else {
        return Ok(unread_roster(Cause::Unreadable, MISSING_STRUCTURE_PAYLOAD));
    };
    let Some(payload) = framed_payload(bytes) else {
        return Ok(unread_roster(Cause::Unreadable, STRUCTURE_ENVELOPE));
    };

    let mut anchored = crate::om::scan::prefix_matches(payload, ROSTER_ANCHOR)
        .filter_map(|offset| offset.checked_add(4))
        .chain(
            crate::om::scan::prefix_matches(payload, MODEL_FRAME)
                .filter_map(|offset| offset.checked_sub(2)),
        )
        .filter_map(|start| parse_candidate(payload, start))
        .peekable();
    let selected = if anchored.peek().is_some() {
        select_roster_candidate(anchored)
    } else {
        select_roster_candidate(
            lane_anchors(payload)
                .filter_map(|lane| metadata_start(payload, lane))
                .filter_map(|start| parse_candidate(payload, start)),
        )
    };
    let Some(candidate) = selected else {
        if has_empty_component_roster(payload) {
            return Ok((Vec::new(), Vec::new(), FastLoadOccurrences::default(), None));
        }
        if has_recognized_roster_anchor(payload) {
            return Ok(unread_roster(
                Cause::Unreadable,
                INCOMPLETE_COMPONENT_ROSTER,
            ));
        }
        return Ok(unread_roster(Cause::Undecoded, UNDECODED_COMPONENT_ROSTER));
    };

    let mut prototypes = Vec::new();
    let mut at = candidate.prototypes_offset;
    for ordinal in 0..candidate.prototype_count {
        let (offset, name) = parse_string(payload, &mut at).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("NX fast-load prototype parse changed")
        })?;
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("NX fast-load prototype ordinal exceeds u32"))?;
        prototypes.push(FastLoadComponentPrototype {
            id: format!("nx:fast-load:prototype#{ordinal}"),
            ordinal,
            name: name.to_owned(),
            source_entry: entry.name.clone(),
            source_offset: roster_offset(entry_offset, offset)?,
        });
    }
    let mut uuids = Vec::new();
    let mut at = candidate.uuids_offset;
    for ordinal in 0..candidate.uuid_count {
        let (offset, text) = parse_tagged_string(payload, &mut at, 3).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("NX fast-load UUID parse changed")
        })?;
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("NX fast-load UUID ordinal exceeds u32"))?;
        let uuid = RosterIdentity::try_from(text.to_owned())
            .map_err(cadmpeg_core::CodecError::malformed)?;
        uuids.push(FastLoadComponentUuid {
            id: format!("nx:fast-load:uuid#{ordinal}"),
            ordinal,
            uuid,
            source_entry: entry.name.clone(),
            source_offset: roster_offset(entry_offset, offset)?,
        });
    }
    let lane_bytes = |offset: usize| -> Result<&[u8], CodecError> {
        let end = offset
            .checked_add(candidate.occurrence_count)
            .ok_or_else(|| CodecError::malformed("NX fast-load occurrence lane overflows"))?;
        payload
            .get(offset..end)
            .ok_or_else(|| CodecError::malformed("NX fast-load occurrence lane changed"))
    };
    let markers = lane_bytes(candidate.occurrence_markers_offset)?;
    let prototype_indices = lane_bytes(candidate.occurrences_offset)?;
    let uuid_indices = lane_bytes(candidate.uuid_indices_offset)?;
    let mut records = Vec::new();
    for (ordinal, ((marker, prototype_index), uuid_index)) in markers
        .iter()
        .zip(prototype_indices)
        .zip(uuid_indices)
        .enumerate()
    {
        let marker = OccurrenceMarker::try_from(*marker).map_err(CodecError::malformed)?;
        let prototype_index =
            RosterIndex::try_from(*prototype_index).map_err(CodecError::malformed)?;
        let uuid_index = RosterIndex::try_from(*uuid_index).map_err(CodecError::malformed)?;
        let component_uuid = uuids
            .get(uuid_index.ordinal())
            .ok_or_else(|| CodecError::malformed("NX fast-load UUID index changed"))?;
        let ordinal_u32 = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("NX fast-load occurrence ordinal exceeds u32"))?;
        let marker_offset = candidate
            .occurrence_markers_offset
            .checked_add(ordinal)
            .ok_or_else(|| CodecError::malformed("NX fast-load marker offset overflows"))?;
        let uuid_offset = candidate
            .uuid_indices_offset
            .checked_add(ordinal)
            .ok_or_else(|| CodecError::malformed("NX fast-load UUID index offset overflows"))?;
        let occurrence_offset = candidate
            .occurrences_offset
            .checked_add(ordinal)
            .ok_or_else(|| CodecError::malformed("NX fast-load occurrence offset overflows"))?;
        records.push(FastLoadComponentOccurrence {
            id: format!("nx:fast-load:occurrence#{ordinal_u32}"),
            ordinal: ordinal_u32,
            marker,
            marker_source_offset: roster_offset(entry_offset, marker_offset)?,
            prototype_index,
            component_uuid: component_uuid.id.clone(),
            uuid_source_offset: roster_offset(entry_offset, uuid_offset)?,
            source_entry: entry.name.clone(),
            source_offset: roster_offset(entry_offset, occurrence_offset)?,
        });
    }
    let flags = OccurrenceLaneFlags::try_from(candidate.occurrence_lane_flags)
        .map_err(CodecError::malformed)?;
    let occurrences =
        FastLoadOccurrences::from_decoded(candidate.occurrence_lane_form, flags, records)?;
    Ok((prototypes, uuids, occurrences, None))
}

fn framed_payload(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.get(..envelope::PAYLOAD_LEN)? != [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0] {
        return None;
    }
    let payload_len = usize::try_from(View::u32_be_at(bytes, envelope::PAYLOAD_LEN)?).ok()?;
    if payload_len.checked_add(envelope::LEN)? != bytes.len() {
        return None;
    }
    bytes.get(envelope::LEN..)
}

fn parse_metadata_list<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a str> {
    take(bytes, at, 1)?.eq(&[1]).then_some(())?;
    let count = decoded_count(*take(bytes, at, 1)?.first()?)?;
    let mut first = None;
    for index in 0..count {
        let (_, value) = parse_string(bytes, at)?;
        if index == 0 {
            first = Some(value);
        }
    }
    first
}

fn has_empty_component_roster(payload: &[u8]) -> bool {
    crate::om::scan::prefix_matches(payload, MODEL_FRAME).any(|model_at| {
        let Some(start) = model_at.checked_sub(2) else {
            return false;
        };
        let mut at = start;
        if parse_metadata_list(payload, &mut at) != Some("MODEL") {
            return false;
        }
        // Five zero bytes mark empty state, occurrence, reference, prototype, and UUID lanes.
        if take(payload, &mut at, 5) != Some(&[0; 5]) {
            return false;
        }
        match payload.get(at) {
            Some(0) => true,
            Some(1) => parse_metadata_list(payload, &mut at).is_some(),
            _ => false,
        }
    })
}

fn has_recognized_roster_anchor(payload: &[u8]) -> bool {
    crate::om::scan::prefix_matches(payload, ROSTER_ANCHOR)
        .next()
        .is_some()
        || lane_anchors(payload).next().is_some()
        || crate::om::scan::prefix_matches(payload, MODEL_FRAME).any(|model_at| {
            let Some(mut at) = model_at.checked_sub(2) else {
                return false;
            };
            parse_metadata_list(payload, &mut at) == Some("MODEL")
        })
}

fn parse_candidate(bytes: &[u8], start: usize) -> Option<Candidate> {
    let mut at = start;
    {
        (!parse_metadata_list(bytes, &mut at)?.is_empty()).then_some(())?;
        take(bytes, &mut at, 1)?.eq(&[1]).then_some(())?;
        let state_count = decoded_count(*take(bytes, &mut at, 1)?.first()?)?;
        let (&form, flags) = take(bytes, &mut at, state_count)?.split_first()?;
        let occurrence_lane_form = OccurrenceLaneForm::try_from(form).ok()?;
        (!flags.is_empty() && flags.iter().all(|flag| *flag <= 1)).then_some(())?;
        let occurrence_lane_flags = flags.to_vec();

        take(bytes, &mut at, 1)?.eq(&[1]).then_some(())?;
        let occurrence_count = decoded_count(*take(bytes, &mut at, 1)?.first()?)?;
        let occurrence_markers_offset = at;
        take(bytes, &mut at, occurrence_count)?
            .iter()
            .all(|marker| OccurrenceMarker::try_from(*marker).is_ok())
            .then_some(())?;
        take(bytes, &mut at, 1)?.eq(&[1]).then_some(())?;
        let reference_count = decoded_count(*take(bytes, &mut at, 1)?.first()?)?;
        for _ in 0..reference_count.checked_add(3)? {
            nullable_compact_index(bytes, &mut at)?;
        }

        take(bytes, &mut at, 1)?.eq(&[1]).then_some(())?;
        let prototype_count = decoded_count(*take(bytes, &mut at, 1)?.first()?)?;
        let prototypes_offset = at;
        for _ in 0..prototype_count {
            parse_string(bytes, &mut at)?;
        }

        take(bytes, &mut at, 1)?.eq(&[1]).then_some(())?;
        (decoded_count(*take(bytes, &mut at, 1)?.first()?)? == occurrence_count).then_some(())?;
        let occurrences_offset = at;
        take(bytes, &mut at, occurrence_count)?
            .iter()
            .all(|index| {
                RosterIndex::try_from(*index).is_ok_and(|index| index.ordinal() < prototype_count)
            })
            .then_some(())?;

        take(bytes, &mut at, 1)?.eq(&[1]).then_some(())?;
        let uuid_count = decoded_count(*take(bytes, &mut at, 1)?.first()?)?;
        let uuids_offset = at;
        for _ in 0..uuid_count {
            let (_, identity) = parse_tagged_string(bytes, &mut at, 3)?;
            RosterIdentity::try_from(identity.to_owned()).ok()?;
        }
        take(bytes, &mut at, 1)?.eq(&[1]).then_some(())?;
        (decoded_count(*take(bytes, &mut at, 1)?.first()?)? == occurrence_count).then_some(())?;
        let uuid_indices_offset = at;
        take(bytes, &mut at, occurrence_count)?
            .iter()
            .all(|index| {
                RosterIndex::try_from(*index).is_ok_and(|index| index.ordinal() < uuid_count)
            })
            .then_some(())?;

        Some(Candidate {
            start,
            end: at,
            prototype_count,
            prototypes_offset,
            occurrence_lane_form,
            occurrence_lane_flags,
            occurrence_markers_offset,
            occurrences_offset,
            occurrence_count,
            uuid_count,
            uuids_offset,
            uuid_indices_offset,
        })
    }
}

fn lane_anchors(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    (0..bytes.len()).filter(move |&at| {
        let Some(state_start) = at.checked_add(2) else {
            return false;
        };
        let Some(&[1, encoded]) = bytes.get(at..state_start) else {
            return false;
        };
        let Some(state_count) = decoded_count(encoded).filter(|count| *count >= 2) else {
            return false;
        };
        let Some(state_end) = state_start.checked_add(state_count) else {
            return false;
        };
        let Some(count_at) = state_end.checked_add(1) else {
            return false;
        };
        let Some(marker_at) = state_end.checked_add(2) else {
            return false;
        };
        bytes
            .get(state_start..state_end)
            .is_some_and(|state| state.iter().all(|byte| *byte <= 1))
            && bytes.get(state_end) == Some(&1)
            && bytes
                .get(count_at)
                .is_some_and(|count| decoded_count(*count).is_some())
            && bytes
                .get(marker_at)
                .is_some_and(|marker| OccurrenceMarker::try_from(*marker).is_ok())
    })
}

fn metadata_start(bytes: &[u8], lane: usize) -> Option<usize> {
    let mut end = lane;
    let mut count = 0_usize;
    loop {
        if count > 0 {
            let header = [1, u8::try_from(count.checked_add(1)?).ok()?];
            if bytes.get(end.checked_sub(2)?..end) == Some(&header[..]) {
                return end.checked_sub(2);
            }
        }
        if count == 254 || bytes.get(end.checked_sub(1)?) != Some(&0) {
            return None;
        }
        let string_end = end;
        let text_end = string_end.checked_sub(1)?;
        end = (0..string_end.checked_sub(2)?)
            .rev()
            .take(usize::from(u8::MAX))
            .find(|&tag| {
                let Some(len_at) = tag.checked_add(1) else {
                    return false;
                };
                let Some(text_start) = tag.checked_add(2) else {
                    return false;
                };
                let Some(expected_len) = text_end.checked_sub(tag) else {
                    return false;
                };
                bytes.get(tag) == Some(&4)
                    && bytes
                        .get(len_at)
                        .is_some_and(|length| usize::from(*length) == expected_len)
                    && bytes
                        .get(text_start..text_end)
                        .is_some_and(|text| text.iter().all(|byte| *byte >= 0x20))
            })?;
        count = count.checked_add(1)?;
    }
}

fn nullable_compact_index(bytes: &[u8], at: &mut usize) -> Option<()> {
    let unread = bytes.get(*at..)?;
    let width = match *unread.first()? {
        0xff => 1,
        _ => usize::from(CompactIndexAtom::read(unread)?.byte_len()),
    };
    take(bytes, at, width).map(|_| ())
}

fn decoded_count(encoded: u8) -> Option<usize> {
    usize::from(encoded)
        .checked_sub(1)
        .filter(|count| *count > 0)
}

fn parse_string<'a>(bytes: &'a [u8], at: &mut usize) -> Option<(usize, &'a str)> {
    parse_tagged_string(bytes, at, 4)
}

fn parse_tagged_string<'a>(bytes: &'a [u8], at: &mut usize, tag: u8) -> Option<(usize, &'a str)> {
    let offset = *at;
    take(bytes, at, 1)?.eq(&[tag]).then_some(())?;
    let framed_len = decoded_count(*take(bytes, at, 1)?.first()?)?;
    let framed = take(bytes, at, framed_len)?;
    let (&terminator, value) = framed.split_last()?;
    value.iter().all(|byte| *byte >= 0x20).then_some(())?;
    (terminator == 0).then_some(())?;
    Some((offset, std::str::from_utf8(value).ok()?))
}

use cadmpeg_core::bytes::take_at as take;

#[cfg(test)]
mod tests {
    use super::occurrences::FastLoadOccurrences;
    use super::{
        fast_load_component_object_groups, fast_load_component_roster, select_roster_candidate,
        Candidate, FastLoadComponentObjectGroup, OccurrenceLaneForm, DUPLICATE_STRUCTURE_ENTRY,
        ENTRY_NAME, INCOMPLETE_COMPONENT_ROSTER, MISSING_STRUCTURE_PAYLOAD, STRUCTURE_ENVELOPE,
        UNDECODED_COMPONENT_ROSTER,
    };
    use crate::container::Container;
    use crate::container::{DirEntry, Region};
    use crate::native::om::object_uuid::ObjectUuidValue;
    use crate::test_support::test_wire::{assert_canonical_wire, assert_rejects_edit};
    use cadmpeg_core::bytes::find;
    use cadmpeg_core::bytes::rfind;
    use cadmpeg_core::serde_erase::json;

    fn string(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend([4, u8::try_from(value.len() + 2).expect("short test string")]);
        bytes.extend(value.as_bytes());
        bytes.push(0);
    }

    fn payload(names: &[&str], indices: &[u8]) -> Vec<u8> {
        let markers = vec![b'9'; indices.len()];
        payload_with_occurrence_lane(names, indices, 0, &markers)
    }

    fn payload_with_occurrence_lane(
        names: &[&str],
        indices: &[u8],
        occurrence_lane_form: u8,
        markers: &[u8],
    ) -> Vec<u8> {
        payload_with_metadata("MODEL", names, indices, occurrence_lane_form, markers)
    }

    fn payload_with_metadata(
        metadata: &str,
        names: &[&str],
        indices: &[u8],
        occurrence_lane_form: u8,
        markers: &[u8],
    ) -> Vec<u8> {
        payload_with_metadata_values(
            &[1, 2, 0x42, 0],
            &[metadata],
            names,
            indices,
            occurrence_lane_form,
            markers,
        )
    }

    fn payload_with_metadata_values(
        preamble: &[u8],
        metadata: &[&str],
        names: &[&str],
        indices: &[u8],
        occurrence_lane_form: u8,
        markers: &[u8],
    ) -> Vec<u8> {
        assert_eq!(indices.len(), markers.len());
        let mut bytes = preamble.to_vec();
        bytes.extend([
            1,
            u8::try_from(metadata.len() + 1).expect("short test metadata list"),
        ]);
        for value in metadata {
            string(&mut bytes, value);
        }
        bytes.extend([
            1,
            3,
            occurrence_lane_form,
            0,
            1,
            u8::try_from(indices.len() + 1).expect("short test occurrence list"),
        ]);
        bytes.extend(markers);
        bytes.extend([
            1,
            2,
            0xff,
            0xff,
            0xff,
            0xff,
            1,
            u8::try_from(names.len() + 1).expect("short test prototype list"),
        ]);
        for name in names {
            string(&mut bytes, name);
        }
        bytes.extend([
            1,
            u8::try_from(indices.len() + 1).expect("short test occurrence list"),
        ]);
        bytes.extend(indices);
        bytes.extend([1, 2]);
        bytes.extend([3, 38]);
        bytes.extend(b"01234567-89ab-cdef-0123-456789abcdef");
        bytes.push(0);
        bytes.extend([
            1,
            u8::try_from(indices.len() + 1).expect("short test occurrence list"),
        ]);
        bytes.extend(std::iter::repeat_n(1, indices.len()));
        bytes
    }

    struct RosterParts<'a> {
        preamble: &'a [u8],
        metadata: &'a [&'a str],
        lane_state: &'a [u8],
        markers: &'a [u8],
        references: &'a [u8],
        names: &'a [&'a str],
        prototype_indices: &'a [u8],
        identities: &'a [&'a str],
        identity_indices: &'a [u8],
    }

    fn counted(bytes: &mut Vec<u8>, count: usize) {
        bytes.extend([1, u8::try_from(count + 1).expect("short test list")]);
    }

    fn roster(parts: &RosterParts<'_>) -> Vec<u8> {
        let mut bytes = parts.preamble.to_vec();
        counted(&mut bytes, parts.metadata.len());
        for value in parts.metadata {
            string(&mut bytes, value);
        }
        counted(&mut bytes, parts.lane_state.len());
        bytes.extend(parts.lane_state);
        counted(&mut bytes, parts.markers.len());
        bytes.extend(parts.markers);
        bytes.extend(parts.references);
        counted(&mut bytes, parts.names.len());
        for name in parts.names {
            string(&mut bytes, name);
        }
        counted(&mut bytes, parts.prototype_indices.len());
        bytes.extend(parts.prototype_indices);
        counted(&mut bytes, parts.identities.len());
        for identity in parts.identities {
            bytes.extend([3, u8::try_from(identity.len() + 2).expect("short identity")]);
            bytes.extend(identity.as_bytes());
            bytes.push(0);
        }
        counted(&mut bytes, parts.identity_indices.len());
        bytes.extend(parts.identity_indices);
        bytes
    }

    const UUID: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const PERSISTENT: &str = "host.GenuineInt.1.0.2.3";

    fn unanchored_roster() -> RosterParts<'static> {
        RosterParts {
            preamble: &[1, 2, 0x05, 1, 2, 0x06],
            metadata: &["A", "MODEL", "B", "MODEL"],
            lane_state: &[1, 1, 0],
            markers: b"9:1",
            references: &[1, 3, 0x10, 0x11, 0xff, 0xff, 0xff],
            names: &["plate", "bolt"],
            prototype_indices: &[1, 2, 2],
            identities: &[UUID, PERSISTENT],
            identity_indices: &[1, 2, 2],
        }
    }

    fn container(payload: Vec<u8>) -> Container<'static> {
        let mut data = vec![0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
        data.extend(
            u32::try_from(payload.len())
                .expect("short test payload")
                .to_be_bytes(),
        );
        data.extend(payload);
        let len = cadmpeg_core::decode::u64_from_index(data.len());
        Container {
            data: data.into(),
            layout: crate::container::test_modern_layout(0x06),
            entries: vec![DirEntry {
                name: ENTRY_NAME.into(),
                region: Region::Header,
                body: crate::container::DirEntryBody::File { offset: 0, len },
            }],
            fastload_table: None,
            indexed_section_layouts: std::sync::OnceLock::new(),
            om_section_cache: std::sync::OnceLock::new(),
        }
    }

    fn candidate_span(start: usize, end: usize) -> Candidate {
        Candidate {
            start,
            end,
            prototype_count: 0,
            prototypes_offset: 0,
            occurrence_lane_form: OccurrenceLaneForm::Base,
            occurrence_lane_flags: vec![0],
            occurrence_markers_offset: 0,
            occurrences_offset: 0,
            occurrence_count: 0,
            uuid_count: 0,
            uuids_offset: 0,
            uuid_indices_offset: 0,
        }
    }

    #[track_caller]
    fn assert_no_roster(container: &Container, why: &str) {
        assert_no_roster_with_cause(container, cadmpeg_ir::unknown::part::Cause::Unreadable, why);
    }

    #[track_caller]
    fn assert_no_roster_with_cause(
        container: &Container,
        cause: cadmpeg_ir::unknown::part::Cause,
        why: &str,
    ) {
        assert_eq!(
            fast_load_component_roster(container).unwrap(),
            (
                Vec::new(),
                Vec::new(),
                FastLoadOccurrences::default(),
                Some((cause, why)),
            )
        );
    }

    #[track_caller]
    fn read_roster(
        container: &Container,
    ) -> (
        Vec<super::FastLoadComponentPrototype>,
        Vec<super::FastLoadComponentUuid>,
        FastLoadOccurrences,
    ) {
        let (prototypes, uuids, occurrences, unreadable) =
            fast_load_component_roster(container).unwrap();
        assert_eq!(unreadable, None);
        (prototypes, uuids, occurrences)
    }

    #[test]
    fn extracts_repeated_component_occurrences() {
        let container = container(payload(&["plate", "bolt", "nut"], &[1, 2, 2, 3]));
        let (prototypes, uuids, occurrences) = read_roster(&container);
        assert_eq!(uuids.len(), 1);
        assert_eq!(
            u8::from(
                occurrences
                    .wire_records()
                    .next()
                    .unwrap()
                    .occurrence_lane_form
            ),
            0
        );
        assert_eq!(u8::from(occurrences.as_slice()[0].marker), b'9');
        assert_eq!(
            prototypes
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["plate", "bolt", "nut"]
        );
        assert_eq!(
            occurrences
                .as_slice()
                .iter()
                .map(|o| u8::from(o.prototype_index))
                .collect::<Vec<_>>(),
            [1, 2, 2, 3]
        );
        assert_eq!(
            occurrences.as_slice()[1].prototype(),
            occurrences.as_slice()[2].prototype()
        );
    }

    #[test]
    fn extracts_roster_with_extended_model_metadata_header() {
        let (prototypes, uuids, occurrences) =
            read_roster(&container(payload_with_metadata_values(
                &[1, 1, 2, 0x42, 0],
                &["MODEL", "None"],
                &["gear", "rod"],
                &[1, 2],
                0,
                b"99",
            )));
        assert_eq!(
            prototypes
                .iter()
                .map(|prototype| prototype.name.as_str())
                .collect::<Vec<_>>(),
            ["gear", "rod"]
        );
        assert_eq!(uuids.len(), 1);
        assert_eq!(occurrences.as_slice().len(), 2);
        assert_eq!(u8::from(occurrences.as_slice()[1].prototype_index), 2);
    }

    #[test]
    fn extracts_roster_located_by_its_lane_state() {
        let parts = unanchored_roster();
        let (prototypes, uuids, occurrences) = read_roster(&container(roster(&parts)));
        assert_eq!(
            prototypes
                .iter()
                .map(|prototype| prototype.name.as_str())
                .collect::<Vec<_>>(),
            ["plate", "bolt"]
        );
        assert_eq!(
            uuids
                .iter()
                .map(|uuid| uuid.uuid.as_str())
                .collect::<Vec<_>>(),
            [UUID, PERSISTENT]
        );
        assert!(uuids[1].uuid.canonical_uuid().is_none());
        let wire = occurrences.wire_records().collect::<Vec<_>>();
        assert_eq!(u8::from(wire[0].occurrence_lane_form), 1);
        assert_eq!(wire[0].occurrence_lane_flags.as_bytes(), [1, 0]);
        assert_eq!(
            occurrences
                .as_slice()
                .iter()
                .map(|occurrence| u8::from(occurrence.marker))
                .collect::<Vec<_>>(),
            [b'9', b':', b'1']
        );
        assert_eq!(occurrences.as_slice()[2].component_uuid, uuids[1].id);
    }

    #[test]
    fn a_roster_with_no_counted_reference_keeps_its_three_base_references() {
        let parts = RosterParts {
            lane_state: &[1, 1, 0],
            references: &[1, 1, 0xff, 0xff, 0xff],
            ..unanchored_roster()
        };
        let (_, _, occurrences) = read_roster(&container(roster(&parts)));
        assert_eq!(occurrences.as_slice().len(), 3);
    }

    #[test]
    fn roster_lane_state_and_references_take_their_counted_lengths() {
        for (lane_state, references) in [
            (&[0, 0][..], &[1, 2, 0xff, 0xff, 0xff, 0xff][..]),
            (&[0, 1, 0][..], &[1, 2, 0xff, 0x10, 0x11, 0x12][..]),
            (
                &[1, 1, 0, 0, 1][..],
                &[1, 5, 0x20, 0x21, 0x22, 0x23, 0x10, 0x11, 0x12][..],
            ),
            (&[1, 1, 0][..], &[1, 2, 0x81, 0x00, 0xff, 0xff, 0xff][..]),
        ] {
            let parts = RosterParts {
                lane_state,
                references,
                ..unanchored_roster()
            };
            let (_, _, occurrences) = read_roster(&container(roster(&parts)));
            assert_eq!(occurrences.as_slice().len(), 3, "{lane_state:?}");
        }
        for (lane_state, references, cause, why) in [
            (
                &[1][..],
                &[1, 2, 0xff, 0xff, 0xff, 0xff][..],
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                UNDECODED_COMPONENT_ROSTER,
            ),
            (
                &[1, 2, 0][..],
                &[1, 2, 0xff, 0xff, 0xff, 0xff][..],
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                UNDECODED_COMPONENT_ROSTER,
            ),
            (
                &[1, 1, 0][..],
                &[1, 2, 0xff, 0xff, 0xff][..],
                cadmpeg_ir::unknown::part::Cause::Unreadable,
                INCOMPLETE_COMPONENT_ROSTER,
            ),
            (
                &[1, 1, 0][..],
                &[1, 1, 0xff, 0xff, 0xff][..],
                cadmpeg_ir::unknown::part::Cause::Unreadable,
                INCOMPLETE_COMPONENT_ROSTER,
            ),
        ] {
            let parts = RosterParts {
                lane_state,
                references,
                ..unanchored_roster()
            };
            assert_no_roster_with_cause(&container(roster(&parts)), cause, why);
        }
    }

    #[test]
    fn lane_state_anchor_does_not_make_an_anchored_roster_ambiguous() {
        let anchored = payload(&["nut"], &[1]);
        let unanchored = roster(&unanchored_roster());
        for bytes in [
            [anchored.clone(), unanchored.clone()].concat(),
            [unanchored, anchored].concat(),
        ] {
            let (prototypes, _, occurrences) = read_roster(&container(bytes));
            assert_eq!(prototypes.len(), 1);
            assert_eq!(prototypes[0].name, "nut");
            assert_eq!(occurrences.as_slice().len(), 1);
        }
    }

    #[test]
    fn rejects_two_byte_occurrence_count_atomically() {
        let mut bytes = roster(&unanchored_roster());
        let lane = [1, 4, b'9', b':', b'1'];
        let at = bytes
            .windows(lane.len())
            .position(|window| window == lane)
            .unwrap();
        bytes.splice(at..at + lane.len(), [1, 0x80, 4, b'9', b':', b'1']);
        assert_no_roster_with_cause(
            &container(bytes),
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            UNDECODED_COMPONENT_ROSTER,
        );
    }

    #[test]
    fn roster_identities_are_uuids_or_persistent_identifiers() {
        for identity in ["nodots", "01234567-89AB-cdef-0123-456789abcdef", ""] {
            let parts = RosterParts {
                identities: &[UUID, identity],
                ..unanchored_roster()
            };
            assert_eq!(
                fast_load_component_roster(&container(roster(&parts))).unwrap(),
                (
                    Vec::new(),
                    Vec::new(),
                    FastLoadOccurrences::default(),
                    Some((
                        cadmpeg_ir::unknown::part::Cause::Unreadable,
                        INCOMPLETE_COMPONENT_ROSTER,
                    )),
                ),
                "{identity}"
            );
        }
        let identity = super::RosterIdentity::try_from(PERSISTENT.to_owned()).unwrap();
        assert_eq!(
            json::to_string(&identity).unwrap(),
            json::to_string(PERSISTENT).unwrap()
        );
        assert!(serde_json::from_str::<super::RosterIdentity>(r#""nodots""#)
            .unwrap_err()
            .to_string()
            .contains("uuid"));
    }

    #[test]
    fn object_groups_skip_persistent_roster_identities() {
        let (_, uuids, occurrences) = read_roster(&container(roster(&unanchored_roster())));
        let value = ObjectUuidValue {
            id: "nx:test:object-uuid#0".into(),
            section_ordinal: 0,
            uuid: uuids[0].uuid.canonical_uuid().unwrap().clone(),
            records: cadmpeg_core::nonempty::NonEmpty::new(["nx:test:record#0".to_owned()])
                .unwrap(),
            source_entry: "om".into(),
            source_offset: 200,
        };
        let groups =
            fast_load_component_object_groups(&uuids, occurrences.as_slice(), &[value]).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].component_uuid, uuids[0].id);
    }

    #[test]
    fn rejects_unknown_occurrence_marker_atomically() {
        let bytes = payload_with_occurrence_lane(&["plate"], &[1], 0, b"7");
        assert_no_roster(&container(bytes), INCOMPLETE_COMPONENT_ROSTER);
    }

    #[test]
    fn groups_equal_uuid_multiplicity_without_pairing_instances() {
        let container = container(payload(&["plate", "bolt"], &[1, 2, 2]));
        let (_, uuids, occurrences) = read_roster(&container);
        let values = (0..3)
            .map(|ordinal| ObjectUuidValue {
                id: format!("nx:test:object-uuid#{ordinal}"),
                section_ordinal: 0,
                uuid: uuids[0].uuid.canonical_uuid().unwrap().clone(),
                records: cadmpeg_core::nonempty::NonEmpty::new([format!(
                    "nx:test:record#{ordinal}"
                )])
                .unwrap(),
                source_entry: "om".into(),
                source_offset: 200 + ordinal,
            })
            .collect::<Vec<_>>();
        let groups =
            fast_load_component_object_groups(&uuids, occurrences.as_slice(), &values).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members.occurrences().count(), 3);
        assert_eq!(groups[0].members.object_uuid_values().count(), 3);
        assert_eq!(
            groups[0].members.object_uuid_values().nth(1).unwrap(),
            "nx:test:object-uuid#1"
        );

        assert!(
            fast_load_component_object_groups(&uuids, occurrences.as_slice(), &values[..2])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn rejects_out_of_range_prototype_index_atomically() {
        let container = container(payload(&["plate"], &[1, 2]));
        assert_no_roster(&container, INCOMPLETE_COMPONENT_ROSTER);
    }

    #[test]
    fn rejects_mismatched_envelope_length_atomically() {
        let mut container = container(payload(&["plate"], &[1]));
        container.data.to_mut()[11] += 1;
        assert_no_roster(&container, STRUCTURE_ENVELOPE);
    }

    #[test]
    fn rejects_mismatched_occurrence_counts_atomically() {
        let mut bytes = payload(&["plate", "bolt"], &[1, 2]);
        let count_frame = [1, 3];
        let offset =
            rfind(&bytes, &count_frame).expect("fixture contains terminal occurrence count");
        bytes[offset + 1] = 2;
        assert_no_roster(&container(bytes), INCOMPLETE_COMPONENT_ROSTER);
    }

    #[test]
    fn rejects_unterminated_string_atomically() {
        let mut bytes = payload(&["plate"], &[1]);
        let terminator = find(&bytes, b"MODEL").expect("fixture contains MODEL") + 5;
        bytes[terminator] = b'X';
        assert_no_roster(&container(bytes), INCOMPLETE_COMPONENT_ROSTER);
    }

    #[test]
    fn rejects_multiple_valid_rosters_atomically() {
        let mut first = payload(&["plate"], &[1]);
        first.extend(payload(&["bolt"], &[1]));
        let container = container(first);
        assert_no_roster(&container, INCOMPLETE_COMPONENT_ROSTER);
    }

    #[test]
    fn a_second_structure_entry_leaves_the_roster_unread() {
        let mut container = container(payload(&["plate"], &[1]));
        let body = container.entries[0].body;
        container.entries.push(DirEntry {
            name: ENTRY_NAME.into(),
            region: Region::Header,
            body,
        });
        assert_no_roster(&container, DUPLICATE_STRUCTURE_ENTRY);
    }

    #[test]
    fn a_structure_entry_whose_bytes_are_missing_leaves_the_roster_unread() {
        let mut container = container(payload(&["plate"], &[1]));
        container.entries[0].body = crate::container::DirEntryBody::File {
            offset: 10_000,
            len: 4,
        };
        assert_no_roster(&container, MISSING_STRUCTURE_PAYLOAD);
    }

    #[test]
    fn a_part_without_a_structure_entry_has_no_roster_loss() {
        let mut container = container(Vec::new());
        container.entries.clear();
        assert_eq!(
            fast_load_component_roster(&container).unwrap(),
            (Vec::new(), Vec::new(), FastLoadOccurrences::default(), None)
        );
    }

    #[test]
    fn a_part_with_a_zero_count_structure_roster_has_no_roster_loss() {
        let mut base = vec![0x01, 0x04];
        for text in ["MODEL", "Entire Part", "Empty"] {
            base.push(0x04);
            base.push(u8::try_from(text.len() + 2).unwrap());
            base.extend_from_slice(text.as_bytes());
            base.push(0x00);
        }
        let mut zero_tail = base.clone();
        zero_tail.extend_from_slice(&[0; 6]);
        let mut list_tail = base;
        list_tail.extend_from_slice(&[0; 5]);
        list_tail.extend_from_slice(&[0x01, 0x02, 0x04, 0x07]);
        list_tail.extend_from_slice(b"MODEL\0");
        for payload in [zero_tail, list_tail] {
            let (prototypes, uuids, occurrences) = read_roster(&container(payload));
            assert!(prototypes.is_empty());
            assert!(uuids.is_empty());
            assert!(occurrences.as_slice().is_empty());
        }
    }

    #[test]
    fn an_unmodeled_structure_stream_reports_undecoded_instead_of_unreadable() {
        let payload = vec![0x4f, 0x4d, 0x01, 0x01, 0x00, 0x00, 0x00, 0x0a];
        assert_no_roster_with_cause(
            &container(payload),
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            UNDECODED_COMPONENT_ROSTER,
        );
    }

    #[test]
    fn same_start_nested_roster_candidate_is_resolved_before_uniqueness() {
        let candidate =
            select_roster_candidate(vec![candidate_span(10, 40), candidate_span(10, 100)])
                .expect("same-start nested candidate is owned by the outer span");
        assert_eq!((candidate.start, candidate.end), (10, 100));
    }

    #[test]
    fn partially_overlapping_roster_candidates_remain_ambiguous() {
        assert!(
            select_roster_candidate(vec![candidate_span(10, 50), candidate_span(30, 70)]).is_none()
        );
    }

    #[test]
    fn occurrence_wire_preserves_closed_source_bytes() {
        let json = r#"{"id":"occurrence","ordinal":0,"occurrence_lane_form":1,"marker":49,"marker_source_offset":12,"prototype":"nx:fast-load:prototype#253","prototype_index":254,"component_uuid":"uuid","uuid_source_offset":20,"source_entry":"om","source_offset":16}"#;
        let occurrences: FastLoadOccurrences = serde_json::from_str(&format!("[{json}]")).unwrap();
        let occurrence = occurrences.wire_records().next().unwrap();
        assert_eq!(json::to_string(&occurrence).unwrap(), json);
        for (field, invalid) in [
            ("occurrence_lane_form", 2),
            ("occurrence_lane_form", 255),
            ("marker", 0),
            ("marker", 50),
            ("prototype_index", 0),
            ("prototype_index", 255),
        ] {
            let mut wire: serde_json::Value = serde_json::from_str(json).unwrap();
            wire[field] = invalid.into();
            assert!(
                json::from_value::<FastLoadOccurrences>(cadmpeg_core::json!([wire]))
                    .unwrap_err()
                    .to_string()
                    .contains(field)
            );
        }
        let flagged = json.replace(
            r#""occurrence_lane_form":1,"#,
            r#""occurrence_lane_form":1,"occurrence_lane_flags":"0100","#,
        );
        let occurrences: FastLoadOccurrences =
            serde_json::from_str(&format!("[{flagged}]")).unwrap();
        let occurrence = occurrences.wire_records().next().unwrap();
        assert_eq!(json::to_string(&occurrence).unwrap(), flagged);
        for invalid in [r#""""#, r#""02""#, r#""0102""#] {
            let wire = json.replace(
                r#""occurrence_lane_form":1,"#,
                &format!(r#""occurrence_lane_form":1,"occurrence_lane_flags":{invalid},"#),
            );
            assert!(
                serde_json::from_str::<FastLoadOccurrences>(&format!("[{wire}]"))
                    .unwrap_err()
                    .to_string()
                    .contains("occurrence_lane_flags")
            );
        }
        let invalid = json.replace("nx:fast-load:prototype#253", "nx:fast-load:prototype#252");
        assert!(serde_json::from_str::<FastLoadOccurrences>(&format!("[{invalid}]")).is_err());
    }

    #[test]
    fn uuid_group_preserves_flat_wire_and_rejects_missing_members() {
        let json = r#"{"id":"group","component_uuid":"component","uuid":"00000000-0000-0000-0000-000000000000","occurrences":["use"],"object_uuid_values":["value"],"source_entry":"om","source_offset":12}"#;
        assert_canonical_wire::<FastLoadComponentObjectGroup>(json);
        assert_rejects_edit::<FastLoadComponentObjectGroup>(
            json,
            "/object_uuid_values",
            cadmpeg_core::json!([]),
            "occurrences/object_uuid_values",
        );
    }
}
