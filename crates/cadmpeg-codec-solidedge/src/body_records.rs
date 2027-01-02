// SPDX-License-Identifier: Apache-2.0
//! Body records of `CLSID_JMPartOwner` (`docs/formats/solidedge.md` §12.3).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::View;
use cadmpeg_core::text::decimal_number;

use crate::layout::{
    part_owner_bodies as owner, part_owner_body_count as record_count,
    part_owner_body_entry as entry, part_owner_body_record as record, part_owner_body_tail as tail,
    part_owner_body_zeros as zeros,
};
use crate::psm::{Cluster, TypeTable};

pub(crate) mod older;

const OWNER_CLASS: &str = "CLSID_JMPartOwner";
pub(crate) const KIND_DESIGN: u8 = 1;
pub(crate) const KIND_CONSTRUCTION: u8 = 2;
const LONG_FORM: u32 = 0x8000_0000;
const NAMED: u32 = 1;
/// The tail byte of a record that states a name in place of the creator.
const NAMED_ORIGIN: u8 = 2;
/// The tail byte of a record that states a source body in place of the creator.
const BODY_ORIGIN: u8 = 7;
/// The marker bits that every record sets.
const MARKER_BASE: u8 = 0x84;
/// The marker bit of a record that lists the bodies its features absorbed.
const ABSORBS: u8 = 0x02;
/// The marker bit of a record that states an identifier function.
const HAS_IDENTIFIER_FUNCTION: u8 = 0x08;
/// A marker bit that adds no field.
const NO_FIELD: u8 = 0x10;
const COPY_MARKER: u8 = 0x9c;
const END: u32 = 15;
/// The value that follows the last record of some synchronous owners.
const END_EXTENDED: u32 = 31;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignBody {
    pub(crate) body: Option<u32>,
    pub(crate) creator: Option<u32>,
    pub(crate) features: BTreeSet<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordedBody {
    pub(crate) copied: bool,
    pub(crate) body_id: u32,
    pub(crate) creator: Option<u32>,
    pub(crate) features: BTreeSet<u32>,
}

#[derive(Default)]
pub(crate) struct BodyRecords {
    pub(crate) design: Vec<RecordedBody>,
}

pub(crate) fn body_records(cluster: &Cluster<'_>, types: &TypeTable) -> Option<BodyRecords> {
    recorded_bodies(cluster, types, KIND_DESIGN).map(|design| BodyRecords { design })
}

/// The bodies of kind `kind` of the only owner object that records one.
pub(crate) fn recorded_bodies(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    kind: u8,
) -> Option<Vec<RecordedBody>> {
    let mut sets = cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
        .filter_map(|object| records(object.bytes))
        .filter(|records| records.iter().any(|record| record.kind == kind));
    let records = sets.next()?;
    if sets.next().is_some() {
        return None;
    }
    let bodies = records
        .into_iter()
        .filter(|record| record.kind == kind)
        .map(|record| RecordedBody {
            copied: record.copied,
            body_id: record.body_id,
            creator: record.creator,
            features: record.features,
        })
        .collect();
    Some(bodies)
}

/// What the owner record of one body states about the body (§12.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedBody {
    kind: u8,
    pub(crate) style: u32,
    name: Option<String>,
    ordinal: u32,
}

impl OwnedBody {
    /// Whether the record states the body name `name`: as text, or as the
    /// ordinal of the default name of its kind.
    pub(crate) fn states_name(&self, name: &str) -> bool {
        if let Some(own) = &self.name {
            return own == name;
        }
        let stem = match self.kind {
            KIND_DESIGN => "Design Body_",
            KIND_CONSTRUCTION => "Curve Body_",
            _ => return false,
        };
        name.strip_prefix(stem)
            .and_then(decimal_number)
            .is_some_and(|number: u32| number == self.ordinal)
    }
}

