// SPDX-License-Identifier: Apache-2.0
//! Curve carriers that the visible-body list shows as wire edges.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;

use crate::families::b5::graph::{one_face_on_each_plane, AXIS_SYSTEM_CARRIERS};
use crate::wire::bytes::{allocation_reference, leading_count};
use crate::wire::records::{ConsolidatedFrameFlag as Flag, ConsolidatedRecord, LogicalExtents};

use super::{payload, Allocations, SelectedGroups};

#[derive(Default)]
pub(in crate::families::freeform) struct ShownWires {
    pub(in crate::families::freeform) curves: BTreeSet<usize>,
    pub(in crate::families::freeform) unread_groups: usize,
}

impl ShownWires {
    pub(super) fn read(
        selected: &SelectedGroups,
        bytes: &[u8],
        extents: &LogicalExtents,
    ) -> Result<Self, CodecError> {
        let mut shown = Self::default();
        for &start in &selected.groups {
            let curves = group_curves(&selected.allocation, bytes, start).and_then(|curves| {
                curves
                    .into_iter()
                    .map(|start| extents.physical(start))
                    .collect::<Option<Vec<_>>>()
            });
            match curves {
                Some(curves) => shown.curves.extend(curves),
                None => {
                    shown.unread_groups = shown.unread_groups.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("CATIA unread wire group count overflow")
                    })?;
                }
            }
        }
        Ok(shown)
    }
}

fn group_curves(alloc: &Allocations, bytes: &[u8], start: usize) -> Option<Vec<usize>> {
    let group = alloc
        .records
        .binary_search_by_key(&start, |record| record.source_range().start)
        .ok()?;
    let mut curves = Vec::new();
    for member in members(alloc, bytes, group)? {
        match alloc.records[member].class() {
            0x5d | 0x64 => {}
            0x5c => {
                for edge in members(alloc, bytes, member)? {
                    let frame = &alloc.records[edge];
                    if frame.class() != 0x5e {
                        return None;
                    }
                    if frame.flag() != Flag::Flag83 {
                        let curve = edge_curve(alloc, bytes, edge)?;
                        curves.push(alloc.records[curve].source_range().start);
                    }
                }
            }
            0x61 => {
                let faces = members(alloc, bytes, member)?;
                let datum = faces.iter().all(|&face| {
                    let frame = &alloc.records[face];
                    frame.class() == 0x5f && frame.flag() == Flag::Flag83
                });
                if !datum && !is_axis_system(alloc, bytes, group, &faces) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(curves)
}

pub(super) fn is_axis_system(
    alloc: &Allocations,
    bytes: &[u8],
    group: usize,
    faces: &[usize],
) -> bool {
    let Some(start) = axis_system_carrier_start(&alloc.records, group) else {
        return false;
    };
    is_axis_system_group(&alloc.records, start, faces, |face| {
        members(alloc, bytes, face).and_then(|references| references.first().copied())
    })
}

pub(in crate::families::freeform) fn axis_system_carrier_start(
    records: &[ConsolidatedRecord],
    group: usize,
) -> Option<usize> {
    let start = group.checked_sub(AXIS_SYSTEM_CARRIERS.len())?;
    (records[start..group]
        .iter()
        .all(|record| record.family() == crate::wire::records::ConsolidatedFamily::B)
        && records[start..group]
            .iter()
            .map(ConsolidatedRecord::class)
            .eq(AXIS_SYSTEM_CARRIERS))
    .then_some(start)
}

pub(in crate::families::freeform) fn is_axis_system_group(
    records: &[ConsolidatedRecord],
    carrier_start: usize,
    faces: &[usize],
    mut first_ref: impl FnMut(usize) -> Option<usize>,
) -> bool {
    use crate::wire::records::ConsolidatedFamily as Family;
    let (Some(second), Some(third)) = (carrier_start.checked_add(1), carrier_start.checked_add(2))
    else {
        return false;
    };
    one_face_on_each_plane(&[carrier_start, second, third], faces, |&face, &plane| {
        records[face].family() == Family::B
            && records[face].class() == 0x5f
            && records[face].flag() == Flag::Flag03
            && first_ref(face) == Some(plane)
    })
}

fn members(alloc: &Allocations, bytes: &[u8], index: usize) -> Option<Vec<usize>> {
    let data = payload(bytes, &alloc.records[index])?;
    let (count, mut at) = leading_count(data)?;
    (0..count)
        .map(|_| alloc.resolve(index, allocation_reference(data, &mut at)?, true))
        .collect()
}

fn edge_curve(alloc: &Allocations, bytes: &[u8], edge: usize) -> Option<usize> {
    let data = payload(bytes, &alloc.records[edge])?;
    let mut at = 0;
    let mut fields = Vec::new();
    while at < data.len() {
        fields.push(allocation_reference(data, &mut at)?);
    }
    let map = match *fields.as_slice() {
        [map, _, _, _, _, _] => alloc.resolve(edge, map, true)?,
        [_, _, start, end, _] => {
            let map_of = |reference| {
                let parameter = alloc.resolve(edge, reference, true)?;
                if alloc.records[parameter].class() != 0x06 {
                    return None;
                }
                members(alloc, bytes, parameter)?.first().copied()
            };
            let map = map_of(start)?;
            if map_of(end)? != map {
                return None;
            }
            map
        }
        _ => return None,
    };
    if alloc.records[map].class() != 0x24 {
        return None;
    }
    let &[curve] = members(alloc, bytes, map)?.as_slice() else {
        return None;
    };
    matches!(alloc.records[curve].class(), 0x0e | 0x0f | 0x16).then_some(curve)
}
