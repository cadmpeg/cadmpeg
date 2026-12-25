// SPDX-License-Identifier: Apache-2.0
//! Curve carriers that the visible-body list shows as wire edges.

use std::collections::BTreeSet;

use crate::families::b5::graph::{one_face_on_each_plane, AXIS_SYSTEM_CARRIERS};
use crate::wire::bytes::allocation_reference;
use crate::wire::records::{
    physical_offset as file_offset, ConsolidatedFamily as Family, ConsolidatedFrameFlag as Flag,
    ConsolidatedRecord, SourceExtent,
};

use super::{payload, Allocations, SelectedGroups};

/// The wire edges of the groups that one visible-body list names.
#[derive(Default)]
pub(in crate::families::freeform) struct ShownWires {
    /// File offset of each curve frame that a shown wire edge uses.
    pub(in crate::families::freeform) curves: BTreeSet<usize>,
    /// Named groups that hold more than datums and resolved wire edges.
    pub(in crate::families::freeform) unread_groups: usize,
}

impl ShownWires {
    /// The wires of the groups in `selected`, whose logical source is `bytes`.
    pub(super) fn read(selected: &SelectedGroups, bytes: &[u8], extents: &[SourceExtent]) -> Self {
        let mut shown = Self::default();
        for &start in &selected.groups {
            let curves = group_curves(&selected.allocation, bytes, start).and_then(|curves| {
                curves
                    .into_iter()
                    .map(|start| file_offset(extents, start))
                    .collect::<Option<Vec<_>>>()
            });
            match curves {
                Some(curves) => shown.curves.extend(curves),
                None => shown.unread_groups += 1,
            }
        }
        shown
    }
}

/// Logical start of each curve frame that a wire edge of the group at `start`
/// uses. Points, axis systems, datum faces, and datum edges add no curve. A
/// group with any other member has no reading.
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

/// Whether `faces` are the coordinate planes of the axis system whose group is
/// record `group`.
pub(super) fn is_axis_system(
    alloc: &Allocations,
    bytes: &[u8],
    group: usize,
    faces: &[usize],
) -> bool {
    is_axis_system_group(&alloc.records, group, faces, |face| {
        members(alloc, bytes, face).and_then(|references| references.first().copied())
    })
}

/// Whether `faces` are the coordinate planes of the axis system whose group is
/// record `group`.
pub(in crate::families::freeform) fn is_axis_system_group(
    records: &[ConsolidatedRecord],
    group: usize,
    faces: &[usize],
    mut first_ref: impl FnMut(usize) -> Option<usize>,
) -> bool {
    let Some(start) = group.checked_sub(AXIS_SYSTEM_CARRIERS.len()) else {
        return false;
    };
    records[start..group]
        .iter()
        .all(|record| record.family() == Family::B)
        && records[start..group]
            .iter()
            .map(ConsolidatedRecord::class)
            .eq(AXIS_SYSTEM_CARRIERS)
        && one_face_on_each_plane(&[start, start + 1, start + 2], faces, |&face, &plane| {
            records[face].family() == Family::B
                && records[face].class() == 0x5f
                && records[face].flag() == Flag::Flag03
                && first_ref(face) == Some(plane)
        })
}

/// The leading `(count, payload_offset)` of a counted reference payload.
pub(in crate::families::freeform) fn leading_count(data: &[u8]) -> Option<(usize, usize)> {
    let (count, at) = match *data.first()? {
        0x08 => (usize::from(*data.get(1)?), 2),
        0x18 => (
            usize::from(cadmpeg_core::decode::View::u16_le_at(data, 1)?),
            3,
        ),
        lead => (usize::from(lead.checked_sub(0x80)?), 1),
    };
    (count != 0).then_some((count, at))
}

/// The counted references that start the payload of record `index`.
fn members(alloc: &Allocations, bytes: &[u8], index: usize) -> Option<Vec<usize>> {
    let data = payload(bytes, &alloc.records[index])?;
    let (count, mut at) = leading_count(data)?;
    (0..count)
        .map(|_| alloc.resolve(index, allocation_reference(data, &mut at)?, true))
        .collect()
}

/// The curve frame of a wire edge. A six-field edge names its curve map. A
/// five-field edge names the two endpoint parameters, which name that map.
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
