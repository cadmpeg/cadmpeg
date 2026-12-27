// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::test_support::edit;

#[test]
fn periodic_nurbs_parameters_preserve_phase_and_wrap_for_evaluation() {
    let nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ],
        None,
        true,
    )
    .unwrap();
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs.clone()));
    assert_eq!(
        cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            0.5
        ),
        cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            2.5
        )
    );

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = geometry;
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        ir.geometry.edges[0].curve().cloned(),
        Some([0.5, 2.5]),
    )
    .unwrap();
    assert!(!validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));

    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        ir.geometry.edges[0].curve().cloned(),
        Some([0.5, 2.500_001]),
    )
    .unwrap();
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));

    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = &mut ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry
    else {
        panic!("unexpected branch")
    };
    {
        let replacement = false;
        edit::replace(nurbs, |previous| {
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                previous.degree(),
                previous.knots().to_vec(),
                previous.pole_rows().clone(),
                replacement,
            )
        })
        .unwrap();
    };
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        ir.geometry.edges[0].curve().cloned(),
        Some([0.5, 2.5]),
    )
    .unwrap();
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));
}
