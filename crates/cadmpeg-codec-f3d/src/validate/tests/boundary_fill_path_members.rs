// SPDX-License-Identifier: Apache-2.0

use crate::records::{
    feature::scope::{DesignFeatureKind, DesignParameterScope},
    topology::{
        body_recipe::DesignBodyRecipeOperand,
        construction::{
            DesignConstructionOperandGroup, DesignConstructionOperandPath,
            DesignConstructionOperandPathDraft, DesignConstructionOperandRole,
            DesignConstructionPathPlacement,
        },
        extrude_selection::DesignOperandRole,
    },
};

struct Member {
    kind: DesignFeatureKind,
    role: DesignOperandRole,
    paths: bool,
    owner_group: u32,
    group: bool,
}

const ADMITTED: Member = Member {
    kind: DesignFeatureKind::BoundaryFill,
    role: DesignOperandRole::ROLE_0X5,
    paths: true,
    owner_group: 100,
    group: true,
};

fn group(role: DesignOperandRole, paths: bool) -> DesignConstructionOperandGroup {
    let mut group = super::construction_group::native(false, false)
        .design_construction_operand_groups
        .remove(0);
    group.operand_role = DesignConstructionOperandRole::Other(role);
    if paths {
        group
            .frame
            .try_set_auxiliary_paths(vec![DesignConstructionOperandPath::try_new(
                DesignConstructionOperandPathDraft {
                    record_index: 103,
                    byte_offset: 1_200,
                    class_tag: "292".to_owned().try_into().unwrap(),
                    entity_ref: 55,
                    entity_ref_offset: 1_257,
                    placement: DesignConstructionPathPlacement::Compact(true),
                    scope_record_index: 10,
                    scope_record_index_offset: 1_270,
                    nested_record_index: 105,
                    nested_record_index_offset: 1_281,
                    following_record_index: 104,
                    following_byte_offset: 1_297,
                    following_class_tag: "326".to_owned().try_into().unwrap(),
                },
            )
            .unwrap()])
            .unwrap();
    }
    group
}

fn operand(owner_group: u32) -> DesignBodyRecipeOperand {
    serde_json::from_str(&format!(
        r#"{{"id":"f3d:Design/BulkStream.dat:design-body-recipe-operand#1100","scope_record_index":10,"group_record_index":{owner_group},"group_member_ordinal":0,"record_index":101,"byte_offset":1100,"class_tag":"308","asset_id":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d","asset_id_offset":1144,"context_id":"1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e","context_id_offset":1220,"references":[],"nested_record_index":104,"nested_record_index_offset":1126,"recipe_id":"recipe","next_record_index":105,"next_byte_offset":1340}}"#
    ))
    .unwrap()
}

fn admitted(member: Member) -> bool {
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        member.kind,
        10,
    );
    let group = group(member.role, member.paths);
    crate::validate::assembly::body_recipe_reference_table_is_admitted(
        Some(&scope),
        member.group.then_some(&group),
        &operand(member.owner_group),
    )
}

#[test]
fn a_boundary_fill_path_member_admits_an_empty_reference_table() {
    assert!(admitted(ADMITTED));
}

#[test]
fn a_boundary_fill_member_without_auxiliary_paths_refuses_an_empty_reference_table() {
    assert!(!admitted(Member {
        paths: false,
        ..ADMITTED
    }));
}

#[test]
fn a_boundary_fill_group_of_another_role_refuses_an_empty_reference_table() {
    assert!(!admitted(Member {
        role: DesignOperandRole::BODIES_A,
        ..ADMITTED
    }));
}

#[test]
fn a_path_member_outside_boundary_fill_refuses_an_empty_reference_table() {
    assert!(!admitted(Member {
        kind: DesignFeatureKind::Split,
        ..ADMITTED
    }));
}

#[test]
fn a_path_member_of_another_group_refuses_an_empty_reference_table() {
    assert!(!admitted(Member {
        owner_group: 200,
        ..ADMITTED
    }));
}

#[test]
fn a_boundary_fill_member_without_its_group_refuses_an_empty_reference_table() {
    assert!(!admitted(Member {
        group: false,
        ..ADMITTED
    }));
}
