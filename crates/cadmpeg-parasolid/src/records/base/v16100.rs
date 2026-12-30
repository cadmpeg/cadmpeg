// SPDX-License-Identifier: Apache-2.0
//! Field lists of schemas 14000 to 16100: the base-13006 lists with the
//! schema-30100 LIST list.

use super::super::BorrowedField;

pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        70 => &super::v30100::LIST,
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}
