// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_lookups::curve_by_id;
use crate::test_support::test_neutral_topology::{
    add_curve, add_edge, add_point, add_vertex, x_axis_line,
};
use crate::test_support::{
    assert_lossless, assert_valid_model, decode, directory_target, mentions,
};
use std::io::Cursor;

use super::SourceParameterMap;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;

use crate::parameter::{Token, TokenValue};
use crate::test_support::test_curves_and_surfaces::{
    function_offset_line_file, linear_offset_line_file, offset_file_with_source,
    offset_quarter_circle_with_absolute_native_parameters, placed_uniform_offset_circle_file,
    placed_uniform_offset_line_file, uniform_offset_circle_file,
    uniform_offset_circle_file_with_parameters, wide_control_linear_offset_line_file,
    wide_distance_linear_offset_line_file,
};
use crate::IgesCodec;
use crate::{directory::DirectoryEntry, directory::SourceStatus, parameter::ParameterRecord};

const EPS_OFFSET_ENDPOINT_MATCH: f64 = 1.0e-9;
const EPS_SOURCE_PARAMETER_DOMAIN: f64 = 1.0e-12;
const EPS_PLACED_OFFSET: f64 = 1.0e-12;

#[test]
fn source_parameter_map_preserves_a_finite_ratio_of_wide_intervals() {
    let interval = IncreasingParameterInterval::new([-f64::MAX, f64::MAX]).unwrap();
    let map = SourceParameterMap::new(interval, interval);
    assert_eq!(map.scale(), 1.0);
    assert_eq!(map.to_neutral(0.0), 0.0);
    assert_eq!(map.to_neutral(f64::MAX), f64::MAX);
}

fn vector_distance(left: Vector3, right: Vector3) -> f64 {
    (left.x - right.x)
        .hypot(left.y - right.y)
        .hypot(left.z - right.z)
}

fn source_entry(entity_type: i64, form: i64) -> DirectoryEntry {
    DirectoryEntry {
        status: SourceStatus::from_codes([0, 1, 0, 0]),
        form,
        label: *b"SOURCE  ",
        ..directory_target(1, entity_type)
    }
}

fn numeric_record(values: &[(usize, f64)]) -> ParameterRecord {
    let length = values.iter().map(|(index, _)| index + 1).max().unwrap_or(0);
    let mut tokens = (0..length)
        .map(|_| Token {
            value: TokenValue::real(0.0),
            span: 0..0,
        })
        .collect::<Vec<_>>();
    for (index, value) in values {
        tokens[*index].value = TokenValue::real(*value);
    }
    let parameter_end = tokens.len();
    ParameterRecord::from_test_tokens(1, 1..2, Vec::new(), parameter_end, tokens, Vec::new())
}

#[test]
fn source_parameter_map_uses_the_iges_domain_for_each_bounded_curve_form() {
    let neutral = [2.0, 5.0];
    for (entity_type, form, native) in [
        (102, 0, [2.0, 5.0]),
        (110, 0, [0.0, 1.0]),
        (106, 11, [2.0, 5.0]),
        (106, 12, [2.0, 5.0]),
        (106, 13, [2.0, 5.0]),
        (106, 63, [2.0, 5.0]),
        (112, 0, [2.0, 5.0]),
        (126, 0, [2.0, 5.0]),
        (126, 5, [2.0, 5.0]),
    ] {
        let map = super::source_parameter_map(
            &source_entry(entity_type, form),
            &numeric_record(&[]),
            FiniteVector::new(neutral).unwrap(),
        )
        .expect("bounded source domain");
        assert_eq!(
            map.native.endpoints(),
            native,
            "Type {entity_type} Form {form}"
        );
        assert!((map.to_neutral(native[0]) - neutral[0]).abs() < EPS_SOURCE_PARAMETER_DOMAIN);
        assert!((map.to_neutral(native[1]) - neutral[1]).abs() < EPS_SOURCE_PARAMETER_DOMAIN);
    }
}

