// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared rolling-ball blend cache.

// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{solve, BlendCache, BlendInputs, Spine, SpineDomain};
use crate::xt::emitted::evaluate::nurbs_surface_point;
use cadmpeg_core::CodecError;

const FIT_TOLERANCE: f64 = 1.0e-6;
const STEP: f64 = 1.0e-4;

/// The cache when every face vertex lies on it.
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
    nurbs_surface_point(ctx, surface, u, v)
        .unwrap()
        .unwrap()
        .get()
}

/// The oriented normal of the cache by central differences.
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
            spine: &spine,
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
    // The face spans x from 0 to 10; the cache covers it with a 5% margin.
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
    // Each spine direction and support order: the arc from the first
    // support to the second turns against the spine tangent in two of the
    // four, and with it in the other two.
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
                    spine: &spine,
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
            spine: &spine,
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
            spine: &spine,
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
fn chart_spine_is_moved_onto_the_ball_centres() {
    check_closed_chart(0.0);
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
    let spine = Spine {
        curve: &curve,
        domain: SpineDomain::Periodic([16383.0, 16384.0]),
        knots: Vec::new(),
        samples: std::cell::OnceCell::new(),
    };
    let start = 16383.5_f64.next_up();
    let mut parameters = (0..16)
        .map(|step| 16383.0 + f64::from(step) / 16.0)
        .collect::<Vec<_>>();
    parameters[8] = start;
    let extent = spine.extent(&parameters).expect("a whole-period extent");
    assert!(extent.full_period);
    assert_eq!(extent.range[0].to_bits(), start.to_bits());
    assert_ne!(
        (extent.range[1] - extent.range[0]).to_bits(),
        1.0_f64.to_bits()
    );
    assert!(spine.widen(extent) == extent);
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
            spine: &spine,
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
fn supports_the_ball_cannot_touch_together_leave_no_cache() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let ceiling = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 10.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    );
    let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 5.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let boundary = [Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 10.0)];
    let cache = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &spine,
            supports: [&floor, &ceiling],
            radius: 2.0,
            boundary: &boundary,
            vertices: &[],
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap();
    assert!(cache.is_none());
}

#[test]
fn cache_that_misses_a_face_vertex_is_refused() {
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
    // A vertex 0.5 mm inside the quarter cylinder, where no point of the
    // blend lies.
    let mut vertices = boundary.to_vec();
    vertices.push(Point3::new(5.0, 2.0, 0.5));
    let cache = solve_holding(
        &ctx,
        &BlendInputs {
            spine: &spine,
            supports: [&floor, &wall],
            radius: 2.0,
            boundary: &boundary,
            vertices: &vertices,
            tolerance: FIT_TOLERANCE,
        },
    )
    .unwrap();
    assert!(cache.is_none());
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
            spine: &spine,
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
        super::vertex_miss(&ctx, &cache, &spine, vertices)
            .unwrap()
            .unwrap()
    };
    assert!(miss(&boundary) <= FIT_TOLERANCE);
    // A point 0.01 mm outside the quarter cylinder, half way round it.
    let out = 2.0 + 0.01;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let mut vertices = boundary.to_vec();
    vertices.push(Point3::new(5.0, 2.0 - out * half, 2.0 - out * half));
    assert!((miss(&vertices) - 0.01).abs() <= 10.0 * FIT_TOLERANCE);
}

#[test]
fn a_spine_knot_beside_a_stretch_end_cuts_no_patch() {
    // A fillet of radius 2 between the floor and the wall rolls along x on a
    // degree-one spine whose knot lies 1e-6 inside the widened stretch end
    // 10.5. The knot merges with that end, and every cache span is wider
    // than a millionth of the stretch.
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
            spine: &spine,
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
fn only_an_edge_with_its_own_span_contributes_samples_to_coverage() {
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ));
    let ends = [Point3::new(1.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)];
    let (mut boundary, mut covered) = (Vec::new(), Vec::new());
    crate::test_support::with_decode_context(|ctx| {
        super::sample_edge(ctx, &curve, None, Some(ends), &mut boundary, &mut covered).unwrap();
        assert!(covered.is_empty());
        let count = boundary.len();
        assert_eq!(count, super::EDGE_SAMPLES + 1);
        super::sample_edge(
            ctx,
            &curve,
            Some([1.0, 2.0]),
            None,
            &mut boundary,
            &mut covered,
        )
        .unwrap();
        assert_eq!(covered, boundary[..count]);
        assert_eq!(covered, boundary[count..]);
    });
}

#[test]
fn projection_finds_the_stationary_point_across_the_periodic_seam() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            12.0,
        )
        .unwrap(),
    ));
    let spine = Spine::new(&ctx, &curve).unwrap().unwrap();
    for angle in [0.001_f64, std::f64::consts::TAU - 0.002, 1.23] {
        let point = [15.0 * angle.cos(), 15.0 * angle.sin(), -1.0];
        let projected = spine
            .project(&ctx, point, super::Projection::CoverageSeed)
            .unwrap()
            .unwrap();
        assert!((projected - angle).abs() < 1.0e-12);
    }
}

#[test]
fn projection_uses_the_nearest_bounded_end_outside_the_spine() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            },
            false,
        )
        .unwrap(),
    ));
    let spine = Spine::new(&ctx, &curve).unwrap().unwrap();
    for (x, expected) in [(-2.0, 0.0), (3.0, 1.0), (0.333, 0.333)] {
        let projected = spine
            .project(&ctx, [x, 5.0, 0.0], super::Projection::CoverageSeed)
            .unwrap()
            .unwrap();
        assert!((projected - expected).abs() < 1.0e-12);
    }
}

#[test]
fn projection_finds_a_corner_between_spine_samples() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let corner = 0.491;
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, corner, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(-1.0, 1.0, 0.0),
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                ],
            },
            false,
        )
        .unwrap(),
    ));
    let spine = Spine::new(&ctx, &curve).unwrap().unwrap();
    let projected = spine
        .project(&ctx, [0.0, -2.0, 0.0], super::Projection::CoverageSeed)
        .unwrap()
        .unwrap();
    assert!((projected - corner).abs() < 1.0e-12);
}
