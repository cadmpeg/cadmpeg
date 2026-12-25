// SPDX-License-Identifier: Apache-2.0
use crate::test_support::native_fixture::f3d_native_mut;
use crate::test_support::operand_group_frame;

fn face_findings(
    kind: crate::records::recipes::ConstructionRecipeKind,
    operand_length: u64,
    recipe_byte_offset: u64,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    scope_face_findings(
        crate::records::feature::scope::DesignFeatureKind::OffsetFaces,
        kind,
        operand_length,
        recipe_byte_offset,
    )
}

fn scope_face_findings(
    scope_kind: crate::records::feature::scope::DesignFeatureKind,
    kind: crate::records::recipes::ConstructionRecipeKind,
    operand_length: u64,
    recipe_byte_offset: u64,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    operand_findings(
        scope_kind,
        kind,
        operand_length,
        recipe_byte_offset,
        None,
        None,
        0,
    )
}

/// A construction-operand group with record index 1 and sole member 100 at
/// scope reference `ordinal`.
fn face_operand_group(
    role: crate::records::topology::extrude_selection::DesignOperandRole,
    ordinal: u32,
) -> crate::records::topology::construction::DesignConstructionOperandGroup {
    use crate::records::{
        identity::Located,
        topology::construction::{
            DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
            DesignConstructionOperandGroupFrame, DesignConstructionOperandRole,
        },
    };
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: "f3d:Design/BulkStream.dat:design-construction-operand-group#1".into(),
        scope_record_index: 10,
        scope_reference_ordinal: ordinal,
        record_index: 1,
        byte_offset: 800,
        class_tag: "277".to_owned().try_into().unwrap(),
        members: vec![Located {
            value: 100,
            offset: 826,
        }],
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(821, 858))
            .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(role),
        role_offset: 840,
        paired_class_tag: "258".to_owned().try_into().unwrap(),
        paired_byte_offset: 880,
    })
    .unwrap()
}

/// The fixture IR of one face operand, record 100, and the operand id.
/// With `group_role`, the operand is the sole member of a group of that role at
/// scope reference zero. Without it, the operand is direct scope reference two.
/// With `next_reference_at`, the operand is scope reference one and the header
/// of scope reference two, record 2, starts at that offset. With
/// `group_ordinal` one, the group is scope reference one.
fn operand_ir(
    scope_kind: crate::records::feature::scope::DesignFeatureKind,
    kind: crate::records::recipes::ConstructionRecipeKind,
    operand_length: u64,
    recipe_byte_offset: u64,
    group_role: Option<crate::records::topology::extrude_selection::DesignOperandRole>,
    next_reference_at: Option<u64>,
    group_ordinal: u32,
) -> (cadmpeg_ir::CadIr, String) {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::scope::DesignParameterScope,
        recipes::ConstructionRecipe,
        references::DesignClassTag,
        topology::{
            body_recipe::DesignOperandGroup, face::DesignFaceOperand, face::DesignFaceOperandDraft,
        },
    };

    let stream = "f3d:Design/BulkStream.dat";
    let operand_id = format!("{stream}:design-face-operand#100");
    let recipe_id = format!("{stream}:construction-recipe#0");

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#10"),
        scope_kind,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(if next_reference_at.is_some() {
                    vec![1, 100, 2]
                } else if group_ordinal == 0 {
                    vec![1, 2, 100]
                } else {
                    (2..2 + group_ordinal).chain([1, 100]).collect()
                });
            draft.layout_fixture_frame();
        })
        .unwrap();
    let class_tag = DesignClassTag::try_from("365".to_owned()).unwrap();
    let recipe_program_offset = recipe_byte_offset.saturating_add(operand_length);
    let operand = DesignFaceOperand::try_new(DesignFaceOperandDraft {
        id: operand_id.clone(),
        scope_record_index: 10,
        scope_reference_ordinal: if group_role.is_some() {
            group_ordinal
        } else {
            2
        },
        group: group_role.map(|_| DesignOperandGroup {
            group_record_index: 1,
            group_member_ordinal: 0,
        }),
        record_index: 100,
        byte_offset: recipe_byte_offset - 47,
        class_tag: class_tag.clone(),
        paired_byte_offset: recipe_byte_offset - 31,
        paired_class_tag: DesignClassTag::try_from("366".to_owned()).unwrap(),
        recipe_record_index: 103,
        recipe_record_byte_offset: recipe_byte_offset - 15,
        recipe_id: recipe_id.clone(),
        recipe_prefix_offset: recipe_byte_offset - 4,
        recipe_prefix_bytes: Vec::new(),
        recipe_references: Vec::new(),
        recipe_kind: kind,
        recipe_program_offset,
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
        next_record_index: if next_reference_at == Some(recipe_program_offset.saturating_add(8)) {
            2
        } else {
            105
        },
        next_byte_offset: recipe_program_offset.saturating_add(8),
    })
    .unwrap();
    {
        let mut native = f3d_native_mut(&mut ir);
        native.design_parameter_scopes = vec![scope];
        native.design_record_headers = vec![DesignRecordHeader {
            id: format!("{stream}:design-record-header#100"),
            record_index: 100,
            class_tag: class_tag.clone(),
            byte_offset: recipe_byte_offset - 47,
        }];
        native
            .design_record_headers
            .extend(next_reference_at.map(|byte_offset| DesignRecordHeader {
                id: format!("{stream}:design-record-header#2"),
                record_index: 2,
                class_tag,
                byte_offset,
            }));
        native.construction_recipes = vec![ConstructionRecipe {
            id: recipe_id.clone(),
            byte_offset: recipe_byte_offset,
            kind,
            design: None,
            recipe_index: 0,
            record_index: None,
        }];
        native.design_face_operands = vec![operand];
        native.design_construction_operand_groups = group_role
            .map(|role| face_operand_group(role, group_ordinal))
            .into_iter()
            .collect();
    }
    (ir, operand_id)
}

/// The invalid-frame findings of the operand `operand_id` in `ir`.
fn frame_findings(
    (ir, operand_id): &(cadmpeg_ir::CadIr, String),
) -> Vec<cadmpeg_ir::report::check::Finding> {
    super::native_findings(ir)
        .into_iter()
        .filter(|finding| {
            finding.message == "Fusion Design face operand has an invalid scope or recipe frame"
                && finding.entity.as_deref() == Some(operand_id.as_str())
        })
        .collect::<Vec<_>>()
}

/// The invalid-frame findings of the `operand_ir` fixture.
fn operand_findings(
    scope_kind: crate::records::feature::scope::DesignFeatureKind,
    kind: crate::records::recipes::ConstructionRecipeKind,
    operand_length: u64,
    recipe_byte_offset: u64,
    group_role: Option<crate::records::topology::extrude_selection::DesignOperandRole>,
    next_reference_at: Option<u64>,
    group_ordinal: u32,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    frame_findings(&operand_ir(
        scope_kind,
        kind,
        operand_length,
        recipe_byte_offset,
        group_role,
        next_reference_at,
        group_ordinal,
    ))
}

#[test]
fn face_operand_rejects_overflowed_program_origin() {
    let findings = face_findings(
        crate::records::recipes::ConstructionRecipeKind::Face,
        16,
        u64::MAX - 15,
    );
    assert_eq!(findings.len(), 1);
}
