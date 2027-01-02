// SPDX-License-Identifier: Apache-2.0
//! Schema-35001 field lists: the schema-30100 lists with the lattice pointers
//! on `BODY`, the extra pointer before `type` on `REGION`, and 16
//! `legal_owners` flags on `ATTRIB_DEF`.

use super::super::{BorrowedField, DataType};
use super::v30100::{pointer, scalar};

pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY,
        19 => &REGION,
        80 => &ATTRIB_DEF,
        _ => return super::v30100::fields(kind),
    })
}

pub(super) const fn assumes(kind: u16) -> bool {
    matches!(kind, 12 | 19 | 80)
}

pub(super) const MAXIMUM: u16 = super::v30100::MAXIMUM;

pub(in crate::records) const BODY: [BorrowedField<'static>; 36] = super::with_field(
    &super::with_field::<35, 34>(&super::v30100::BODY, 3, pointer("lattice", 1006)),
    20,
    pointer("boundary_lattice", 1006),
);

const REGION: [BorrowedField<'static>; 9] =
    super::with_field(&super::v30100::REGION, 6, pointer("reserved", 0));

const ATTRIB_DEF: [BorrowedField<'static>; 7] = [
    pointer("next", 80),
    pointer("identifier", 79),
    scalar("type_id", DataType::Integer),
    BorrowedField::new("actions", DataType::Byte, 0, 8, true),
    pointer("field_names", 99),
    BorrowedField::new("legal_owners", DataType::Logical, 0, 16, true),
    BorrowedField::new("fields", DataType::Byte, 0, 1, true),
];
