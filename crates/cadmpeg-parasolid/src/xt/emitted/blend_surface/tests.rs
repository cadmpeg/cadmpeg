// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared rolling-ball blend cache.

// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{solve, BlendCache, BlendInputs, ProjectedSpine, Spine, SpineDomain, SpineExtent};
use crate::xt::emitted::evaluate::finite;
use cadmpeg_core::CodecError;

const FIT_TOLERANCE: f64 = 1.0e-6;
const STEP: f64 = 1.0e-4;

fn solve_holding(
    ctx: &DecodeContext<'_>,
    inputs: &BlendInputs<'_>,
) -> Result<Option<BlendCache>, CodecError> {
    Ok(solve(ctx, inputs, |_, fit| fit())?
        .filter(|solved| solved.holds)
        .map(|solved| solved.cache))
}

fn plane(normal: Vector3, u_axis: Vector3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), normal, u_axis).unwrap(),
    )
}

fn point(ctx: &DecodeContext<'_>, surface: &NurbsSurface, u: f64, v: f64) -> Point3 {
    finite(cadmpeg_ir::eval::decode::nurbs_surface_point(
        ctx, surface, u, v,
    ))
    .unwrap()
    .unwrap()
    .get()
}

fn normal(ctx: &DecodeContext<'_>, surface: &NurbsSurface, u: f64, v: f64) -> [f64; 3] {
    let difference =
        |left: Point3, right: Point3| [right.x - left.x, right.y - left.y, right.z - left.z];
    let along = difference(
        point(ctx, surface, u - STEP, v),
        point(ctx, surface, u + STEP, v),
    );
    let across = difference(
        point(ctx, surface, u, v - STEP),
        point(ctx, surface, u, v + STEP),
    );
    let normal = super::cross(along, across);
    if surface.normal_reversed() {
        normal.map(|lane| -lane)
    } else {
        normal
    }
}

fn u_range(surface: &NurbsSurface) -> [f64; 2] {
    let knots = surface.u_knots().as_slice();
    [knots[0], knots[knots.len() - 1]]
}

#[test]
fn fillet_between_two_planes_is_a_quarter_cylinder_facing_its_spine() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 2.0, 2.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let boundary = [
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(10.0, 2.0, 0.0),
        Point3::new(0.0, 0.0, 2.0),
        Point3::new(10.0, 0.0, 2.0),
    ];
    let cache = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &ProjectedSpine::new(&spine),
            supports: [&floor, &wall],
            radius: 2.0,
            boundary: &boundary,
            vertices: &boundary,
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap()
    .expect("a quarter cylinder");
    assert!(cache.fit_tolerance <= FIT_TOLERANCE);
    let [low, high] = u_range(&cache.surface);
    assert!(!cache.surface.u_periodic());
    assert!((low + 0.5).abs() <= FIT_TOLERANCE && (high - 10.5).abs() <= FIT_TOLERANCE);
    for u in [0.5, 3.0, 7.5] {
        for v in [0.1, 0.5, 0.9] {
            let at = point(&ctx, &cache.surface, u, v);
            assert!(((at.y - 2.0).hypot(at.z - 2.0) - 2.0).abs() <= FIT_TOLERANCE);
            let outward = [0.0, at.y - 2.0, at.z - 2.0];
            assert!(super::dot(normal(&ctx, &cache.surface, u, v), outward) > 0.0);
        }
    }
}

