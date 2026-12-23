// SPDX-License-Identifier: Apache-2.0

use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandRole,
};
use crate::test_support::operand_group_frame;

pub(super) fn profile_group(index: u32, ordinal: u32) -> DesignConstructionOperandGroup {
    profile_group_with_members(index, ordinal, 1)
}

pub(super) fn profile_group_with_members(
    index: u32,
    ordinal: u32,
    member_count: u32,
) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: format!("f3d:Design/BulkStream.dat:operand-group#{index}"),
        scope_record_index: 12,
        scope_reference_ordinal: ordinal,
        record_index: index,
        byte_offset: 1000,
        class_tag: "332".to_owned().try_into().unwrap(),
        members: (0..member_count)
            .map(|member| crate::records::identity::Located {
                value: index + 100 + member,
                offset: 1026 + u64::from(member) * 11,
            })
            .collect(),
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(1021, 1072))
            .unwrap(),
        operand_role: DesignConstructionOperandRole::ExtrudeProfile,
        role_offset: 1054,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 1125,
    })
    .unwrap()
}
