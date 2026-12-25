// SPDX-License-Identifier: Apache-2.0
mod class_296;
mod coil;
mod distance_tail;
mod extent;
mod reference_forms;

mod current_target;

use crate::design::decode::scopes::parameter_scope::parse_parameter_scope;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::lp_utf16;

/// Append the label, the fixed tail and the paired header that close a
/// synthetic scope record.
fn close_scope_record(
    bytes: &mut Vec<u8>,
    label: &str,
    tail_len: usize,
    previous_state_at: usize,
    paired_class_tag: [u8; 3],
    record_index: u32,
) {
    lp_utf16(bytes, label);
    let mut tail = vec![0; tail_len];
    tail[0..4].copy_from_slice(&1u32.to_le_bytes());
    tail[previous_state_at..previous_state_at + 4].copy_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&tail);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&paired_class_tag);
    bytes.extend_from_slice(&record_index.to_le_bytes());
}

/// Parse the scope record at the start of `bytes`.
fn parse_scope_at_start(
    bytes: &[u8],
    record_index: u32,
    class_tag: &str,
) -> Option<DesignParameterScope> {
    parse_parameter_scope(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        record_index,
        &crate::records::references::DesignClassTag::try_from(class_tag.to_owned()).unwrap(),
        0,
    )
    .unwrap()
}

/// The side extents that a shifted prologue states.
struct ShiftedSides {
    discriminators: [u32; 2],
    offsets: [u64; 2],
    extent: DesignExtrudeExtent,
}

/// The solid `LegacyShifted` prologue whose fixed block starts with the
/// operation word at `operation_at`.
fn legacy_shifted(
    operation_at: u64,
    operation: DesignExtrudeOperation,
    direction_face_extend_values: [u32; 2],
    direction_reversed: bool,
    start: DesignExtrudeStart,
    sides: &ShiftedSides,
) -> DesignExtrudePrologue {
    DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        operation,
        operation_offset: operation_at,
        direction_face_extend_values,
        side_extent_discriminators: sides.discriminators,
        side_extent_discriminator_offsets: sides.offsets,
        extent: Some(sides.extent),
        distance_tail: None,
        direction_face_extend_offsets: [operation_at + 4, operation_at + 8],
        direction_reversed,
        direction_reversed_offset: operation_at + 12,
        solid_operation: true,
        solid_operation_offset: operation_at + 13,
        start,
        start_offset: operation_at + 14,
    }
}
