// SPDX-License-Identifier: Apache-2.0
//! Unit tests of a refined pcurve whose curve ends where its surface
//! collapses one parameter.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, SphereSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use crate::xt::emitted::chart_refine::REFINED_CHORD_TOLERANCE_MM;
use crate::xt::emitted::evaluate::{curve_point, pcurve_uv, solved_surface_point};
use crate::xt::emitted::project::site::refined_chart_pcurve;

const RADIUS: f64 = 10.0;
/// The angle an arc of these tests turns about the center of its circle.
const ARC: f64 = 1.2;
const NORTH: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const X_AXIS: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

fn with_test_context<T>(f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    f(&ctx)
}

fn sphere() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(ORIGIN, NORTH, X_AXIS, RADIUS).unwrap())
}

fn eastward(longitude: f64) -> Vector3 {
    Vector3::new(longitude.cos(), longitude.sin(), 0.0)
}

fn minus(vector: Vector3) -> Vector3 {
    vector.scale(-1.0)
}

/// The circle where a plane whose normal makes the angle `tilt` with the unit
/// vector `through` cuts the sphere. It passes the sphere point `through` at
/// parameter 0 in the direction `leaving`, or against it when `reversed`.
fn circle_through(through: Vector3, leaving: Vector3, tilt: f64, reversed: bool) -> CurveGeometry {
    let normal = through.cross(leaving).scale(tilt.sin()) + through.scale(tilt.cos());
    let center = normal.scale(RADIUS * tilt.cos());
    let reference = (through + normal.scale(-tilt.cos())).scale(tilt.sin().recip());
    CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(center.x, center.y, center.z),
            if reversed { minus(normal) } else { normal },
            reference,
            RADIUS * tilt.sin(),
        )
        .unwrap(),
    ))
}

/// The degree-one pcurve through `points` at even steps of `range`.
fn polyline([low, high]: [f64; 2], points: Vec<Point2>) -> PcurveGeometry {
    let steps = u32::try_from(points.len() - 1).unwrap();
    let mut knots = vec![low];
    knots.extend((0..steps).map(|step| low + (high - low) * f64::from(step) / f64::from(steps)));
    knots.extend([high; 2]);
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(1, knots, PcurveNurbsPoles::Polynomial { points }, false).unwrap(),
    }
}

/// The stored pcurve of `chart` on the sphere: its exact parameters at even
/// steps, with longitude 0 at a pole.
fn stored_on_sphere(
    ctx: &DecodeContext<'_>,
    chart: &CurveGeometry,
    [low, high]: [f64; 2],
    steps: u32,
) -> PcurveGeometry {
    let points = (0..=steps)
        .map(|step| {
            let t = low + (high - low) * f64::from(step) / f64::from(steps);
            let point = curve_point(ctx, chart, t).unwrap().unwrap().get();
            let ring = point.x.hypot(point.y);
            if ring < 1.0e-9 {
                Point2::new(0.0, FRAC_PI_2.copysign(point.z))
            } else {
                Point2::new(point.y.atan2(point.x), point.z.atan2(ring))
            }
        })
        .collect();
    polyline([low, high], points)
}

fn nurbs_of(pcurve: &PcurveGeometry) -> (&PcurveNurbs, Vec<Point2>) {
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        panic!("expected a B-spline pcurve");
    };
    let PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows() else {
        panic!("expected a polynomial pcurve");
    };
    (nurbs, points.iter().map(|point| point.get()).collect())
}

/// The largest distance of the image of `pcurve` from `chart` at the same
/// parameter, sampled evenly and at steps that halve toward both ends.
fn departure(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    chart: &CurveGeometry,
    [low, high]: [f64; 2],
) -> f64 {
    let even = (0..=4000).map(|step| f64::from(step) / 4000.0);
    let halving = (1..=40).flat_map(|power| {
        let fraction = 0.5_f64.powi(power);
        [fraction, 1.0 - fraction]
    });
    even.chain(halving).fold(0.0, |largest: f64, fraction| {
        let t = low + (high - low) * fraction;
        let uv = pcurve_uv(ctx, pcurve, t).unwrap().unwrap().get();
        let image = solved_surface_point(ctx, surface, uv.u, uv.v)
            .unwrap()
            .unwrap()
            .get();
        let expected = curve_point(ctx, chart, t).unwrap().unwrap().get();
        largest.max(image.distance(expected))
    })
}

