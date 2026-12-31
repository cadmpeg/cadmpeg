// SPDX-License-Identifier: Apache-2.0
//! Wire edges that state no parameter range, written and read back.

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::geometry::analytic::{LineCurve, ParabolaCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::topology::{EdgeCarrier, EdgeEnds};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::loss::UsdLossCode;
use crate::test_support::{decode, has, losses, round_trip};

const READ_BACK: f64 = 1e-6;

const LINE: &str = "#usda 1.0\ndef BasisCurves \"C\"\n{\n    uniform token type = \"linear\"\n    int[] curveVertexCounts = [2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0)]\n}\n";

fn wire_edge(geometry: SolvedCurveGeometry, vertices: &[Point3]) -> CadIr {
    let (mut ir, _, _) = decode(LINE).into_parts();
    let topology = &mut ir.geometry;
    topology.curves[0].geometry = CurveGeometry::Solved(geometry);
    topology.curves[0].parameter_range = None;
    topology.points.truncate(vertices.len());
    topology.vertices.truncate(vertices.len());
    for (point, position) in topology.points.iter_mut().zip(vertices) {
        point.set_position(FinitePoint3::new(*position).expect("finite"));
    }
    let [start, end] = [0, vertices.len() - 1].map(|at| {
        let point = &topology.points[at].id;
        topology
            .vertices
            .iter()
            .find(|vertex| vertex.point == *point)
            .expect("the vertex of the point")
            .id
            .clone()
    });
    let edge = &mut topology.edges[0];
    edge.carrier = EdgeCarrier::unbounded(edge.curve().cloned());
    edge.ends = Some(EdgeEnds::new(start, end));
    ir
}

pub(super) fn read_back(ir: &CadIr) -> Vec<Point3> {
    let back = round_trip(ir, "usda-1.0");
    let [curve] = back.geometry.curves.as_slice() else {
        panic!("one curve: {:?}", back.geometry.curves);
    };
    let geometry = curve.geometry.solved().expect("solved curve");
    let [start, end] = back.geometry.edges[0].param_range().map_or_else(
        || {
            geometry
                .closed_traversal_range()
                .expect("a closed curve")
                .endpoints()
        },
        FiniteVector::get,
    );
    (0..=8)
        .map(|step| {
            let parameter = start + (end - start) * f64::from(step) / 8.0;
            curve_point(EvaluationAdmission::Standard, geometry, parameter)
                .expect("point")
                .get()
        })
        .collect()
}

pub(super) fn near(point: Point3, [x, y, z]: [f64; 3]) -> bool {
    point.distance(Point3::new(x, y, z)) < READ_BACK
}

fn reports(ir: &CadIr, code: UsdLossCode) -> bool {
    has(&losses(ir), &code.kind().to_string())
}

const SQUARE: [[f64; 2]; 5] = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0]];

fn square(knots: [f64; 7], periodic: bool) -> SolvedCurveGeometry {
    let corners = SQUARE.map(|[x, y]| Point3::new(x, y, 0.0)).to_vec();
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(1, knots.to_vec(), corners, None, periodic).expect("spline"),
    )
}

fn unit_circle() -> SolvedCurveGeometry {
    cadmpeg_test_support::model::xy_circle(1.0)
}

#[test]
fn a_circle_edge_on_one_vertex_is_a_full_turn_from_that_vertex() {
    let points = read_back(&wire_edge(unit_circle(), &[Point3::new(0.0, 1.0, 0.0)]));
    assert!(near(points[0], [0.0, 1.0, 0.0]), "{points:?}");
    assert!(near(points[4], [0.0, -1.0, 0.0]), "{points:?}");
    assert!(near(points[8], [0.0, 1.0, 0.0]), "{points:?}");
}

#[test]
fn a_circle_edge_on_one_vertex_starts_there_on_a_circle_with_an_interval() {
    let mut ir = wire_edge(unit_circle(), &[Point3::new(0.0, 1.0, 0.0)]);
    ir.geometry.curves[0].parameter_range =
        IncreasingParameterInterval::new([0.0, std::f64::consts::TAU]);
    let points = read_back(&ir);
    assert!(near(points[0], [0.0, 1.0, 0.0]), "{points:?}");
    assert!(near(points[8], [0.0, 1.0, 0.0]), "{points:?}");
}

#[test]
fn a_spline_edge_with_no_range_runs_between_its_vertices() {
    let line = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("spline");
    let ir = wire_edge(
        SolvedCurveGeometry::Nurbs(line),
        &[Point3::new(2.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0)],
    );
    let points = read_back(&ir);
    assert!(near(points[0], [2.0, 0.0, 0.0]), "{points:?}");
    assert!(near(points[8], [5.0, 0.0, 0.0]), "{points:?}");
}

fn lift() -> Transform {
    cadmpeg_test_support::model::translate(0.0, 0.0, 5.0)
}

#[test]
fn a_periodic_spline_edge_across_the_seam_keeps_its_part() {
    let periodic = square([-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0], true);
    let placed = SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(periodic.clone()), lift()).expect("placement"),
    );
    for (geometry, z) in [(periodic, 0.0), (placed, 5.0)] {
        let ir = wire_edge(
            geometry,
            &[Point3::new(0.0, 2.0, z), Point3::new(2.0, 0.0, z)],
        );
        let points = read_back(&ir);
        for (at, corner) in [(0, [0.0, 2.0, z]), (4, [0.0, 0.0, z]), (8, [2.0, 0.0, z])] {
            assert!(near(points[at], corner), "{points:?}");
        }
        assert!(!reports(&ir, UsdLossCode::ExportCurveRangeNotWritten));
    }
}

