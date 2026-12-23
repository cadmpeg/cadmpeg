// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::sheet_metal::{
    DesignEdgeFlangeEdge, DesignEdgeFlangeOperation, DesignEdgeFlangeSelection,
    DesignEdgeFlangeShape, DesignHemOperation,
};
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
    #[derive(serde::Serialize)]
    struct NestedRecord<'a> {
        id: &'static str,
        value: &'a DesignEdgeFlangeOperation,
    }
    let operation: DesignEdgeFlangeOperation =
        json::from_value(edge_flange_wire_for_borrowed("two_sides_per_edge")).unwrap();
    let record = NestedRecord {
        id: "f3d:native:edge-flange#0",
        value: &operation,
    };
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_parameter_scopes",
        || super::EDGE_FLANGE_OPERATION_CLONE_COUNT.with(|count| count.set(0)),
        || super::EDGE_FLANGE_OPERATION_CLONE_COUNT.with(std::cell::Cell::get),
    );
}

#[test]
fn hem_operand_indices_derive_from_groups_and_reject_wire_disagreement() {
    let wire = cadmpeg_core::json!({
        "edge_wrapper_record_index":1, "edge_group_record_index":2, "edge_operand_record_index":5,
        "aggregate_group_record_index":6, "aggregate_operand_record_index":9,
        "parameter_owners":{"gap":10, "length":11}, "form":"open", "frame":"version_seven",
        "settings_record_index":12, "thickness_copy":0.25, "thickness_copy_offset":100,
        "bend_position": "adjacent", "flipped": false
    });
    let mut flipped = wire.clone();
    flipped["flipped"] = true.into();
    let reversed: DesignHemOperation = json::from_value(flipped.clone()).unwrap();
    assert!(reversed.flipped);
    assert_eq!(json::to_value(reversed).unwrap(), flipped);
    for (field, value) in [
        ("flipped", cadmpeg_core::json!(2)),
        ("bend_position", cadmpeg_core::json!("unknown")),
        ("form", cadmpeg_core::json!("rolled")),
        ("gap_form", cadmpeg_core::json!("open")),
        ("direction_reversal_byte", cadmpeg_core::json!(0)),
    ] {
        let mut invalid = wire.clone();
        invalid[field] = value;
        assert!(json::from_value::<DesignHemOperation>(invalid).is_err());
    }
    for (owners, admitted) in [
        (cadmpeg_core::json!({"gap":10, "length":11}), true),
        (cadmpeg_core::json!({"angle":10, "radius":11}), false),
        (
            cadmpeg_core::json!({"gap":10, "length":11, "radius":13}),
            false,
        ),
    ] {
        let mut unstated = wire.clone();
        unstated["form"] = cadmpeg_core::json!("unstated");
        unstated["parameter_owners"] = owners;
        let hem: DesignHemOperation = json::from_value(unstated.clone()).unwrap();
        assert!(hem.form_is_derived());
        assert_eq!(hem.takes_gap_form(), admitted);
        unstated["gap_form"] = cadmpeg_core::json!("open");
        assert_eq!(
            json::from_value::<DesignHemOperation>(unstated).is_ok(),
            admitted
        );
    }
    let mut operation: DesignHemOperation = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(operation).unwrap(), wire);
    for (group, operand) in [
        ("edge_group_record_index", "edge_operand_record_index"),
        (
            "aggregate_group_record_index",
            "aggregate_operand_record_index",
        ),
    ] {
        let mut invalid = wire.clone();
        invalid[group] = cadmpeg_core::json!(u32::MAX);
        invalid[operand] = cadmpeg_core::json!(u32::MAX);
        assert!(json::from_value::<DesignHemOperation>(invalid).is_err());
    }
    operation.edge_group_record_index = 20_u32.try_into().unwrap();
    operation.aggregate_group_record_index = 30_u32.try_into().unwrap();
    assert_eq!(operation.edge_operand_record_index(), 23);
    assert_eq!(operation.aggregate_operand_record_index(), 33);
    let changed = json::to_value(operation).unwrap();
    assert_eq!(changed["edge_operand_record_index"], 23);
    assert_eq!(changed["aggregate_operand_record_index"], 33);
    for field in [
        "edge_operand_record_index",
        "aggregate_operand_record_index",
    ] {
        let mut invalid = wire.clone();
        invalid[field] = cadmpeg_core::json!(99);
        assert!(json::from_value::<DesignHemOperation>(invalid).is_err());
    }
}

