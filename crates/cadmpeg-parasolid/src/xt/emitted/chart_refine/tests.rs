// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared chart refinement.

use crate::xt::emitted::blend_fit::{BlendGeometry, Side, SolvedSpines};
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
fn a_perturbed_chart_along_tangent_cylinders_refines_onto_tangency_line() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    let cyl = |x: f64| {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(x, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                10.0,
            )
            .unwrap(),
        ))
    };
    let left = cyl(-10.0);
    let right = cyl(10.0);
    let points = vec![
        Point3::new(0.02, 0.0, 0.0),
        Point3::new(-0.02, 0.0, 5.0),
        Point3::new(0.01, 0.0, 10.0),
    ];
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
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
        [Support::Analytic(&left), Support::Analytic(&right)],
    )
    .unwrap()
    .expect("tangent cylinders should refine off-surface chart points");
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for s in [0.0, 0.5, 1.0, 1.5, 2.0] {
        let point = evaluate::finite(cadmpeg_ir::eval::decode::curve_point(&ctx, &solved, s))
            .unwrap()
            .unwrap()
            .get();
        assert!(
            point.x.abs() < 1.0e-7 && point.y.abs() < 1.0e-7,
            "{point:?}"
        );
    }
}

#[test]
fn a_refused_alternate_tangent_project_leaves_seeds_and_hints_unchanged() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use std::cell::RefCell;

    let nurbs = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial {
                rows: vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                    vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
                ],
            },
            false,
        )
        .unwrap(),
    ));
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let supports = [Support::Analytic(&nurbs), Support::Analytic(&plane)];
    let initial_seeds = [Some(Point2::new(0.1, 0.1)), None];
    let initial_hints = [None, None];
    let refiner = super::Refiner {
        ctx: &ctx,
        supports,
        hoisted_feet: super::hoist_feet(supports),
        seeds: RefCell::new(initial_seeds),
        span_hints: RefCell::new(initial_hints),
        refusal: RefCell::new(None),
    };
    let result = super::alternate_tangent_project(&refiner, Point3::new(5.0, 5.0, 0.5), 1.0);
    assert_eq!(result, None);
    assert_eq!(*refiner.seeds.borrow(), initial_seeds);
    assert_eq!(*refiner.span_hints.borrow(), initial_hints);
}

#[test]
fn a_near_tangent_point_already_on_supports_does_not_slide() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use std::cell::RefCell;

    let plane = floor();
    let cyl = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 10.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let supports = [Support::Analytic(&plane), Support::Analytic(&cyl)];
    let refiner = super::Refiner {
        ctx: &ctx,
        supports,
        hoisted_feet: super::hoist_feet(supports),
        seeds: RefCell::new([None, None]),
        span_hints: RefCell::new([None, None]),
        refusal: RefCell::new(None),
    };
    // At x = 0.0005 the point is on the plane and 1.25e-8 mm off the cylinder
    // while |n1 x n2|^2 ~= 2.5e-9 < MIN_TRANSVERSALITY (1e-8). Alternating
    // projection without a reach guard would slide 0.0005 mm to (0, 0, 0).
    assert!(super::project(&refiner, Point3::new(0.0005, 0.0, 0.0)).is_none());
}

