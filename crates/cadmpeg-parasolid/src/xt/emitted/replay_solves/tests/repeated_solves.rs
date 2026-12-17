// SPDX-License-Identifier: Apache-2.0
//! Repeated surface-point and curve-inversion solves.

use super::*;

/// Agreement of an inverted curve parameter with its specified value.
const PARAMETER_TOLERANCE: f64 = 1.0e-10;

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
    let expected =
        crate::xt::emitted::project::nurbs_parameter_at_point(&ctx, &curve, target).unwrap();
    let crate::xt::emitted::project::InverseResolution::Unique(parameter) = expected else {
        panic!("the line has one parameter at its midpoint");
    };
    assert!((parameter - 0.5).abs() < PARAMETER_TOLERANCE);
    for _ in 0..100 {
        assert_eq!(
            ReplaySolves::curve_parameter(Some(&replay), &ctx, &curve.clone(), target).unwrap(),
            expected
        );
    }
    assert_eq!(read_lock(&replay.shared.curve_parameters).entries.len(), 1);
}
