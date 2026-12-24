// SPDX-License-Identifier: Apache-2.0
//! Wire edges that state no parameter range, written and read back.

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve, ParabolaCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{EdgeCarrier, EdgeEnds, IncreasingParameterInterval};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

use crate::loss::UsdLossCode;
use crate::test_support::{decode, has, losses, round_trip};

/// Distance in millimetres within which a point read back equals the written
/// one. The layer holds binary32 points in metres.
const READ_BACK: f64 = 1e-6;

const LINE: &str = "#usda 1.0\ndef BasisCurves \"C\"\n{\n    uniform token type = \"linear\"\n    int[] curveVertexCounts = [2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0)]\n}\n";

/// A document whose one edge lies on `geometry`, states no range, and runs
/// from the first of `vertices` to the last.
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

/// The points at nine even steps of the one edge of `ir`, written and read
/// back.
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
        |range| range.get(),
    );
    (0..=8)
        .map(|step| {
            let parameter = start + (end - start) * f64::from(step) / 8.0;
            curve_point_solved(EvaluationAdmission::Standard, geometry, parameter)
                .expect("point")
                .get()
        })
        .collect()
}

pub(super) fn near(point: Point3, [x, y, z]: [f64; 3]) -> bool {
    point.distance(Point3::new(x, y, z)) < READ_BACK
}

/// Whether the write of `ir` reports `code`.
fn reports(ir: &CadIr, code: UsdLossCode) -> bool {
    has(&losses(ir), &code.kind().to_string())
}

/// The corners, first and last alike, of a square with sides of 4.
const SQUARE: [[f64; 2]; 5] = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0]];

/// The spline that runs along [`SQUARE`] with one parameter unit for a side.
fn square(knots: [f64; 7], periodic: bool) -> SolvedCurveGeometry {
    let corners = SQUARE.map(|[x, y]| Point3::new(x, y, 0.0)).to_vec();
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(1, knots.to_vec(), corners, None, periodic).expect("spline"),
    )
}

fn unit_circle() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("circle"),
    )
}

#[test]
fn a_circle_edge_with_no_range_runs_between_its_vertices() {
    let ir = wire_edge(
        unit_circle(),
        &[Point3::new(0.0, 1.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
    );
    let points = read_back(&ir);
    assert!(near(points[0], [0.0, 1.0, 0.0]), "{points:?}");
    assert!(near(points[8], [1.0, 0.0, 0.0]), "{points:?}");
    // Counterclockwise from (0, 1) to (1, 0), the arc stays out of the first
    // quadrant.
    assert!(
        points[1..8]
            .iter()
            .all(|point| point.x <= READ_BACK || point.y <= READ_BACK),
        "{points:?}"
    );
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
fn a_circle_edge_with_a_vertex_off_the_circle_ends_at_the_foot_of_the_vertex() {
    let ir = wire_edge(
        unit_circle(),
        &[Point3::new(0.0, 1.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
    );
    let points = read_back(&ir);
    assert!(near(points[0], [0.0, 1.0, 0.0]), "{points:?}");
    assert!(near(points[8], [1.0, 0.0, 0.0]), "{points:?}");
    assert!(has(&losses(&ir), "record.invalid"));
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

/// The placement that moves a point by 5 along z.
fn lift() -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ])
    .expect("transform")
}

#[test]
fn a_periodic_spline_edge_across_the_seam_is_written_whole() {
    let periodic = square([-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0], true);
    let placed = SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(periodic.clone()), lift()).expect("placement"),
    );
    for (geometry, z) in [(periodic, 0.0), (placed, 5.0)] {
        // The edge runs from the last side of the square to the first.
        let ir = wire_edge(
            geometry,
            &[Point3::new(0.0, 2.0, z), Point3::new(2.0, 0.0, z)],
        );
        let points = read_back(&ir);
        for (at, [x, y]) in SQUARE.into_iter().enumerate() {
            assert!(near(points[2 * at], [x, y, z]), "{points:?}");
        }
        assert!(reports(&ir, UsdLossCode::ExportCurveRangeNotWritten));
    }
}

/// The edge runs from the last side of the square to the first. The spline
/// does not repeat, so the edge takes the three corners between them and not
/// the one where the spline closes.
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

/// The tolerance of one vertex admits both ends of the edge. The other vertex
/// lies off the line by more than its own.
#[test]
fn a_vertex_off_its_line_within_the_tolerance_of_the_edge_is_widened() {
    let line =
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).expect("line");
    let mut ir = wire_edge(
        SolvedCurveGeometry::Line(line),
        &[Point3::new(1.0, 0.0, 0.0), Point3::new(3.0, 0.1, 0.0)],
    );
    let start = ir.geometry.edges[0].start().cloned().expect("a start");
    for vertex in &mut ir.geometry.vertices {
        vertex.tolerance = (vertex.id == start)
            .then(|| PositiveLength::new(0.5))
            .flatten();
    }
    let points = read_back(&ir);
    assert!(near(points[0], [1.0, 0.0, 0.0]), "{points:?}");
    assert!(near(points[8], [3.0, 0.0, 0.0]), "{points:?}");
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

/// The parabola of the points `(t² / 2, t)`.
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