#[test]
fn a_chart_where_its_supports_touch_stays_on_both() {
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
        let point = evaluate::finite(cadmpeg_ir::eval::decode::curve_point(&ctx, &solved, s))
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

fn floor() -> SurfaceGeometry {
    SurfaceGeometry::Solved(cadmpeg_test_support::model::xy_plane())
}

fn tube() -> SurfaceGeometry {
    SurfaceGeometry::Solved(cadmpeg_test_support::model::z_cylinder(10.0))
}

fn assert_on_circle(curve: NurbsCurve, samples: u32, tolerance: f64) -> [Point3; 2] {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let knots = curve.knots().as_slice().to_vec();
    let (low, high) = (knots[0], knots[knots.len() - 1]);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let point = |t: f64| {
        evaluate::finite(cadmpeg_ir::eval::decode::curve_point(&ctx, &solved, t))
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

mod ribbon {
    use super::{
        CurveGeometry, NurbsCurve, NurbsPoles3, Point3, SolvedCurveGeometry, SolvedSurfaceGeometry,
        SurfaceGeometry,
    };
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};

    const PITCH: f64 = 4.0;
    const WIDTH: f64 = 3.8;
    const QUARTERS: u32 = 12;
    pub(super) const HEIGHT: f64 = -0.4;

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
        SurfaceGeometry::Solved(cadmpeg_test_support::model::xy_plane_at(Point3::new(
            0.0, 0.0, HEIGHT,
        )))
    }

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
fn a_point_far_from_the_origin_converges_to_its_rounding() {
    let center = Point3::new(1.0e5, -2.0e5, 3.0e5);
    let axis = Vector3::new(2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0);
    let reference = Vector3::new(6.0 / 7.0, 2.0 / 7.0, -3.0 / 7.0);
    let across = axis.cross(reference);
    let slope = 0.75;
    let normal = reference.scale(0.6) + axis.scale(0.8);
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(center, normal, across).unwrap(),
    ));
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(center, axis, reference, 10.0).unwrap(),
    ));
    let supports = [Support::Analytic(&cylinder), Support::Analytic(&plane)];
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
    for index in 0..720_u16 {
        let angle = 0.5 * f64::from(index).to_radians();
        let radial = reference.scale(angle.cos()) + across.scale(angle.sin());
        let on = center.translated(radial + axis.scale(-slope * angle.cos()), 10.0);
        let (found, _) = super::project(&refiner, on.translated(axis, 1.0e-3))
            .unwrap_or_else(|| panic!("the point at half degree {index} converges"));
        assert!(found.distance(on) < 1.0e-2, "{index}: {found:?}");
        for (slot, support) in supports.into_iter().enumerate() {
            let (foot, _) = super::support_foot(&refiner, slot, support, found).unwrap();
            assert!(foot.distance(found) < 1.0e-8, "{index}: {found:?}");
        }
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
    let mut near = Point2::new(1.0, 4.2);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for sample in 0..=360 {
        let at = f64::from(sample) / 20.0;
        let on = |curve: &CurveGeometry| {
            evaluate::finite(cadmpeg_ir::eval::decode::curve_point(&ctx, curve, at))
                .unwrap()
                .unwrap()
                .get()
        };
        let (stored, refined) = (on(&chart), on(&solved));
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
            None,
        )
        .unwrap()
        .unwrap_or_else(|| panic!("{at}: off the ribbon at {refined:?}"))
        .get();
    }
}

mod flank {
    use super::{Point3, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    const PITCH: f64 = 2.0;
    const RISE: f64 = 1.0;
    const QUARTERS: u32 = 96;

    pub(super) fn surface() -> SurfaceGeometry {
        surface_with(PITCH, RISE, 8.0, 10.0)
    }

    pub(super) fn surface_with(pitch: f64, rise: f64, inner: f64, outer: f64) -> SurfaceGeometry {
        let drop = pitch / 4.0;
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
                    vec![row(inner, 0.0), row(outer, rise)],
                    Some(vec![weights.clone(), weights]),
                ),
                false,
            )
            .unwrap(),
        ))
    }

    pub(super) fn point(u: f64, v: f64) -> Point3 {
        point_with(PITCH, RISE, 8.0, 10.0, u, v)
    }

    pub(super) fn point_with(
        pitch: f64,
        rise: f64,
        inner: f64,
        outer: f64,
        u: f64,
        v: f64,
    ) -> Point3 {
        let quarter = v.floor();
        let part = v - quarter;
        let basis = [
            (1.0 - part) * (1.0 - part),
            2.0 * part * (1.0 - part) * FRAC_1_SQRT_2,
            part * part,
        ];
        let weight: f64 = basis.iter().sum();
        let ahead = (basis[0] + basis[1]) / weight;
        let aside = (basis[1] + basis[2]) / weight;
        let start = quarter * FRAC_PI_2;
        let radius = inner + (outer - inner) * u;
        let lift = (basis[1] * 0.5 + basis[2]) / weight;
        Point3::new(
            radius * (ahead * start.cos() - aside * start.sin()),
            radius * (ahead * start.sin() + aside * start.cos()),
            u * rise + (quarter + lift) * pitch / 4.0,
        )
    }

    pub(super) fn cylinder() -> SurfaceGeometry {
        cylinder_with(9.0)
    }

    pub(super) fn cylinder_with(radius: f64) -> SurfaceGeometry {
        SurfaceGeometry::Solved(cadmpeg_test_support::model::z_cylinder(radius))
    }
}

fn polyline(points: Vec<Point3>) -> NurbsCurve {
    let last = f64::from(u32::try_from(points.len() - 1).unwrap());
    let mut knots = vec![0.0];
    knots.extend((0..u32::try_from(points.len()).unwrap()).map(f64::from));
    knots.push(last);
    NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap()
}