#[test]
fn an_edge_against_a_closed_spline_that_does_not_repeat_reports_its_arc() {
    let ir = wire_edge(
        square([0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], false),
        &[Point3::new(0.0, 2.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
    );
    let points = read_back(&ir);
    assert!(near(points[0], [2.0, 0.0, 0.0]), "{points:?}");
    assert!(near(points[4], [4.0, 4.0, 0.0]), "{points:?}");
    assert!(near(points[8], [0.0, 2.0, 0.0]), "{points:?}");
    assert!(reports(&ir, UsdLossCode::ExportEdgeRangeAssumed));
}

#[test]
fn a_vertex_off_its_circle_within_the_tolerance_of_the_edge_is_widened() {
    let mut ir = wire_edge(
        unit_circle(),
        &[Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.1, 0.0)],
    );
    let start = ir.geometry.edges[0].start().cloned().expect("a start");
    for vertex in &mut ir.geometry.vertices {
        vertex.tolerance = (vertex.id == start)
            .then(|| PositiveLength::new(0.5))
            .flatten();
    }
    let points = read_back(&ir);
    assert!(near(points[0], [1.0, 0.0, 0.0]), "{points:?}");
    assert!(near(points[8], [0.0, 1.0, 0.0]), "{points:?}");
    assert!(reports(&ir, UsdLossCode::ExportVertexToleranceWidened));
}

#[test]
fn a_placed_line_runs_between_its_vertices() {
    let line =
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).expect("line");
    let placed =
        PlacedCurve::try_new(Box::new(SolvedCurveGeometry::Line(line)), lift()).expect("placement");
    let ir = wire_edge(
        SolvedCurveGeometry::Transformed(placed),
        &[Point3::new(1.0, 0.0, 5.0), Point3::new(3.0, 0.0, 5.0)],
    );
    let points = read_back(&ir);
    assert!(near(points[0], [1.0, 0.0, 5.0]), "{points:?}");
    assert!(near(points[8], [3.0, 0.0, 5.0]), "{points:?}");
}

fn parabola() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.5,
        )
        .expect("parabola"),
    )
}

#[test]
fn a_parabola_edge_on_one_vertex_is_not_written() {
    let ir = wire_edge(parabola(), &[Point3::new(0.0, 0.0, 0.0)]);
    assert!(has(&losses(&ir), "export.curve-not-written"));
}

#[test]
fn an_edge_against_its_parabola_runs_between_its_vertices() {
    let ir = wire_edge(
        parabola(),
        &[Point3::new(2.0, 2.0, 0.0), Point3::new(0.0, 0.0, 0.0)],
    );
    let points = read_back(&ir);
    assert!(near(points[0], [0.0, 0.0, 0.0]), "{points:?}");
    assert!(near(points[8], [2.0, 2.0, 0.0]), "{points:?}");
}

#[test]
fn an_unranged_nurbs_edge_shifted_away_from_its_vertices_is_refused() {
    let shifted = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 100.0, 0.0), Point3::new(1.0, 100.0, 0.0)],
            None,
            false,
        )
        .expect("spline"),
    );
    let ir = wire_edge(
        shifted,
        &[Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
    );
    assert!(reports(&ir, UsdLossCode::ExportCurveNotWritten));
}

#[test]
fn an_unranged_placed_nurbs_edge_on_its_vertices_is_written() {
    let base = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("spline"),
    );
    let shift = Transform::from_finite_rows([
        [
            cadmpeg_ir::scalar::FiniteReal::ONE,
            cadmpeg_ir::scalar::FiniteReal::ZERO,
            cadmpeg_ir::scalar::FiniteReal::ZERO,
            cadmpeg_ir::scalar::FiniteReal::ZERO,
        ],
        [
            cadmpeg_ir::scalar::FiniteReal::ZERO,
            cadmpeg_ir::scalar::FiniteReal::ONE,
            cadmpeg_ir::scalar::FiniteReal::ZERO,
            cadmpeg_ir::scalar::FiniteReal::new(100.0).expect("finite"),
        ],
        [
            cadmpeg_ir::scalar::FiniteReal::ZERO,
            cadmpeg_ir::scalar::FiniteReal::ZERO,
            cadmpeg_ir::scalar::FiniteReal::ONE,
            cadmpeg_ir::scalar::FiniteReal::ZERO,
        ],
    ]);
    let placed = SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(base), shift).expect("placement"),
    );
    let ir = wire_edge(
        placed,
        &[Point3::new(0.0, 100.0, 0.0), Point3::new(1.0, 100.0, 0.0)],
    );
    let points = read_back(&ir);
    let close = |got: Point3, want: [f64; 3]| {
        got.distance(Point3::new(want[0], want[1], want[2])) <= 1.0e-5
    };
    assert!(close(points[0], [0.0, 100.0, 0.0]), "{points:?}");
    assert!(
        close(points[points.len() - 1], [1.0, 100.0, 0.0]),
        "{points:?}"
    );
}

#[test]
fn an_unranged_nurbs_edge_within_linear_tolerance_is_written() {
    let base = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("spline"),
    );
    let mut ir = wire_edge(
        base,
        &[Point3::new(0.0, 0.001, 0.0), Point3::new(1.0, 0.001, 0.0)],
    );
    ir.tolerances.linear = PositiveLength::new(0.01).expect("positive");
    ir.geometry.edges[0].tolerance = None;
    for vertex in &mut ir.geometry.vertices {
        vertex.tolerance = None;
    }
    let points = read_back(&ir);
    assert!(near(points[0], [0.0, 0.0, 0.0]), "{points:?}");
    assert!(
        near(points[points.len() - 1], [1.0, 0.0, 0.0]),
        "{points:?}"
    );
}
