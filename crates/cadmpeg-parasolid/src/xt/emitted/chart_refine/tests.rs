// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared chart refinement.

use crate::xt::emitted::evaluate;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::Support;

#[test]
fn a_closed_chart_refines_to_a_curve_with_one_closure_point() {
    let floor = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let tube = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    ));
    let turn = std::f64::consts::TAU / 16.0;
    let mut points = (0..16)
        .map(|index| {
            let angle = f64::from(index) * turn;
            Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0)
        })
        .collect::<Vec<_>>();
    points.push(points[0]);
    let mut knots = vec![0.0];
    knots.extend((0..=16).map(f64::from));
    knots.push(16.0);
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    ));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&floor), Support::Analytic(&tube)],
    )
    .unwrap()
    .unwrap();

    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let NurbsPoles3::Polynomial { points } = refined.curve.pole_rows() else {
        panic!("a refined chart is polynomial");
    };
    assert_eq!(points.first(), points.last());
}

#[test]
fn a_chart_where_its_supports_touch_stays_on_both() {
    // The floor z = 0 and a plane tilted 1e-5 from it about the y axis
    // touch along the y axis.
    let floor = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let tilted = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(-1.0e-5, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 1.0e-5),
        )
        .unwrap(),
    ));
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 3.0, 0.0),
    ];
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 3.0, 3.0],
            NurbsPoles3::Polynomial { points },
            false,
        )
        .unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&floor), Support::Analytic(&tilted)],
    )
    .unwrap()
    .unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for s in [0.0, 0.5, 1.0, 2.0, 3.0] {
        let point = evaluate::curve_point(&ctx, &solved, s)
            .unwrap()
            .unwrap()
            .get();
        assert!(
            point.x.abs() < 1.0e-9 && point.z.abs() < 1.0e-9,
            "{point:?}"
        );
        assert!((point.y - s).abs() < 1.0e-9, "{point:?}");
    }
}

#[test]
fn a_node_without_a_tangent_takes_the_arc_through_its_neighbour() {
    // On the unit circle about the origin, the arc leaving (1, 0, 0)
    // along +y reaches (0, 1, 0) heading along -x.
    let tangent = super::arc_tangent(
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Some(Vector3::new(0.0, 1.0, 0.0)),
    )
    .unwrap();
    assert!(tangent.cross(Vector3::new(-1.0, 0.0, 0.0)).norm() < 1.0e-12);
}

fn floor() -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ))
}

fn tube() -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    ))
}

/// Assert that `curve` lies within `tolerance` of the circle of radius 10
/// in z = 0 at `samples` parameters, and return its two ends.
fn assert_on_circle(curve: NurbsCurve, samples: u32, tolerance: f64) -> [Point3; 2] {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let knots = curve.knots().as_slice().to_vec();
    let (low, high) = (knots[0], knots[knots.len() - 1]);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let point = |t: f64| {
        evaluate::curve_point(&ctx, &solved, t)
            .unwrap()
            .unwrap()
            .get()
    };
    for index in 0..=samples {
        let p = point(low + (high - low) * f64::from(index) / f64::from(samples));
        assert!(p.z.abs() <= tolerance, "{p:?}");
        assert!((p.x.hypot(p.y) - 10.0).abs() <= tolerance, "{p:?}");
    }
    [point(low), point(high)]
}

#[test]
fn a_chart_on_a_plane_and_a_cylinder_refines_onto_their_circle() {
    // Chart points lie near the circle of radius 10 in z = 0, off it by
    // the chord sag of a coarse polyline.
    let points = (0..=8)
        .map(|k| {
            let angle = std::f64::consts::FRAC_PI_2 * f64::from(k) / 8.0;
            Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0)
        })
        .collect::<Vec<_>>();
    let mut knots = vec![0.0];
    knots.extend((0..=8).map(f64::from));
    knots.push(8.0);
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    ));
    let (plane, cylinder) = (floor(), tube());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&plane), Support::Analytic(&cylinder)],
    )
    .unwrap()
    .unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let [start, end] = assert_on_circle(refined.curve, 64, super::REFINED_CHORD_TOLERANCE_MM);
    assert!(start.distance(Point3::new(10.0, 0.0, 0.0)) < 1.0e-9);
    assert!(end.distance(Point3::new(0.0, 10.0, 0.0)) < 1.0e-9);
}