#[test]
fn a_section_cache_stops_its_margin_at_a_support_end() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(-4.0, 0.0, 0.0), Point3::new(-4.0, 2.0, 0.0)],
                    vec![Point3::new(4.0, 0.0, 0.0), Point3::new(4.0, 2.0, 0.0)],
                ],
                None,
            ),
            false,
        )
        .unwrap(),
    );
    let wall = plane(Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0)).unwrap(),
    ));
    let spine = ProjectedSpine::new(&spine);
    let boundary = [
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 0.0, 1.0),
        Point3::new(1.0, 2.0, 0.0),
        Point3::new(0.0, 2.0, 1.0),
    ];
    let inputs = BlendInputs {
        spine: &spine,
        supports: [&floor, &wall],
        radius: 1.0,
        boundary: &boundary,
        vertices: &boundary,
        tolerance: FIT_TOLERANCE,
    };
    let chart = Spine::new(&ctx, &spine).unwrap().unwrap();
    let prior = super::solve_over(
        &ctx,
        &inputs,
        &chart,
        SpineExtent {
            range: [-0.1, 2.1],
            full_period: false,
        },
    )
    .unwrap()
    .unwrap();
    assert!(prior.surface.control_grid().windows(2).any(|rows| {
        let (a, b) = (rows[0][0].get(), rows[1][0].get());
        a.distance(b) < 1.0e-9 && (a.y <= 0.0 || a.y >= 2.0)
    }));
    let fitted = solve_holding(&ctx, &inputs).unwrap().unwrap();
    assert_eq!(u_range(&fitted.surface), [0.0, 2.0]);
    for along in 0..=16 {
        let u = f64::from(along) / 8.0;
        for across in 0..=16 {
            if along != 0 && along != 16 && across != 0 && across != 16 {
                continue;
            }
            let v = f64::from(across) / 16.0;
            let at = point(&ctx, &fitted.surface, u, v);
            assert!((at.y - u).abs() <= FIT_TOLERANCE);
            assert!(((at.x - 1.0).hypot(at.z - 1.0) - 1.0).abs() <= FIT_TOLERANCE);
            if across == 0 {
                assert!(at.distance(Point3::new(1.0, u, 0.0)) <= FIT_TOLERANCE);
            }
            if across == 16 {
                assert!(at.distance(Point3::new(0.0, u, 1.0)) <= FIT_TOLERANCE);
            }
        }
    }
    let corner_boundary = [
        boundary[0],
        boundary[1],
        Point3::new(1.0, 2.0, 0.0),
        Point3::new(0.0, 2.1, 0.99_f64.sqrt()),
    ];
    let corner_inputs = BlendInputs {
        boundary: &corner_boundary,
        vertices: &corner_boundary,
        ..inputs
    };
    let corner = solve_holding(&ctx, &corner_inputs).unwrap().unwrap();
    assert!(u_range(&corner.surface)[1] > 2.1);
    let fixed_contact = point(&ctx, &corner.surface, 2.05, 0.0);
    assert!(fixed_contact.distance(Point3::new(1.0, 2.0, 0.0)) <= FIT_TOLERANCE);
}

#[test]
fn moving_section_contacts_keep_the_same_margin_control_points() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 1.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let spine = ProjectedSpine::new(&spine);
    let boundary = [Point3::new(0.0, 1.0, 0.0), Point3::new(10.0, 1.0, 0.0)];
    let inputs = BlendInputs {
        spine: &spine,
        supports: [&floor, &wall],
        radius: 1.0,
        boundary: &boundary,
        vertices: &boundary,
        tolerance: FIT_TOLERANCE,
    };
    let chart = Spine::new(&ctx, &spine).unwrap().unwrap();
    let prior = super::solve_over(
        &ctx,
        &inputs,
        &chart,
        SpineExtent {
            range: [-0.5, 10.5],
            full_period: false,
        },
    )
    .unwrap()
    .unwrap();
    let fitted = solve_holding(&ctx, &inputs).unwrap().unwrap();
    assert_eq!(fitted.surface.pole_grid(), prior.surface.pole_grid());
    assert_eq!(fitted.surface.u_knots(), prior.surface.u_knots());
    assert_eq!(fitted.fit_tolerance, prior.fit_tolerance);
}

