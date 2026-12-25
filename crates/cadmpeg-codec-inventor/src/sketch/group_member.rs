// SPDX-License-Identifier: Apache-2.0
//! Member group of a planar sketch.
//!
//! The record stores no curve. Its reference list names point, line, and
//! spline records of the sketch that lists the group, and those records
//! project as ordinary sketch entities.

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::InventorLossCode;
use crate::pmdc::{reference_list, state_content_header};
use crate::reader::Cursor;

/// The record type of a planar-sketch member group.
const GROUP_TYPE: [u8; 16] = [
    0x9d, 0x85, 0x8c, 0x5d, 0x53, 0x46, 0x66, 0xea, 0x4b, 0xf6, 0xda, 0xa1, 0x82, 0xa8, 0x38, 0xf2,
];

/// Whether `type_id` names a planar-sketch member group.
pub(crate) fn is_group_member_type(type_id: [u8; 16]) -> bool {
    type_id == GROUP_TYPE
}

/// Reads a member group. The payload must match the layout to the last byte.
/// The reference and the list stay unread as geometry: admission only proves
/// that the record stores no curve of its own.
pub(crate) fn admit(type_id: [u8; 16], payload: View<'_>, version: u8) -> Result<(), CodecError> {
    if !is_group_member_type(type_id) {
        return Err(CodecError::malformed("Inventor PmDc group member type"));
    }
    let mut cursor = Cursor::new(payload);
    state_content_header(&mut cursor, version)?;
    if cursor.i32("group member state")? != -1 {
        return Err(CodecError::malformed(
            "Inventor PmDc group member state is not -1",
        ));
    }
    cursor.reference("group member reference")?;
    if version > 16 {
        super::reference_scalar_map(&mut cursor)?;
        super::reference_pair_map(&mut cursor)?;
    }
    reference_list(&mut cursor, 2, "group member list")?;
    cursor.finish("group member")
}

/// The loss for member group records that stay native.
pub(crate) fn member_loss(count: usize) -> LossNote {
    InventorLossCode::SketchGroupMemberNative.note(format!(
        "Retained {count} Inventor sketch group member record(s): the record stores no curve, the points, lines, and spline that it names remain ordinary sketch entities, and no group outline enters a sketch profile.",
    ))
}