#[test]
fn a_nurbs_and_plane_intersection_refines_onto_both() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    let (plane, _) = (floor(), tube());
    let w = FRAC_1_SQRT_2;
    let ring = [(10.0, 0.0, 1.0), (10.0, 10.0, w), (0.0, 10.0, 1.0)];
    let rows = [-1.0, 1.0]
        .into_iter()
        .map(|z| ring.iter().map(|&(x, y, _)| Point3::new(x, y, z)).collect())
        .collect();
    let weights = (0..2)
        .map(|_| ring.iter().map(|&(_, _, wt)| wt).collect())
        .collect();
    let nurbs_tube = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(
                2,
                vec![0.0, 0.0, 0.0, FRAC_PI_2, FRAC_PI_2, FRAC_PI_2],
                false,
            ),
            NurbsSurfaceLanes::new(rows, Some(weights)),
            false,
        )
        .unwrap(),
    ));
    let points = (0..=8)
        .map(|k| {
            let angle = FRAC_PI_2 * f64::from(k) / 8.0;
            Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0)
        })
        .collect::<Vec<_>>();
    let mut knots = vec![0.0];
    knots.extend((0..=8).map(f64::from));
    knots.push(8.0);
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&plane), Support::Analytic(&nurbs_tube)],
    )
    .unwrap()
    .unwrap();
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref nurbs_chart)) = chart else {
        panic!("degree-one chart");
    };
    let (on_supports, first_feet) = super::stored_on_supports_with_feet(
        &ctx,
        nurbs_chart,
        [Support::Analytic(&plane), Support::Analytic(&nurbs_tube)],
    )
    .unwrap();
    assert!(!on_supports);
    let refined_seeded = super::refine_with_feet(
        &ctx,
        &chart,
        [Support::Analytic(&plane), Support::Analytic(&nurbs_tube)],
        first_feet,
    )
    .unwrap()
    .unwrap();
    assert_eq!(refined.curve, refined_seeded.curve);
    assert_eq!(
        refined.chord_error_mm.to_bits(),
        refined_seeded.chord_error_mm.to_bits()
    );
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let [start, end] = assert_on_circle(refined.curve, 64, super::REFINED_CHORD_TOLERANCE_MM);
    assert!(start.distance(Point3::new(10.0, 0.0, 0.0)) < 1.0e-9);
    assert!(end.distance(Point3::new(0.0, 10.0, 0.0)) < 1.0e-9);
}

