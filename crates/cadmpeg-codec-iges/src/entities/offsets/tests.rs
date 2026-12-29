// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_lookups::curve_by_id;
use crate::test_support::{assert_lossless, assert_valid_model, decode, mentions};

use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::test_support::test_curves_and_surfaces::{
    linear_offset_line_file, offset_file_with_source,
    offset_quarter_circle_with_absolute_native_parameters, placed_uniform_offset_circle_file,
    uniform_offset_circle_file_with_parameters, wide_control_linear_offset_line_file,
    wide_distance_linear_offset_line_file,
};

const EPS_PLACED_OFFSET: f64 = 1.0e-12;

#[track_caller]
fn point_position(result: &cadmpeg_ir::codec::DecodeResult, id: &str) -> Point3 {
    result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == id)
        .unwrap_or_else(|| panic!("no point {id}"))
        .position()
        .get()
}

#[track_caller]
fn exact_offset_range<'a>(
    result: &'a cadmpeg_ir::codec::DecodeResult,
    id: &str,
) -> Option<&'a cadmpeg_ir::geometry::curve_offsets::CurveOffsetRange<cadmpeg_ir::scalar::FiniteReal>>
{
    let offset = curve_by_id(result.ir(), id);
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = offset.geometry.solved() else {
        panic!("expected an exact degree-one offset carrier");
    };
    assert_eq!(nurbs.knots().as_slice(), [0.0, 0.0, 10.0, 10.0]);
    assert_eq!(
        nurbs.control_points(),
        vec![Point3::new(0.0, 1.0, 0.0), Point3::new(10.0, 3.0, 0.0)]
    );
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Offset(definition) =
        result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("expected a retained offset law");
    };
    definition.range().as_ref()
}

#[track_caller]
fn assert_offset_line_controls(bytes: Vec<u8>, controls: &[Point3]) {
    let result = decode(bytes);
    let offset = curve_by_id(result.ir(), "iges:model:curve#D3");
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = offset.geometry.solved() else {
        panic!("expected an exact degree-one offset carrier");
    };
    assert_eq!(nurbs.control_points(), controls);
}

fn vector_distance(left: Vector3, right: Vector3) -> f64 {
    (left.x - right.x)
        .hypot(left.y - right.y)
        .hypot(left.z - right.z)
}