#[test]
fn a_chart_that_starts_far_along_a_wound_support_refines_on_its_own_turn() {
    // Choose a steeper radial rise and inner-edge sample so even the span-
    // midpoint restart picks a midpoint on the adjacent turn (~1.79 mm away),
    // exercising `seed_on_supports` to recover the chart's own turn.
    let (pitch, rise, inner, outer, u) = (4.0, 8.0, 16.0, 20.0, 0.1);
    let radius = inner + (outer - inner) * u;
    let (surface, cylinder) = (
        flank::surface_with(pitch, rise, inner, outer),
        flank::cylinder_with(radius),
    );
    let supports = [Support::Analytic(&surface), Support::Analytic(&cylinder)];
    let points = (0..=8)
        .map(|k| flank::point_with(pitch, rise, inner, outer, u, 29.3 + f64::from(k) / 4.0))
        .collect::<Vec<_>>();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let (missed, _, _) = evaluate::nurbs_surface_foot_seeded_hinted(
        &ctx,
        &surface,
        points[0],
        None,
        &mut None,
        evaluate::CollapsedNormal::Shared,
    )
    .unwrap()
    .unwrap();
    assert!(missed.distance(points[0]) > 1.0, "{missed:?}");

    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(polyline(points.clone())));
    let refined = super::refine(&ctx, &chart, supports).unwrap().unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for sample in 0..=64 {
        let at = f64::from(sample) / 8.0;
        let p = evaluate::finite(cadmpeg_ir::eval::decode::curve_point(&ctx, &solved, at))
            .unwrap()
            .unwrap()
            .get();
        assert!((p.x.hypot(p.y) - radius).abs() < 2.0e-5, "{at}: {p:?}");
        let height = flank::point_with(pitch, rise, inner, outer, u, 29.3 + at / 4.0).z;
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
fn a_chart_that_runs_on_past_the_end_of_a_support_refines_up_to_it() {
    let (surface, cylinder) = (flank::surface(), flank::cylinder());
    let supports = [Support::Analytic(&surface), Support::Analytic(&cylinder)];
    let mut points = (0..=4)
        .map(|k| flank::point(0.5, 29.3 + f64::from(k) / 4.0))
        .collect::<Vec<_>>();
    // No edge runs over these two, and no intersection is there.
    points.insert(0, Point3::new(points[0].x, points[0].y, points[0].z + 40.0));
    points.push(Point3::new(points[5].x + 30.0, points[5].y, points[5].z));
    let stored = polyline(points.clone());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let stretch = super::used_stretch(&stored, [1.0, 5.0]).unwrap();
    assert_eq!(stretch, [1, 5]);
    let refined = super::refine_stretch(&ctx, &stored, stretch, supports, 0.5)
        .unwrap()
        .unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    assert!(refined.left_points.is_empty());
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    let at = |parameter: f64| {
        evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
            &ctx, &solved, parameter,
        ))
        .unwrap()
        .unwrap()
        .get()
    };
    for sample in 0..=32 {
        let p = at(1.0 + f64::from(sample) / 8.0);
        assert!((p.x.hypot(p.y) - 9.0).abs() < 2.0e-5, "{sample}: {p:?}");
    }
    // The stored straight pieces, each at its own parameters.
    assert!(at(0.0).distance(points[0]) < 1.0e-9);
    assert!(at(6.0).distance(points[6]) < 1.0e-9);
    let middle = Point3::new(points[5].x + 15.0, points[5].y, points[5].z);
    assert!(at(5.5).distance(middle) < 1.0e-4);
}

#[test]
fn the_used_stretch_of_a_chart_ends_at_the_stored_points_around_it() {
    let chart = polyline(
        (0..5)
            .map(|index| Point3::new(10.0 * f64::from(index), 0.0, 0.0))
            .collect(),
    );
    let stretch = |used| super::used_stretch(&chart, used);
    assert_eq!(stretch([1.4, 2.4]), Some([1, 3]));
    assert_eq!(stretch([2.4, 1.4]), Some([1, 3]));
    // Within the limit of a stored point, that point is the end.
    assert_eq!(stretch([0.99999, 3.00001]), Some([1, 3]));
    assert_eq!(stretch([0.9, 3.1]), None);
    assert_eq!(stretch([0.0, 4.0]), None);
    assert_eq!(stretch([-1.0, 1.0]), Some([0, 1]));
    assert_eq!(stretch([2.0, 2.0]), None);
}

