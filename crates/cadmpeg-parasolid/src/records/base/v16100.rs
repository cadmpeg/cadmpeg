// SPDX-License-Identifier: Apache-2.0
//! Schema-16100 field lists: the base-13006 lists with the schema-30100 LIST
//! list.

use super::super::BorrowedField;

/// The schema-16100 field list of `kind`.
pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        70 => &super::v30100::LIST,
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}
