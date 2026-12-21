// SPDX-License-Identifier: Apache-2.0

use crate::records::{
    feature::scope::{DesignFeatureKind, DesignParameterScope},
    topology::{
        body_recipe::DesignBodyRecipeOperand,
        construction::{DesignConstructionOperandGroup, DesignConstructionOperandRole},
        extrude_selection::DesignOperandRole,
    },
};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

struct Case {
    kind: DesignFeatureKind,
    role: DesignOperandRole,
    optional_references: usize,
    second_member: bool,
    group: bool,
}

const ADMITTED: Case = Case {
    kind: DesignFeatureKind::BoundaryFill,
    role: DesignOperandRole::ROLE_0X5,
    optional_references: 2,
    second_member: false,
    group: true,
};

fn group(
    role: DesignOperandRole,
    optional_references: usize,
    second_member: bool,
) -> DesignConstructionOperandGroup {
    let mut group = json::to_value(
        &super::construction_group::native(false, false).design_construction_operand_groups[0],
    )
    .unwrap();
    let indices = &[103_u32, 106][..optional_references];
    let offsets = &[1_037_u64, 1_048][..optional_references];
    group["frame"]["auxiliary_record_indices"] = cadmpeg_core::json!(indices);
    group["frame"]["auxiliary_record_offsets"] = cadmpeg_core::json!(offsets);
    if second_member {
        group["members"] = cadmpeg_core::json!([101, 107]);
        group["member_offsets"] = cadmpeg_core::json!([1_026, 1_037]);
    }
    let mut group: DesignConstructionOperandGroup = json::from_value(group).unwrap();
    group.operand_role = DesignConstructionOperandRole::Other(role);
    group
}

fn operand() -> DesignBodyRecipeOperand {
    serde_json::from_str(&format!(
        r#"{{"id":"{STREAM}:design-body-recipe-operand#101","scope_record_index":10,"group_record_index":100,"group_member_ordinal":0,"record_index":101,"byte_offset":1100,"class_tag":"365","asset_id":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d","asset_id_offset":1144,"context_id":"1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e","context_id_offset":1224,"references":[],"nested_record_index":104,"nested_record_index_offset":1126,"recipe_id":"{STREAM}:construction-recipe#0","next_record_index":105,"next_byte_offset":1400}}"#
    ))
    .unwrap()
}

fn admitted(case: Case) -> bool {
    let scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#10"),
        case.kind,
        10,
    );
    let group = group(case.role, case.optional_references, case.second_member);
    crate::validate::assembly::body_recipe_reference_table_is_admitted(
        Some(&scope),
        case.group.then_some(&group),
        &operand(),
    )
}

#[test]
fn a_boundary_fill_path_member_admits_an_empty_reference_table() {
    assert!(admitted(ADMITTED));
}

#[test]
fn a_boundary_fill_member_without_optional_references_refuses_an_empty_reference_table() {
    assert!(!admitted(Case {
        optional_references: 0,
        ..ADMITTED
    }));
}

#[test]
fn a_boundary_fill_member_with_one_optional_reference_refuses_an_empty_reference_table() {
    assert!(!admitted(Case {
        optional_references: 1,
        ..ADMITTED
    }));
}

#[test]
fn a_boundary_fill_group_of_another_role_refuses_an_empty_reference_table() {
    assert!(!admitted(Case {
        role: DesignOperandRole::BODIES_A,
        ..ADMITTED
    }));
}

#[test]
fn a_path_member_outside_boundary_fill_refuses_an_empty_reference_table() {
    assert!(!admitted(Case {
        kind: DesignFeatureKind::Split,
        ..ADMITTED
    }));
}

#[test]
fn a_boundary_fill_member_beside_another_member_refuses_an_empty_reference_table() {
    assert!(!admitted(Case {
        second_member: true,
        ..ADMITTED
    }));
}

#[test]
fn a_boundary_fill_member_without_its_group_refuses_an_empty_reference_table() {
    assert!(!admitted(Case {
        group: false,
        ..ADMITTED
    }));
}

fn nested_frame_findings(optional_references: usize) -> usize {
    use crate::records::{
        decal::DesignRecordHeader,
        identity::{RecordedValue, ReferenceRun},
        recipes::{
            ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
            ConstructionRecipeSelector,
        },
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#10"),
        DesignFeatureKind::BoundaryFill,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    {
        let mut native = crate::test_support::native_fixture::f3d_native_mut(&mut ir);
        native.design_parameter_scopes = vec![scope];
        native.design_construction_operand_groups = vec![group(
            DesignOperandRole::ROLE_0X5,
            optional_references,
            false,
        )];
        native.design_record_headers = vec![DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#101"),
            record_index: 101,
            class_tag: "365".to_owned().try_into().unwrap(),
            byte_offset: 1_100,
        }];
        native.construction_recipes = vec![ConstructionRecipe {
            id: format!("{STREAM}:construction-recipe#0"),
            byte_offset: 1_320,
            kind: ConstructionRecipeKind::Body,
            design: Some(ConstructionRecipeDesign {
                id: RecordedValue {
                    value: "301".into(),
                    offset: 1_297,
                },
                selector: Some(ConstructionRecipeSelector {
                    value: 105,
                    byte_offset: 1_300,
                }),
            }),
            recipe_index: 0,
            record_index: Some(RecordedValue {
                value: 104,
                offset: 0,
            }),
        }];
        native.design_body_recipe_operands = vec![operand()];
    }
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).expect("validate the native namespace")
    });
    findings
        .iter()
        .filter(|finding| {
            finding.message == "Fusion Design body recipe operand has an invalid nested frame"
        })
        .count()
}

#[test]
fn validation_admits_an_empty_table_through_the_owner_group_of_a_boundary_fill_member() {
    assert_eq!(nested_frame_findings(2), 0);
    assert_eq!(nested_frame_findings(0), 1);
}
