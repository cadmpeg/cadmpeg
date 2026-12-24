// SPDX-License-Identifier: Apache-2.0
//! Each conic curve's NURBS form equals the conic at sample parameters, and
//! the closed trim loops of a face lie within one period of its other trims.

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point_solved, nurbs_curve_point_at};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, HyperbolaCurve, ParabolaCurve};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::exact::ArcAxis;
use super::curve_nurbs;

/// Relative distance within which a conic and its NURBS form agree at a
/// sample parameter.
const EXACT_FORM_AGREEMENT: f64 = 1e-9;

fn assert_nurbs_equals(curve: &SolvedCurveGeometry, range: [f64; 2], map: impl Fn(f64) -> f64) {
    let nurbs = curve_nurbs(curve, range).expect("the conic has a NURBS form");
    for step in 0..=8 {
        let parameter = range[0] + (range[1] - range[0]) * f64::from(step) / 8.0;
        let expected = curve_point_solved(EvaluationAdmission::Standard, curve, parameter)
            .expect("the conic has a point")
            .get();
        let actual = nurbs_curve_point_at(EvaluationAdmission::Standard, &nurbs, map(parameter))
            .expect("the NURBS form has a point");
        let scale = 1.0 + expected.x.abs().max(expected.y.abs()).max(expected.z.abs());
        assert!(
            actual.distance(expected) <= EXACT_FORM_AGREEMENT * scale,
            "{curve:?} at {parameter}"
        );
    }
}

fn arc_map(range: [f64; 2], hyperbolic: bool) -> impl Fn(f64) -> f64 {
    let axis = ArcAxis::new(range[0], range[1], hyperbolic).expect("the range has arcs");
    move |value| axis.parameter(value)
}

#[test]
fn conic_curves_equal_their_nurbs_forms() {
    let center = Point3::new(2.0, -1.0, 0.5);
    let axis = Vector3::new(0.0, 0.6, 0.8);
    let major = Vector3::new(1.0, 0.0, 0.0);

    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(center, axis, major, 1.5).expect("circle fixture"),
    );
    let range = [0.25, 4.0];
    assert_nurbs_equals(&circle, range, arc_map(range, false));

    let ellipse = SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(center, axis, major, 3.0, 1.0).expect("ellipse fixture"),
    );
    let range = [0.0, std::f64::consts::TAU];
    assert_nurbs_equals(&ellipse, range, arc_map(range, false));

    let hyperbola = SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(center, axis, major, 2.0, 0.5).expect("hyperbola fixture"),
    );
    let range = [-1.5, 2.0];
    assert_nurbs_equals(&hyperbola, range, arc_map(range, true));

    let parabola = SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(center, axis, major, 0.75).expect("parabola fixture"),
    );
    assert_nurbs_equals(&parabola, [-2.0, 3.0], |value| value);
}

/// A stated spline from `from` to `to` in the surface parameters.
fn segment(from: [f64; 2], to: [f64; 2]) -> super::CoedgePcurve {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::math::Point2;
    let length = (to[0] - from[0]).hypot(to[1] - from[1]);
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(
            Point2::new(from[0], from[1]),
            Point2::new((to[0] - from[0]) / length, (to[1] - from[1]) / length),
        )
        .expect("a line pcurve"),
    );
    let spline = super::super::exact::pcurve_spline(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &line,
        [0.0, length],
    )
    .expect("a line spline");
    super::CoedgePcurve {
        id: format!("test:model:pcurve#{from:?}-{to:?}"),
        form: super::PcurveForm::Stated(spline),
    }
}

fn splines(trims: &[([f64; 2], [f64; 2])]) -> Vec<super::Spline> {
    trims
        .iter()
        .map(|&(from, to)| match segment(from, to).form {
            super::PcurveForm::Stated(spline) => spline,
            super::PcurveForm::AsIs | super::PcurveForm::Patch(_) => panic!("unexpected branch"),
        })
        .collect()
}

