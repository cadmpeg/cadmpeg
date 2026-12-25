// SPDX-License-Identifier: Apache-2.0
//! Body records of `CLSID_JMPartOwner` (`docs/formats/solidedge.md` §12.3).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;

use crate::layout::{
    part_owner_bodies as owner, part_owner_body_count as record_count,
    part_owner_body_entry as entry, part_owner_body_record as record, part_owner_body_tail as tail,
    part_owner_body_zeros as zeros,
};
use crate::psm::{Cluster, TypeTable};

pub(crate) mod older;

/// The object class that holds the body records.
const OWNER_CLASS: &str = "CLSID_JMPartOwner";
/// The record kind of a design body.
pub(crate) const KIND_DESIGN: u8 = 1;
/// The record kind of a construction body.
pub(crate) const KIND_CONSTRUCTION: u8 = 2;
/// The record-form bit that selects the eight zero bytes after the form.
const LONG_FORM: u32 = 0x8000_0000;
/// The record-form bit that states a body name and ordinal.
const NAMED: u32 = 1;
/// The tail flag value for a live-section ASCII-named construction body.
const LIVE_SECTION_FLAG: u8 = 2;
/// The value that follows the last record.
const END: u32 = 15;
/// The value that follows the last record of some synchronous owners.
const END_EXTENDED: u32 = 31;
/// The entries that one byte of the block before the entry table covers.
const ENTRIES_PER_BLOCK_BYTE: usize = 8;

/// The feature objects of one design body record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignBody {
    /// The feature object that created the body.
    pub(crate) creator: u32,
    /// The feature objects that the record lists.
    pub(crate) features: BTreeSet<u32>,
}

/// A creator-to-body entry parsed from a `0x84` owner body record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CreatorBody {
    pub(crate) kind: u8,
    pub(crate) body_id: u32,
    /// True when the record's feature list names any feature besides its creator.
    pub(crate) has_other_features: bool,
}

/// Unique map from creator feature object identifier to its [`CreatorBody`]
/// across all `CLSID_JMPartOwner` objects whose body records use the `0x84` form.
pub(crate) fn creator_body_ids(
    cluster: &Cluster<'_>,
    types: &TypeTable,
) -> BTreeMap<u32, CreatorBody> {
    let mut found: BTreeMap<u32, Option<CreatorBody>> = BTreeMap::new();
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
            found
                .entry(creator)
                .and_modify(|slot| {
                    if *slot != Some(body) {
                        *slot = None;
                    }
                })
                .or_insert(Some(body));
        }
    }
    found
        .into_iter()
        .filter_map(|(creator, body)| body.map(|body| (creator, body)))
        .collect()
}

/// The design body record of a document whose body records state one design
/// body. `None` where no record set reads, or where more than one does.
pub(crate) fn sole_design_body(cluster: &Cluster<'_>, types: &TypeTable) -> Option<DesignBody> {
    let older_form = types.has_legacy_feature_storage();
    let mut sets = cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
        .filter_map(|object| {
            records(object.bytes)
                .map(design_bodies)
                .or_else(|| older_form.then(|| older::records(object.bytes)).flatten())
        });
    let found = sets.next()?;
    if sets.next().is_some() {
        return None;
    }
    let [body] = <[DesignBody; 1]>::try_from(found).ok()?;
    Some(body)
}

/// The offset after the entry table of an owner object. The table starts one
/// byte later for each further eight entries.
fn table_end(bytes: &[u8]) -> Option<usize> {
    let entries = usize::try_from(View::u32_le_at(bytes, owner::ENTRY_COUNT)?).ok()?;
    entries
        .checked_mul(entry::LEN)?
        .checked_add(owner::LEN)?
        .checked_add(
            entries
                .checked_sub(1)
                .map_or(0, |rest| rest / ENTRIES_PER_BLOCK_BYTE),
        )
}

