// SPDX-License-Identifier: Apache-2.0
//! History-module unit tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use crate::test_support::operand_group_frame;
use cadmpeg_f3d_native::records::topology::{
    construction::{DesignConstructionOperandGroup, DesignConstructionOperandGroupFrame},
    extrude_selection::DesignOperandRole,
};

mod body_history;
mod hem_carriers;
mod surface_patch;
mod two_clause_binding;
mod work_geometry;

fn direct_body_fixture() -> (
    cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    &'static str,
    DesignConstructionOperandGroup,
    cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    cadmpeg_ir::topology::Body,
    cadmpeg_ir::topology::Region,
    cadmpeg_ir::topology::Shell,
    cadmpeg_ir::topology::Face,
) {
    use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Region, Shell};

    let scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::CoilPrimitive,
        10,
    )
    .unwrap();
    let group_id = "f3d:Design/BulkStream.dat:design-construction-operand-group#20";
    let group = DesignConstructionOperandGroup::try_from(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
            id: group_id.into(),
            scope_record_index: 10,
            scope_reference_ordinal: 0,
            record_index: 20,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("280".to_owned())
                .unwrap(),
            members: vec![cadmpeg_f3d_native::records::identity::Located {
                value: 21,
                offset: 0,
            }],
            lost_edge_references: Vec::new(),
            frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(0, 18))
                .unwrap(),
            operand_role:
                cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
                    DesignOperandRole::BODIES_B,
                ),
            role_offset: 0,
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "259".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 0,
        },
    )
    .unwrap();
    let operand =
        cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand::try_new(
            cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperandDraft {
                id: "f3d:Design/BulkStream.dat:design-body-recipe-operand#21".into(),
                scope_record_index: 10,
                owner:
                    cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandOwner::Group {
                        group_record_index: 20,
                        group_member_ordinal: 0,
                    },
                record_index: 21,
                byte_offset: 0,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "384".to_owned(),
                )
                .unwrap(),
                asset_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
                )
                .unwrap(),
                asset_id_offset: 56,
                context_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
                )
                .unwrap(),
                context_id_offset: 132,
                selector_tail: None,

                references: vec![
                    cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeReference {
                        design_reference: 301,
                        design_reference_offset: 25,
                        form: 33,
                        form_offset: 33,
                        candidate_faces: vec![
                            FaceId::mint("f3d:brep:entity#7").expect("identity grammar")
                        ],
                        preceding_candidate_faces: Vec::new(),
                        preceding_body_slots: Vec::new(),
                    },
                ],
                nested_record_index: 24,
                nested_record_index_offset: 38,
                recipe_id: "f3d:Design/BulkStream.dat:construction-recipe#23".into(),
                resolved_face_slot: None,
                resolved_body_state_id: None,
                resolved_body_slot: None,
                resolved_body_face_slots: Vec::new(),
                next_record_index: 25,
                next_byte_offset: 256,
            },
        )
        .unwrap();
    let body = Body {
        id: BodyId::mint("f3d:brep:body#1").expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: Some(true),
        unstated: None,
    };
    let region = Region::new(
        RegionId::mint("test:model:region#1").expect("identity grammar"),
        body.id.clone(),
        vec![ShellId::mint("test:model:shell#1").expect("identity grammar")],
    );
    let shell = Shell::new(
        ShellId::mint("test:model:shell#1").expect("identity grammar"),
        region.id.clone(),
    );
    let face = crate::test_support::bare_face("f3d:brep:entity#7", "test:model:shell#1");
    (scope, group_id, group, operand, body, region, shell, face)
}
