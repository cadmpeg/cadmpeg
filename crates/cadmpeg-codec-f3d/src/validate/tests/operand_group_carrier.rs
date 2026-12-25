// SPDX-License-Identifier: Apache-2.0

use crate::test_support::operand_group_frame;

fn native(trailing_only: bool) -> cadmpeg_f3d_native::native::F3dNative {
    use cadmpeg_f3d_native::records::{
        identity::Located,
        topology::construction::{
            DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
        },
    };
    let mut native = super::construction_group::native(false, false);
    if trailing_only {
        let mut member = native.design_construction_operand_groups[0].clone();
        member.id = "f3d:Design/BulkStream.dat:design-construction-operand-group#101".into();
        member.record_index = 101;
        member.scope_reference_ordinal = 1;
        native.design_construction_operand_groups.push(member);
        native.design_construction_operand_groups[0].frame =
            DesignConstructionOperandGroupFrame::try_from(
                DesignConstructionOperandGroupFrameDraft {
                    trailing_records: vec![Located {
                        value: 102,
                        offset: 1_038,
                    }],
                    ..operand_group_frame(1_021, 1_058)
                },
            )
            .unwrap();
    }
    native
}

pub(super) fn native_with_identity() -> cadmpeg_f3d_native::native::F3dNative {
    use cadmpeg_f3d_native::records::{
        mesh::DesignRelaxedGuidText,
        references::DesignClassTag,
        topology::edge_identity::{
            DesignEdgeIdentityLayout, DesignEdgeIdentityOperand, DesignEdgeIdentityOperandDraft,
        },
    };
    let mut native = native(false);
    native.design_edge_identity_operands.push(
        DesignEdgeIdentityOperand::try_new(DesignEdgeIdentityOperandDraft {
            id: "f3d:Design/BulkStream.dat:edge-identity#101".into(),
            scope_record_index: 10,
            group_record_index: 100,
            group_member_ordinal: 0,
            record_index: 101,
            byte_offset: 100,
            class_tag: DesignClassTag::try_from("297".to_owned()).unwrap(),
            layout: DesignEdgeIdentityLayout::Full,
            local_id: 13,
            asset_id: DesignRelaxedGuidText::try_from(
                "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
            )
            .unwrap(),
            asset_id_offset: 142,
            context_id: DesignRelaxedGuidText::try_from(
                "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
            )
            .unwrap(),
            context_id_offset: 218,
            historical: None,
            treatment_radius_candidates: Vec::new(),
            transition_edge_candidates: Vec::new(),
            resolved_edge_slots: Vec::new(),
            resolved_edge_slot: None,
            resolution_identity_id: None,
        })
        .unwrap(),
    );
    native
}