/// A ribbon along the axis that winds three times round the cylinder of radius
/// 10 and falls by `PITCH` per turn, and a plane that crosses it.
mod ribbon {
    use super::{
        CurveGeometry, NurbsCurve, NurbsPoles3, PlaneSurface, Point3, SolvedCurveGeometry,
        SolvedSurfaceGeometry, SurfaceGeometry, Vector3,
    };
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};

    const PITCH: f64 = 4.0;
    const WIDTH: f64 = 3.8;
    const QUARTERS: u32 = 12;
    /// The height of the crossing plane.
    pub(super) const HEIGHT: f64 = -0.4;

    /// The ribbon starts at angle zero with its lower side at height zero.
    /// `u` runs from the lower to the upper side, `v` counts quarter turns.
    pub(super) fn surface() -> SurfaceGeometry {
        let drop = PITCH / 4.0;
        let row = |side: f64| {
            let mut poles = vec![Point3::new(10.0, 0.0, side)];
            for quarter in 0..QUARTERS {
                let start = f64::from(quarter) * FRAC_PI_2;
                let (middle, end) = (start + FRAC_PI_2 / 2.0, start + FRAC_PI_2);
                let height = side - f64::from(quarter) * drop;
                let reach = 10.0 / FRAC_1_SQRT_2;
                poles.push(Point3::new(
                    reach * middle.cos(),
                    reach * middle.sin(),
                    height - drop / 2.0,
                ));
                poles.push(Point3::new(
                    10.0 * end.cos(),
                    10.0 * end.sin(),
                    height - drop,
                ));
            }
            poles
        };
        let weights = (0..=2 * QUARTERS)
            .map(|pole| if pole % 2 == 1 { FRAC_1_SQRT_2 } else { 1.0 })
            .collect::<Vec<_>>();
        let mut knots = vec![0.0];
        for quarter in 0..=QUARTERS {
            knots.extend([f64::from(quarter); 2]);
        }
        knots.push(f64::from(QUARTERS));
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(2, knots, false),
                NurbsSurfaceLanes::new(
                    vec![row(0.0), row(WIDTH)],
                    Some(vec![weights.clone(), weights]),
                ),
                false,
            )
            .unwrap(),
        ))
    }

    pub(super) fn plane() -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, HEIGHT),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ))
    }

    /// The degree-one chart of the crossing, 338 degrees from the ribbon's
    /// upper side at angle 378 back to angle 40. The height of a rational
    /// quarter turn is not linear in its angle: at 36 degrees the lower side
    /// of the ribbon passes 0.01 above the plane, so the chart ends at 40.
    pub(super) fn chart() -> CurveGeometry {
        let (from, to) = (TAU * (WIDTH - HEIGHT) / PITCH, 40.0_f64.to_radians());
        let points = (0..=18)
            .map(|k| {
                let angle = from + (to - from) * f64::from(k) / 18.0;
                Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), HEIGHT)
            })
            .collect::<Vec<_>>();
        let mut knots = vec![0.0];
        knots.extend((0..=18).map(f64::from));
        knots.push(18.0);
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
        ))
    }
}

#[test]
fn a_point_beside_the_end_of_a_support_is_no_intersection() {
    // The chart starts 18 degrees into the ribbon's second turn. The start of
    // the ribbon passes the same angle 0.2 above the plane.
    let (plane, surface) = (ribbon::plane(), ribbon::surface());
    let supports = [Support::Analytic(&plane), Support::Analytic(&surface)];
    let angle = 18.0_f64.to_radians();
    let point = Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), ribbon::HEIGHT);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let project_from = |seed: Point2| {
        let refiner = super::Refiner {
            ctx: &ctx,
            supports,
            hoisted_feet: super::hoist_feet(supports),
            seeds: std::cell::RefCell::new([None, Some(seed)]),
            span_hints: std::cell::RefCell::new([None, None]),
            refusal: std::cell::RefCell::new(None),
        };
        super::project(&refiner, point)
    };
    let (found, _) = project_from(Point2::new(1.0, 4.2)).unwrap();
    assert!(found.distance(point) < 1.0e-9, "{found:?}");
    assert!(project_from(Point2::new(0.0, 0.2)).is_none());
}

#[test]
fn a_point_far_from_the_origin_converges_to_its_rounding() {
    let center = Point3::new(1.0e6, -2.0e6, 3.0e6);
    let axis = Vector3::new(2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0);
    let reference = Vector3::new(6.0 / 7.0, 2.0 / 7.0, -3.0 / 7.0);
    let across = axis.cross(reference);
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(center, axis, reference).unwrap(),
    ));
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(center, axis, reference, 10.0).unwrap(),
    ));
    let supports = [Support::Analytic(&plane), Support::Analytic(&cylinder)];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refiner = super::Refiner {
        ctx: &ctx,
        supports,
        hoisted_feet: super::hoist_feet(supports),
        seeds: std::cell::RefCell::new([None, None]),
        span_hints: std::cell::RefCell::new([None, None]),
        refusal: std::cell::RefCell::new(None),
    };
    for index in 0..360_u16 {
        let angle = f64::from(index).to_radians();
        let radial = reference.scale(angle.cos()) + across.scale(angle.sin());
        let on = center.translated(radial, 10.0);
        let (found, _) = super::project(&refiner, on.translated(radial + axis, 1.0e-3))
            .unwrap_or_else(|| panic!("the point at {index} degrees converges"));
        assert!(found.distance(on) < 1.0e-8, "{found:?}");
    }
}

