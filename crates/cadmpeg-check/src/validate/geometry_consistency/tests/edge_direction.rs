// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::Check;

fn cube_with_spline_edge(poles: impl FnOnce(Point3, Point3) -> Vec<Point3>) -> CadIr {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let position = |ir: &CadIr, vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|candidate| &candidate.id == vertex)
            .expect("edge vertex");
        ir.geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("vertex point")
            .position()
            .get()
    };
    let edge = &ir.geometry.edges[0];
    let (start, end) = (
        position(&ir, &edge.ends.as_ref().unwrap().start),
        position(&ir, &edge.ends.as_ref().unwrap().end),
    );
    let curve_id = edge.curve().cloned().expect("cube edge curve");
    assert_eq!(
        ir.geometry
            .edges
            .iter()
            .filter(|edge| edge.curve() == Some(&curve_id))
            .count(),
        1
    );
    let controls = poles(start, end);
    let mut knots = vec![0.0];
    knots.extend((0..controls.len()).map(|index| f64::from(u32::try_from(index).unwrap())));
    knots.push(knots[knots.len() - 1]);
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .expect("edge curve");
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(1, knots, controls, None, false).unwrap(),
    ));
    curve.parameter_range = None;
    ir.geometry.edges[0].set_param_range(None);
    ir
}

fn against_curve_findings(ir: &CadIr) -> usize {
    let report = validate_neutral(ir).expect("validate the neutral model");
    report
        .findings
        .iter()
        .filter(|finding| {
            finding.check == Check::GeometricConsistency
                && finding.entity.as_deref() == Some(ir.geometry.edges[0].id.as_str())
                && finding.rule.as_str()
                    == "geometry_consistency.edge-runs-against-curve-start-vertex"
        })
        .count()
}

#[test]
fn a_rangeless_edge_along_its_curve_has_no_direction_finding() {
    let ir = cube_with_spline_edge(|start, end| vec![start, end]);
    assert_eq!(against_curve_findings(&ir), 0);
}

#[test]
fn a_rangeless_edge_against_its_curve_is_flagged() {
    let ir = cube_with_spline_edge(|start, end| vec![end, start]);
    assert_eq!(against_curve_findings(&ir), 1);
}

#[test]
fn a_rangeless_edge_on_a_closed_curve_has_no_direction_finding() {
    let ir = cube_with_spline_edge(|start, end| vec![end, start, end]);
    assert_eq!(against_curve_findings(&ir), 0);
}

#[test]
fn a_rangeless_edge_on_part_of_its_curve_has_no_direction_finding() {
    let ir = cube_with_spline_edge(|start, end| {
        let beyond = |from: Point3, to: Point3| {
            Point3::new(
                2.0 * to.x - from.x,
                2.0 * to.y - from.y,
                2.0 * to.z - from.z,
            )
        };
        vec![beyond(start, end), beyond(end, start)]
    });
    assert_eq!(against_curve_findings(&ir), 0);
}

#[test]
fn a_vertexless_edge_on_a_placed_open_carrier_is_flagged() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::PlacedCurve;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::transform::Transform;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().expect("edge curve");
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .expect("edge curve");
    let line = SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).expect("line"),
    );
    let placement = Transform::affine([
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("placement");
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(line), placement).expect("placed curve"),
    ));
    curve.parameter_range = None;
    ir.geometry.edges[0].ends = None;
    ir.geometry.edges[0].set_param_range(None);
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        report.findings.iter().any(|finding| {
            finding.check == Check::GeometricConsistency
                && finding.entity.as_deref() == Some(ir.geometry.edges[0].id.as_str())
                && finding.rule.as_str() == "geometry_consistency.edge-no-vertex-lies-open-carrier"
        }),
        "expected open-carrier finding on placed line edge, got: {:?}",
        report.findings
    );
}

#[test]
fn a_vertexless_parameterized_intersection_is_closed_by_its_supports_not_its_cache() {
    let mut ir = cadmpeg_ir::test_support::vertex_tolerance::tolerant_edge_cube();
    // The supports run over [0, 10] from one corner to the other; the cache is
    // a full circle, which closes on itself.
    ir.geometry.edges[0].ends = None;
    ir.geometry.edges[0].set_param_range(None);
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        report.findings.iter().any(|finding| {
            finding.entity.as_deref() == Some(ir.geometry.edges[0].id.as_str())
                && finding.rule.as_str() == "geometry_consistency.edge-no-vertex-lies-open-carrier"
        }),
        "expected the open-carrier finding, got: {:?}",
        report.findings
    );
}