#[test]
fn source_parameter_map_preserves_absolute_and_explicit_native_domains() {
    let circle = super::source_parameter_map(
        &source_entry(100, 0),
        &numeric_record(&[(4, 0.0), (5, -1.0), (6, 1.0), (7, 0.0)]),
        FiniteVector::new([10.0, 20.0]).unwrap(),
    )
    .expect("circular-arc domain");
    assert!(
        (circle.native.lower() - 3.0 * std::f64::consts::FRAC_PI_2).abs()
            < EPS_SOURCE_PARAMETER_DOMAIN
    );
    assert!(
        (circle.native.upper() - 2.0 * std::f64::consts::PI).abs() < EPS_SOURCE_PARAMETER_DOMAIN
    );
    assert!((circle.to_neutral(circle.native.lower()) - 10.0).abs() < EPS_SOURCE_PARAMETER_DOMAIN);
    assert!((circle.to_neutral(circle.native.upper()) - 20.0).abs() < EPS_SOURCE_PARAMETER_DOMAIN);

    let explicit = super::source_parameter_map(
        &source_entry(130, 0),
        &numeric_record(&[(13, -4.0), (14, 6.0)]),
        FiniteVector::new([10.0, 20.0]).unwrap(),
    )
    .expect("offset-curve domain");
    assert_eq!(explicit.native.endpoints(), [-4.0, 6.0]);
    assert!((explicit.to_neutral(-4.0) - 10.0).abs() < EPS_SOURCE_PARAMETER_DOMAIN);
    assert!((explicit.to_neutral(6.0) - 20.0).abs() < EPS_SOURCE_PARAMETER_DOMAIN);
}

#[test]
fn source_parameter_map_rejects_unbounded_line_forms() {
    for form in [1, 2] {
        assert!(super::source_parameter_map(
            &source_entry(110, form),
            &numeric_record(&[]),
            FiniteVector::new([0.0, 1.0]).unwrap(),
        )
        .is_none());
    }
}

#[test]
fn source_parameter_map_rejects_non_affine_curve_and_non_curve_domains() {
    for (entity_type, form) in [
        (104, 0),
        (104, 1),
        (104, 2),
        (104, 3),
        (106, 1),
        (106, 2),
        (106, 3),
        (106, 20),
        (106, 40),
    ] {
        assert!(super::source_parameter_map(
            &source_entry(entity_type, form),
            &numeric_record(&[]),
            FiniteVector::new([0.0, 1.0]).unwrap(),
        )
        .is_none());
    }
}

#[test]
fn offset_source_range_uses_the_unique_curve_endpoint_match() {
    let source_id = CurveId::mint("test:model:curve#source").expect("identity grammar");
    let mut ir = CadIr::empty();
    add_curve(&mut ir, &source_id, x_axis_line());
    add_point(&mut ir, "wrong-start-point", Point3::new(10.0, 0.0, 0.0));
    add_point(&mut ir, "wrong-end-point", Point3::new(11.0, 0.0, 0.0));
    add_point(&mut ir, "matching-start-point", Point3::new(0.0, 0.0, 0.0));
    add_point(&mut ir, "matching-end-point", Point3::new(2.0, 0.0, 0.0));
    add_vertex(&mut ir, "wrong-start", "wrong-start-point");
    add_vertex(&mut ir, "wrong-end", "wrong-end-point");
    add_vertex(&mut ir, "matching-start", "matching-start-point");
    add_vertex(&mut ir, "matching-end", "matching-end-point");
    add_edge(
        &mut ir,
        "wrong-occurrence",
        &source_id,
        [5.0, 6.0],
        ["wrong-start", "wrong-end"],
    );
    add_edge(
        &mut ir,
        "matching-occurrence",
        &source_id,
        [0.0, 2.0],
        ["matching-start", "matching-end"],
    );

    let source = &ir.geometry.curves[0];
    assert_eq!(
        crate::test_support::with_service_context(&[], |ctx| super::source_parameter_range(
            ctx,
            &ir,
            &source_id,
            source.geometry.solved().expect("solved carrier"),
            EPS_OFFSET_ENDPOINT_MATCH,
        ))
        .expect("source parameter selection")
        .map(FiniteVector::get),
        Some([0.0, 2.0])
    );
}

