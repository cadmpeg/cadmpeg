// SPDX-License-Identifier: Apache-2.0

#[test]
fn face_operand_rejects_overflowed_node_offset() {
    use crate::records::{
        recipes::ConstructionRecipeKind,
        references::DesignClassTag,
        topology::face::{DesignFaceOperand, DesignFaceOperandDraft},
    };

    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let stream = "f3d:Design/BulkStream.dat";
    let recipe_id = format!("{stream}:construction-recipe#0");
    let program = vec![0, -1];
    let next_byte_offset = 1_063 + u64::try_from(program.len()).unwrap() * 4;
    let mut operand = DesignFaceOperand::try_new(DesignFaceOperandDraft {
        id: format!("{stream}:design-face-operand#100"),
        scope_record_index: 10,
        scope_reference_ordinal: 2,
        group: None,
        record_index: 100,
        byte_offset: 1_000,
        class_tag: DesignClassTag::try_from("365".to_owned()).unwrap(),
        paired_byte_offset: 1_016,
        paired_class_tag: DesignClassTag::try_from("366".to_owned()).unwrap(),
        recipe_record_index: 103,
        recipe_record_byte_offset: 1_032,
        recipe_id,
        recipe_prefix_offset: 1_043,
        recipe_references: Vec::new(),
        recipe_prefix_bytes: Vec::new(),
        recipe_kind: ConstructionRecipeKind::Face,
        recipe_program_offset: 1_063,
        recipe_program: program,
        recipe_nodes: Vec::new(),
        candidate_faces: Vec::new(),
        unreferenced_candidate_faces: Vec::new(),
        alternate_selector_candidate_faces: Vec::new(),
        preceding_candidate_faces: Vec::new(),
        changed_candidate_faces: Vec::new(),
        historical_support_contexts: Vec::new(),
        resolved_face_slots: Vec::new(),
        resolved_active_face: None,
        next_record_index: 105,
        next_byte_offset,
    })
    .unwrap();
    operand.recipe_program_offset = u64::MAX;
    operand.recipe_program = vec![0, -1, -1, 2];
    let native = crate::native::F3dNative {
        design_face_operands: vec![operand],
        ..Default::default()
    };
    let error = crate::test_support::with_decode_context(|service_ctx| {
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            service_ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        super::super::face_operands::validate_face_operands(&ctx, &mut Vec::new(), &[]).unwrap_err()
    });
    assert!(
        matches!(error, cadmpeg_core::CodecError::Malformed(ref message)
        if message == "F3D face recipe node offset overflows")
    );
}

#[test]
fn full_round_face_selection_needs_a_resolved_or_candidate_face() {
    use crate::records::{
        recipes::ConstructionRecipeKind,
        references::DesignClassTag,
        topology::face::{DesignFaceOperand, DesignFaceOperandDraft},
    };
    use cadmpeg_ir::ids::FaceId;

    let stream = "f3d:Design/BulkStream.dat";
    let operand = || {
        DesignFaceOperand::try_new(DesignFaceOperandDraft {
            id: format!("{stream}:design-face-operand#100"),
            scope_record_index: 10,
            scope_reference_ordinal: 2,
            group: None,
            record_index: 100,
            byte_offset: 1_000,
            class_tag: DesignClassTag::try_from("365".to_owned()).unwrap(),
            paired_byte_offset: 1_016,
            paired_class_tag: DesignClassTag::try_from("366".to_owned()).unwrap(),
            recipe_record_index: 103,
            recipe_record_byte_offset: 1_032,
            recipe_id: format!("{stream}:construction-recipe#0"),
            recipe_prefix_offset: 1_043,
            recipe_references: Vec::new(),
            recipe_prefix_bytes: Vec::new(),
            recipe_kind: ConstructionRecipeKind::Face,
            recipe_program_offset: 1_063,
            recipe_program: vec![0, -1],
            recipe_nodes: Vec::new(),
            candidate_faces: Vec::new(),
            unreferenced_candidate_faces: Vec::new(),
            alternate_selector_candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            changed_candidate_faces: Vec::new(),
            historical_support_contexts: Vec::new(),
            resolved_face_slots: Vec::new(),
            resolved_active_face: None,
            next_record_index: 105,
            next_byte_offset: 1_071,
        })
        .unwrap()
    };
    let face = FaceId::mint("f3d:brep:entity#12").expect("identity grammar");
    assert!(!super::super::fillets::full_round_face_is_selected(
        &operand()
    ));
    let mut resolved = operand();
    resolved.resolved_face_slots = vec![12];
    assert!(super::super::fillets::full_round_face_is_selected(
        &resolved
    ));
    let mut preceding = operand();
    preceding.preceding_candidate_faces = vec![face.clone()];
    assert!(super::super::fillets::full_round_face_is_selected(
        &preceding
    ));
    let mut changed = operand();
    changed.changed_candidate_faces = vec![face];
    assert!(super::super::fillets::full_round_face_is_selected(&changed));
}

