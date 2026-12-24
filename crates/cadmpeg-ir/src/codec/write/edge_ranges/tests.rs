// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::unstated_edge_ranges;
use crate::geometry::analytic::CircleCurve;
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::{Curve, CurveGeometry, PlacedCurve, SolvedCurveGeometry};
use crate::ids::{CurveId, EdgeId, PointId, VertexId};
use crate::math::{Point3, Vector3};
use crate::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use crate::transform::Transform;
use crate::units::FinitePoint3;
use crate::CadIr;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

/// Distance within which a stated parameter equals the expected one.
const EPS_PARAMETER: f64 = 1.0e-12;

/// The range that the plan states for an edge on `curve` from the first of
/// `vertices` to the last, and whether the plan exchanges its ends.
fn stated_range(
    curve: SolvedCurveGeometry,
    vertices: &[Point3],
    directed: bool,
) -> Option<([f64; 2], bool)> {
    let mut ir = CadIr::empty();
    let vertex = |key: usize| VertexId::mint(format!("test:model:vertex#{key}")).expect("id");
    for (key, position) in vertices.iter().enumerate() {
        let point = PointId::mint(format!("test:model:point#{key}")).expect("id");
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(*position).expect("finite"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertex(key),
            point,
            tolerance: None,
        });
    }
    let curve_id = CurveId::mint("test:model:curve#c").expect("id");
    ir.geometry.curves.push(Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(curve),
        parameter_range: None,
        source_object: None,
    });
    ir.geometry.edges.push(Edge {
        id: EdgeId::mint("test:model:edge#e").expect("id"),
        carrier: EdgeCarrier::Curve(curve_id),
        ends: Some(EdgeEnds::new(vertex(0), vertex(vertices.len() - 1))),
        tolerance: None,
    });
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let plan = unstated_edge_ranges(&ctx, &ir, |_| directed).expect("no resource limit")?;
    plan.apply(&mut ir);
    let edge = &ir.geometry.edges[0];
    let exchanged = edge.ends.as_ref().expect("ends").start != vertex(0);
    edge.param_range().map(|range| (range.get(), exchanged))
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

/// The degree-1 curve through `poles` with a knot at each whole parameter.
fn path(poles: &[[f64; 2]], periodic: bool) -> SolvedCurveGeometry {
    let last = u32::try_from(poles.len() - 1).expect("few poles");
    let mut knots = vec![0.0];
    knots.extend((0..=last).map(f64::from));
    knots.push(f64::from(last));
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            knots,
            poles
                .iter()
                .map(|[x, y]| Point3::new(*x, *y, 0.0))
                .collect(),
            None,
            periodic,
        )
        .expect("path"),
    )
}

#[track_caller]
fn assert_range(actual: Option<([f64; 2], bool)>, expected: [f64; 2], exchanged: bool) {
    let (range, was_exchanged) = actual.expect("a stated range");
    assert!(
        range
            .into_iter()
            .zip(expected)
            .all(|(value, expected)| (value - expected).abs() <= EPS_PARAMETER),
        "{range:?} is not {expected:?}"
    );
    assert_eq!(was_exchanged, exchanged);
}

#[test]
fn an_arc_starts_within_the_first_turn() {
    let ends = [Point3::new(0.0, -1.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
    let expected = [1.5 * PI, TAU];
    assert_range(stated_range(unit_circle(), &ends, true), expected, false);
    let placed = PlacedCurve::try_new(Box::new(unit_circle()), Transform::identity())
        .expect("placed circle");
    let placed = SolvedCurveGeometry::Transformed(placed);
    assert_range(stated_range(placed, &ends, true), expected, false);
}

#[test]
fn a_closed_circle_edge_states_the_turn_from_a_vertex_off_the_angle_zero() {
    let top = [Point3::new(0.0, 1.0, 0.0)];
    let expected = [FRAC_PI_2, FRAC_PI_2 + TAU];
    assert_range(stated_range(unit_circle(), &top, true), expected, false);
    let origin = [Point3::new(1.0, 0.0, 0.0)];
    assert_eq!(stated_range(unit_circle(), &origin, true), None);
}

#[test]
fn an_edge_on_a_spline_runs_between_its_vertices() {
    let line = path(&[[0.0, 0.0], [10.0, 0.0]], false);
    let ends = [Point3::new(2.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0)];
    assert_range(stated_range(line.clone(), &ends, false), [0.2, 0.5], false);
    let against = [ends[1], ends[0]];
    assert_range(
        stated_range(line.clone(), &against, false),
        [0.2, 0.5],
        true,
    );
    assert_eq!(stated_range(line, &against, true), None);
}

#[test]
fn an_edge_on_a_periodic_spline_crosses_the_seam() {
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
    let ends = [Point3::new(0.0, 0.5, 0.0), Point3::new(0.5, 0.0, 0.0)];
    let periodic = stated_range(path(&square, true), &ends, true);
    assert_range(periodic, [3.5, 4.5], false);
    assert_eq!(stated_range(path(&square, false), &ends, true), None);
}