/// The owner record of each body identifier. An identifier that two records
/// state differently has none.
pub(crate) fn owned_bodies(cluster: &Cluster<'_>, types: &TypeTable) -> BTreeMap<u32, OwnedBody> {
    let mut found = HashMap::new();
    for record in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
        .filter_map(|object| records(object.bytes))
        .flatten()
        .filter(|record| matches!(record.kind, KIND_DESIGN | KIND_CONSTRUCTION))
    {
        let body = OwnedBody {
            kind: record.kind,
            style: record.style,
            name: record.name,
            ordinal: record.ordinal,
        };
        insert_consistent(&mut found, record.body_id, body);
    }
    found
        .into_iter()
        .filter_map(|(id, body)| Some((id, body?)))
        .collect()
}

/// A creator-to-body entry parsed from an owner body record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CreatorBody {
    pub(crate) kind: u8,
    pub(crate) body_id: u32,
    pub(crate) has_other_features: bool,
}

/// Unique map from creator feature object identifier to its [`CreatorBody`]
/// across all `CLSID_JMPartOwner` objects whose body records read.
pub(crate) fn creator_body_ids(
    cluster: &Cluster<'_>,
    types: &TypeTable,
) -> BTreeMap<u32, CreatorBody> {
    let mut found = HashMap::new();
    for object in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
    {
        for record in records(object.bytes).unwrap_or_default() {
            let Some(creator) = record.creator else {
                continue;
            };
            if !matches!(record.kind, KIND_DESIGN | KIND_CONSTRUCTION) {
                continue;
            }
            let body = CreatorBody {
                kind: record.kind,
                body_id: record.body_id,
                has_other_features: record.features.iter().any(|&feature| feature != creator),
            };
            insert_consistent(&mut found, creator, body);
        }
    }
    found
        .into_iter()
        .filter_map(|(creator, body)| body.map(|body| (creator, body)))
        .collect()
}

pub(crate) fn sole_design_body(cluster: &Cluster<'_>, types: &TypeTable) -> Option<DesignBody> {
    let mut created = design_records(cluster, types)?
        .into_iter()
        .filter(|body| body.creator.is_some());
    created.next().filter(|_| created.next().is_none())
}

pub(crate) fn design_records(cluster: &Cluster<'_>, types: &TypeTable) -> Option<Vec<DesignBody>> {
    let older_form = types.has_legacy_feature_storage();
    let mut sets = cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
        .filter_map(|object| {
            records(object.bytes)
                .map(design_bodies)
                .or_else(|| older_form.then(|| older::records(object.bytes)).flatten())
        })
        .filter(|bodies: &Vec<DesignBody>| bodies.iter().any(|body| body.creator.is_some()));
    let found = sets.next()?;
    if sets.next().is_some() {
        return None;
    }
    Some(found)
}

/// The entry table of a part owner and the offset after it. The count is at
/// `count_at`. A block of one byte for each eight entries, and one at least,
/// starts at `block`, and the entries follow it (§4.1, §12.3).
pub(crate) fn owner_entries(bytes: &[u8], count_at: usize, block: usize) -> Option<(&[u8], usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let start = block.checked_add(count.max(1).div_ceil(8))?;
    crate::counted_rows(bytes, count_at, start, entry::LEN)
}

/// The bodies that the groups at `at` absorb, one group for each absorbing
/// feature, and the offset after the groups.
fn absorbed_by_groups(bytes: &[u8], at: usize) -> Option<(BTreeSet<u32>, usize)> {
    let count = View::u32_le_at(bytes, at)?;
    let mut next = at.checked_add(4)?;
    let mut absorbed = BTreeSet::new();
    for _ in 0..count {
        let (bodies, end) = crate::counted_words::<BTreeSet<_>>(bytes, next.checked_add(4)?)?;
        absorbed.extend(bodies);
        next = end;
    }
    Some((absorbed, next))
}

/// One body record of `CLSID_JMPartOwner`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Record {
    kind: u8,
    copied: bool,
    body_id: u32,
    style: u32,
    /// The feature object that created the body. A record can state a name or
    /// a source body in its place.
    creator: Option<u32>,
    /// The feature objects that the record lists.
    features: BTreeSet<u32>,
    name: Option<String>,
    ordinal: u32,
}

/// The design bodies of `records`.
fn design_bodies(records: Vec<Record>) -> Vec<DesignBody> {
    records
        .into_iter()
        .filter(|record| record.kind == KIND_DESIGN)
        .map(|record| DesignBody {
            body: Some(record.body_id),
            creator: record.creator,
            features: record.features,
        })
        .collect()
}