/// A full-turn loop closed over `[-2π, 0]` moves one period up to hold an
/// inner loop over `[1, 1.5]`, and stays out where the inner loop over
/// `[-1, 1.5]` leaves no period that holds both.
#[test]
fn closed_loops_move_by_whole_periods_into_the_face() {
    use std::f64::consts::TAU;
    let periods = [Some(TAU), None];
    let closed = || {
        splines(&[
            ([0.0, 0.0], [0.0, 30.0]),
            ([0.0, 30.0], [-TAU, 30.0]),
            ([-TAU, 30.0], [-TAU, 0.0]),
            ([-TAU, 0.0], [0.0, 0.0]),
        ])
    };
    for (inner, held) in [(1.0, true), (-1.0, false)] {
        let mut pcurves = (0..4)
            .map(|index| (format!("outer-{index}"), None))
            .collect::<Vec<_>>();
        for (index, (from, to)) in [
            ([inner, 10.0], [inner, 20.0]),
            ([inner, 20.0], [1.5, 20.0]),
            ([1.5, 20.0], [1.5, 10.0]),
            ([1.5, 10.0], [inner, 10.0]),
        ]
        .into_iter()
        .enumerate()
        {
            pcurves.push((format!("inner-{index}"), Some(segment(from, to))));
        }
        let placed = super::place_closed_loops(&pcurves, vec![(0..4, closed())], periods);
        assert_eq!(placed.is_some(), held, "inner loop from u = {inner}");
        if let Some(placed) = placed {
            let bounds = super::parameter_bounds(&placed[0].1).expect("bounds");
            assert!(
                (bounds[0][0] - 0.0).abs() <= 1e-12 && (bounds[0][1] - TAU).abs() <= 1e-12,
                "{bounds:?}"
            );
        }
    }
}

/// A closed loop is kept only where its span fits the bound of a written
/// periodic patch: one period times `1 + 1e-12`.
#[test]
fn closed_loops_span_at_most_the_patch_bound() {
    use std::f64::consts::TAU;
    for (width, held) in [(TAU, true), (TAU + 1e-9, false)] {
        let closed = splines(&[
            ([0.0, 0.0], [0.0, 30.0]),
            ([0.0, 30.0], [width, 30.0]),
            ([width, 30.0], [width, 0.0]),
            ([width, 0.0], [0.0, 0.0]),
        ]);
        let pcurves = (0..4)
            .map(|index| (format!("loop-{index}"), None))
            .collect::<Vec<_>>();
        let placed = super::place_closed_loops(&pcurves, vec![(0..4, closed)], [Some(TAU), None]);
        assert_eq!(placed.is_some(), held, "loop of width {width}");
    }
}

/// A trim on an edge between two vertices runs the way whose end images lie
/// at less than half the summed distance to the coedge's start and end
/// vertices of the other way, and its direction is not decided where neither
/// way does.
#[test]
fn trim_direction_on_an_open_edge_is_decided_by_a_clear_margin() {
    use cadmpeg_ir::ids::VertexId;
    use cadmpeg_ir::topology::{EdgeEnds, Sense};
    use std::collections::HashMap;
    let spline = splines(&[([0.0, 0.0], [1.0, 0.0])]).remove(0);
    let ends = EdgeEnds {
        start: VertexId::mint("test:model:vertex#start").expect("identity grammar"),
        end: VertexId::mint("test:model:vertex#end").expect("identity grammar"),
    };
    let image = |[u, v]: [f64; 2]| {
        Ok::<_, cadmpeg_core::decode::ResourceLimit>(Some(Point3::new(u, v, 0.0)))
    };
    let against = |start: [f64; 3], end: [f64; 3], sense: Sense| {
        let vertices = HashMap::from([
            (
                "test:model:vertex#start",
                (Point3::new(start[0], start[1], start[2]), None),
            ),
            (
                "test:model:vertex#end",
                (Point3::new(end[0], end[1], end[2]), None),
            ),
        ]);
        super::runs_against_vertices(&spline, sense, &ends, &vertices, &image)
            .expect("no resource limit")
    };
    let (origin, unit) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    assert_eq!(against(origin, unit, Sense::Forward), Some(false));
    assert_eq!(against(origin, unit, Sense::Reversed), Some(true));
    assert_eq!(against(unit, origin, Sense::Forward), Some(true));
    let middle = [0.5, 0.0, 0.0];
    assert_eq!(against(middle, middle, Sense::Forward), None);
    let (near_start, near_end) = ([0.45, 0.0, 0.0], [0.55, 0.0, 0.0]);
    assert_eq!(against(near_start, near_end, Sense::Forward), None);
    let missing = HashMap::new();
    assert_eq!(
        super::runs_against_vertices(&spline, Sense::Forward, &ends, &missing, &image)
            .expect("no resource limit"),
        None
    );
}

