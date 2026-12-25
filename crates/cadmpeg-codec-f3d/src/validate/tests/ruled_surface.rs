// SPDX-License-Identifier: Apache-2.0
//! The header and the references of a ruled surface.

use super::super::parameter_scopes::{ruled_surface_inputs_hold, ruled_surface_operation_valid};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope, DesignScopePayload};
use crate::records::feature::surface_ops::{
    DesignRuledSurfaceCorner, DesignRuledSurfaceDirection, DesignRuledSurfaceMethod,
    DesignRuledSurfaceOperation,
};
use crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;
use crate::records::identity::ReferenceRun;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::extrusion;

const EDGES: DesignOperandRole = DesignOperandRole::BODIES_B;
const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;

/// An operation whose controls start at byte `controls_at`.
fn operation(property_block: bool, controls_at: u64) -> DesignRuledSurfaceOperation {
    DesignRuledSurfaceOperation {
        property_flag: u8::from(property_block),
        property_block,
        method: DesignRuledSurfaceMethod::Tangent,
        method_offset: controls_at + 25,
        corner: DesignRuledSurfaceCorner::Rounded,
        corner_offset: controls_at + 1,
        alternate_face: false,
        alternate_face_offset: controls_at,
        angle_owner_record_index: 12,
        distance_owner_record_index: 11,
        edge_group_record_indices: vec![13],
        auxiliary_record_indices: vec![99],
        input_record_indices: vec![15],
        entity_guid: None,
        direction: None,
    }
}

fn scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Extrude,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated((11..17).collect());
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn valid(operation: &DesignRuledSurfaceOperation) -> bool {
    ruled_surface_operation_valid(&scope(), operation)
}

fn group(record: u32, member: u32, role: DesignOperandRole) -> DesignConstructionOperandGroup {
    let role = DesignConstructionOperandRole::Other(role);
    let mut group = extrusion::group(1, 90 + record, &[member], role);
    group.record_index = record;
    group
}

/// An edge operand of `scope` whose recipe has `program`.
fn edge(scope: &DesignParameterScope, record: u32, program: &[i32]) -> DesignEdgeOperand {
    const STREAM: &str = "f3d:Design/BulkStream.dat";
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-edge-operand#{record}"),
        "scope_record_index": scope.record_index,
        "scope_reference_ordinal": 0,
        "record_index": record,
        "byte_offset": 0,
        "class_tag": "350",
        "paired_byte_offset": 16,
        "paired_class_tag": "260",
        "recipe_record_index": record + 3,
        "recipe_record_byte_offset": 32,
        "recipe_id": format!("{STREAM}:construction-recipe#{record}"),
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": program,
        "changed_boundary_edge_slots": [],
        "deleted_boundary_edge_slots": [],
        "next_record_index": record + 4,
        "next_byte_offset": 160
    }))
    .unwrap()
}

#[test]
fn only_inputs_that_start_with_the_first_ruled_edge_hold_without_a_warning() {
    let scope = scope();
    let holds = |inputs: &[u32], program: &[i32]| {
        let operation = DesignRuledSurfaceOperation {
            method: DesignRuledSurfaceMethod::Direction,
            input_record_indices: inputs.to_vec(),
            direction: Some(DesignRuledSurfaceDirection {
                carrier_record_index: 16,
                selector_record_index: 14,
                vector: [0.0, 1.0, 0.0].map(crate::test_support::real),
                frame: crate::records::feature::direction_frame::DesignDirectionFrame::Owner,
                selection: None,
            }),
            ..operation(true, 25)
        };
        assert!(valid(&operation) || inputs.last() != Some(&16));
        let (first, input) = (group(13, 101, EDGES), group(15, 111, EDGES));
        let edges = [edge(&scope, 101, &[7]), edge(&scope, 111, program)];
        ruled_surface_inputs_hold(&scope, &operation, &[&first, &input], &edges)
    };
    assert!(holds(&[15, 16], &[7]));
    assert!(!holds(&[15, 16], &[8]));
    assert!(!holds(&[15, 16, 16], &[7]));
    assert!(!holds(&[16], &[7]));
    assert!(!holds(&[], &[7]));
}

#[test]
fn only_edge_groups_with_one_recipe_for_each_member_hold_without_a_warning() {
    let scope = scope();
    let holds = |boundary, input, edges: &[u32]| {
        let (first, input) = (group(13, 101, boundary), group(15, 111, input));
        let edges = edges
            .iter()
            .map(|record| edge(&scope, *record, &[7]))
            .collect::<Vec<_>>();
        ruled_surface_inputs_hold(&scope, &operation(true, 25), &[&first, &input], &edges)
    };
    assert!(holds(EDGES, EDGES, &[101, 111]));
    assert!(!holds(FACES, EDGES, &[101, 111]));
    assert!(!holds(EDGES, FACES, &[101, 111]));
    assert!(!holds(EDGES, EDGES, &[101]));
    assert!(!holds(EDGES, EDGES, &[101, 111, 111]));
}

#[test]
fn a_group_of_another_role_is_no_error_where_the_operation_names_it() {
    let findings = |role, named: bool| {
        crate::test_support::with_decode_context(|decode| {
            let mut native = super::construction_group::native(true, false);
            let operation = DesignRuledSurfaceOperation {
                edge_group_record_indices: vec![13],
                input_record_indices: if named { vec![100] } else { Vec::new() },
                ..operation(true, 25)
            };
            native.design_parameter_scopes[0]
                .try_edit(|draft| draft.payload = DesignScopePayload::SurfaceRuled(operation))
                .unwrap();
            native.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(role);
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            findings.len()
        })
    };
    assert_eq!(findings(EDGES, true), 0);
    assert_eq!(findings(FACES, true), 0);
    assert_eq!(findings(EDGES, false), 1);
}

#[test]
fn only_a_version_4_point_direction_record_is_a_direction_carrier() {
    let holds = DesignRuledSurfaceDirection::carrier_type_holds;
    assert!(holds(POINT_DIRECTION_TYPE_GUID, 4));
    assert!(!holds(POINT_DIRECTION_TYPE_GUID, 1));
    assert!(!holds(POINT_DIRECTION_TYPE_GUID, 2));
    assert!(!holds("D26351F0-5940-4D23-AA20-2C35475A6D9E", 4));
}

#[test]
fn the_controls_start_after_the_header_that_the_property_block_gives() {
    assert!(valid(&operation(false, 21)));
    assert!(valid(&operation(true, 25)));
    assert!(!valid(&operation(false, 25)));
    assert!(!valid(&operation(true, 21)));
    for (property_flag, property_block, held) in [
        (0, true, true),
        (2, true, true),
        (1, false, false),
        (2, false, false),
    ] {
        let stored = DesignRuledSurfaceOperation {
            property_flag,
            ..operation(property_block, if property_block { 25 } else { 21 })
        };
        assert_eq!(valid(&stored), held, "{property_flag} {property_block}");
    }
}

#[test]
fn the_edge_groups_and_the_selection_inputs_stand_in_the_reference_table() {
    let valid_with = |change: &dyn Fn(&mut DesignRuledSurfaceOperation)| {
        let mut operation = operation(true, 25);
        change(&mut operation);
        valid(&operation)
    };
    assert!(!valid_with(&|operation| operation
        .input_record_indices
        .push(17)));
    assert!(!valid_with(&|operation| operation
        .edge_group_record_indices
        .push(17)));
    assert!(!valid_with(&|operation| operation
        .edge_group_record_indices
        .clear()));
}
