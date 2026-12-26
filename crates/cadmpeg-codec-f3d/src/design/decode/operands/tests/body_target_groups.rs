// SPDX-License-Identifier: Apache-2.0
//! Extrude `0x5` groups that select bodies instead of termination faces.

use crate::design::decode::operands::extrude_roles::release_extrude_body_target_groups;
use crate::test_support::operand_group_frame;
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
    DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole, DesignOperandRole,
};
use cadmpeg_ir::ids::FaceId;

pub(super) const SCOPE: u32 = 80;
const GROUP: u32 = 90;
const MEMBER: u32 = 201;

fn face_run(usage: DesignExtrudeFaceRole) -> DesignConstructionOperandRole {
    DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::SelectedStart,
        usage,
    }
}

pub(super) fn group(role: DesignConstructionOperandRole) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        scope_reference_ordinal: 7,
        byte_offset: 900,
        class_tag: "331".to_owned().try_into().unwrap(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                trailing_records: vec![cadmpeg_f3d_native::records::identity::Located {
                    value: 200,
                    offset: 943,
                }],
                ..operand_group_frame(921, 971)
            },
        )
        .unwrap(),
        role_offset: 953,
        paired_class_tag: "262".to_owned().try_into().unwrap(),
        paired_byte_offset: 1024,
        ..crate::design::test_support::operand_group_draft(
            format!("f3d:Design/BulkStream.dat:operand-group#{GROUP}"),
            SCOPE,
            GROUP,
            crate::design::test_support::located_members(&[MEMBER], 926),
            role,
        )
    })
    .unwrap()
}

fn operand(scope: u32, group_record_index: u32, ordinal: u32) -> DesignBodyRecipeOperand {
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        id: format!("f3d:Design/BulkStream.dat:body-recipe-operand#{MEMBER}"),
        owner: DesignOperandOwner::Group {
            group_record_index,
            group_member_ordinal: ordinal,
        },
        class_tag: "350".to_owned().try_into().unwrap(),
        references: vec![DesignBodyRecipeReference {
            candidate_faces: vec![FaceId::mint("f3d:brep:entity#12").expect("identity grammar")],
            ..crate::design::test_support::body_recipe_reference(301, 33)
        }],
        nested_record_index: 204,
        recipe_id: "f3d:Design/BulkStream.dat:construction-recipe#205".into(),
        next_record_index: 205,
        next_byte_offset: 256,
        ..crate::design::test_support::body_recipe_operand_draft(
            "f3d:Design/BulkStream.dat",
            scope,
            MEMBER,
        )
    })
    .unwrap()
}

fn released(
    role: DesignConstructionOperandRole,
    operands: &[DesignBodyRecipeOperand],
) -> DesignConstructionOperandRole {
    let mut groups = [group(role)];
    release_extrude_body_target_groups(&mut groups, operands);
    groups[0].operand_role
}

#[test]
fn termination_run_of_body_recipes_returns_to_its_source_role() {
    let termination = face_run(DesignExtrudeFaceRole::Termination);
    assert_eq!(
        released(termination, &[operand(SCOPE, GROUP, 0)]),
        DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5)
    );
}