#[test]
fn flange_selection_couples_single_edge_aggregate_and_preserves_multiple_operands() {
    assert!(
        DesignEdgeFlangeEdge::from_columns(vec![1], vec![u32::MAX], &[u32::MAX], vec![3]).is_err()
    );
    assert!(super::DesignRecipeGroupIndex::try_from(u32::MAX).is_err());
    assert_eq!(
        super::DesignRecipeGroupIndex::try_from(u32::MAX - 3)
            .unwrap()
            .operand(),
        u32::MAX
    );
    let mut edge = DesignEdgeFlangeEdge {
        wrapper: 10,
        group_record_index: 20_u32.try_into().unwrap(),
        aggregate_operand_record_index: 33,
    };
    assert_eq!(edge.operand_record_index(), 23);
    edge.group_record_index = 25_u32.try_into().unwrap();
    assert_eq!(edge.operand_record_index(), 28);
    assert!(DesignEdgeFlangeSelection::try_new(
        DesignEdgeFlangeShape::FullEdge {
            edges: vec![edge],
            height: crate::records::feature::sheet_metal::DesignEdgeFlangeHeightExtent::Distance
        },
        30
    )
    .is_ok());
    edge.aggregate_operand_record_index = 34;
    assert!(DesignEdgeFlangeSelection::try_new(
        DesignEdgeFlangeShape::FullEdge {
            edges: vec![edge],
            height: crate::records::feature::sheet_metal::DesignEdgeFlangeHeightExtent::Distance
        },
        30
    )
    .is_err());
    assert!(DesignEdgeFlangeSelection::try_new(
        DesignEdgeFlangeShape::FullEdge {
            edges: vec![
                edge,
                DesignEdgeFlangeEdge {
                    wrapper: 11,
                    group_record_index: 26_u32.try_into().unwrap(),
                    aggregate_operand_record_index: 35
                }
            ],
            height: crate::records::feature::sheet_metal::DesignEdgeFlangeHeightExtent::Distance
        },
        30
    )
    .is_ok());
    let wire = cadmpeg_core::json!({
        "edge_wrapper_record_indices":[10], "edge_group_record_indices":[20], "edge_operand_record_indices":[23],
        "aggregate_group_record_index":30, "aggregate_operand_record_indices":[33],
        "height_owner_record_index":40, "angle_owner_record_index":41, "width_mode":"full_edge",
        "width_distance_owner_record_indices":[], "settings_record_index":42, "thickness_copy":0.25,
        "thickness_copy_offset":50, "reference_side_code":4, "height_datum":"inner_faces", "bend_position":"adjacent"
    });
    assert!(json::from_value::<DesignEdgeFlangeOperation>(wire.clone()).is_ok());
    for field in [
        "edge_operand_record_indices",
        "aggregate_operand_record_indices",
    ] {
        let mut invalid = wire.clone();
        invalid[field] = cadmpeg_core::json!([99]);
        assert!(json::from_value::<DesignEdgeFlangeOperation>(invalid).is_err());
    }
    let mut multiple = wire;
    multiple["edge_wrapper_record_indices"] = cadmpeg_core::json!([10, 11]);
    multiple["edge_group_record_indices"] = cadmpeg_core::json!([20, 21]);
    multiple["edge_operand_record_indices"] = cadmpeg_core::json!([23, 24]);
    multiple["aggregate_operand_record_indices"] = cadmpeg_core::json!([34, 35]);
    assert!(json::from_value::<DesignEdgeFlangeOperation>(multiple).is_ok());
}
