// SPDX-License-Identifier: Apache-2.0

use super::super::write_at;
use crate::test_support::decode;
use crate::test_support::test_curves_and_surfaces::conic_arc_file;
use crate::IgesVersion;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;

#[test]
fn encode_emits_the_typed_ellipse_form_for_v5_0() {
    let decoded = decode(conic_arc_file(0, b"104,0.25,0,1,0,0,-1,0,2,0,0,1;"));
    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_0);
    assert!(!report.losses.iter().any(|loss| {
        loss.code.taxonomy() == cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred
    }));

    let round_trip = decode(written);
    let conic = round_trip
        .ir()
        .native
        .namespace_any("iges")
        .expect("the output has an IGES namespace")
        .arenas()["entities"]
        .iter()
        .find(|record| record.field("entity_type") == Some(104.into()))
        .expect("the output has a Type 104 entity");
    assert_eq!(conic.field("form"), Some(1.into()));
    assert!(round_trip.report().losses.is_empty());
    assert_eq!(
        round_trip.report().dialects().unwrap().primary().declared()["effective_version"],
        "5.0"
    );
    let validation =
        cadmpeg_ir::validate_neutral(round_trip.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn transformed_nurbs_overflow_is_refused_without_changing_the_source() {
    let nurbs = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![
            Point3::new(f64::MAX, 0.0, 0.0),
            Point3::new(f64::MAX, 1.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let transform = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, f64::MAX],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedCurve::try_new(
            Box::new(SolvedCurveGeometry::Nurbs(nurbs)),
            transform,
        )
        .expect("placed curve"),
    ));
    let before = geometry.clone();
    let error =
        crate::writer::flatten_curve(geometry.solved().expect("solved carrier")).unwrap_err();
    assert!(error.to_string().contains("non-finite"));
    assert_eq!(geometry, before);
}

#[test]
fn a_spline_under_a_scale_is_its_scaled_poles() {
    let nurbs = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 5.0, 6.0)],
        None,
        false,
    )
    .unwrap();
    let scale = cadmpeg_ir::transform::Transform::affine([
        [2.0, 0.0, 0.0, 1.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .unwrap();
    let placed = SolvedCurveGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedCurve::try_new(
            Box::new(SolvedCurveGeometry::Nurbs(nurbs)),
            scale,
        )
        .expect("placed curve"),
    );
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(written)) =
        crate::writer::flatten_curve(&placed).expect("a spline without a placement")
    else {
        panic!("a spline stays a spline");
    };
    assert_eq!(
        written
            .control_points()
            .iter()
            .map(|pole| pole.get())
            .collect::<Vec<_>>(),
        [Point3::new(3.0, 4.0, 6.0), Point3::new(9.0, 10.0, 12.0)]
    );
}

/// The Type 126 closed flag (PROP2) states whether the curve starts and ends
/// at one point over the parameter range that the entity states, within the
/// Global minimum resolution.
#[test]
fn the_type_126_closed_flag_follows_the_stated_parameter_range() {
    let circle = SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("a circle"),
    )
    .to_nurbs([0.0, std::f64::consts::TAU], 4)
    .expect("a rational circle over one turn");
    let degree = usize::try_from(circle.degree()).expect("a degree");
    let knots = circle
        .knots()
        .finite_knots()
        .map(cadmpeg_ir::scalar::FiniteReal::get)
        .collect::<Vec<_>>();
    let domain = [knots[degree], knots[circle.control_points().len()]];
    for (range, closed) in [
        (domain, "1"),
        ([domain[0], domain[0].midpoint(domain[1])], "0"),
        ([domain[0].midpoint(domain[1]), domain[1]], "0"),
    ] {
        let mut entities = [crate::writer::encode_nurbs(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &circle,
            cadmpeg_ir::units::FiniteVector::new(range).expect("a finite range"),
            "circle",
        )
        .expect("the curve is written")];
        crate::writer::state_spline_claims(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut entities,
            cadmpeg_ir::units::COINCIDENCE_TOLERANCE,
            &mut Vec::new(),
        )
        .expect("the claims are stated");
        let [entity] = entities;
        let parameters = String::from_utf8(entity.parameter_body).expect("ASCII parameters");
        assert_eq!(entity.type_code, 126);
        assert_eq!(
            parameters.split(',').nth(3),
            Some(closed),
            "range {range:?}: {parameters}"
        );
    }
}

fn spline_entity(body: &str, claims: Option<Vec<Point3>>) -> crate::writer::Entity {
    crate::writer::Entity {
        type_code: 126,
        form: 0,
        label: "NURBS",
        status: crate::writer::EntityStatus::Independent,
        parameter_body: body.as_bytes().to_vec(),
        transform: None,
        restates: Vec::new(),
        spline_claims: claims.map(|control_points| crate::writer::SplineClaims::Curve {
            control_points,
            endpoint_distance: Some(1.0),
        }),
    }
}

/// A control point whose distance from the first is not finite leaves the
/// control points without a plane, so `PROP1` is 0 with zero normal fields.
#[test]
fn control_points_beyond_the_finite_range_define_no_plane() {
    let mut entities = [spline_entity(
        "3,1,@PLANAR@,@CLOSED@,1,0,@NORMAL@;",
        Some(vec![
            Point3::new(-1.0e308, 0.0, 0.0),
            Point3::new(1.0e308, 0.0, 0.0),
            Point3::new(-1.0e308, 1.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ]),
    )];
    crate::writer::state_spline_claims(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut entities,
        cadmpeg_ir::units::COINCIDENCE_TOLERANCE,
        &mut Vec::new(),
    )
    .expect("the claims are stated");
    let [entity] = entities;
    assert_eq!(
        String::from_utf8(entity.parameter_body).expect("ASCII parameters"),
        "3,1,0,0,1,0,0,0,0;"
    );
}

/// The writer refuses a Type 126 body that does not hold each claim once, and
/// any body that keeps a claim it did not state.
#[test]
fn an_unstated_spline_claim_is_refused() {
    let points = vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
    for (name, entity) in [
        (
            "missing claim",
            spline_entity("1,1,@PLANAR@,1,0,@NORMAL@;", Some(points.clone())),
        ),
        (
            "repeated claim",
            spline_entity("1,1,@PLANAR@,@CLOSED@,@CLOSED@,@NORMAL@;", Some(points)),
        ),
        (
            "claim without values",
            spline_entity("1,1,@PLANAR@,@CLOSED@,1,0,@NORMAL@;", None),
        ),
    ] {
        let mut entities = [entity];
        assert!(
            matches!(
                crate::writer::state_spline_claims(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    &mut entities,
                    cadmpeg_ir::units::COINCIDENCE_TOLERANCE,
                    &mut Vec::new(),
                ),
                Err(cadmpeg_core::CodecError::Malformed(_))
            ),
            "{name}"
        );
    }
}
