// SPDX-License-Identifier: Apache-2.0

use crate::test_support::operand_group_frame;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandRole,
};

pub(super) fn profile_group(index: u32, ordinal: u32) -> DesignConstructionOperandGroup {
    profile_group_with_members(index, ordinal, 1)
}

pub(super) fn profile_group_with_members(
    index: u32,
    ordinal: u32,
    member_count: u32,
) -> DesignConstructionOperandGroup {
    let members: Vec<u32> = (0..member_count).map(|m| index + 100 + m).collect();
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        scope_reference_ordinal: ordinal,
        byte_offset: 1000,
        class_tag: "332".to_owned().try_into().unwrap(),
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(1021, 1072))
            .unwrap(),
        role_offset: 1054,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 1125,
        ..crate::design::test_support::operand_group_draft(
            format!("f3d:Design/BulkStream.dat:operand-group#{index}"),
            12,
            index,
            crate::design::test_support::located_members(&members, 1026),
            DesignConstructionOperandRole::ExtrudeProfile,
        )
    })
    .unwrap()
}