#[test]
fn a_chart_that_ends_at_the_apex_of_a_dome_refines_onto_both() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    // A quarter of a pointed dome about the z axis, r = 4v and z = 6v - 2v².
    // Its edge v = 0 collapses to the apex, where the normal differs from one
    // meridian to the next.
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let meridian = |x: f64, y: f64| {
        [(0.0, 0.0), (2.0, 3.0), (4.0, 4.0)]
            .map(|(r, z)| Point3::new(r * x, r * y, z))
            .to_vec()
    };
    let axis = || NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false);
    let dome = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            axis(),
            axis(),
            NurbsSurfaceLanes::new(
                vec![meridian(1.0, 0.0), meridian(1.0, 1.0), meridian(0.0, 1.0)],
                Some(vec![vec![1.0; 3], vec![half; 3], vec![1.0; 3]]),
            ),
            false,
        )
        .unwrap(),
    ));
    // The plane x = y holds the axis and cuts the dome along one meridian.
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(half, -half, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap(),
    ));
    let points = (0..=8)
        .map(|k| {
            let v = 1.0 - f64::from(k) / 8.0;
            Point3::new(4.0 * v * half, 4.0 * v * half, 6.0 * v - 2.0 * v * v)
        })
        .collect();
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(polyline(points)));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let supports = [Support::Analytic(&plane), Support::Analytic(&dome)];
    let refined = super::refine(&ctx, &chart, supports).unwrap().unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for sample in 0..=64 {
        let at = f64::from(sample) / 8.0;
        let p = evaluate::finite(cadmpeg_ir::eval::decode::curve_point(&ctx, &solved, at))
            .unwrap()
            .unwrap()
            .get();
        let v = p.x.hypot(p.y) / 4.0;
        assert!((p.x - p.y).abs() < 2.0e-5, "{at}: {p:?}");
        assert!(
            (p.z - (6.0 * v - 2.0 * v * v)).abs() < 5.0e-5,
            "{at}: {p:?}"
        );
    }
}

#[test]
fn a_chart_beside_a_contact_track_is_not_on_its_supports() {
    // A ball of radius 2 rolls along y in the corner of the floor `z = 0` and
    // the wall `x = 0`, and touches the floor on the line `x = 2`. A chart on
    // the floor 0.005 beside that line leaves the pipe by 0.005^2 / 4, within
    // the linear resolution.
    let floor = floor();
    let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    ));
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(polyline(vec![
        Point3::new(2.0, 0.0, 2.0),
        Point3::new(2.0, 10.0, 2.0),
    ])));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let solved_spines = SolvedSpines::default();
    let ball = BlendGeometry::new(
        &ctx,
        &spine,
        [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
        2.0,
        &solved_spines,
    )
    .unwrap();
    let supports = [Support::Analytic(&floor), Support::Track(&ball, 0)];
    let along = |x: f64| polyline(vec![Point3::new(x, 0.25, 0.0), Point3::new(x, 0.75, 0.0)]);

    let on = |chart: &NurbsCurve| {
        super::stored_on_supports_with_feet(&ctx, chart, supports)
            .unwrap()
            .0
    };
    assert!(on(&along(2.0)));
    let beside = along(2.005);
    assert!(!on(&beside));

    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(beside));
    let refined = super::refine(&ctx, &chart, supports).unwrap().unwrap();
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for (parameter, y) in [(0.0, 0.25), (0.5, 0.5), (1.0, 0.75)] {
        let point = evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
            &ctx, &solved, parameter,
        ))
        .unwrap()
        .unwrap()
        .get();
        assert!(
            point.distance(Point3::new(2.0, y, 0.0)) <= super::REFINED_CHORD_TOLERANCE_MM,
            "{point:?}"
        );
    }
}

#[test]
fn a_contact_track_whose_ends_come_close_is_followed_on_its_own_arm() {
    // A ball of radius 2 rolls 300 degrees around the corner of the floor
    // `z = 0` and a tube of radius 10. It touches the floor on a circle of
    // radius 8, whose two ends are nearer to each other than to its middle.
    let floor = floor();
    let tube = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    ));
    let around = |degrees: f64, z: f64| {
        let (sine, cosine) = degrees.to_radians().sin_cos();
        Point3::new(8.0 * cosine, 8.0 * sine, z)
    };
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(polyline(
        (0..=10)
            .map(|step| around(30.0 * f64::from(step), 2.0))
            .collect(),
    )));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let solved_spines = SolvedSpines::default();
    let ball = BlendGeometry::new(
        &ctx,
        &spine,
        [vec![Side::Surface(&floor)], vec![Side::Surface(&tube)]],
        2.0,
        &solved_spines,
    )
    .unwrap();
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(polyline(
        (0..=7)
            .map(|step| around(3.0 + 42.0 * f64::from(step), 0.0))
            .collect(),
    )));
    let supports = [Support::Analytic(&floor), Support::Track(&ball, 0)];
    let refined = super::refine(&ctx, &chart, supports).unwrap().unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for sample in 0..=70 {
        let at = f64::from(sample) / 10.0;
        let point = evaluate::finite(cadmpeg_ir::eval::decode::curve_point(&ctx, &solved, at))
            .unwrap()
            .unwrap()
            .get();
        assert!(point.z.abs() <= 2.0e-5, "{at}: {point:?}");
        assert!(
            (point.x.hypot(point.y) - 8.0).abs() <= 2.0e-5,
            "{at}: {point:?}"
        );
        let near = around(3.0 + 42.0 * at, 0.0);
        assert!(point.distance(near) < 0.5, "{at}: {point:?} {near:?}");
    }
}
