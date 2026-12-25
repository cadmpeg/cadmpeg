// SPDX-License-Identifier: Apache-2.0
//! Records that hold an admitted positive scalar refuse a stored value outside it.

use crate::records::feature::{
    body_ops::DesignScaleOperation,
    direct_face::DesignShellOperation,
    fixed_parameters::DesignFixedChamferDistance,
    mirror::DesignMirrorConstruction,
    patterns::{DesignCircularPatternAxis, DesignCircularPatternConstruction},
    surface_ops::{DesignSurfaceExtendOperation, DesignSurfaceOffsetSupport},
};
use crate::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::scalar::{NonZeroAngle, PositiveReal};
use serde::de::DeserializeOwned;
use serde::Serialize;

fn positive(value: f64) -> PositiveReal {
    PositiveReal::new(value).expect("positive fixture value")
}

/// The record round-trips, and replacing `field` with zero is refused with an
/// error naming `refusal`.
fn refuses_zero<T>(record: &T, field: &str, refusal: &str)
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let wire = json::to_value(record).expect("serialize record");
    assert_eq!(
        &json::from_value::<T>(wire.clone()).expect("round trip"),
        record
    );
    let mut invalid = wire;
    invalid[field] = cadmpeg_core::json!(0.0);
    let error = json::from_value::<T>(invalid)
        .expect_err("zero is refused")
        .to_string();
    assert!(error.contains(refusal), "{error}");
}

#[test]
fn scale_operation_refuses_a_nonpositive_uniform_factor() {
    refuses_zero(
        &DesignScaleOperation {
            body_group_record_index: 102,
            center_record_index: 105,
            center_position: None,
            further_body_group_record_indices: Vec::new(),
            factors: crate::records::feature::body_ops::DesignScaleFactors::Uniform {
                factor: positive(2.5),
                offset: 21,
            },
            matrix_offset: None,
        },
        "uniform_factor",
        "uniform_factor must be positive and finite",
    );
}

#[test]
fn mirror_construction_refuses_a_nonpositive_stitch_tolerance() {
    let wire = r#"{"count":2,"count_record_index":11,"count_offset":0,"stitch_tolerance":0.001,"stitch_tolerance_record_index":12,"stitch_tolerance_offset":51,"seed_group_record_index":20,"plane_group_record_index":30}"#;
    let construction: DesignMirrorConstruction =
        serde_json::from_str(wire).expect("owned mirror tolerance");
    refuses_zero(
        &construction,
        "stitch_tolerance",
        "stitch_tolerance must be positive and finite",
    );
}

#[test]
fn shell_operation_refuses_a_nonpositive_thickness() {
    refuses_zero(
        &DesignShellOperation {
            thickness: positive(0.25),
            thickness_record_index: 7,
            thickness_offset: 40,
            outward: true,
            outward_offset: 60,
            tangent_chain: false,
            rounded_corners: None,
            outside: None,
            group_record_index: None,
            auxiliary_references: Vec::new(),
        },
        "thickness",
        "PositiveReal",
    );
}

#[test]
fn chamfer_distance_refuses_a_nonpositive_value() {
    refuses_zero(
        &DesignFixedChamferDistance {
            value: positive(0.04),
            record_index: 9,
            value_offset: 40,
        },
        "value",
        "PositiveReal",
    );
}

#[test]
fn surface_extend_operation_refuses_a_nonpositive_tolerance() {
    refuses_zero(
        &DesignSurfaceExtendOperation {
            distance: crate::test_support::real(1.0),
            distance_offset: 10,
            distance_record_index: 3,
            boundary_record_index: 4,
            boundary_reference_record_index: 5,
            boundary_reference_offset: 24,
            edge_record_indices: vec![6],
            tolerance: positive(1.0e-6),
            tolerance_offset: 57,
            method_code: None,
            method_code_offset: None,
        },
        "tolerance",
        "PositiveReal",
    );
}

#[test]
fn surface_offset_boundary_carrier_refuses_a_nonpositive_tolerance() {
    let support = DesignSurfaceOffsetSupport::BoundaryCarrier {
        boundary_record_index: 4,
        boundary_reference_record_index: 5,
        boundary_reference_offset: 24,
        edge_record_indices: vec![6],
        tolerance: positive(1.0e-6),
        tolerance_offset: 57,
    };
    let wire = json::to_value(&support).expect("serialize support");
    assert_eq!(
        json::from_value::<DesignSurfaceOffsetSupport>(wire.clone()).expect("round trip"),
        support
    );
    let mut invalid = wire;
    invalid["value"]["tolerance"] = cadmpeg_core::json!(0.0);
    let error = json::from_value::<DesignSurfaceOffsetSupport>(invalid)
        .expect_err("zero is refused")
        .to_string();
    assert!(error.contains("PositiveReal"), "{error}");
}

