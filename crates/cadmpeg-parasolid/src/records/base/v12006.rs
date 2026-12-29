// SPDX-License-Identifier: Apache-2.0
//! Field lists of schema `12006`: the base-11004 lists with the two-field
//! base-13006 `CURVE_DATA` (135) list (`self_int` and `analytic_form`).

use super::super::BorrowedField;

pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    match kind {
        135 => super::fields(super::BaseVersion::V13006, kind),
        _ => super::fields(super::BaseVersion::V11004, kind),
    }
}

pub(super) const fn assumes(kind: u16) -> bool {
    kind == 135
}