#[test]
fn a_chart_never_refines_onto_the_tangent_past_the_end_of_a_support() {
    let (plane, surface) = (ribbon::plane(), ribbon::surface());
    let chart = ribbon::chart();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&plane), Support::Analytic(&surface)],
    )
    .unwrap()
    .expect("every stored point lies on the ribbon and on the plane");
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(band)) = &surface else {
        panic!("the ribbon is a B-spline surface");
    };
    // Near the first stored point: the second turn of the ribbon.
    let mut near = Point2::new(1.0, 4.2);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for sample in 0..=360 {
        let at = f64::from(sample) / 20.0;
        let on = |curve: &CurveGeometry| {
            evaluate::curve_point(&ctx, curve, at)
                .unwrap()
                .unwrap()
                .get()
        };
        let (stored, refined) = (on(&chart), on(&solved));
        // The sag of a 19 degree chord on a radius of 10 is 0.137.
        assert!(stored.distance(refined) < 0.14, "{at}: {refined:?}");
        assert!(
            (refined.z - ribbon::HEIGHT).abs() <= super::REFINED_CHORD_TOLERANCE_MM,
            "{at}: off the plane at {refined:?}"
        );
        near = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
            &ctx,
            band,
            refined,
            Some(near),
            super::REFINED_CHORD_TOLERANCE_MM,
        )
        .unwrap()
        .unwrap_or_else(|| panic!("{at}: off the ribbon at {refined:?}"))
        .get();
    }
}

/// The flank of a thread: a ruled B-spline band from radius 8 to radius 10
/// that rises `RISE` across its width and `PITCH` per turn, 24 turns long.
/// The coarse grid of an unseeded foot search has its `v` nodes three turns
/// apart, all at angle zero.
mod flank {
    use super::{Point3, SolvedSurfaceGeometry, SurfaceGeometry, Vector3};
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    const PITCH: f64 = 2.0;
    const RISE: f64 = 1.0;
    const QUARTERS: u32 = 96;

