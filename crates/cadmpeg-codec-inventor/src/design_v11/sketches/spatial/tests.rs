// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_test_support::ids::mint;

fn point(x: f64, y: f64, z: f64) -> CurveShape {
    CurveShape::Point(Point3::new(x, y, z))
}

#[test]
fn point_on_curve_agreement_tests_the_bounded_interval() {
    let tolerance = 1e-5;
    // An arc from angle 0 to a quarter turn about +z, radius 10.
    let arc = CurveShape::Arc {
        center: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
        reference: Vector3::new(1.0, 0.0, 0.0),
        radius: 10.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(10.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 10.0, 0.0),
    };
    // A point on the carrier at a half turn lies outside the arc.
    assert!(!point_on_curve_agrees(
        &point(-10.0, 0.0, 0.0),
        &arc,
        tolerance
    ));
    // The stored end points and a point inside the interval agree.
    assert!(point_on_curve_agrees(
        &point(10.0, 0.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(0.0, 10.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            0.0
        ),
        &arc,
        tolerance
    ));
    // A point off the carrier disagrees.
    assert!(!point_on_curve_agrees(
        &point(11.0, 0.0, 0.0),
        &arc,
        tolerance
    ));

    // An ellipse arc from angle 0 to a quarter turn, radii 10 and 5.
    let ellipse = CurveShape::Ellipse {
        center: Point3::new(0.0, 0.0, 0.0),
        major_direction: Vector3::new(1.0, 0.0, 0.0),
        minor_direction: Vector3::new(0.0, 1.0, 0.0),
        major_radius: 10.0,
        minor_radius: 5.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(10.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 5.0, 0.0),
    };
    // A point on the carrier at a half turn lies outside the arc.
    assert!(!point_on_curve_agrees(
        &point(-10.0, 0.0, 0.0),
        &ellipse,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(10.0, 0.0, 0.0),
        &ellipse,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(0.0, 5.0, 0.0),
        &ellipse,
        tolerance
    ));

    // Past the minor-axis end of a flat ellipse arc the carrier moves at the
    // major radius: an angle of 5e-7 beyond the end is 5e-5 mm past it.
    let flat = CurveShape::Ellipse {
        center: Point3::new(0.0, 0.0, 0.0),
        major_direction: Vector3::new(1.0, 0.0, 0.0),
        minor_direction: Vector3::new(0.0, 1.0, 0.0),
        major_radius: 100.0,
        minor_radius: 10.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(100.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 10.0, 0.0),
    };
    let beyond = std::f64::consts::FRAC_PI_2 + 5e-7;
    assert!(!point_on_curve_agrees(
        &point(100.0 * beyond.cos(), 10.0 * beyond.sin(), 0.0),
        &flat,
        tolerance
    ));
    // At the major-axis end the carrier moves at the minor radius. An angle
    // of 5e-7 before the start is 5e-6 mm past it, inside the tolerance.
    let before = -5e-7_f64;
    assert!(point_on_curve_agrees(
        &point(100.0 * before.cos(), 10.0 * before.sin(), 0.0),
        &flat,
        tolerance
    ));
    // Twice that overhang is 2e-5 mm, outside the tolerance.
    let earlier = -2e-6_f64;
    assert!(!point_on_curve_agrees(
        &point(100.0 * earlier.cos(), 10.0 * earlier.sin(), 0.0),
        &flat,
        tolerance
    ));
}

#[test]
fn point_on_spline_agrees_only_at_a_stored_end_pole() {
    let tolerance = 1e-5;
    let spline = CurveShape::Nurbs {
        start_point: Point3::new(0.0, 0.0, 0.0),
        end_point: Point3::new(10.0, 0.0, 0.0),
    };
    assert!(point_on_curve_agrees(
        &point(0.0, 0.0, 0.0),
        &spline,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(10.0, 0.0, 0.0),
        &spline,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(0.0, 1e-6, 0.0),
        &spline,
        tolerance
    ));
    // An interior point is not evaluated against the curve.
    assert!(!point_on_curve_agrees(
        &point(5.0, 0.0, 0.0),
        &spline,
        tolerance
    ));
}

#[test]
fn unmatched_member_references_count_as_unemitted() {
    use crate::feature::FeatureInventory;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let type_id = crate::pmdc::type_id_string(crate::sketch::spatial::TYPE);
    let record: Record = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "inventor:pmdc:spatial-sketch#segment-0",
        "segment_token": "segment", "record_ordinal": 0, "type_id": type_id,
        "save_version_major": 31,
        "header": {
            "header_value": 0, "header_id": 1,
            "next": crate::pmdc::PmDcReference::from_packed(0),
            "flags": 0, "flags_extension": 0,
            "context": crate::pmdc::PmDcReference::from_packed(0), "source_index": 1
        },
        "state": 0, "count_value": 0,
        "entities": {"marker": 8, "metadata": {"width": "u16", "values": [2, 0]}, "references": [
            {"index": 0, "qualified": false},
            {"index": 1000, "qualified": true}
        ]},
        "values": [0,0], "lower": [0,0,0], "upper": [1,1,1]
    }))
    .expect("spatial sketch record");
    let inventory = crate::sketch::spatial::Inventory::default();
    let features = FeatureInventory::default();
    let members = MemberIndex::new(&inventory, &features);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let sketch = mint::<SpatialSketchId>("inventor:design:spatial-sketch#segment-0");
    let mut counts = NativeCounts::default();
    // A reference with no record ordinal and a reference that names no member
    // record both count as unemitted.
    let transferred =
        transfer_members(&ctx, &record, &members, &sketch, 1e-5, &mut counts).expect("members");
    assert_eq!(counts.unemitted, 2);
    assert!(transferred.entities.is_empty());
}