#[test]
fn decode_places_uniform_offset_circle_with_a_proper_transform() {
    let result = decode(placed_uniform_offset_circle_file(
        0,
        b"124,0,-1,0,5,1,0,0,0,0,0,1,0;",
    ));
    let offset = curve_by_id(result.ir(), "iges:model:curve#D3");
    let SolvedCurveGeometry::Circle(circle_curve) = *offset
        .geometry
        .solved_cache()
        .expect("solved offset carrier")
    else {
        panic!("expected an exact placed circular offset carrier");
    };
    let center = circle_curve.center().get();
    let axis = *circle_curve.frame().axis().as_raw();
    let ref_direction = *circle_curve.frame().reference().as_raw();
    let radius = circle_curve.radius().get();
    assert!(center.distance(Point3::new(5.0, 0.0, 0.0)) < EPS_PLACED_OFFSET);
    assert!(vector_distance(axis, Vector3::new(0.0, 0.0, 1.0)) < EPS_PLACED_OFFSET);
    assert!(vector_distance(ref_direction, Vector3::new(0.0, 1.0, 0.0)) < EPS_PLACED_OFFSET);
    assert!((radius - 1.5).abs() < EPS_PLACED_OFFSET);
    let procedural = &result.ir().geometry.procedural_curves[0];
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Offset(
        definition_payload_0,
    ) = procedural.definition()
    else {
        panic!("expected an offset construction");
    };
    let source = definition_payload_0.source();
    let cadmpeg_ir::geometry::curve_offsets::OffsetSide::PlaneNormal { normal } =
        definition_payload_0.side()
    else {
        panic!("expected an offset construction");
    };
    assert_eq!(source.as_str(), "iges:model:curve#D3-placed-source");
    assert!(vector_distance(normal.get(), Vector3::new(0.0, 0.0, 1.0)) < EPS_PLACED_OFFSET);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_corrects_offset_normal_handedness_for_a_reflection() {
    let result = decode(placed_uniform_offset_circle_file(
        1,
        b"124,-1,0,0,5,0,1,0,0,0,0,1,0;",
    ));
    let offset = curve_by_id(result.ir(), "iges:model:curve#D3");
    let SolvedCurveGeometry::Circle(circle_curve) = *offset
        .geometry
        .solved_cache()
        .expect("solved offset carrier")
    else {
        panic!("expected an exact reflected circular offset carrier");
    };
    let center = circle_curve.center().get();
    let axis = *circle_curve.frame().axis().as_raw();
    let ref_direction = *circle_curve.frame().reference().as_raw();
    let radius = circle_curve.radius().get();
    assert!(center.distance(Point3::new(5.0, 0.0, 0.0)) < EPS_PLACED_OFFSET);
    assert!(vector_distance(axis, Vector3::new(0.0, 0.0, -1.0)) < EPS_PLACED_OFFSET);
    assert!(vector_distance(ref_direction, Vector3::new(-1.0, 0.0, 0.0)) < EPS_PLACED_OFFSET);
    assert!((radius - 1.5).abs() < EPS_PLACED_OFFSET);
    let start = point_position(&result, "iges:model:point#D3:start");
    assert!(start.distance(Point3::new(3.5, 0.0, 0.0)) < EPS_PLACED_OFFSET);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_maps_absolute_arc_parameters_to_the_neutral_domain() {
    let result = decode(offset_quarter_circle_with_absolute_native_parameters());

    let edge = result
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "iges:model:edge#D3")
        .expect("offset arc");
    assert_eq!(
        edge.param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );
    let start = result
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == edge.ends.as_ref().unwrap().start)
        .and_then(|vertex| {
            result
                .ir()
                .geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
        })
        .expect("offset start point");
    assert_eq!(
        start.position().get(),
        cadmpeg_ir::math::Point3::new(0.0, 1.5, 0.0)
    );
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_does_not_default_an_unused_offset_pointer() {
    let result = decode(uniform_offset_circle_file_with_parameters(
        b"130,1,1,,,,0.5,,,,0,0,1,0,1.5707963267948966;",
    ));

    assert!(result
        .ir()
        .geometry
        .curves
        .iter()
        .all(|curve| curve.id.as_str() != "iges:model:curve#D3"));
    assert!(mentions(
        result.report(),
        "DE2 is not explicit integer zero"
    ));
}

#[test]
fn decode_applies_declared_real_significance_to_curve_offset_normals() {
    for (normal_z, decoded) in [
        (".9999995", true),
        (".99999949", false),
        (".9999999D0", false),
    ] {
        let parameters = format!("130,1,1,0,,,0.5,,,,0,0,{normal_z},0,1.5707963267948966;");
        let result = decode(uniform_offset_circle_file_with_parameters(
            parameters.as_bytes(),
        ));

        let offset = result
            .ir()
            .geometry
            .curves
            .iter()
            .any(|curve| curve.id.as_str() == "iges:model:curve#D3");
        assert_eq!(offset, decoded, "{normal_z}");
        if !decoded {
            assert!(mentions(
                result.report(),
                "offset plane normal is not a unit vector"
            ));
        }
    }
}

#[test]
fn decode_solves_a_parameter_linear_line_offset() {
    for (basis_code, expected_basis) in [
        (
            1,
            cadmpeg_ir::geometry::curve_offsets::CurveOffsetLawBasis::ArcLength,
        ),
        (
            2,
            cadmpeg_ir::geometry::curve_offsets::CurveOffsetLawBasis::Parameter,
        ),
    ] {
        let result = decode(linear_offset_line_file(basis_code));

        let range = exact_offset_range(&result, "iges:model:curve#D3");

        let Some(cadmpeg_ir::geometry::curve_offsets::CurveOffsetRange::Variable {
            distance_law:
                cadmpeg_ir::geometry::curve_offsets::CurveOffsetDistanceLaw::Linear {
                    basis,
                    distances,
                    control_range,
                },
            ..
        }) = range
        else {
            panic!("expected a retained linear offset law");
        };
        assert_eq!(*basis, expected_basis);
        assert_eq!(
            cadmpeg_ir::scalar::FiniteReal::raw_array(*distances),
            [1.0, 3.0]
        );
        assert_eq!(control_range.endpoints(), [0.0, 10.0]);
        assert_lossless(&result);
        assert_valid_model(result.ir());
    }
}

#[test]
fn linear_offset_keeps_finite_distances_across_wide_controls() {
    assert_offset_line_controls(
        wide_control_linear_offset_line_file(),
        &[Point3::new(0.0, 2.0, 0.0), Point3::new(10.0, 2.0, 0.0)],
    );
}

#[test]
fn linear_offset_keeps_finite_endpoints_across_wide_distances() {
    assert_offset_line_controls(
        wide_distance_linear_offset_line_file(),
        &[
            Point3::new(0.0, -9.0e307, 0.0),
            Point3::new(10.0, 9.0e307, 0.0),
        ],
    );
}

fn dropped_ids(message: &str) -> Vec<&str> {
    message
        .split("dropped=[")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .map_or_else(Vec::new, |list| {
            list.split(", ").filter(|id| !id.is_empty()).collect()
        })
}

#[test]
fn an_offset_of_a_given_up_source_is_dropped_with_the_source() {
    let bytes = offset_file_with_source(
        "100",
        b"100,0,0,0,2,0,0,3;",
        b"130,1,1,0,,,0.5,,,,0,0,1,0,1.5707963267948966;",
    );

    let result = decode(bytes);

    let given_up = result
        .report()
        .losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .collect::<Vec<_>>();
    assert_eq!(given_up.len(), 1, "{given_up:#?}");
    crate::test_support::assert_given_up(given_up[0], ("entity", 1));
    assert!(
        dropped_ids(&given_up[0].message) == ["iges:model:curve#D3"],
        "{}",
        given_up[0].message
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::needs(loss).is_some()));
    assert!(result.ir().geometry.curves.is_empty());
}