fn whole_turns_apart(a: f64, b: f64) -> f64 {
    let turns = (a - b) / TAU;
    (turns - turns.round()).abs() * TAU
}

#[test]
fn an_arc_that_ends_on_a_sphere_pole_takes_its_longitude_there() {
    with_test_context(|ctx| {
        let surface = sphere();
        for pole in [NORTH, minus(NORTH)] {
            for longitude in [-FRAC_PI_2, 0.7, 2.4] {
                for reversed in [false, true] {
                    let chart = circle_through(pole, eastward(longitude), PI / 3.0, reversed);
                    let range = if reversed { [-ARC, 0.0] } else { [0.0, ARC] };
                    let stored = stored_on_sphere(ctx, &chart, range, 8);
                    let refined =
                        refined_chart_pcurve(ctx, &stored, range, &surface, &chart, range)
                            .unwrap()
                            .unwrap();
                    let case = format!("{pole:?} {longitude} {reversed}");
                    let (nurbs, points) = nurbs_of(&refined);
                    assert_eq!(nurbs.degree(), 3, "{case}");
                    for pair in points.windows(2) {
                        assert!((pair[1].u - pair[0].u).abs() < 1.0, "{case}: {pair:?}");
                    }
                    let end = if reversed {
                        points[points.len() - 1]
                    } else {
                        points[0]
                    };
                    assert!((end.v.abs() - FRAC_PI_2).abs() < 1.0e-9, "{case}: {end:?}");
                    assert!(
                        whole_turns_apart(end.u, longitude) < 1.0e-6,
                        "{case}: {end:?}"
                    );
                    let off = departure(ctx, &refined, &surface, &chart, range);
                    assert!(off <= REFINED_CHORD_TOLERANCE_MM, "{case}: {off}");
                }
            }
        }
    });
}

#[test]
fn an_arc_beside_a_sphere_pole_keeps_the_rate_of_its_longitude() {
    with_test_context(|ctx| {
        let surface = sphere();
        // The arc starts at its point nearest the pole, 0.1 mm beside it, and
        // runs along the parallel there.
        let miss = 0.1 / RADIUS;
        let through = Vector3::new(miss.sin(), 0.0, miss.cos());
        let chart = circle_through(through, eastward(FRAC_PI_2), PI / 3.0, false);
        let range = [0.0, ARC];
        let stored = stored_on_sphere(ctx, &chart, range, 64);
        let refined = refined_chart_pcurve(ctx, &stored, range, &surface, &chart, range)
            .unwrap()
            .unwrap();
        let (nurbs, points) = nurbs_of(&refined);
        assert_eq!(nurbs.degree(), 3);
        assert!(points[0].u.abs() < 1.0e-6, "{:?}", points[0]);
        let rate = RADIUS * (PI / 3.0).sin() / (RADIUS * miss.sin());
        let third = (nurbs.knots()[4] - nurbs.knots()[0]) / 3.0;
        let step = points[1].u - points[0].u;
        assert!(
            (step - rate * third).abs() < 1.0e-6 * step,
            "{step} {rate} {third}"
        );
        for pair in points.windows(2) {
            assert!((pair[1].u - pair[0].u).abs() < 1.0, "{pair:?}");
        }
    });
}

#[test]
fn an_arc_through_a_sphere_pole_keeps_straight_chords() {
    with_test_context(|ctx| {
        let surface = sphere();
        let chart = circle_through(NORTH, eastward(0.7), FRAC_PI_2, false);
        let range = [-0.5 * ARC, 0.5 * ARC];
        let stored = stored_on_sphere(ctx, &chart, range, 8);
        let refined = refined_chart_pcurve(ctx, &stored, range, &surface, &chart, range)
            .unwrap()
            .unwrap();
        let (nurbs, points) = nurbs_of(&refined);
        assert_eq!(nurbs.degree(), 1);
        for pair in points.windows(2) {
            assert!((pair[1].u - pair[0].u).abs() <= PI + 1.0e-6, "{pair:?}");
        }
    });
}

