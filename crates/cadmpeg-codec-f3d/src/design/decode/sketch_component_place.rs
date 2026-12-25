// SPDX-License-Identifier: Apache-2.0
//! The placement in the root component that a sketch container stores for the
//! component of its Sketch
//! ([spec, Records of a Sketch item](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#records-of-a-sketch-item)).

use cadmpeg_core::decode::View;

use super::sketch::{parse_genesis_entity_header, parse_settled_entity_header};
use crate::bytes::{lp_utf16_bounded_view, matrix_rows_at, take_reference, Reference};
use crate::layout::sketch_item_container_placed_words as words;
use crate::metastream::IndexedRecordOffsets;
use crate::records::sketch_placement::SketchPlacementMatrix;

/// Whether `u8 1` stands before the relation run and before the
/// dimension-frame run, in each form of the container.
const RUN_MARKERS: [[bool; 2]; 3] = [[true, true], [true, false], [false, false]];
/// Offset of the base-record slot of a container that stores no entity name.
const UNNAMED_BASE_RECORD: usize = 21;
/// Bytes of the base-record slot.
const BASE_RECORD_LEN: usize = 8;
/// Code units of the GUID that ends a container without an entity name.
const GUID_UNITS: usize = 36;

/// The placement that the container of the Sketch entity `sketch` stores for
/// its component, where it is not the identity.
pub(crate) fn component_placement(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    sketch: u64,
) -> Option<SketchPlacementMatrix> {
    let index = u32::try_from(sketch).ok()?;
    records
        .frames(index)
        .find_map(|(start, end)| container_placement(bytes.get(start..end)?))
}

/// The placement in `record`, the primary record of a sketch container.
fn container_placement(record: &[u8]) -> Option<SketchPlacementMatrix> {
    let named = parse_genesis_entity_header(record, 0)
        .or_else(|| parse_settled_entity_header(record, 0))
        .map(|header| header.end);
    let base_record = match named {
        Some(end) => end,
        None if record.get(11..UNNAMED_BASE_RECORD)? == [0; 10] => UNNAMED_BASE_RECORD,
        None => return None,
    };
    let runs = base_record.checked_add(BASE_RECORD_LEN)?;
    RUN_MARKERS
        .into_iter()
        .find_map(|markers| placement_after_runs(record, runs, markers))
}

fn placement_after_runs(
    record: &[u8],
    runs: usize,
    markers: [bool; 2],
) -> Option<SketchPlacementMatrix> {
    let mut at = runs;
    for marked in markers {
        if marked {
            take_one(record, &mut at)?;
        }
        take_run(record, &mut at)?;
    }
    let byte = |field: usize| record.get(at.checked_add(field)?).copied();
    if byte(words::ZERO_BYTE)? != words::ZERO_BYTE_VALUE
        || View::u32_le_at(record, at + words::WORD)? > 1
        || byte(words::FLAG)? > 1
        || byte(words::IDENTITY_MARKER)? != words::IDENTITY_MARKER_VALUE
    {
        return None;
    }
    let rows = matrix_rows_at(record, at + words::COMPONENT_PLACEMENT)?;
    let mut at = at + words::X_COUNT;
    take_run(record, &mut at)?;
    take_reference(record, &mut at)?;
    take_one(record, &mut at)?;
    take_local(record, &mut at)?;
    if !closes(record.get(at..)?) {
        return None;
    }
    SketchPlacementMatrix::try_from(rows).ok()
}

/// Whether `tail` ends a container after its Sketch scope reference.
fn closes(tail: &[u8]) -> bool {
    let Some((0, rest)) = tail.split_first() else {
        return false;
    };
    let end = lp_utf16_bounded_view(rest, 0, GUID_UNITS..=GUID_UNITS).map_or(0, |(_, end)| end);
    rest.get(end..) == Some(&[0, 1, 1][..])
}

fn take_one(record: &[u8], at: &mut usize) -> Option<()> {
    if record.get(*at) != Some(&1) {
        return None;
    }
    *at += 1;
    Some(())
}

/// Take a u32 count and that many same-segment references.
fn take_run(record: &[u8], at: &mut usize) -> Option<()> {
    let count = View::u32_le_at(record, *at)?;
    *at += size_of::<u32>();
    for _ in 0..count {
        take_local(record, at)?;
    }
    Some(())
}

fn take_local(record: &[u8], at: &mut usize) -> Option<()> {
    match take_reference(record, at)? {
        Reference::Local { .. } => Some(()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
