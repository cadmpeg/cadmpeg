// SPDX-License-Identifier: Apache-2.0
use super::{ArcChart, CoordinateArcs};
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{nurbs_surface_point, pcurve_uv};
use crate::geometry::nurbs::arc::RationalArc;
use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use crate::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::UnitVector3;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const RADIUS: f64 = 100.0;
const EXACT: f64 = 1.0e-10;

fn cylinder(turn: RationalArc) -> NurbsSurface {
    let profile = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 10.0, 10.0],
        NurbsPoles3::Polynomial {
            points: vec![
                Point3::new(RADIUS, 0.0, 0.0),
                Point3::new(RADIUS, 0.0, 10.0),
            ],
        },
        false,
    )
    .expect("a ruling");
    let axis = UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("a unit axis");
    NurbsSurface::revolved(&profile, Point3::new(0.0, 0.0, 0.0), axis, turn, true)
        .expect("a cylinder")
}

fn full_turn() -> RationalArc {
    RationalArc::circular([0.0, TAU], [0.0, TAU]).expect("a turn")
}

fn line(ends: [[f64; 2]; 2]) -> PcurveNurbs {
    let points = ends.map(|[u, v]| Point2::new(u, v)).to_vec();
    PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial { points },
        false,
    )
    .expect("a line")
}

fn restated(chart: &ArcChart, source: &PcurveNurbs, range: [f64; 2]) -> PcurveNurbs {
    chart
        .restate(Standard, source.clone(), range)
        .expect("no resource limit")
        .expect("the curve has an image")
}

fn point_at(curve: &PcurveNurbs, parameter: f64) -> Point2 {
    let geometry = PcurveGeometry::Nurbs {
        nurbs: curve.clone(),
    };
    pcurve_uv(Standard, &geometry, parameter)
        .expect("a point")
        .get()
}

fn on_cylinder(curve: &PcurveNurbs, parameter: f64) -> Point3 {
    let point = point_at(curve, parameter);
    nurbs_surface_point(Standard, &cylinder(full_turn()), point.u, point.v)
        .expect("a surface point")
        .get()
}

fn at_angle(angle: f64, height: f64) -> Point3 {
    Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), height)
}

#[test]
fn a_ruling_between_the_joints_stays_on_its_edge() {
    let angle = PI / 8.0;
    let source = line([[0.0, angle], [10.0, angle]]);
    assert!((on_cylinder(&source, 0.5).distance(at_angle(angle, 5.0)) - 1.57).abs() < 0.01);
    let chart = ArcChart::new(
        CoordinateArcs::default(),
        CoordinateArcs::Whole(full_turn()),
    );
    let image = restated(&chart, &source, [0.0, 1.0]);
    for parameter in [0.0, 0.5, 1.0] {
        let expected = at_angle(angle, 10.0 * parameter);
        assert!(on_cylinder(&image, parameter).distance(expected) < EXACT);
    }
}

#[test]
fn a_rim_keeps_its_height_and_its_parameters() {
    let chart = ArcChart::new(
        CoordinateArcs::default(),
        CoordinateArcs::Whole(full_turn()),
    );
    let source = line([[4.0, 0.25], [4.0, 5.0]]);
    let image = restated(&chart, &source, [0.71, 0.13]);
    for parameter in [0.0, 0.13, 0.71, 1.0] {
        let expected = at_angle(0.25 + 4.75 * parameter, 4.0);
        assert!(on_cylinder(&image, parameter).distance(expected) < EXACT);
    }
    for step in 0..=1000_u32 {
        let parameter = f64::from(step) / 1000.0;
        assert_eq!(point_at(&image, parameter).u, 4.0);
        let expected = at_angle(0.25 + 4.75 * parameter, 4.0);
        assert!(on_cylinder(&image, parameter).distance(expected) < 2.0e-6 * RADIUS);
    }
    assert!(image.pole_rows().count() < 150);
}

#[test]
fn a_rim_whose_height_is_rounded_has_an_image() {
    let chart = ArcChart::new(
        CoordinateArcs::default(),
        CoordinateArcs::Whole(full_turn()),
    );
    let source = line([[4.0, 0.25], [4.0 + 1.0e-11, 5.0]]);
    let image = restated(&chart, &source, [0.0, 1.0]);
    for step in 0..=1000_u32 {
        let parameter = f64::from(step) / 1000.0;
        assert!((point_at(&image, parameter).u - 4.0).abs() < 1.0e-10);
        let expected = at_angle(0.25 + 4.75 * parameter, 4.0);
        assert!(on_cylinder(&image, parameter).distance(expected) < 2.0e-6 * RADIUS);
    }
}

#[test]
fn a_helix_follows_its_edge_at_equal_parameters() {
    let chart = ArcChart::new(
        CoordinateArcs::default(),
        CoordinateArcs::Whole(full_turn()),
    );
    let source = line([[1.0, 0.25], [9.0, 5.0]]);
    let image = restated(&chart, &source, [0.0, 1.0]);
    for step in 0..=1000_u32 {
        let parameter = f64::from(step) / 1000.0;
        let expected = at_angle(0.25 + 4.75 * parameter, 1.0 + 8.0 * parameter);
        let distance = on_cylinder(&image, parameter).distance(expected);
        assert!(distance < 2.0e-6 * RADIUS, "{parameter}: {distance}");
    }
}