#[test]
fn a_cache_runs_from_its_first_support_and_faces_away_from_its_spine() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let boundary = [
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(10.0, 2.0, 0.0),
        Point3::new(0.0, 0.0, 2.0),
        Point3::new(10.0, 0.0, 2.0),
    ];
    for direction in [1.0, -1.0] {
        let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(
                Point3::new(5.0, 2.0, 2.0),
                Vector3::new(direction, 0.0, 0.0),
            )
            .unwrap(),
        ));
        for (supports, first_height) in [([&floor, &wall], 0.0), ([&wall, &floor], 2.0)] {
            let cache = solve_holding(
                &ctx,
                &BlendInputs {
                    spine: &ProjectedSpine::new(&spine),
                    supports,
                    radius: 2.0,
                    boundary: &boundary,
                    vertices: &boundary,
                    tolerance: FIT_TOLERANCE,
                },
            )
            .unwrap()
            .expect("a quarter cylinder");
            let [low, high] = u_range(&cache.surface);
            for u in [low.midpoint(high), low + 0.25 * (high - low)] {
                let start = point(&ctx, &cache.surface, u, 0.0);
                let end = point(&ctx, &cache.surface, u, 1.0);
                assert!((start.z - first_height).abs() <= FIT_TOLERANCE, "{start:?}");
                assert!(
                    (end.z - (2.0 - first_height)).abs() <= FIT_TOLERANCE,
                    "{end:?}"
                );
                for v in [0.1, 0.5, 0.9] {
                    let at = point(&ctx, &cache.surface, u, v);
                    let outward = [0.0, at.y - 2.0, at.z - 2.0];
                    assert!(super::dot(normal(&ctx, &cache.surface, u, v), outward) > 0.0);
                }
            }
        }
    }
}

#[test]
fn ring_around_a_boss_covers_the_whole_spine_as_a_torus() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let boss = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    );
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            12.0,
        )
        .unwrap(),
    ));
    let mut boundary = Vec::new();
    for step in 0..36 {
        let angle = f64::from(step) * std::f64::consts::TAU / 36.0;
        boundary.push(Point3::new(12.0 * angle.cos(), 12.0 * angle.sin(), 0.0));
        boundary.push(Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 2.0));
    }
    let cache = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &ProjectedSpine::new(&spine),
            supports: [&floor, &boss],
            radius: 2.0,
            boundary: &boundary,
            vertices: &[],
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap()
    .expect("a torus");
    let partial = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &ProjectedSpine::new(&spine),
            supports: [&floor, &boss],
            radius: 2.0,
            boundary: &boundary[..18],
            vertices: &[],
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap()
    .expect("a partial torus");
    assert!(!partial.surface.u_periodic());

    assert!(cache.fit_tolerance <= FIT_TOLERANCE);
    let [low, high] = u_range(&cache.surface);
    assert!((high - low - std::f64::consts::TAU).abs() <= FIT_TOLERANCE);
    assert!(cache.surface.u_periodic());
    assert!(!cache.surface.v_periodic());
    for fraction in [0.05, 0.3, 0.55, 0.8] {
        let u = low + fraction * (high - low);
        for v in [0.1, 0.5, 0.9] {
            let at = point(&ctx, &cache.surface, u, v);
            let ring = at.x.hypot(at.y);
            assert!(((ring - 12.0).hypot(at.z - 2.0) - 2.0).abs() <= 2.0 * FIT_TOLERANCE);
            let outward = [
                at.x - 12.0 * at.x / ring,
                at.y - 12.0 * at.y / ring,
                at.z - 2.0,
            ];
            assert!(super::dot(normal(&ctx, &cache.surface, u, v), outward) > 0.0);
        }
    }
}

#[test]
fn closed_chart_with_large_knot_origin_is_periodic() {
    check_closed_chart(16383.0);
}

#[test]
fn whole_period_extent_is_marked_where_its_width_rounds() {
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let projected = ProjectedSpine::new(&curve);
    let spine = Spine {
        projected: &projected,
        domain: SpineDomain::Periodic([16383.0, 16384.0]),
        knots: Vec::new(),
        degree: 1,
    };
    let start = 16383.5_f64.next_up();
    let mut parameters = (0..16)
        .map(|step| 16383.0 + f64::from(step) / 16.0)
        .collect::<Vec<_>>();
    parameters[8] = start;
    let extent = SpineExtent::spanned(&parameters, spine.period()).expect("a whole-period extent");
    assert!(extent.full_period);
    assert_eq!(extent.range[0].to_bits(), start.to_bits());
    assert_ne!(
        (extent.range[1] - extent.range[0]).to_bits(),
        1.0_f64.to_bits()
    );
    assert!(spine.widen(extent) == extent);
}

