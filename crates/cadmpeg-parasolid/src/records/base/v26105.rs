// SPDX-License-Identifier: Apache-2.0
//! Schema-26105 field lists: the base-13006 lists with the 26105 edits, and
//! the assumed list of the part-list type 176.

use super::super::{BorrowedField, DataType};
use super::v30100::{pointer, scalar, variable};

pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY,
        19 => &super::v30100::REGION,
        70 => &super::v30100::LIST,
        74 => &super::v30100::POINTER_LIS_BLOCK,
        101 => &WORLD,
        PART_LIST => &PART_LIST_FIELDS,
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}

pub(super) const fn assumes(kind: u16) -> bool {
    kind == PART_LIST
}

pub(super) const MAXIMUM: u16 = 196;

const PART_LIST: u16 = 176;

const PART_LIST_FIELDS: [BorrowedField<'static>; 5] = [
    scalar("n_entries", DataType::Integer),
    scalar("index_map_offset", DataType::Integer),
    pointer("next_block", PART_LIST),
    pointer("reference", 1001),
    variable("entries", DataType::Pointer, 1001),
];

/// Positions in `v30100::BODY`. Schema 26105 has no `mesh`, `polyline`,
/// `boundary_polyline`, or `mesh_offset_data`, and it stores `boundary_mesh`
/// after `vertex`.
const BODY_AT: [usize; 30] = [
    0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 24, 25, 26, 22, 27, 28,
    29, 30, 31, 32,
];

const BODY: [BorrowedField<'static>; 30] = super::select_fields(&super::v30100::BODY, &BODY_AT);

/// Positions in `v30100::WORLD`. Schema 26105 stores `mesh` after
/// `current_id` and has no `polyline` or `mesh_offset_data`.
const WORLD_AT: [usize; 16] = [0, 1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 7, 14, 15, 16];

const WORLD: [BorrowedField<'static>; 16] = super::select_fields(&super::v30100::WORLD, &WORLD_AT);