#[test]
fn circular_pattern_construction_refuses_a_zero_angle() {
    refuses_zero(
        &DesignCircularPatternConstruction {
            axis_entity: None,
            axis_separator_flag_offset: None,
            symmetric: None,
            suppressed: None,
            compute_option: None,
            seed_kind: None,
            count: std::num::NonZeroU32::new(25).unwrap(),
            count_record_index: 11,
            count_offset: 40,
            angle: NonZeroAngle::new(std::f64::consts::TAU).expect("nonzero angle"),
            angle_record_index: 12,
            angle_offset: 80,
            axis: DesignCircularPatternAxis::Inline {
                origin: crate::test_support::reals([1.0, 2.0, 3.0]),
                origin_offset: 100,
                direction: cadmpeg_ir::units::UnitVector3::normalized(
                    cadmpeg_ir::math::Vector3::new(-1.0, 0.0, 0.0),
                )
                .expect("unit axis"),
                direction_offset: 124,
                entity_kind: Some(9),
                record_length: Some(221),
            },
            axis_record_index: 13,
            selection_record_index: 14,
        },
        "angle",
        "NonZeroAngle",
    );
}

#[test]
fn edge_treatment_radius_candidate_refuses_a_nonpositive_radius() {
    refuses_zero(
        &DesignEdgeTreatmentRadiusCandidate {
            edge_slot: 4,
            radius: positive(3.0),
        },
        "radius",
        "PositiveReal",
    );
}

#[test]
fn circular_pattern_construction_refuses_zero_count() {
    let wire = cadmpeg_core::json!({
        "count": 0, "count_record_index": 1, "count_offset": 2,
        "angle": 1.0, "angle_record_index": 3, "angle_offset": 4,
        "axis": {"kind":"inline", "origin":[0.0,0.0,0.0], "origin_offset":5,
            "direction":[0.0,0.0,1.0], "direction_offset":6},
        "axis_record_index":7, "selection_record_index":8
    });
    let error = json::from_value::<DesignCircularPatternConstruction>(wire).unwrap_err();
    assert!(error.to_string().contains("nonzero"), "{error}");
}

#[test]
fn mirror_native_plane_refuses_zero_and_nonunit_normals() {
    let wire = r#"{"count":2,"count_record_index":11,"count_offset":0,"stitch_tolerance":0.001,"stitch_tolerance_offset":51,"stitch_tolerance_record_index":12,"seed_group_record_index":20,"plane_group_record_index":30,"plane_origin":[0.0,0.0,0.0]}"#;
    let mut value: serde_json::Value = serde_json::from_str(wire).unwrap();
    for normal in [[0.0, 0.0, 0.0], [0.0, 0.0, 2.0]] {
        value["plane_normal"] = cadmpeg_core::json!(normal);
        let error = json::from_value::<DesignMirrorConstruction>(value.clone()).unwrap_err();
        assert!(error
            .to_string()
            .contains("plane_normal must be a unit vector"));
    }
    value["plane_origin"] = json::to_value(
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)).unwrap(),
    )
    .unwrap();
    value["plane_normal"] = json::to_value(cadmpeg_ir::units::FiniteVector3::from(
        cadmpeg_ir::units::UnitVector3::Z_AXIS,
    ))
    .unwrap();
    let plane: DesignMirrorConstruction = json::from_value(value.clone()).unwrap();
    assert_eq!(json::to_value(plane).unwrap(), value);
}

#[test]
fn scale_axis_factors_round_trip_and_reject_partial_or_mixed_forms() {
    let wire = cadmpeg_core::json!({
        "body_group_record_index": 102,
        "center_record_index": 105,
        "axis_factors": [1.0, 2.0, 3.0],
        "axis_factor_offsets": [60, 100, 140],
        "matrix_offset": 60
    });
    let value: DesignScaleOperation = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(value).unwrap(), wire);
    for field in ["axis_factors", "axis_factor_offsets"] {
        let mut invalid = wire.clone();
        invalid.as_object_mut().unwrap().remove(field);
        assert!(json::from_value::<DesignScaleOperation>(invalid).is_err());
    }
    for factors in [[0.0, 2.0, 3.0], [1.0, -2.0, 3.0]] {
        let mut invalid = wire.clone();
        invalid["axis_factors"] = cadmpeg_core::json!(factors);
        assert!(json::from_value::<DesignScaleOperation>(invalid).is_err());
    }
    let mut mixed = wire;
    mixed["uniform_factor"] = cadmpeg_core::json!(2.0);
    mixed["uniform_factor_offset"] = cadmpeg_core::json!(25);
    assert!(json::from_value::<DesignScaleOperation>(mixed).is_err());
}