#[test]
fn a_shared_spine_gives_the_parameters_of_a_fresh_one() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            7.0,
            5.0,
        )
        .unwrap(),
    ));
    let shared = ProjectedSpine::new(&curve);
    let parameter = |spine: &ProjectedSpine<'_>, point: Point3| {
        let spine = Spine::new(&ctx, spine).unwrap().unwrap();
        spine.project(&ctx, point).unwrap().unwrap().to_bits()
    };
    for point in [[9.0, 2.5, 3.0], [-4.0, 8.0, 1.0], [9.0, 2.5, 3.0]] {
        let point = Point3::new(point[0], point[1], point[2]);
        let fresh = parameter(&ProjectedSpine::new(&curve), point);
        assert_eq!(parameter(&shared, point), fresh);
    }
    assert_eq!(shared.parameters.borrow().len(), 2);
}

fn check_closed_chart(origin: f64) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let boss = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    );
    let radius = 11.8;
    let handle = radius * 4.0 / 3.0 * (std::f64::consts::PI / 8.0).tan();
    let points = vec![
        Point3::new(radius, 0.0, 2.0),
        Point3::new(radius, handle, 2.0),
        Point3::new(handle, radius, 2.0),
        Point3::new(0.0, radius, 2.0),
        Point3::new(-handle, radius, 2.0),
        Point3::new(-radius, handle, 2.0),
        Point3::new(-radius, 0.0, 2.0),
        Point3::new(-radius, -handle, 2.0),
        Point3::new(-handle, -radius, 2.0),
        Point3::new(0.0, -radius, 2.0),
        Point3::new(handle, -radius, 2.0),
        Point3::new(radius, -handle, 2.0),
        Point3::new(radius, 0.0, 2.0),
    ];
    let mut knots = vec![origin; 4];
    for fraction in [0.25, 0.5, 0.75] {
        knots.extend([origin + fraction; 3]);
    }
    knots.extend([origin + 1.0; 4]);
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    ));
    let mut boundary = Vec::new();
    for step in 0..36 {
        let angle = f64::from(step) * std::f64::consts::TAU / 36.0;
        boundary.push(Point3::new(12.0 * angle.cos(), 12.0 * angle.sin(), 0.0));
        boundary.push(Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 2.0));
    }
    let cache = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &ProjectedSpine::new(&spine),
            supports: [&floor, &boss],
            radius: 2.0,
            boundary: &boundary,
            vertices: &[],
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap()
    .expect("a torus through the corrected centres");
    assert!(cache.surface.u_periodic());
    assert!(cache.fit_tolerance <= 2.0 * FIT_TOLERANCE);
    let [low, high] = u_range(&cache.surface);
    for fraction in [0.02, 0.21, 0.5, 0.77] {
        let u = low + fraction * (high - low);
        for v in [0.0, 0.3, 0.7, 1.0] {
            let at = point(&ctx, &cache.surface, u, v);
            let ring = at.x.hypot(at.y);
            assert!(((ring - 12.0).hypot(at.z - 2.0) - 2.0).abs() <= 2.0 * FIT_TOLERANCE);
        }
    }
}

#[test]
fn a_vertex_miss_is_the_largest_vertex_distance_from_the_cache() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 2.0, 2.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let boundary = [
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(10.0, 2.0, 0.0),
        Point3::new(0.0, 0.0, 2.0),
        Point3::new(10.0, 0.0, 2.0),
    ];
    let cache = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &ProjectedSpine::new(&spine),
            supports: [&floor, &wall],
            radius: 2.0,
            boundary: &boundary,
            vertices: &boundary,
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap()
    .expect("a quarter cylinder");
    let miss = |vertices: &[Point3]| {
        super::vertex_miss(&ctx, &cache, &ProjectedSpine::new(&spine), vertices)
            .unwrap()
            .unwrap()
    };
    assert!(miss(&boundary) <= FIT_TOLERANCE);
    let out = 2.0 + 0.01;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let mut vertices = boundary.to_vec();
    vertices.push(Point3::new(5.0, 2.0 - out * half, 2.0 - out * half));
    assert!((miss(&vertices) - 0.01).abs() <= 10.0 * FIT_TOLERANCE);
}