/// A trim fits its edge within the fit tolerance of the pcurve record it is
/// written under, not within that of another pcurve of its coedge.
#[test]
fn a_trim_fits_its_edge_within_the_fit_tolerance_of_its_own_record() {
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveMetadata};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PcurveId, VertexId};
    use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, EdgeEnds, PcurveUse, Sense};
    use std::collections::HashMap;

    const APART: f64 = 0.01;
    const FACE_TOLERANCE: f64 = 1e-6;
    let origin = Point3::new(0.0, 0.0, 0.0);
    let along = Vector3::new(1.0, 0.0, 0.0);
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(origin, Vector3::new(0.0, 0.0, 1.0), along).expect("a plane"),
    ));
    let curve = Curve {
        id: CurveId::mint("test:model:curve#1").expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(origin, along).expect("a line"),
        )),
        parameter_range: None,
        source_object: None,
    };
    let ends = EdgeEnds::new(
        VertexId::mint("test:model:vertex#start").expect("identity grammar"),
        VertexId::mint("test:model:vertex#end").expect("identity grammar"),
    );
    let edge = Edge {
        id: EdgeId::mint("test:model:edge#1").expect("identity grammar"),
        carrier: EdgeCarrier::new(Some(curve.id.clone()), Some([0.0, 1.0])).expect("a range"),
        ends: Some(ends),
        tolerance: None,
    };
    let record = |id: &str, fit: f64| Pcurve {
        id: PcurveId::mint(id).expect("identity grammar"),
        geometry: super::exact::pcurve_geometry(splines(&[([0.0, APART], [1.0, APART])]).remove(0))
            .expect("a pcurve"),
        metadata: PcurveMetadata::general(
            None,
            None,
            Some(FitTolerance::try_new(fit).expect("a fit tolerance")),
        ),
    };
    let coedge_id = CoedgeId::mint("test:model:coedge#1").expect("identity grammar");
    let vertices = HashMap::from([
        ("test:model:vertex#start", (origin, None)),
        ("test:model:vertex#end", (Point3::new(1.0, 0.0, 0.0), None)),
    ]);
    let edges = HashMap::from([(edge.id.as_str(), &edge)]);
    let curves = HashMap::from([(curve.id.as_str(), &curve)]);
    let (own, other) = ("test:model:pcurve#own", "test:model:pcurve#other");
    for (own_fit, other_fit, fits) in [(1e-9, 1.0, false), (1.0, 1e-9, true)] {
        let records = [record(own, own_fit), record(other, other_fit)];
        let coedge = Coedge {
            id: coedge_id.clone(),
            owner_loop: LoopId::mint("test:model:loop#1").expect("identity grammar"),
            edge: edge.id.clone(),
            radial_next: coedge_id.clone(),
            sense: Sense::Forward,
            pcurves: records
                .iter()
                .map(|record| PcurveUse {
                    pcurve: record.id.clone(),
                    isoparametric: None,
                    parameter_range: None,
                })
                .collect(),
            use_curve: None,
        };
        let records = records
            .iter()
            .map(|record| (record.id.as_str(), record))
            .collect::<HashMap<_, _>>();
        let pcurves = [(
            coedge_id.as_str().to_owned(),
            Some(super::CoedgePcurve {
                id: own.to_owned(),
                form: segment([0.0, APART], [1.0, APART]).form,
            }),
        )];
        let trims = super::LoopTrims {
            coedges: &[&coedge],
            pcurves: &pcurves,
            surface: "test:model:surface#1",
            records: &records,
            edges: &edges,
            vertices: &vertices,
            curves: &curves,
        };
        assert_eq!(
            super::trims_fit_edges(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &plane,
                FACE_TOLERANCE,
                &trims,
            )
            .expect("no resource limit"),
            fits,
            "own fit {own_fit}, other fit {other_fit}"
        );
    }
}
