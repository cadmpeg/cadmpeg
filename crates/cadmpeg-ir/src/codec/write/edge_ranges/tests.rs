// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{unstated_edge_ranges, EdgeRangePlan};
use crate::geometry::analytic::{CircleCurve, ParabolaCurve};
use crate::geometry::curve_payloads::SubsetCurveConstruction;
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::{Curve, CurveGeometry, PlacedCurve, ProceduralCurve, SolvedCurveGeometry};
use crate::ids::{CurveId, EdgeId, PointId, ProceduralCurveId, VertexId};
use crate::index::ModelIndex;
use crate::math::{Point3, Vector3};
use crate::topology::{Edge, EdgeCarrier, EdgeEnds, IncreasingParameterInterval, Point, Vertex};
use crate::transform::Transform;
use crate::units::FinitePoint3;
use crate::CadIr;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

/// Distance within which a stated parameter equals the expected one.
const EPS_PARAMETER: f64 = 1.0e-12;

/// A document whose one edge lies on `curve`, states no range, and runs from
/// the first of `vertices` to the last.
fn unranged(curve: SolvedCurveGeometry, vertices: &[Point3]) -> CadIr {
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
    ir
}

/// [`unranged`] on the part `range` of `source`, run against it where `sense`
/// is false.
fn unranged_on_trim(
    source: SolvedCurveGeometry,
    range: [f64; 2],
    sense: bool,
    vertices: &[Point3],
) -> CadIr {
    let source_id = CurveId::mint("test:model:curve#source").expect("id");
    let subset =
        SubsetCurveConstruction::try_new(source_id.clone(), range, sense, None).expect("a trim");
    let mut ir = unranged(subset.local_cache(&source).expect("a cache"), vertices);
    ir.geometry.curves.push(Curve {
        id: source_id,
        geometry: CurveGeometry::Solved(source),
        parameter_range: None,
        source_object: None,
    });
    let curve = ir.geometry.curves[0].id.clone();
    let construction = ProceduralCurveId::mint("test:model:construction#c").expect("id");
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(construction, ProceduralCurveDefinition::Subset(subset)),
        )
        .expect("the trim defines the curve");
    ir
}

/// The plan for the edge of `ir`, whose direction a use fixes where
/// `directed` is true.
fn plan(ir: &CadIr, directed: bool) -> Option<EdgeRangePlan> {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let index = ModelIndex::new_model_only(ir);
    unstated_edge_ranges(&ctx, &index, &ir.geometry, |_| directed).expect("no resource limit")
}

/// The range that the plan states for the edge of `ir`, and whether the plan
/// exchanges its ends.
fn planned_range(mut ir: CadIr, directed: bool) -> Option<([f64; 2], bool)> {
    let plan = plan(&ir, directed)?;
    let start = ir.geometry.edges[0].start().cloned();
    plan.apply(&mut ir);
    let edge = &ir.geometry.edges[0];
    let exchanged = edge.start() != start.as_ref();
    edge.param_range().map(|range| (range.get(), exchanged))
}

/// [`planned_range`] of the edge of [`unranged`].
fn stated_range(
    curve: SolvedCurveGeometry,
    vertices: &[Point3],
    directed: bool,
) -> Option<([f64; 2], bool)> {
    planned_range(unranged(curve, vertices), directed)
}