#[test]
fn revolve_axis_admits_face_and_bounded_face_recipes() {
    use crate::records::recipes::ConstructionRecipeKind as Kind;
    assert!(super::super::fillets::revolve_axis_recipe_kind_admitted(
        Kind::Face
    ));
    assert!(super::super::fillets::revolve_axis_recipe_kind_admitted(
        Kind::BoundedFace
    ));
    assert!(!super::super::fillets::revolve_axis_recipe_kind_admitted(
        Kind::Body
    ));
}

#[test]
fn revolve_face_operands_belong_to_the_axis_or_a_target_group() {
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    assert!(super::super::fillets::revolve_face_group_role_admitted(
        Role::ROLE_0X21
    ));
    assert!(super::super::fillets::revolve_face_group_role_admitted(
        Role::ROLE_0X5
    ));
    for role in [Role::PROFILE, Role::BODIES_A, Role::BODIES_B, Role::FACES] {
        assert!(!super::super::fillets::revolve_face_group_role_admitted(
            role
        ));
    }
}

#[test]
fn a_revolve_profile_group_admits_a_bounded_face_operand() {
    use crate::records::recipes::ConstructionRecipeKind as Kind;
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    let admitted = super::super::fillets::revolve_profile_face_admitted;
    assert!(admitted(Role::PROFILE, Kind::BoundedFace));
    assert!(!admitted(Role::PROFILE, Kind::Face));
    assert!(!admitted(Role::ROLE_0X21, Kind::BoundedFace));
}

#[test]
fn mirror_admits_its_selection_runs_and_bounded_plane_operand() {
    use crate::records::recipes::ConstructionRecipeKind as Kind;
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    for role in [
        Role::BODIES_A,
        Role::BODIES_B,
        Role::ROLE_0X5,
        Role::ROLE_0X10,
    ] {
        assert!(super::super::fillets::mirror_group_role_admitted(role));
    }
    for role in [Role::PROFILE, Role::FACES, Role::ROLE_0X21, Role::ROLE_0X7] {
        assert!(!super::super::fillets::mirror_group_role_admitted(role));
    }
    assert!(super::super::fillets::mirror_operand_recipe_admitted(
        Role::BODIES_B,
        Kind::Face
    ));
    assert!(super::super::fillets::mirror_operand_recipe_admitted(
        Role::ROLE_0X5,
        Kind::BoundedFace
    ));
    assert!(!super::super::fillets::mirror_operand_recipe_admitted(
        Role::BODIES_B,
        Kind::BoundedFace
    ));
    assert!(super::super::fillets::mirror_operand_recipe_admitted(
        Role::ROLE_0X5,
        Kind::Face
    ));
    assert!(!super::super::fillets::mirror_operand_recipe_admitted(
        Role::ROLE_0X5,
        Kind::Edge
    ));
    assert!(!super::super::fillets::mirror_operand_recipe_admitted(
        Role::ROLE_0X10,
        Kind::Face
    ));
}

#[test]
fn a_face_operand_next_index_agrees_with_the_header_at_its_next_offset() {
    use super::super::face_operands::face_operand_next_header_matches as matches_next;
    assert!(matches_next(Some(104), 104, true));
    assert!(!matches_next(Some(104), 105, true));
    assert!(!matches_next(Some(104), 0, true));
    assert!(matches_next(None, 0, false));
    assert!(matches_next(None, 0, true));
    assert!(matches_next(None, 105, false));
    assert!(!matches_next(None, 105, true));
}

#[test]
fn draft_neutral_plane_admits_face_and_bounded_face_recipes() {
    use super::super::face_operands::draft_face_recipe_admitted as admitted;
    use crate::records::recipes::ConstructionRecipeKind as Kind;
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    assert!(admitted(Role::ROLE_0X21, Kind::Face));
    assert!(admitted(Role::ROLE_0X21, Kind::BoundedFace));
    assert!(admitted(Role::ROLE_0X10, Kind::BoundedFace));
    assert!(!admitted(Role::ROLE_0X10, Kind::Face));
    assert!(!admitted(Role::ROLE_0X5, Kind::BoundedFace));
}

