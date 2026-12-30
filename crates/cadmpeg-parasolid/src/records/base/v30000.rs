// SPDX-License-Identifier: Apache-2.0
//! Schema-30000 field lists: the base-13006 lists with the 30000 edits.
//!
//! Assembly, body, and world are the schema-30100 lists without the trailing
//! `mesh_offset_data` field. The other kinds are the schema-30100 lists.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::BorrowedField;

pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    use super::v30100::{ASSEMBLY, BODY, WORLD};
    Some(match kind {
        10 => ASSEMBLY.split_last()?.1,
        12 => BODY.split_last()?.1,
        101 => WORLD.split_last()?.1,
        19 | 38 | 41 | 70 | 74 | 204 => return super::v30100::fields(kind),
        kind if assumes(kind) => return super::v30100::fields(kind),
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}

pub(super) const fn assumes(kind: u16) -> bool {
    matches!(kind, 185 | 189..=193 | 200 | 201)
}

pub(super) const MAXIMUM: u16 = 205;