/// The point of [`unit_circle`] at `angle`.
fn on_circle(angle: f64) -> Point3 {
    Point3::new(angle.cos(), angle.sin(), 0.0)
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
fn a_closed_circle_edge_states_the_turn_from_its_vertex() {
    for angle in [0.0, FRAC_PI_2] {
        let range = stated_range(unit_circle(), &[on_circle(angle)], true);
        assert_range(range, [angle, angle + TAU], false);
    }
    // The interval of the circle starts at its bottom point.
    let mut ir = unranged(unit_circle(), &[on_circle(-FRAC_PI_2)]);
    let interval = [-FRAC_PI_2, 1.5 * PI];
    ir.geometry.curves[0].parameter_range = IncreasingParameterInterval::new(interval);
    assert_range(planned_range(ir, true), interval, false);
    let mut ir = unranged(unit_circle(), &[on_circle(FRAC_PI_2)]);
    ir.geometry.curves[0].parameter_range = IncreasingParameterInterval::new(interval);
    let from_the_top = [FRAC_PI_2, FRAC_PI_2 + TAU];
    assert_range(planned_range(ir, true), from_the_top, false);
    // The circle states half a turn, so no whole turn lies on it.
    let mut ir = unranged(unit_circle(), &[on_circle(0.0)]);
    ir.geometry.curves[0].parameter_range = IncreasingParameterInterval::new([0.0, PI]);
    assert_eq!(planned_range(ir, true), None);
}

#[test]
fn a_closed_edge_states_the_whole_of_a_curve_that_closes_at_its_vertex() {
    let corner = [Point3::new(0.0, 0.0, 0.0)];
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
    for periodic in [false, true] {
        let closed = stated_range(path(&square, periodic), &corner, true);
        assert_range(closed, [0.0, 4.0], false);
        let middle = [Point3::new(0.5, 0.0, 0.0)];
        assert_eq!(stated_range(path(&square, periodic), &middle, true), None);
    }
    assert_eq!(stated_range(path(&square[..3], false), &corner, true), None);
    // A whole turn trimmed from the top of the circle.
    let turn = [FRAC_PI_2, FRAC_PI_2 + TAU];
    let top = unranged_on_trim(unit_circle(), turn, true, &[on_circle(FRAC_PI_2)]);
    assert_range(planned_range(top, true), [0.0, TAU], false);
    let bottom = unranged_on_trim(unit_circle(), turn, true, &[on_circle(-FRAC_PI_2)]);
    assert_eq!(planned_range(bottom, true), None);
}

/// Sweeps of a circle: the angle of the end of a third of a turn is past the
/// sweep by one rounding step.
const SWEEPS: [f64; 6] = [FRAC_PI_2, TAU / 3.0, PI, 3.2, 1.5 * PI, 6.0];

#[test]
fn an_edge_over_a_trimmed_circle_spans_the_trim() {
    for from in [0.0, 0.7, 4.0, -2.0] {
        for sweep in SWEEPS {
            let ends = [on_circle(from), on_circle(from + sweep)];
            let back = [ends[1], ends[0]];
            let trimmed = |sense, ends: &[Point3]| {
                unranged_on_trim(unit_circle(), [from, from + sweep], sense, ends)
            };
            let whole = [0.0, sweep];
            assert_range(planned_range(trimmed(true, &ends), true), whole, false);
            assert_range(planned_range(trimmed(false, &back), true), whole, false);
            // An edge that runs against the trimmed curve.
            assert_range(planned_range(trimmed(true, &back), false), whole, true);
            assert_range(planned_range(trimmed(false, &ends), false), whole, true);
            assert_eq!(planned_range(trimmed(true, &back), true), None);
        }
    }
}

#[test]
fn an_edge_within_a_trimmed_circle_stays_in_the_trim() {
    let trim = [1.0, 1.0 + 1.5 * PI];
    let ends = [on_circle(1.5), on_circle(5.0)];
    let forward = unranged_on_trim(unit_circle(), trim, true, &ends);
    assert_range(planned_range(forward, true), [0.5, 4.0], false);
    // The trimmed curve holds no arc from the angle 5 on to the angle 1.5.
    let back = [ends[1], ends[0]];
    let against = unranged_on_trim(unit_circle(), trim, true, &back);
    assert_range(planned_range(against, false), [0.5, 4.0], true);
}

#[test]
fn an_edge_over_a_trim_across_the_seam_of_a_periodic_spline_spans_the_trim() {
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
    let ends = [Point3::new(0.0, 0.5, 0.0), Point3::new(0.5, 0.0, 0.0)];
    let trimmed = unranged_on_trim(path(&square, true), [3.5, 4.5], true, &ends);
    assert_range(planned_range(trimmed, true), [0.0, 1.0], false);
}

/// The distances from the curve that the plan reports for the edge of `ir`.
fn off_curve(ir: &CadIr) -> Vec<f64> {
    let plan = plan(ir, true).expect("a plan");
    plan.off_curve
        .iter()
        .flat_map(|(_, vertices)| vertices.iter().map(|(_, distance)| *distance))
        .collect()
}

#[test]
fn an_edge_with_a_vertex_off_its_conic_runs_to_the_foot_of_the_vertex() {
    let out = |angle: f64| Point3::new(1.1 * angle.cos(), 1.1 * angle.sin(), 0.0);
    let placed = SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(unit_circle()), Transform::identity())
            .expect("placed circle"),
    );
    let ends = [on_circle(0.0), out(FRAC_PI_2)];
    let turn = [out(FRAC_PI_2)];
    for curve in [unit_circle(), placed] {
        let open = unranged(curve.clone(), &ends);
        let closed = unranged(curve, &turn);
        for (ir, expected) in [
            (open, [0.0, FRAC_PI_2]),
            (closed, [FRAC_PI_2, FRAC_PI_2 + TAU]),
        ] {
            let [distance] = off_curve(&ir)[..] else {
                panic!("one vertex off the circle");
            };
            assert!((distance - 0.1).abs() < EPS_PARAMETER, "{distance}");
            assert_range(planned_range(ir, true), expected, false);
        }
    }
    for sweep in SWEEPS {
        let ends = [on_circle(0.0), out(sweep)];
        let trimmed = unranged_on_trim(unit_circle(), [0.0, sweep], true, &ends);
        assert_eq!(off_curve(&trimmed).len(), 1);
        assert_range(planned_range(trimmed, true), [0.0, sweep], false);
    }
    // The foot of the second vertex lies past the end of the trim.
    let past = [on_circle(0.0), on_circle(FRAC_PI_2 + 0.2)];
    let trimmed = unranged_on_trim(unit_circle(), [0.0, FRAC_PI_2], true, &past);
    assert_eq!(off_curve(&trimmed).len(), 1);
    assert_range(planned_range(trimmed, true), [0.0, FRAC_PI_2], false);
}