#[test]
fn rectangular_pattern_bodies_b_admits_face_recipes_only() {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        recipes::{ConstructionRecipe, ConstructionRecipeKind as Kind},
        references::DesignClassTag,
        topology::construction::{DesignConstructionOperandGroup, DesignConstructionOperandRole},
        topology::extrude_selection::DesignOperandRole as Role,
        topology::face::{DesignFaceOperand, DesignFaceOperandDraft},
    };

    let check = |role: Role, recipe_kind: Kind| {
        let stream = "f3d:Design/BulkStream.dat";
        let scope_id = format!("{stream}:design-parameter-scope#10");
        let mut scope =
            DesignParameterScope::empty(&scope_id, DesignFeatureKind::RectangularPattern, 10);
        scope
            .try_edit(|draft| {
                draft.reference_members = crate::records::identity::ReferenceRun::located(vec![
                    crate::records::identity::Located {
                        value: 20,
                        offset: 14,
                    },
                ]);
            })
            .unwrap();
        let group = DesignConstructionOperandGroup::try_from(
            crate::records::topology::construction::DesignConstructionOperandGroupDraft {
                id: format!("{stream}:design-construction-operand-group#20"),
                scope_record_index: 10,
                scope_reference_ordinal: 0,
                record_index: 20,
                byte_offset: 200,
                class_tag: DesignClassTag::try_from("276".to_owned()).unwrap(),
                members: vec![crate::records::identity::Located {
                    value: 100,
                    offset: 226,
                }],
                lost_edge_references: Vec::new(),
                frame: crate::records::topology::construction::DesignConstructionOperandGroupFrame::try_from(
                    crate::records::topology::construction::DesignConstructionOperandGroupFrameDraft {
                        member_count_offset: 221,
                        auxiliary_records: Vec::new(),
                        auxiliary_paths: Vec::new(),
                        trailing_records: Vec::new(),
                        trailing_transforms: Vec::new(),
                        trailing_dual_transforms: Vec::new(),
                        trailing_flags: Vec::new(),
                        opaque_index: 1,
                        opaque_index_offset: 271,
                        opaque_scalar: 0.0,
                        opaque_scalar_offset: 275,
                        variant: false,
                        closing_flag: false,
                    },
                )
                .unwrap(),
                operand_role: DesignConstructionOperandRole::Other(role),
                role_offset: 253,
                paired_class_tag: DesignClassTag::try_from("262".to_owned()).unwrap(),
                paired_byte_offset: 300,
            },
        )
        .unwrap();
        let recipe_id = format!("{stream}:construction-recipe#103");
        let recipe = ConstructionRecipe {
            id: recipe_id.clone(),
            kind: recipe_kind,
            byte_offset: 1_047,
            recipe_index: 0,
            record_index: None,
            design: None,
        };
        let header = DesignRecordHeader {
            id: format!("{stream}:design-record-header#100"),
            record_index: 100,
            class_tag: DesignClassTag::try_from("273".to_owned()).unwrap(),
            byte_offset: 1_000,
        };
        let operand_len = match recipe_kind {
            Kind::BoundedFace => 24,
            _ => 16,
        };
        let program = vec![0, -1];
        let recipe_program_offset = 1_047 + operand_len;
        let next_byte_offset = recipe_program_offset + u64::try_from(program.len()).unwrap() * 4;
        let header_next = DesignRecordHeader {
            id: format!("{stream}:design-record-header#104"),
            record_index: 104,
            class_tag: DesignClassTag::try_from("273".to_owned()).unwrap(),
            byte_offset: next_byte_offset,
        };
        let operand = DesignFaceOperand::try_new(DesignFaceOperandDraft {
            id: format!("{stream}:design-face-operand#1000"),
            scope_record_index: 10,
            scope_reference_ordinal: 0,
            group: Some(crate::records::topology::body_recipe::DesignOperandGroup {
                group_record_index: 20,
                group_member_ordinal: 0,
            }),
            record_index: 100,
            byte_offset: 1_000,
            class_tag: DesignClassTag::try_from("273".to_owned()).unwrap(),
            paired_byte_offset: 1_016,
            paired_class_tag: DesignClassTag::try_from("262".to_owned()).unwrap(),
            recipe_record_index: 103,
            recipe_record_byte_offset: 1_032,
            recipe_id,
            recipe_prefix_offset: 1_043,
            recipe_references: Vec::new(),
            recipe_prefix_bytes: Vec::new(),
            recipe_kind,
            recipe_program_offset,
            recipe_program: program,
            recipe_nodes: Vec::new(),
            candidate_faces: Vec::new(),
            unreferenced_candidate_faces: Vec::new(),
            alternate_selector_candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            changed_candidate_faces: Vec::new(),
            historical_support_contexts: Vec::new(),
            resolved_face_slots: Vec::new(),
            resolved_active_face: None,
            next_record_index: 104,
            next_byte_offset,
        })
        .unwrap();
        let native = crate::native::F3dNative {
            design_parameter_scopes: vec![scope],
            design_construction_operand_groups: vec![group],
            construction_recipes: vec![recipe],
            design_record_headers: vec![header, header_next],
            design_face_operands: vec![operand],
            ..Default::default()
        };
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        ir.fragment = true;
        native
            .store(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
            )
            .unwrap();
        crate::test_support::with_decode_context(|service_ctx| {
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                service_ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::face_operands::validate_face_operands(&ctx, &mut findings, &[]).unwrap();
            findings.into_iter().any(|finding| {
                finding.message == "Fusion Design face operand has an invalid scope or recipe frame"
            })
        })
    };

    assert!(!check(Role::BODIES_B, Kind::Face));
    assert!(check(Role::BODIES_B, Kind::BoundedFace));
    assert!(check(Role::ROLE_0X10, Kind::Face));
}