#[test]
fn an_offset_of_a_source_that_no_pass_projects_keeps_its_own_charge() {
    let bytes = offset_file_with_source(
        "134",
        b"134,0,0,0,0;",
        b"130,1,1,0,,,0.5,,,,0,0,1,0,1.5707963267948966;",
    );

    let result = decode(bytes);

    crate::test_support::assert_gives_up(result.report(), &[("entity", 3)]);
    let given_up = result
        .report()
        .losses
        .iter()
        .find(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .unwrap();
    assert_eq!(
        given_up.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(
        given_up.message.contains("offset source curve is missing"),
        "{}",
        given_up.message
    );
    assert!(
        dropped_ids(&given_up.message).is_empty(),
        "{}",
        given_up.message
    );
}

#[test]
fn uniform_offset_circle_refuses_non_coplanar_tilted_normal() {
    let tilt = 1.0e-5_f64;
    let bytes = offset_file_with_source(
        "100",
        b"100,0,0,0,1000,0,1000,0;",
        format!(
            "130,1,1,0,,,0.5,,,,{},0,{},0,1.5707963267948966;",
            tilt.sin(),
            tilt.cos()
        )
        .as_bytes(),
    );
    let result = decode(bytes);
    assert!(
        result
            .ir()
            .geometry
            .curves
            .iter()
            .all(|curve| curve.id.as_str() != "iges:model:curve#D3"),
        "expected tilted circle offset to be refused"
    );
}

#[test]
fn zero_distance_uniform_offset_on_nurbs_keeps_source_curve() {
    let bytes = offset_file_with_source(
        "126",
        b"126,1,1,0,0,1,0,0,0,1,1,1,1,0,0,0,1,0,0,0,1,0,0,1;",
        b"130,1,1,0,,,0.0,,,,0,0,1,0,1;",
    );
    let result = decode(bytes);
    let source = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "iges:model:curve#D1")
        .expect("source NURBS curve");
    let offset = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "iges:model:curve#D3")
        .expect("offset NURBS curve");
    assert_eq!(
        offset.geometry.solved(),
        source.geometry.solved(),
        "expected zero-distance offset to preserve source NURBS geometry, losses={:#?}",
        result.report().losses
    );
}

#[test]
fn offset_arc_interval_end_accepts_stated_rounding_and_refuses_outside() {
    let accepted = decode(offset_file_with_source(
        "100",
        b"100,0,0,0,10,0,9.993908270191,0.348994967025;",
        b"130,1,1,0,,,0.5,,,,0,0,1,0,0.0349065850398866;",
    ));
    assert!(
        accepted
            .ir()
            .geometry
            .curves
            .iter()
            .any(|curve| curve.id.as_str() == "iges:model:curve#D3"),
        "losses={:#?}",
        accepted.report().losses
    );

    let refused = decode(offset_file_with_source(
        "100",
        b"100,0,0,0,10,0,9.993908270191,0.348994967025;",
        b"130,1,1,0,,,0.5,,,,0,0,1,0,0.05;",
    ));
    assert!(
        refused
            .ir()
            .geometry
            .curves
            .iter()
            .all(|curve| curve.id.as_str() != "iges:model:curve#D3"),
        "expected TT2=0.05 to be refused"
    );
}

#[test]
fn offset_of_admitted_large_radius_arc_keeps_its_bounded_range() {
    use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};

    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,1e-12,1e7,6Hauthor,3Horg,11,0,0H,0H;";
    let bytes = owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                100,
                0,
                "ARC",
                "00010000",
                "100,0,0,0,1e6,0,0,1000000.000000001;",
            ),
            OwnedTestEntity::new(
                130,
                0,
                "OFFSET",
                "00000000",
                "130,1,1,0,3,2,10,0,0,0,0,0,1,0,1.5707963267948966;",
            ),
        ],
        global,
    );
    let result = decode(bytes);
    assert!(
        !mentions(
            result.report(),
            "offset source has no bounded neutral parameter domain"
        ),
        "admitted Type 100 arc was rejected by offset range lookup: {:#?}",
        result.report().losses
    );
}
