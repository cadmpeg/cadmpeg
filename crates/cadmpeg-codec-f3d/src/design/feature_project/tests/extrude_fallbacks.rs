// SPDX-License-Identifier: Apache-2.0

use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
    DesignConstructionOperandRole,
};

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
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 1021,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                opaque_index: 1,
                opaque_index_offset: 1072,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 1076,
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::ExtrudeProfile,
        role_offset: 1054,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 1125,
    })
    .unwrap()
}