#[test]
fn a_spine_knot_beside_a_stretch_end_cuts_no_patch() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let knot = 10.5 - 1.0e-6;
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![-5.0, -5.0, knot, 20.0, 20.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(-5.0, 2.0, 2.0),
                    Point3::new(knot, 2.0, 2.0),
                    Point3::new(20.0, 2.0, 2.0),
                ],
            },
            false,
        )
        .unwrap(),
    ));
    let boundary = [
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(10.0, 2.0, 0.0),
        Point3::new(0.0, 0.0, 2.0),
        Point3::new(10.0, 0.0, 2.0),
    ];
    let cache = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &ProjectedSpine::new(&spine),
            supports: [&floor, &wall],
            radius: 2.0,
            boundary: &boundary,
            vertices: &boundary,
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap()
    .expect("a quarter cylinder");
    let [low, high] = u_range(&cache.surface);
    assert!((high - 10.5).abs() <= FIT_TOLERANCE, "{high}");
    let mut knots = cache.surface.u_knots().as_slice().to_vec();
    knots.dedup();
    for pair in knots.windows(2) {
        assert!(pair[1] - pair[0] > (high - low) * 1.0e-6, "{knots:?}");
    }
}

#[test]
fn solve_section_rejects_contact_error_above_blend_fit_tolerance() {
    use cadmpeg_ir::geometry::analytic::{LineCurve, SphereSurface};
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let sphere = SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(0.0, 0.0, -50.01),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            50.0,
        )
        .unwrap(),
    );
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(50.0, 0.0, 100.0), Vector3::new(0.0, 1.0, 0.0)).unwrap(),
    ));
    let projected = ProjectedSpine::new(&curve);
    let spine = Spine::new(&ctx, &projected).unwrap().unwrap();
    let solver = super::Solver {
        ctx: &ctx,
        radius: 100.0,
        supports: [&floor, &sphere],
        spine: &spine,
        extent: [-1.0, 1.0],
        full_period: false,
        sections: std::collections::BTreeMap::new(),
    };
    let section = solver.solve_section(0.0).unwrap();
    assert!(
        section.is_none(),
        "expected solve_section to reject ~0.01 mm contact residual (> 1e-6 * 100 = 1e-4 mm), got {:?}",
        section.map(|s| s.deviation)
    );
}

#[test]
fn a_section_cache_that_meets_only_the_vertices_requests_another_fit() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 1.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let vertices = [Point3::new(0.0, 1.0, 0.0), Point3::new(4.0, 0.0, 1.0)];
    let half = std::f64::consts::FRAC_1_SQRT_2;
    for departure in [0.0, 0.01] {
        let boundary = [
            vertices[0],
            Point3::new(
                2.0,
                1.0 - (1.0 + departure) * half,
                1.0 - (1.0 + departure) * half,
            ),
            vertices[1],
        ];
        let fit = solve(
            &ctx,
            &BlendInputs {
                spine: &ProjectedSpine::new(&spine),
                supports: [&floor, &wall],
                radius: 1.0,
                boundary: &boundary,
                vertices: &vertices,
                tolerance: FIT_TOLERANCE,
            },
            |_, fit| fit(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(fit.holds, departure == 0.0);
        let miss = super::vertex_miss(&ctx, &fit.cache, &ProjectedSpine::new(&spine), &boundary)
            .unwrap()
            .unwrap();
        assert!((miss - departure).abs() <= FIT_TOLERANCE);
    }
}

#[test]
fn seed_ranges_returns_empty_for_degenerate_extent_without_dividing_by_zero() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 1.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let projected = ProjectedSpine::new(&curve);
    let spine = Spine::new(&ctx, &projected).unwrap().unwrap();
    let solver = super::Solver {
        ctx: &ctx,
        radius: 1.0,
        supports: [&floor, &wall],
        spine: &spine,
        extent: [0.0, 0.0],
        full_period: false,
        sections: std::collections::BTreeMap::new(),
    };
    assert!(solver.seed_ranges([0.0, 0.0]).is_empty());
}

#[test]
fn a_ball_touches_a_placed_cylinder() {
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    );
    let shift = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let placed = SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(Box::new(cylinder), shift).unwrap(),
    );
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let (contact, _) = super::foot(&ctx, &placed, [13.0, 0.0, 1.0], None, &mut None)
        .expect("admitted")
        .expect("a contact");
    assert!((contact[0] - 12.0).abs() < 1e-12, "{contact:?}");
}