#[test]
fn a_parabola_edge_runs_between_its_vertices_in_each_direction() {
    let parabola = SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.5,
        )
        .expect("parabola"),
    );
    // The point at the parameter `t` is `(t² / 2, t)`.
    let at = |t: f64| Point3::new(0.5 * t * t, t, 0.0);
    let ends = [at(1.0), at(3.0)];
    let back = [ends[1], ends[0]];
    assert_range(
        stated_range(parabola.clone(), &ends, true),
        [1.0, 3.0],
        false,
    );
    assert_range(
        stated_range(parabola.clone(), &back, false),
        [1.0, 3.0],
        true,
    );
    assert_eq!(stated_range(parabola.clone(), &back, true), None);
    let mut off = at(3.0);
    off.x += 0.1;
    let ir = unranged(parabola, &[ends[0], off]);
    assert_eq!(off_curve(&ir).len(), 1);
    assert_range(planned_range(ir, true), [1.0, 3.0], false);
}

#[test]
fn an_exchanged_edge_on_a_closed_curve_reports_the_other_arc() {
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
    let ends = [Point3::new(1.0, 0.5, 0.0), Point3::new(0.5, 0.0, 0.0)];
    let closed = unranged(path(&square, false), &ends);
    assert_range(planned_range(closed.clone(), false), [0.5, 1.5], true);
    let assumed = plan(&closed, false).expect("a plan").assumed_arcs;
    assert_eq!(assumed.len(), 1, "{assumed:?}");
    let open = unranged(path(&square[..4], false), &ends);
    assert_range(planned_range(open.clone(), false), [0.5, 1.5], true);
    assert!(plan(&open, false).expect("a plan").assumed_arcs.is_empty());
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
