// SPDX-License-Identifier: Apache-2.0
//! The PCB item that creates the component of a scope.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::meta::{metadata_for_bulk_stream, scan_design_primary_frames};
use crate::bytes::take_reference;
use crate::container::ContainerScan;
use crate::layout::component_record_with_item as layout;
use crate::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::component_item::{DesignComponentItem, COLLECTION_REFERENCE};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;

const PCB: &str = "B0EEF272-DF39-419E-905C-38FDB5032817";
const COMPONENT_RECORD: &str = "5D15E992-1E93-4D79-A553-10D2624148AE";

pub(super) fn registered(row: &SegmentTypeData, guid: &str, versions: &[u32]) -> bool {
    row.type_guid.as_str().eq_ignore_ascii_case(guid)
        && versions.contains(&row.version)
        && row.module == DESIGN_MODULE_FUSION
}

/// The record index of the local reference at `at` in `bytes`, and where the
/// reference ends.
pub(super) fn local(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut end = at;
    let (target, _) = take_reference(bytes, &mut end)?.into_local()?;
    let target = u32::try_from(target).ok().filter(|target| *target != 0)?;
    Some((target, end))
}

pub(super) fn zeros(bytes: &[u8], at: usize, len: usize) -> bool {
    at.checked_add(len)
        .and_then(|end| bytes.get(at..end))
        .is_some_and(|reserved| reserved.iter().all(|byte| *byte == 0))
}

/// The item and the owner collection that the component record `record`
/// names, where its paired header starts at `paired`. The item is at its
/// offset in the record.
fn component_record(record: &[u8], paired: usize) -> Option<(Located<u32>, u32)> {
    let header = crate::layout::indexed_design_record_header::LEN;
    if !zeros(record, header, layout::MARKER.checked_sub(header)?)
        || record.get(layout::MARKER) != Some(&layout::MARKER_VALUE)
    {
        return None;
    }
    let (_, after) = local(record, layout::AGGREGATE_REFERENCE)?;
    let timestamps = [2, 3]
        .into_iter()
        .filter_map(|flags| after.checked_add(flags))
        .find(|at| record.get(*at) == Some(&1))?;
    let (_, at) = local(record, timestamps)?;
    let (item, after) = local(record, at)?;
    if !zeros(record, after, 1) || after.checked_add(1)? != paired {
        return None;
    }
    if !zeros(record, paired.checked_add(header)?, 8) {
        return None;
    }
    let (collection, end) = local(record, paired.checked_add(COLLECTION_REFERENCE)?)?;
    (end == record.len()).then_some((
        Located {
            value: item,
            offset: u64_from_index(at.checked_add(1)?),
        },
        collection,
    ))
}

/// Marks each scope whose owner collection belongs to a component that a PCB
/// item creates with that item.
pub(crate) fn mark_component_items(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
) -> Result<(), CodecError> {
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let items = meta
            .types
            .iter()
            .filter(|row| registered(row, PCB, &[1, 2]))
            .flat_map(|row| row.entities.values().copied())
            .collect::<HashSet<_>>();
        if items.is_empty() {
            continue;
        }
        let Ok(frames) = scan_design_primary_frames(scan, &entry.name, &meta) else {
            continue;
        };
        let view = scan
            .entry_view(&entry.name)
            .ok_or_else(|| CodecError::malformed(format_args!("entry {} not found", entry.name)))?;
        let bytes = view.window();
        let mut created = HashMap::<u32, Option<Located<u32>>>::new();
        for frame in frames
            .iter()
            .filter(|frame| registered(frame.design_type, COMPONENT_RECORD, &[1]))
        {
            let Some((item, collection)) = bytes
                .get(frame.start..frame.end)
                .zip(frame.member_end.checked_sub(frame.start))
                .and_then(|(record, paired)| component_record(record, paired))
                .filter(|(item, _)| items.contains(&u64::from(item.value)))
            else {
                continue;
            };
            let item = u64_from_index(frame.start)
                .checked_add(item.offset)
                .map(|offset| Located { offset, ..item });
            created
                .entry(collection)
                .and_modify(|found| *found = None)
                .or_insert(item);
        }
        mark(
            view,
            &crate::ids::native_scope(&entry.name),
            &created,
            scopes,
        );
    }
    Ok(())
}

/// Marks each of `scopes` in `stream`, whose bytes are `view`, with the item
/// that `created` holds for its owner collection.
fn mark(
    view: View<'_>,
    stream: &str,
    created: &HashMap<u32, Option<Located<u32>>>,
    scopes: &mut [DesignParameterScope],
) {
    for scope in scopes
        .iter_mut()
        .filter(|scope| crate::ids::native_stream(&scope.id) == Some(stream))
    {
        let Some(at) = usize::try_from(scope.paired_byte_offset())
            .ok()
            .and_then(|paired| paired.checked_add(COLLECTION_REFERENCE))
        else {
            continue;
        };
        scope.component_item = local(view.window(), at).and_then(|(collection, _)| {
            Some(DesignComponentItem {
                item: (*created.get(&collection)?)?,
                collection: Located {
                    value: collection,
                    offset: u64_from_index(at.checked_add(1)?),
                },
            })
        });
    }
}

#[cfg(test)]
mod tests;