#[test]
fn decode_defaults_unused_uniform_offset_scalars_to_zero() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(uniform_offset_circle_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let offset = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "iges:model:curve#D3")
        .unwrap();
    let SolvedCurveGeometry::Circle(circle_curve) = *offset
        .geometry
        .solved_cache()
        .expect("solved offset carrier")
    else {
        panic!("expected an exact circular offset carrier");
    };
    let radius = circle_curve.radius().get();
    assert_eq!(radius, 1.5);
    let edge = result
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "iges:model:edge#D3")
        .unwrap();
    assert_eq!(
        edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );
    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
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
fn decode_places_uniform_offset_line_with_a_proper_transform() {
    let result = decode(placed_uniform_offset_line_file(
        0,
        b"124,0,-1,0,5,1,0,0,0,0,0,1,0;",
    ));
    let offset = curve_by_id(result.ir(), "iges:model:curve#D3");
    let SolvedCurveGeometry::Line(line_curve) = *offset
        .geometry
        .solved_cache()
        .expect("solved offset carrier")
    else {
        panic!("expected an exact placed line offset carrier");
    };
    let origin = line_curve.origin().get();
    let direction = *line_curve.direction().as_raw();
    assert!(origin.distance(Point3::new(4.5, 0.0, 0.0)) < EPS_PLACED_OFFSET);
    assert!(vector_distance(direction, Vector3::new(0.0, 1.0, 0.0)) < EPS_PLACED_OFFSET);
    let end = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "iges:model:point#D3:end")
        .expect("placed line offset end point");
    assert!(end.position().get().distance(Point3::new(4.5, 2.0, 0.0)) < EPS_PLACED_OFFSET);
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
    let start = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "iges:model:point#D3:start")
        .expect("reflected offset start point");
    assert!(start.position().get().distance(Point3::new(3.5, 0.0, 0.0)) < EPS_PLACED_OFFSET);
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
        edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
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

        let offset = curve_by_id(result.ir(), "iges:model:curve#D3");
        let Some(SolvedCurveGeometry::Nurbs(nurbs)) = offset.geometry.solved() else {
            panic!("expected an exact degree-one offset carrier");
        };
        assert_eq!(nurbs.knots().as_slice(), [0.0, 0.0, 10.0, 10.0]);
        assert_eq!(
            nurbs.control_points(),
            vec![
                cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
                cadmpeg_ir::math::Point3::new(10.0, 3.0, 0.0),
            ]
        );
        let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Offset(
            definition_payload_0,
        ) = &result.ir().geometry.procedural_curves[0].definition()
        else {
            panic!("expected a retained linear offset law");
        };
        let Some(cadmpeg_ir::geometry::curve_offsets::CurveOffsetRange::Variable {
            distance_law:
                cadmpeg_ir::geometry::curve_offsets::CurveOffsetDistanceLaw::Linear {
                    basis,
                    distances,
                    control_range,
                },
            ..
        }) = definition_payload_0.range()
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
    let result = IgesCodec
        .decode(
            &mut Cursor::new(wide_control_linear_offset_line_file()),
            &DecodeOptions::default(),
        )
        .expect("wide linear offset file decodes");
    let offset = curve_by_id(result.ir(), "iges:model:curve#D3");
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = offset.geometry.solved() else {
        panic!("expected an exact degree-one offset carrier");
    };
    assert_eq!(
        nurbs.control_points(),
        vec![Point3::new(0.0, 2.0, 0.0), Point3::new(10.0, 2.0, 0.0)]
    );
}

#[test]
fn linear_offset_keeps_finite_endpoints_across_wide_distances() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(wide_distance_linear_offset_line_file()),
            &DecodeOptions::default(),
        )
        .expect("wide distance offset file decodes");
    let offset = curve_by_id(result.ir(), "iges:model:curve#D3");
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = offset.geometry.solved() else {
        panic!("expected an exact degree-one offset carrier");
    };
    assert_eq!(
        nurbs.control_points(),
        vec![
            Point3::new(0.0, -9.0e307, 0.0),
            Point3::new(10.0, 9.0e307, 0.0),
        ]
    );
}

#[test]
fn decode_solves_a_polynomial_coordinate_function_offset() {
    let result = decode(function_offset_line_file());

    let offset = curve_by_id(result.ir(), "iges:model:curve#D5");
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = offset.geometry.solved() else {
        panic!("expected an exact function-offset carrier");
    };
    assert_eq!(nurbs.knots().as_slice(), [0.0, 0.0, 10.0, 10.0]);
    assert_eq!(
        nurbs.control_points(),
        vec![
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(10.0, 3.0, 0.0),
        ]
    );
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Offset(
        definition_payload_0,
    ) = &result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("expected a retained coordinate-function offset law");
    };
    let Some(cadmpeg_ir::geometry::curve_offsets::CurveOffsetRange::Variable {
        distance_law:
            cadmpeg_ir::geometry::curve_offsets::CurveOffsetDistanceLaw::Coordinate {
                function,
                coordinate,
                basis,
                function_parameter_offset,
                function_parameter_scale,
            },
        ..
    }) = definition_payload_0.range()
    else {
        panic!("expected a retained coordinate-function offset law");
    };
    assert_eq!(function.as_str(), "iges:model:curve#D3");
    assert_eq!(coordinate.get(), 2);
    assert_eq!(
        *basis,
        cadmpeg_ir::geometry::curve_offsets::CurveOffsetLawBasis::Parameter
    );
    assert_eq!(function_parameter_offset.get(), 0.0);
    assert_eq!(function_parameter_scale.get(), 0.1);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

/// The ids in the `dropped=[..]` list of a `record.unreadable` message.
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

    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();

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

    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();

    crate::test_support::assert_gives_up(result.report(), &[("entity", 3)]);
    let given_up = result
        .report()
        .losses
        .iter()
        .find(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .unwrap();
    // A Type 134 source is a valid entity that no pass projects.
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
