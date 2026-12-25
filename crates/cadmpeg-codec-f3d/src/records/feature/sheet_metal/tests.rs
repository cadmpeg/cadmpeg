// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::sheet_metal::DesignEdgeFlangeOperation;
use cadmpeg_core::serde_erase::json;

fn edge_flange_wire_for_borrowed(mode: &str) -> serde_json::Value {
    let (owners, owners_by_edge) = match mode {
        "full_edge" => (cadmpeg_core::json!([]), cadmpeg_core::json!([])),
        "symmetric" => (cadmpeg_core::json!([50]), cadmpeg_core::json!([])),
        "two_sides" => (cadmpeg_core::json!([50, 51]), cadmpeg_core::json!([])),
        "symmetric_per_edge" => (cadmpeg_core::json!([50, 51]), cadmpeg_core::json!([])),
        "two_sides_per_edge" => (
            cadmpeg_core::json!([50, 51, 52, 53]),
            cadmpeg_core::json!([[50, 51], [52, 53]]),
        ),
        _ => panic!("unexpected branch"),
    };
    cadmpeg_core::json!({
        "edge_wrapper_record_indices":[10,11], "edge_group_record_indices":[20,21],
        "edge_operand_record_indices":[23,24], "aggregate_group_record_index":30,
        "aggregate_operand_record_indices":[34,35], "height_owner_record_index":40,
        "angle_owner_record_index":41, "width_mode":mode,
        "width_distance_owner_record_indices":owners,
        "width_distance_owner_record_indices_by_edge":owners_by_edge,
        "settings_record_index":42, "thickness_copy":0.25, "thickness_copy_offset":50,
        "reference_side_code":4, "height_datum":"inner_faces", "bend_position":"adjacent"
    })
}

#[test]
fn edge_flange_operation_borrowed_wire_matches_owned_wire_bytes() {
    for mode in [
        "full_edge",
        "symmetric",
        "two_sides",
        "symmetric_per_edge",
        "two_sides_per_edge",
    ] {
        let wire = edge_flange_wire_for_borrowed(mode);
        let operation: DesignEdgeFlangeOperation = json::from_value(wire).unwrap();
        let owned = super::DesignEdgeFlangeOperationSerde::from(operation.clone());
        assert_eq!(
            json::to_vec(&operation).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn edge_flange_operation_native_retained_limit_refuses_before_clone() {
    let operation: DesignEdgeFlangeOperation =
        json::from_value(edge_flange_wire_for_borrowed("two_sides_per_edge")).unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:edge-flange#0",
        &operation,
        "design_parameter_scopes",
        &super::EDGE_FLANGE_OPERATION_CLONE_COUNT,
    );
}