/// The feature object identifiers of the counted list at `at`, and the offset
/// after the list.
fn feature_list(bytes: &[u8], at: usize) -> Option<(BTreeSet<u32>, usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let list = at.checked_add(4)?;
    if count > bytes.len().checked_sub(list)? / 4 {
        return None;
    }
    let features = (0..count)
        .map(|index| View::u32_le_at(bytes, list + index * 4))
        .collect::<Option<_>>()?;
    Some((features, list.checked_add(count.checked_mul(4)?)?))
}

/// Explicit body styles (`body_id -> style_key`) from all `CLSID_JMPartOwner`
/// records in `cluster` where `style != 0`.
pub(crate) fn body_styles(cluster: &Cluster<'_>, types: &TypeTable) -> BTreeMap<u32, u32> {
    let mut styles = BTreeMap::new();
    for record in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
        .filter_map(|object| records(object.bytes))
        .flatten()
        .filter(|record| record.style != 0)
    {
        styles.entry(record.body_id).or_insert(record.style);
    }
    styles
}

/// One body record of `CLSID_JMPartOwner`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Record {
    kind: u8,
    body_id: u32,
    style: u32,
    /// The feature object that created the body. A live-section record states
    /// a name in its place.
    creator: Option<u32>,
    /// The feature objects that the record lists.
    features: BTreeSet<u32>,
}

/// The design bodies of `records`.
fn design_bodies(records: Vec<Record>) -> Vec<DesignBody> {
    records
        .into_iter()
        .filter(|record| record.kind == KIND_DESIGN)
        .filter_map(|record| {
            Some(DesignBody {
                creator: record.creator?,
                features: record.features,
            })
        })
        .collect()
}

/// The body records of one owner object. `None` unless each counted record
/// reads and the records end at [`END`] or [`END_EXTENDED`].
fn records(bytes: &[u8]) -> Option<Vec<Record>> {
    let count_at = table_end(bytes)?.checked_add(record_count::RECORD_COUNT)?;
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let mut at = count_at.checked_add(4)?;
    if count == 0 || count > bytes.len().checked_sub(at)? / (record::LEN + tail::LEN) {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let (record, next) = record_at(bytes, at)?;
        out.push(record);
        at = next;
    }
    matches!(View::u32_le_at(bytes, at)?, END | END_EXTENDED).then_some(out)
}

/// The record at `at` and the offset after it.
fn record_at(bytes: &[u8], at: usize) -> Option<(Record, usize)> {
    let head = bytes.get(at..at.checked_add(record::LEN)?)?;
    if head.get(record::MARKER) != Some(&record::MARKER_VALUE) {
        return None;
    }
    let kind = *head.get(record::KIND)?;
    let form = View::u32_le_at(head, record::FORM)?;
    let skip = if form & LONG_FORM == 0 { 0 } else { zeros::LEN };
    let start = at.checked_add(record::LEN)?.checked_add(skip)?;
    let creator_at = start.checked_add(tail::FEATURE)?;
    let (creator, list_at) = match *bytes.get(start.checked_add(tail::ONE)?)? {
        tail::ONE_VALUE => (
            Some(View::u32_le_at(bytes, creator_at)?),
            start.checked_add(tail::FEATURE_COUNT)?,
        ),
        LIVE_SECTION_FLAG if kind == KIND_CONSTRUCTION => {
            let name = usize::try_from(View::u32_le_at(bytes, creator_at)?).ok()?;
            (None, creator_at.checked_add(4)?.checked_add(name)?)
        }
        _ => return None,
    };
    let (features, end) = feature_list(bytes, list_at)?;
    let value = usize::try_from(View::u32_le_at(bytes, end)?).ok()?;
    let mut next = end.checked_add(4)?;
    if form & NAMED != 0 {
        next = next.checked_add(value.checked_mul(2)?)?.checked_add(4)?;
    }
    let record = Record {
        kind,
        body_id: View::u32_le_at(bytes, start.checked_add(tail::BODY_ID)?)?,
        style: View::u32_le_at(bytes, start.checked_add(tail::STYLE)?)?,
        creator,
        features,
    };
    Some((record, next))
}

#[cfg(test)]
mod tests;