/// The body records of one owner object. `None` unless each counted record
/// reads and the records end at [`END`] or [`END_EXTENDED`].
fn records(bytes: &[u8]) -> Option<Vec<Record>> {
    let (_, table_end) = owner_entries(bytes, owner::ENTRY_COUNT, owner::LEN)?;
    let count_at = table_end.checked_add(record_count::RECORD_COUNT)?;
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let mut at = count_at.checked_add(4)?;
    let stride = record::LEN.checked_add(tail::LEN)?;
    if count == 0 || stride == 0 || count > bytes.len().checked_sub(at)?.checked_div(stride)? {
        return None;
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let (record, next) = record_at(bytes, at)?;
        out.push(record);
        at = next;
    }
    matches!(View::u32_le_at(bytes, at)?, END | END_EXTENDED).then_some(out)
}

fn record_at(bytes: &[u8], at: usize) -> Option<(Record, usize)> {
    let head = bytes.get(at..at.checked_add(record::LEN)?)?;
    let marker = *head.get(record::MARKER)?;
    if marker & !(ABSORBS | HAS_IDENTIFIER_FUNCTION | NO_FIELD) != MARKER_BASE {
        return None;
    }
    let kind = *head.get(record::KIND)?;
    let form = View::u32_le_at(head, record::FORM)?;
    let skip = if form & LONG_FORM == 0 { 0 } else { zeros::LEN };
    let start = at.checked_add(record::LEN)?.checked_add(skip)?;
    let origin_at = start.checked_add(tail::FEATURE)?;
    let (mut creator, text, mut next) = match *bytes.get(start.checked_add(tail::ONE)?)? {
        tail::ONE_VALUE => (
            Some(View::u32_le_at(bytes, origin_at)?),
            None,
            start.checked_add(tail::FEATURE_COUNT)?,
        ),
        BODY_ORIGIN => (None, None, start.checked_add(tail::FEATURE_COUNT)?),
        NAMED_ORIGIN
            if kind == KIND_CONSTRUCTION || (kind == KIND_DESIGN && marker == COPY_MARKER) =>
        {
            let (text, end) = crate::counted_span(bytes, origin_at, 1)?;
            (None, Some(text), end)
        }
        _ => return None,
    };
    let mut absorbed = None;
    if marker & ABSORBS != 0 {
        let (bodies, end) = crate::counted_words(bytes, next)?;
        absorbed = Some(bodies);
        next = end;
    }
    let (features, end) = crate::counted_words::<BTreeSet<_>>(bytes, next)?;
    if kind == KIND_DESIGN && marker == COPY_MARKER {
        creator = creator.or_else(|| {
            text.and_then(text_creator)
                .filter(|object| features.contains(object))
        });
    }
    next = end;
    if marker & HAS_IDENTIFIER_FUNCTION != 0 {
        next = crate::counted_span(bytes, next, 1)?.1;
    }
    let mut name = None;
    if form & NAMED != 0 {
        let (text, end) = crate::counted_utf16(bytes, next)?;
        name = Some(text);
        next = end;
    }
    let ordinal = View::u32_le_at(bytes, next)?;
    next = next.checked_add(4)?;
    if let Some(absorbed) = absorbed {
        let (grouped, end) = absorbed_by_groups(bytes, next)?;
        if grouped != absorbed {
            return None;
        }
        next = end;
    }
    let record = Record {
        kind,
        copied: marker == COPY_MARKER,
        body_id: View::u32_le_at(bytes, start.checked_add(tail::BODY_ID)?)?,
        style: View::u32_le_at(bytes, start.checked_add(tail::STYLE)?)?,
        creator,
        features,
        name,
        ordinal,
    };
    Some((record, next))
}

fn text_creator(text: &[u8]) -> Option<u32> {
    let (object, number) = std::str::from_utf8(text).ok()?.split_once('+')?;
    decimal_number::<u32>(number)?;
    decimal_number(object)
}

#[cfg(test)]
mod tests;