    /// `u` runs from radius 8 to radius 10, `v` counts quarter turns.
    pub(super) fn surface() -> SurfaceGeometry {
        let drop = PITCH / 4.0;
        let row = |radius: f64, lift: f64| {
            let mut poles = vec![Point3::new(radius, 0.0, lift)];
            for quarter in 0..QUARTERS {
                let start = f64::from(quarter) * FRAC_PI_2;
                let (middle, end) = (start + FRAC_PI_2 / 2.0, start + FRAC_PI_2);
                let height = lift + f64::from(quarter) * drop;
                let reach = radius / FRAC_1_SQRT_2;
                poles.push(Point3::new(
                    reach * middle.cos(),
                    reach * middle.sin(),
                    height + drop / 2.0,
                ));
                poles.push(Point3::new(
                    radius * end.cos(),
                    radius * end.sin(),
                    height + drop,
                ));
            }
            poles
        };
        let weights = (0..=2 * QUARTERS)
            .map(|pole| if pole % 2 == 1 { FRAC_1_SQRT_2 } else { 1.0 })
            .collect::<Vec<_>>();
        let mut knots = vec![0.0];
        for quarter in 0..=QUARTERS {
            knots.extend([f64::from(quarter); 2]);
        }
        knots.push(f64::from(QUARTERS));
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(2, knots, false),
                NurbsSurfaceLanes::new(
                    vec![row(8.0, 0.0), row(10.0, RISE)],
                    Some(vec![weights.clone(), weights]),
                ),
                false,
            )
            .unwrap(),
        ))
    }

    /// The point of the flank at `(u, v)`; for `v` past the last quarter turn,
    /// the point the winding would reach there.
    pub(super) fn point(u: f64, v: f64) -> Point3 {
        let quarter = v.floor();
        let part = v - quarter;
        let basis = [
            (1.0 - part) * (1.0 - part),
            2.0 * part * (1.0 - part) * FRAC_1_SQRT_2,
            part * part,
        ];
        let weight: f64 = basis.iter().sum();
        // The middle pole is `(radius, radius)` in the frame of the quarter.
        let ahead = (basis[0] + basis[1]) / weight;
        let aside = (basis[1] + basis[2]) / weight;
        let start = quarter * FRAC_PI_2;
        let radius = 8.0 + 2.0 * u;
        let rise = (basis[1] * 0.5 + basis[2]) / weight;
        Point3::new(
            radius * (ahead * start.cos() - aside * start.sin()),
            radius * (ahead * start.sin() + aside * start.cos()),
            u * RISE + (quarter + rise) * PITCH / 4.0,
        )
    }

    /// The cylinder of radius 9, which the flank crosses at `u = 0.5`.
    pub(super) fn cylinder() -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                9.0,
            )
            .unwrap(),
        ))
    }

    /// The plane through the axis that holds the ruling of the flank at `v`.
    pub(super) fn meridian(v: f64) -> SurfaceGeometry {
        let on = point(0.0, v);
        let (x, y) = (on.x / 8.0, on.y / 8.0);
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(-y, x, 0.0),
                Vector3::new(x, y, 0.0),
            )
            .unwrap(),
        ))
    }
}

/// The degree-one chart through `points`, one parameter unit apart.
fn polyline(points: Vec<Point3>) -> NurbsCurve {
    let last = f64::from(u32::try_from(points.len() - 1).unwrap());
    let mut knots = vec![0.0];
    knots.extend((0..u32::try_from(points.len()).unwrap()).map(f64::from));
    knots.push(last);
    NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap()
}

#[test]
fn a_chart_that_starts_far_along_a_wound_support_refines_on_its_own_turn() {
    let (surface, cylinder) = (flank::surface(), flank::cylinder());
    let supports = [Support::Analytic(&surface), Support::Analytic(&cylinder)];
    let points = (0..=8)
        .map(|k| flank::point(0.5, 29.3 + f64::from(k) / 4.0))
        .collect::<Vec<_>>();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    // The search with no start misses the first point by a turn or more.
    let (missed, _, _) =
        evaluate::nurbs_surface_foot_seeded_hinted(&ctx, &surface, points[0], None, &mut None)
            .unwrap()
            .unwrap();
    assert!(missed.distance(points[0]) > 1.0, "{missed:?}");

    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(polyline(points.clone())));
    let refined = super::refine(&ctx, &chart, supports).unwrap().unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for sample in 0..=64 {
        let at = f64::from(sample) / 8.0;
        let p = evaluate::curve_point(&ctx, &solved, at)
            .unwrap()
            .unwrap()
            .get();
        assert!((p.x.hypot(p.y) - 9.0).abs() < 2.0e-5, "{at}: {p:?}");
        // Half a turn from the first point to the last, on that turn.
        let height = flank::point(0.5, 29.3 + at / 4.0).z;
        assert!((p.z - height).abs() < 0.05, "{at}: {p:?}");
    }
}

#[test]
fn a_chart_past_the_end_of_a_wound_support_keeps_its_stored_curve() {
    let (surface, cylinder) = (flank::surface(), flank::cylinder());
    let points = (0..=4)
        .map(|k| flank::point(0.5, 95.5 + f64::from(k) / 4.0))
        .collect::<Vec<_>>();
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(polyline(points)));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&surface), Support::Analytic(&cylinder)],
    )
    .unwrap();
    assert!(refined.is_none());
}

