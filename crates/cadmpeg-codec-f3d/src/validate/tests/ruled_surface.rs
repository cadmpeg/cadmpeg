// SPDX-License-Identifier: Apache-2.0
//! The header and the references of a ruled surface.

use super::super::parameter_scopes::ruled_surface_operation_valid;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::surface_ops::{
    DesignRuledSurfaceCorner, DesignRuledSurfaceMethod, DesignRuledSurfaceOperation,
};
use crate::records::identity::ReferenceRun;

/// An operation whose controls start at byte `controls_at`.
fn operation(property_block: bool, controls_at: u64) -> DesignRuledSurfaceOperation {
    DesignRuledSurfaceOperation {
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

fn valid(operation: &DesignRuledSurfaceOperation) -> bool {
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
    ruled_surface_operation_valid(&scope, operation)
}

#[test]
fn the_controls_start_after_the_header_that_the_property_block_gives() {
    assert!(valid(&operation(false, 21)));
    assert!(valid(&operation(true, 25)));
    assert!(!valid(&operation(false, 25)));
    assert!(!valid(&operation(true, 21)));
}

#[test]
fn the_edge_groups_and_the_selection_inputs_stand_in_the_reference_table() {
    let valid_with = |change: &dyn Fn(&mut DesignRuledSurfaceOperation)| {
        let mut operation = operation(true, 25);
        change(&mut operation);
        valid(&operation)
    };
    assert!(valid_with(&|operation| operation
        .input_record_indices
        .clear()));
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
