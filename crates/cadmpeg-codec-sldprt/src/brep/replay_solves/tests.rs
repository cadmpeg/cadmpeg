// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, ResourceLimits};
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::math::Vector3;

use super::*;
use crate::brep::blend_fit::BlendGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;

/// Agreement of an inverted curve parameter with its specified value.
const PARAMETER_TOLERANCE: f64 = 1.0e-10;

fn plane() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

fn line() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 1.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    ))
}

#[test]
fn a_signed_zero_in_a_spine_knot_changes_the_fit_key() {
    let spine = |start: f64| {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![start, 0.0, 1.0, 1.0],
                NurbsPoles3::Polynomial {
                    points: vec![Point3::new(0.0, 1.0, 1.0), Point3::new(1.0, 1.0, 1.0)],
                },
                false,
            )
            .unwrap(),
        ))
    };
    let floor = plane();
    let key = |curve: &CurveGeometry| {
        InputKey::new(&BlendInputs {
            spine: curve,
            supports: [&floor, &floor],
            radius: 1.0,
            boundary: &[],
            vertices: &[],
            tolerance: 0.01,
        })
        .unwrap()
    };
    assert!(key(&spine(0.0)) == key(&spine(0.0)));
    assert!(key(&spine(0.0)) != key(&spine(-0.0)));
}

#[test]
fn procedural_carriers_do_not_share_solved_carrier_keys() {
    let CurveGeometry::Solved(curve) = line() else {
        unreachable!()
    };
    let procedural = CurveGeometry::Procedural {
        construction: cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:curve#construction")
            .unwrap(),
        cache: Some(curve),
    };
    assert!(InputKey::default().curve(&procedural).is_none());
    let procedural = SurfaceGeometry::Procedural {
        construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:surface#construction")
            .unwrap(),
        cache: Some(plane()),
    };
    assert!(InputKey::default().surface_geometry(&procedural).is_none());
}

#[test]
fn chart_key_records_shared_support_state_independently_of_allocation() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let surface = SurfaceGeometry::Solved(plane());
    let spine = line();
    let blend = || {
        BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&surface)], vec![Side::Surface(&surface)]],
            1.0,
        )
        .unwrap()
    };
    let key = |supports| {
        let mut key = InputKey::default();
        key.chart_supports(supports).unwrap();
        key
    };
    let first = blend();
    let second = blend();
    let shared = key([Support::Pipe(&first), Support::Track(&first, 0)]);
    assert!(shared == key([Support::Pipe(&second), Support::Track(&second, 0)]));
    assert!(shared != key([Support::Pipe(&first), Support::Track(&second, 0)]));
    assert!(shared != key([Support::Pipe(&first), Support::Track(&first, 1)]));
}

#[test]
fn a_reused_fit_replays_admission_and_reruns_at_the_original_refusal() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 2,
            ..ResourceLimits::default()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let replay = ReplaySolves::default();
    let memo = RefCell::new(Memo::default());
    let calls = Cell::new(0);
    let solve = || {
        replay.solve(
            &ctx,
            &memo,
            Some(InputKey::default()),
            || {
                calls.set(calls.get() + 1);
                ctx.charge_entities(1, "geometric operation")?;
                Ok(7)
            },
            |_| Some(0),
        )
    };
    assert_eq!(solve().unwrap(), 7);
    assert_eq!(solve().unwrap(), 7);
    assert_eq!(calls.get(), 1);
    let CodecError::ResourceLimit(limit) = solve().unwrap_err() else {
        panic!("expected the original resource refusal");
    };
    assert_eq!(limit.operation, "geometric operation");
    assert_eq!(calls.get(), 2);
}

#[test]
fn repeated_surface_points_solve_once_and_keep_tolerance_in_the_key() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let replay = ReplaySolves::default();
    let surface = plane();
    let calls = Cell::new(0);
    for _ in 0..10_000 {
        assert_eq!(
            replay
                .surface_residual(&ctx, &surface, Point3::new(0.0, 0.0, 2.0), 0.01, || {
                    calls.set(calls.get() + 1);
                    Ok(Some(2.0))
                },)
                .unwrap(),
            Some(2.0)
        );
    }
    assert_eq!(calls.get(), 1);
    assert_eq!(
        replay
            .surface_residual(&ctx, &surface, Point3::new(0.0, 0.0, 2.0), 0.02, || {
                calls.set(calls.get() + 1);
                Ok(None)
            },)
            .unwrap(),
        None
    );
    assert_eq!(calls.get(), 2);
}

#[test]
fn repeated_curve_inversions_share_a_result_across_equal_carriers() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let replay = ReplaySolves::default();
    let curve = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
        },
        false,
    )
    .unwrap();
    let target = Point3::new(1.0, 0.0, 0.0);
    let expected = super::super::graph::nurbs_parameter_at_point(&ctx, &curve, target).unwrap();
    let super::super::graph::InverseResolution::Unique(parameter) = expected else {
        panic!("the line has one parameter at its midpoint");
    };
    assert!((parameter - 0.5).abs() < PARAMETER_TOLERANCE);
    for _ in 0..100 {
        assert_eq!(
            ReplaySolves::curve_parameter(Some(&replay), &ctx, &curve.clone(), target).unwrap(),
            expected
        );
    }
    assert_eq!(replay.curve_parameters.borrow().0.len(), 1);
}

#[test]
fn a_reused_cover_check_answers_for_its_own_allowance() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let axis =
        || cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 10.0, 10.0], false);
    let corner = |x, y| Point3::new(x, y, 0.0);
    let surface = NurbsSurface::new(
        axis(),
        axis(),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![corner(0.0, 0.0), corner(0.0, 10.0)],
                vec![corner(10.0, 0.0), corner(10.0, 10.0)],
            ],
        },
        false,
    )
    .unwrap();
    let cache = BlendCache {
        surface,
        fit_tolerance: 0.0,
    };
    let spine = line();
    let points = [Point3::new(2.0, 5.0, 0.5), Point3::new(8.0, 5.0, 0.5)];
    let replay = ReplaySolves::default();
    let covers = |allowed| {
        ReplaySolves::covers(Some(&replay), &ctx, &cache, &spine, &points, allowed).unwrap()
    };
    assert_eq!(covers(1.0), Some(true));
    assert_eq!(covers(0.1), Some(false));
    assert_eq!(covers(1.0), Some(true));
    assert_eq!(covers(0.1), Some(false));
}

#[test]
fn a_reused_surface_curve_fit_answers_for_its_own_range() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let surface = SurfaceGeometry::Solved(plane());
    let support = sp_curve::Support::Surface(&surface);
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)],
            None,
            false,
        )
        .unwrap(),
    };
    let breaks = [0.0, 0.0, 1.0, 1.0];
    let replay = ReplaySolves::default();
    let fit = |solves, range| {
        ReplaySolves::fit_surface_curve(solves, &ctx, support, &pcurve, range, &breaks)
            .unwrap()
            .unwrap()
    };
    let whole = fit(Some(&replay), [0.0, 1.0]);
    let half = fit(Some(&replay), [0.0, 0.5]);
    assert_ne!(whole, half);
    assert_eq!(fit(Some(&replay), [0.0, 1.0]), whole);
    assert_eq!(fit(Some(&replay), [0.0, 0.5]), half);
    assert_eq!(fit(None, [0.0, 0.5]), half);
}
