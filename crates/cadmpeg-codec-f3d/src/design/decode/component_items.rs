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
use crate::metastream::{MetaStream, PrimaryRecordFrame};
use crate::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::component_item::{
    can_change_bodies, DesignComponentItem, COLLECTION_REFERENCE,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;

pub(super) const PCB: &str = "B0EEF272-DF39-419E-905C-38FDB5032817";
pub(super) const COMPONENT_RECORD: &str = "5D15E992-1E93-4D79-A553-10D2624148AE";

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

/// Whether a marked reference to one of `targets` stands anywhere in `bytes`.
pub(super) fn names_any(bytes: &[u8], targets: &HashSet<u64>) -> bool {
    (0..bytes.len()).any(|at| {
        bytes.get(at) == Some(&1)
            && at
                .checked_add(1)
                .and_then(|target| View::u64_le_at(bytes, target))
                .is_some_and(|target| targets.contains(&target))
    })
}

/// The items that component records name.
#[derive(Default)]
struct Created {
    /// The item of each record, at its offset in the stream, by owner
    /// collection. `None` for a collection that several records name.
    items: HashMap<u32, Option<Located<u32>>>,
    /// A record that does not read names a PCB item.
    unread: bool,
}

/// A record of the component type.
struct Record<'a> {
    /// The record has the module and the version that [`component_record`]
    /// reads.
    known: bool,
    bytes: &'a [u8],
    /// Where the record starts in the stream, and its paired header in the
    /// record.
    start: usize,
    paired: usize,
}

/// The items that `records` name, where `pcb` are the PCB items.
fn created<'a>(records: impl Iterator<Item = Record<'a>>, pcb: &HashSet<u64>) -> Created {
    let mut created = Created::default();
    for record in records {
        let read = component_record(record.bytes, record.paired)
            .filter(|_| record.known)
            .and_then(|(item, collection)| {
                let offset = u64_from_index(record.start).checked_add(item.offset)?;
                Some((Located { offset, ..item }, collection))
            });
        let Some((item, collection)) = read else {
            created.unread |= names_any(record.bytes, pcb);
            continue;
        };
        created
            .items
            .entry(collection)
            .and_modify(|found| *found = None)
            .or_insert(Some(item));
    }
    created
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

/// The PCB items that create components of one Design stream.
#[derive(Default)]
pub(super) struct CreatingItems {
    /// The item, by the owner collection of its component.
    items: HashMap<u32, u32>,
}

impl CreatingItems {
    /// The items that the component records of the stream `bytes` name.
    pub(super) fn read(
        bytes: &[u8],
        meta: &MetaStream,
        frames: &HashMap<u64, PrimaryRecordFrame>,
    ) -> Self {
        let pcb = meta
            .types
            .iter()
            .filter(|row| registered(row, PCB, &[1, 2]))
            .flat_map(|row| row.entities.values().copied())
            .collect::<HashSet<_>>();
        if pcb.is_empty() {
            return Self::default();
        }
        let records = meta
            .types
            .iter()
            .filter(|row| {
                row.type_guid
                    .as_str()
                    .eq_ignore_ascii_case(COMPONENT_RECORD)
            })
            .flat_map(|row| row.entities.values().map(move |entity| (row, entity)))
            .filter_map(|(row, entity)| {
                let frame = frames.get(entity)?;
                Some(Record {
                    known: registered(row, COMPONENT_RECORD, &[1]),
                    bytes: bytes.get(frame.start..frame.end)?,
                    start: frame.start,
                    paired: frame.member_end.checked_sub(frame.start)?,
                })
            });
        let items = created(records, &pcb)
            .items
            .into_iter()
            .filter_map(|(collection, item)| Some((collection, item?.value)))
            .filter(|(_, item)| pcb.contains(&u64::from(*item)))
            .collect();
        Self { items }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The item that creates the component of the scope at `frame`.
    pub(super) fn of_scope(&self, bytes: &[u8], frame: PrimaryRecordFrame) -> Option<u64> {
        if self.is_empty() {
            return None;
        }
        let paired = bytes.get(frame.member_end..frame.end)?;
        let (collection, _) = local(paired, COLLECTION_REFERENCE)?;
        self.items.get(&collection).copied().map(u64::from)
    }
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
        let records = frames
            .iter()
            .filter(|frame| {
                frame
                    .design_type
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(COMPONENT_RECORD)
            })
            .filter_map(|frame| {
                Some(Record {
                    known: registered(frame.design_type, COMPONENT_RECORD, &[1]),
                    bytes: bytes.get(frame.start..frame.end)?,
                    start: frame.start,
                    paired: frame.member_end.checked_sub(frame.start)?,
                })
            });
        let placed = super::body_consumers::removals_of_listed_items(bytes, &meta)?;
        mark(
            view,
            &crate::ids::native_scope(&entry.name),
            &created(records, &items),
            (&items, &placed),
            scopes,
        );
    }
    Ok(())
}

/// Marks each of `scopes` in `stream`, whose bytes are `view`, with the item
/// that `created` holds for its owner collection where that is one of `pcb`.
/// A scope whose collection does not read, or whose component can be that of
/// a PCB item and has no one record, is marked as unread, also where its frame
/// names an owner, which can be no timeline item. The scopes `placed` belong to
/// timeline items of their own and are not marked.
fn mark(
    view: View<'_>,
    stream: &str,
    created: &Created,
    (pcb, placed): (&HashSet<u64>, &HashSet<u64>),
    scopes: &mut [DesignParameterScope],
) {
    for scope in scopes
        .iter_mut()
        .filter(|scope| crate::ids::native_stream(&scope.id) == Some(stream))
        .filter(|scope| !placed.contains(&u64::from(scope.record_index)))
    {
        let Some(at) = usize::try_from(scope.paired_byte_offset())
            .ok()
            .and_then(|paired| paired.checked_add(COLLECTION_REFERENCE))
        else {
            continue;
        };
        let changes = can_change_bodies(scope);
        let collection = local(view.window(), at)
            .zip(at.checked_add(1))
            .map(|((value, _), at)| Located {
                value,
                offset: u64_from_index(at),
            });
        let Some(collection) = collection else {
            scope.component_unread |= changes;
            continue;
        };
        match created.items.get(&collection.value) {
            Some(Some(item)) if pcb.contains(&u64::from(item.value)) => {
                scope.component_item = Some(DesignComponentItem {
                    item: *item,
                    collection,
                });
                scope.component_unread = false;
            }
            Some(Some(_)) => {}
            Some(None) => scope.component_unread |= changes,
            None => scope.component_unread |= changes && created.unread,
        }
    }
}

#[cfg(test)]
mod tests;