#[test]
fn a_ruling_far_along_a_wound_support_is_already_on_both() {
    let (surface, meridian) = (flank::surface(), flank::meridian(29.3));
    let chart = polyline(
        [0.1, 0.5, 0.9]
            .into_iter()
            .map(|u| flank::point(u, 29.3))
            .collect(),
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let (on_supports, _) = super::stored_on_supports_with_feet(
        &ctx,
        &chart,
        [Support::Analytic(&surface), Support::Analytic(&meridian)],
    )
    .unwrap();
    assert!(on_supports);
}

#[test]
fn zz_throwaway_scan() {
    use cadmpeg_ir::geometry::analytic::{SphereSurface, TorusSurface};
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for size in [1.0e3, 1.0e4, 1.0e5, 1.0e6, 1.0e7] {
        let c = Point3::new(1.0 * size, -2.0 * size, 3.0 * size);
        let axis = Vector3::new(2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0);
        let r = Vector3::new(6.0 / 7.0, 2.0 / 7.0, -3.0 / 7.0);
        let n = axis.cross(r);
        let s = |g| SurfaceGeometry::Solved(g);
        let list = [
            (
                "cyl",
                s(SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(c, axis, r, 10.0).unwrap(),
                )),
            ),
            (
                "cyl2",
                s(SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(c, r, n, 11.0).unwrap(),
                )),
            ),
            (
                "plane",
                s(SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(c, r.scale(0.6) + axis.scale(0.8), n).unwrap(),
                )),
            ),
            (
                "sphere",
                s(SolvedSurfaceGeometry::Sphere(
                    SphereSurface::try_new(c.translated(n, 5.0), axis, r, 12.0).unwrap(),
                )),
            ),
            (
                "torus",
                s(SolvedSurfaceGeometry::Torus(
                    TorusSurface::try_new(c, r, n, 12.0, 4.0).unwrap(),
                )),
            ),
        ];
        for i in 0..list.len() {
            for j in i + 1..list.len() {
                let supports = [Support::Analytic(&list[i].1), Support::Analytic(&list[j].1)];
                let refiner = super::Refiner {
                    ctx: &ctx,
                    supports,
                    hoisted_feet: super::hoist_feet(supports),
                    seeds: std::cell::RefCell::new([None, None]),
                    span_hints: std::cell::RefCell::new([None, None]),
                    refusal: std::cell::RefCell::new(None),
                };
                let (mut good, mut bad, mut first) = (0, 0, None);
                for k in 0..720_u16 {
                    let a = f64::from(k).to_radians() * 0.5;
                    let p = c
                        .translated(r.scale(a.cos()) + n.scale(a.sin()), 10.0)
                        .translated(axis, 9.0 * (3.0 * a).sin());
                    // The last iterate of a long run lies on both supports.
                    let mut at = p;
                    let mut near = false;
                    for _ in 0..200 {
                        let (Some((f, nf)), Some((g, ng))) = (
                            super::support_foot(&refiner, 0, supports[0], at),
                            super::support_foot(&refiner, 1, supports[1], at),
                        ) else {
                            break;
                        };
                        let pair = cadmpeg_ir::eval::normal_pair::NormalPair::new([nf, ng]);
                        let gaps = [nf.dot(f.vector_from(at)), ng.dot(g.vector_from(at))];
                        let Some(step) = pair.least_step(gaps, 1.0e-8) else {
                            near = false;
                            break;
                        };
                        near = step.norm() < 1.0e-14 * size * 10.0;
                        at = at.translated(step, 1.0);
                    }
                    if !near || at.distance(p) > 5.0 {
                        continue;
                    }
                    if super::project(&refiner, at.translated(axis, 1.0e-3)).is_some() {
                        good += 1;
                    } else {
                        bad += 1;
                        first.get_or_insert(k);
                    }
                }
                println!(
                    "SCAN {size:e} {} {} good {good} bad {bad} {first:?}",
                    list[i].0, list[j].0
                );
            }
        }
    }
}
