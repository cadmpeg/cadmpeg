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
/// The extended terminator value observed after synchronous body records.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CreatorEntry {
    creator: u32,
    body: CreatorBody,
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
        for entry in creator_records(object.bytes) {
            found
                .entry(entry.creator)
                .and_modify(|slot| {
                    if *slot != Some(entry.body) {
                        *slot = None;
                    }
                })
                .or_insert(Some(entry.body));
        }
    }
    found
        .into_iter()
        .filter_map(|(creator, value)| value.map(|entry| (creator, entry)))
        .collect()
}

/// Creator entries parsed from one owner object.
/// Skips `kind=2, flag=2` live-section records and accepts terminator `15` or
/// `31`; rejects the record set on any unrecognized record header, flag, or
/// terminator.
fn creator_records(bytes: &[u8]) -> Vec<CreatorEntry> {
    let Some(count_at) =
        table_end(bytes).and_then(|end| end.checked_add(record_count::RECORD_COUNT))
    else {
        return Vec::new();
    };
    let Some(count) = View::u32_le_at(bytes, count_at).and_then(|c| usize::try_from(c).ok()) else {
        return Vec::new();
    };
    let Some(mut at) = count_at.checked_add(4) else {
        return Vec::new();
    };
    let Some(rem) = bytes.len().checked_sub(at) else {
        return Vec::new();
    };
    if count == 0 || count > rem / (record::LEN + tail::LEN) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let Some((entry, next)) = creator_record_at(bytes, at) else {
            return Vec::new();
        };
        if let Some(item) = entry {
            out.push(item);
        }
        at = next;
    }
    match View::u32_le_at(bytes, at) {
        Some(END | END_EXTENDED) => out,
        _ => Vec::new(),
    }
}

/// Offset immediately after the body record tail value and optional name/ordinal.
fn record_tail_end(bytes: &[u8], form: u32, end: usize) -> Option<usize> {
    let value = usize::try_from(View::u32_le_at(bytes, end)?).ok()?;
    let mut next = end.checked_add(4)?;
    if form & NAMED != 0 {
        next = next.checked_add(value.checked_mul(2)?)?.checked_add(4)?;
    }
    Some(next)
}

/// One `0x84` body record for creator lookup: `Some(entry)` for `flag == 1`
/// design or construction records, `None` for skipped live-section records
/// (`kind == 2`, `flag == 2`), and the next offset.
fn creator_record_at(bytes: &[u8], at: usize) -> Option<(Option<CreatorEntry>, usize)> {
    let head = bytes.get(at..at.checked_add(record::LEN)?)?;
    if head.get(record::MARKER) != Some(&record::MARKER_VALUE) {
        return None;
    }
    let kind = *head.get(record::KIND)?;
    let form = View::u32_le_at(head, record::FORM)?;
    let skip = if form & LONG_FORM == 0 { 0 } else { zeros::LEN };
    let start = at.checked_add(record::LEN)?.checked_add(skip)?;
    let body_id = View::u32_le_at(bytes, start.checked_add(tail::BODY_ID)?)?;
    let flag = *bytes.get(start.checked_add(tail::ONE)?)?;
    if flag == tail::ONE_VALUE {
        let creator = View::u32_le_at(bytes, start.checked_add(tail::FEATURE)?)?;
        let (features, end) = feature_list(bytes, start.checked_add(tail::FEATURE_COUNT)?)?;
        let next = record_tail_end(bytes, form, end)?;
        let has_other_features = features.iter().any(|&feature| feature != creator);
        let item = matches!(kind, KIND_DESIGN | KIND_CONSTRUCTION).then_some(CreatorEntry {
            creator,
            body: CreatorBody {
                kind,
                body_id,
                has_other_features,
            },
        });
        Some((item, next))
    } else if kind == KIND_CONSTRUCTION && flag == LIVE_SECTION_FLAG {
        let name_at = start.checked_add(tail::FEATURE)?;
        let name_len = usize::try_from(View::u32_le_at(bytes, name_at)?).ok()?;
        let list_at = name_at.checked_add(4)?.checked_add(name_len)?;
        let (_, end) = feature_list(bytes, list_at)?;
        let next = record_tail_end(bytes, form, end)?;
        Some((None, next))
    } else {
        None
    }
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
    for object in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
    {
        if let Some(found) = parse_records(object.bytes) {
            for record in found {
                if record.style != 0 {
                    styles.entry(record.body_id).or_insert(record.style);
                }
            }
        }
    }
    styles
}

/// One parsed body record of `CLSID_JMPartOwner`.
struct Record {
    body_id: u32,
    style: u32,
    design: Option<DesignBody>,
}

/// The design body records of one owner object. The record count follows the
/// entry table. `None` unless the counted records end at [`END`].
fn records(bytes: &[u8]) -> Option<Vec<DesignBody>> {
    Some(
        parse_records(bytes)?
            .into_iter()
            .filter_map(|record| record.design)
            .collect(),
    )
}

/// All body records of one owner object. `None` unless the counted records end
/// at [`END`].
fn parse_records(bytes: &[u8]) -> Option<Vec<Record>> {
    let count_at = table_end(bytes)?.checked_add(record_count::RECORD_COUNT)?;
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let mut at = count_at.checked_add(4)?;
    if count == 0 || count > bytes.len().checked_sub(at)? / (record::LEN + tail::LEN) {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let (record, next) = parse_record_at(bytes, at)?;
        out.push(record);
        at = next;
    }
    (View::u32_le_at(bytes, at)? == END).then_some(out)
}

/// The record at `at` and the offset after it.
fn parse_record_at(bytes: &[u8], at: usize) -> Option<(Record, usize)> {
    let head = bytes.get(at..at.checked_add(record::LEN)?)?;
    if head.get(record::MARKER) != Some(&record::MARKER_VALUE) {
        return None;
    }
    let form = View::u32_le_at(head, record::FORM)?;
    let skip = if form & LONG_FORM == 0 { 0 } else { zeros::LEN };
    let start = at.checked_add(record::LEN)?.checked_add(skip)?;
    if bytes.get(start.checked_add(tail::ONE)?) != Some(&tail::ONE_VALUE) {
        return None;
    }
    let body_id = View::u32_le_at(bytes, start.checked_add(tail::BODY_ID)?)?;
    let style = View::u32_le_at(bytes, start.checked_add(tail::STYLE)?)?;
    let creator = View::u32_le_at(bytes, start.checked_add(tail::FEATURE)?)?;
    let (features, end) = feature_list(bytes, start.checked_add(tail::FEATURE_COUNT)?)?;
    let next = record_tail_end(bytes, form, end)?;
    let design =
        (head.get(record::KIND) == Some(&KIND_DESIGN)).then_some(DesignBody { creator, features });
    Some((
        Record {
            body_id,
            style,
            design,
        },
        next,
    ))
}

#[cfg(test)]
mod tests;