#[test]
fn a_ring_on_a_cylinder_keeps_even_control_points() {
    with_test_context(|ctx| {
        let surface = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(ORIGIN, NORTH, X_AXIS, RADIUS).unwrap(),
        );
        let chart = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(Point3::new(0.0, 0.0, 2.0), NORTH, X_AXIS, RADIUS).unwrap(),
        ));
        let range = [0.0, ARC];
        let stored = polyline(range, vec![Point2::new(0.0, 2.0), Point2::new(ARC, 2.0)]);
        let refined = refined_chart_pcurve(ctx, &stored, range, &surface, &chart, range)
            .unwrap()
            .unwrap();
        let (nurbs, points) = nurbs_of(&refined);
        assert_eq!(nurbs.degree(), 3);
        for (index, point) in points.iter().enumerate() {
            // The poles of a function that is linear in its parameter stand at
            // the means of their inner knots.
            let expected = nurbs.knots()[index + 1..index + 4].iter().sum::<f64>() / 3.0;
            assert!((point.u - expected).abs() < 1.0e-9, "{index}: {point:?}");
            assert!((point.v - 2.0).abs() < 1.0e-9, "{index}: {point:?}");
        }
    });
}

#[test]
fn a_generator_that_starts_at_a_cone_apex_keeps_its_longitude() {
    with_test_context(|ctx| {
        // The apex lies at v = -5, 5 mm below the cone's origin.
        let surface = SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(ORIGIN, NORTH, X_AXIS, 5.0, 1.0, FRAC_PI_4).unwrap(),
        );
        let longitude = 2.4;
        let direction = (eastward(longitude) + NORTH).scale(FRAC_PI_4.cos());
        let chart = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, -5.0), direction).unwrap(),
        ));
        let range = [0.0, 4.0];
        let rise = FRAC_PI_4.cos();
        let stored = polyline(
            range,
            (0_u32..=8)
                .map(|step| {
                    let v = 0.5 * f64::from(step) * rise - 5.0;
                    Point2::new(if step == 0 { 0.0 } else { longitude }, v)
                })
                .collect(),
        );
        let refined = refined_chart_pcurve(ctx, &stored, range, &surface, &chart, range)
            .unwrap()
            .unwrap();
        let (nurbs, points) = nurbs_of(&refined);
        assert_eq!(nurbs.degree(), 3);
        for point in &points {
            assert!(whole_turns_apart(point.u, longitude) < 1.0e-6, "{point:?}");
        }
        let off = departure(ctx, &refined, &surface, &chart, range);
        assert!(off <= REFINED_CHORD_TOLERANCE_MM, "{off}");
    });
}

#[test]
fn a_line_from_a_collapsed_patch_edge_keeps_the_parameter_along_that_edge() {
    with_test_context(|ctx| {
        // The edge u = 0 is one point, so v has no value of its own there.
        let surface = SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::new(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsPoleGrid::Polynomial {
                    rows: vec![
                        vec![ORIGIN, ORIGIN],
                        vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
                    ],
                },
                false,
            )
            .unwrap(),
        );
        let along = 0.75;
        let length = 10.0_f64.hypot(10.0 * along);
        let chart = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(
                ORIGIN,
                Vector3::new(10.0 / length, 10.0 * along / length, 0.0),
            )
            .unwrap(),
        ));
        let range = [0.0, 0.8 * length];
        let stored = polyline(
            range,
            (0_u32..=8)
                .map(|step| {
                    let v = if step == 0 { 0.0 } else { along };
                    Point2::new(0.1 * f64::from(step), v)
                })
                .collect(),
        );
        let refined = refined_chart_pcurve(ctx, &stored, range, &surface, &chart, range)
            .unwrap()
            .unwrap();
        let (nurbs, points) = nurbs_of(&refined);
        assert_eq!(nurbs.degree(), 3);
        for point in &points {
            assert!((point.v - along).abs() < 1.0e-6, "{point:?}");
        }
        let off = departure(ctx, &refined, &surface, &chart, range);
        assert!(off <= REFINED_CHORD_TOLERANCE_MM, "{off}");
    });
}
