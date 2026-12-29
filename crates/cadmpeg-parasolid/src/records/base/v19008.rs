// SPDX-License-Identifier: Apache-2.0
//! Field lists of schema `19008`: the base-13006 lists with the 27-field
//! `BODY` (12) carrying the index-map trailer and the schema-30100 `LIST` (70)
//! and `POINTER_LIS_BLOCK` (74) lists.

use super::super::BorrowedField;

pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY,
        70 => &super::v30100::LIST,
        74 => &super::v30100::POINTER_LIS_BLOCK,
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}

pub(super) const fn assumes(kind: u16) -> bool {
    matches!(kind, 12 | 70 | 74)
}

/// Positions in `v30100::BODY`. Schema 19008 omits `mesh`, `polyline`,
/// `boundary_mesh`, `boundary_polyline`, `child`, `lowest_node_id`, and
/// `mesh_offset_data`.
const BODY_AT: [usize; 27] = [
    0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 24, 25, 26, 27, 28, 29,
    30,
];

const BODY: [BorrowedField<'static>; 27] = super::select_fields(&super::v30100::BODY, &BODY_AT);
