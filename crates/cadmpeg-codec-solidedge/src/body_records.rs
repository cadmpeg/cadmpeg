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
const KIND_DESIGN: u8 = 1;
/// The record-form bit that selects the eight zero bytes after the form.
const LONG_FORM: u32 = 0x8000_0000;
/// The record-form bit that states a body name and ordinal.
const NAMED: u32 = 1;
/// The value that follows the last record.
const END: u32 = 15;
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

/// Offset of `body_id` (`u32`, little-endian) in `part_owner_body_tail` (§12.3).
const TAIL_BODY_ID: usize = 0;
/// Offset of `style` (`u32`, little-endian) in `part_owner_body_tail` (§12.3).
const TAIL_STYLE: usize = 4;

/// Explicit body styles (`body_id -> style_key`) from all `CLSID_JMPartOwner`
/// records in `cluster` where `style != 0`.
pub(crate) fn body_styles(cluster: &Cluster<'_>, types: &TypeTable) -> BTreeMap<u32, u32> {
    let mut styles = BTreeMap::new();
    for object in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(OWNER_CLASS))
    {
        if let Some(found) = record_styles(object.bytes) {
            for (body_id, style) in found {
                styles.entry(body_id).or_insert(style);
            }
        }
    }
    styles
}

/// The `(body_id, style)` pairs of one owner object where `style != 0`.
fn record_styles(bytes: &[u8]) -> Option<Vec<(u32, u32)>> {
    let count_at = table_end(bytes)?.checked_add(record_count::RECORD_COUNT)?;
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let mut at = count_at.checked_add(4)?;
    if count == 0 || count > bytes.len().checked_sub(at)? / (record::LEN + tail::LEN) {
        return None;
    }
    let mut found = Vec::new();
    for _ in 0..count {
        let (body_id, style, next) = record_style_at(bytes, at)?;
        if style != 0 {
            found.push((body_id, style));
        }
        at = next;
    }
    (View::u32_le_at(bytes, at)? == END).then_some(found)
}

/// The `(body_id, style)` and next offset of the record at `at`.
fn record_style_at(bytes: &[u8], at: usize) -> Option<(u32, u32, usize)> {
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
    let body_id = View::u32_le_at(bytes, start.checked_add(TAIL_BODY_ID)?)?;
    let style = View::u32_le_at(bytes, start.checked_add(TAIL_STYLE)?)?;
    let (_, end) = feature_list(bytes, start.checked_add(tail::FEATURE_COUNT)?)?;
    let value = usize::try_from(View::u32_le_at(bytes, end)?).ok()?;
    let mut next = end.checked_add(4)?;
    if form & NAMED != 0 {
        next = next.checked_add(value.checked_mul(2)?)?.checked_add(4)?;
    }
    Some((body_id, style, next))
}

/// The design body records of one owner object. The record count follows the
/// entry table. `None` unless the counted records end at [`END`].
fn records(bytes: &[u8]) -> Option<Vec<DesignBody>> {
    let count_at = table_end(bytes)?.checked_add(record_count::RECORD_COUNT)?;
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let mut at = count_at.checked_add(4)?;
    if count == 0 || count > bytes.len().checked_sub(at)? / (record::LEN + tail::LEN) {
        return None;
    }
    let mut design = Vec::new();
    for _ in 0..count {
        let (body, next) = record_at(bytes, at)?;
        design.extend(body);
        at = next;
    }
    (View::u32_le_at(bytes, at)? == END).then_some(design)
}

/// The record at `at`: its design body, if it is one, and the offset after it.
fn record_at(bytes: &[u8], at: usize) -> Option<(Option<DesignBody>, usize)> {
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
    let creator = View::u32_le_at(bytes, start.checked_add(tail::FEATURE)?)?;
    let (features, end) = feature_list(bytes, start.checked_add(tail::FEATURE_COUNT)?)?;
    let value = usize::try_from(View::u32_le_at(bytes, end)?).ok()?;
    let mut next = end.checked_add(4)?;
    if form & NAMED != 0 {
        // The name, then the body ordinal.
        next = next.checked_add(value.checked_mul(2)?)?.checked_add(4)?;
    }
    let design =
        (head.get(record::KIND) == Some(&KIND_DESIGN)).then_some(DesignBody { creator, features });
    Some((design, next))
}

#[cfg(test)]
mod tests;