#[test]
fn a_curve_that_turns_back_along_the_arc_follows_its_edge() {
    let chart = ArcChart::new(
        CoordinateArcs::default(),
        CoordinateArcs::Whole(full_turn()),
    );
    let source = PcurveNurbs::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                Point2::new(4.0, 0.25),
                Point2::new(4.0, 2.0),
                Point2::new(4.0, 0.5),
            ],
        },
        false,
    )
    .expect("a parabola");
    let image = restated(&chart, &source, [0.0, 1.0]);
    for step in 0..=100_u32 {
        let parameter = f64::from(step) / 100.0;
        let expected = at_angle(point_at(&source, parameter).v, 4.0);
        assert!(on_cylinder(&image, parameter).distance(expected) < 2.0e-6 * RADIUS);
    }
}

#[test]
fn a_closed_arc_repeats_and_an_open_arc_ends() {
    let chart = ArcChart::new(
        CoordinateArcs::default(),
        CoordinateArcs::Whole(full_turn()),
    );
    let angle = PI / 8.0;
    let inside = chart.point(Point2::new(3.0, angle));
    let after = chart.point(Point2::new(3.0, angle + TAU));
    let before = chart.point(Point2::new(3.0, angle - TAU));
    assert!((after.v - inside.v - TAU).abs() < EXACT);
    assert!((before.v - inside.v + TAU).abs() < EXACT);
    assert_eq!(inside.u, 3.0);

    let quarter = RationalArc::circular([0.0, FRAC_PI_2], [0.0, 1.0]).expect("a quarter");
    let chart = ArcChart::new(CoordinateArcs::Whole(quarter), CoordinateArcs::default());
    assert_eq!(chart.point(Point2::new(-7.5, 7.0)), Point2::new(-7.5, 7.0));
    let beyond = chart.point(Point2::new(-0.5, 7.0)).u;
    assert_eq!(beyond, quarter.parameter(-FRAC_PI_2 / 2.0));
    assert!(beyond < -0.5);
    assert!(chart.point(Point2::new(0.25, 7.0)).u > 0.25);
}

#[test]
fn a_profile_of_a_line_and_an_arc_maps_only_the_arc() {
    let arc = RationalArc::circular([0.0, FRAC_PI_2], [2.0, 3.0]).expect("a quarter");
    let chart = ArcChart::new(CoordinateArcs::Parts(vec![arc]), CoordinateArcs::default());
    for outside in [1.25, 2.0, 3.0, 3.25] {
        assert_eq!(chart.point(Point2::new(outside, 0.0)).u, outside);
    }
    assert_eq!(
        chart.point(Point2::new(2.25, 0.0)).u,
        arc.parameter(PI / 8.0)
    );
    let source = line([[1.0, 0.0], [4.0, 6.0]]);
    let image = restated(&chart, &source, [0.0, 1.0]);
    for step in 0..=100_u32 {
        let parameter = f64::from(step) / 100.0;
        let expected = chart.point(point_at(&source, parameter));
        assert!((point_at(&image, parameter).u - expected.u).abs() < 2.0e-6);
        assert!((point_at(&image, parameter).v - expected.v).abs() < 2.0e-5);
    }
    assert!(!chart.is_identity());
    assert!(ArcChart::default().is_identity());
}

#[test]
fn a_sum_surface_with_a_conic_operand_maps_its_angle() {
    use crate::geometry::analytic::{CircleCurve, LineCurve};
    use crate::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::surface_payloads::SumSurfaceConstruction;
    use crate::geometry::{
        CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
        SurfaceGeometry,
    };
    use crate::ids::{CurveId, ProceduralSurfaceId};

    let arc = RationalArc::circular([0.0, FRAC_PI_2], [0.0, FRAC_PI_2]).expect("quarter circle");
    let first_id = CurveId::mint("test:model:curve#circle").expect("curve id");
    let second_id = CurveId::mint("test:model:curve#line").expect("curve id");
    let first = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS,
        )
        .expect("circle"),
    ));
    let second = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)).expect("line"),
    ));
    let poles = arc.poles().collect::<Vec<_>>();
    let points: Vec<Vec<Point3>> = poles
        .iter()
        .map(|pole| {
            [0.0, 10.0]
                .into_iter()
                .map(|z| Point3::new(RADIUS * pole.x, RADIUS * pole.y, z))
                .collect()
        })
        .collect();
    let weights: Vec<Vec<f64>> = poles
        .iter()
        .map(|pole| vec![pole.weight.get(), pole.weight.get()])
        .collect();
    let spline = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, arc.knots(), false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 10.0, 10.0], false),
        NurbsSurfaceLanes::new(points, Some(weights)),
        false,
    )
    .expect("sum spline");
    let surface = SurfaceGeometry::Procedural {
        construction: ProceduralSurfaceId::mint("test:model:ps#sum").expect("ps id"),
        cache: Some(SolvedSurfaceGeometry::Nurbs(spline.clone())),
    };
    let construction = ProceduralSurface::new(
        ProceduralSurfaceId::mint("test:model:ps#sum").expect("ps id"),
        ProceduralSurfaceDefinition::Sum(
            SumSurfaceConstruction::try_new(
                first_id.clone(),
                second_id.clone(),
                Vector3::new(0.0, 0.0, 0.0),
                None,
            )
            .expect("sum"),
        ),
        None,
    );
    let chart = ArcChart::of_solved_form(&surface, &construction, |id| {
        if id == &first_id {
            Some(&first)
        } else if id == &second_id {
            Some(&second)
        } else {
            None
        }
    });
    assert!(
        !chart.is_identity(),
        "sum surface with circle operand must produce an ArcChart"
    );
    let angle = PI / 6.0;
    let mapped = chart.point(Point2::new(angle, 5.0));
    let on_spline = nurbs_surface_point(Standard, &spline, mapped.u, mapped.v)
        .expect("spline point")
        .get();
    assert!(on_spline.distance(at_angle(angle, 5.0)) < EXACT);
}
