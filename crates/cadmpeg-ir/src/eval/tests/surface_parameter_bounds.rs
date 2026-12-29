// SPDX-License-Identifier: Apache-2.0
use super::bilinear_surface;
use crate::eval::nurbs_surface_parameter_segment_chord_bound;
use crate::eval::rational_patch_parameter_segment;
use crate::eval::RationalBezierSurfacePatch;
use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use crate::math::{Point2, Point3};
use crate::scalar::FinitePoint2;
use crate::scalar::IncreasingParameterInterval;
use cadmpeg_core::decode::WorkBudget;

#[test]
fn rational_patch_rejects_out_of_domain_endpoint_instead_of_moving_it() {
    let patch = RationalBezierSurfacePatch {
        u_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        v_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        u_degree: 1,
        v_degree: 1,
        controls: [[0.0, 0.0, 0.0, 1.0]; 4].to_vec(),
    };
    let start = FinitePoint2::new(Point2::new(-0.5, 0.0)).unwrap();
    let end = FinitePoint2::new(Point2::new(0.5, 1.0)).unwrap();
    assert!(rational_patch_parameter_segment(&patch, start, end).is_none());
}

#[test]
fn nurbs_surface_parameter_segment_bound_contains_curved_diagonal() {
    let mut surface = bilinear_surface();
    surface
        .try_map_control_points(|index, point| {
            let mut mapped = point.get();
            if index == 3 {
                mapped.z = 1.0;
            }
            crate::scalar::FinitePoint3::new(mapped).ok_or(())
        })
        .unwrap();
    let parameters = [Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)];
    let chord = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0)];
    let bound = nurbs_surface_parameter_segment_chord_bound(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        parameters,
        chord,
        None,
    )
    .expect("bound the NURBS surface segment's chord deviation")
    .expect("rational Bézier residual bound");

    assert!(bound >= 1.0 / 3.0);
    assert!(bound < 1.0 / 3.0 + 1.0e-12);
    let reverse_bound = nurbs_surface_parameter_segment_chord_bound(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        [parameters[1], parameters[0]],
        [chord[1], chord[0]],
        None,
    )
    .expect("bound the NURBS surface segment's chord deviation")
    .expect("reversed rational Bézier residual bound");
    assert!((reverse_bound - bound).abs() < 1.0e-12);
    for index in 0..=100 {
        let parameter = f64::from(index) / 100.0;
        let point = crate::eval::decode::nurbs_surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &surface,
            parameter,
            parameter,
        )
        .expect("surface point");
        let target = Point3::new(parameter, parameter, parameter);
        let distance = (point.x - target.x)
            .hypot(point.y - target.y)
            .hypot(point.z - target.z);
        assert!(distance <= bound);
    }
}

#[test]
fn surface_segment_bound_refuses_zero_depth_and_keeps_slice_exhaustion_local() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    let surface = bilinear_surface();
    let parameters = [Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)];
    let chord = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)];
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let error =
        nurbs_surface_parameter_segment_chord_bound(&ctx, &surface, parameters, chord, None)
            .unwrap_err();
    assert!(
        matches!(&error, CodecError::ResourceLimit(limit) if limit.dimension == ResourceDimension::RecursionDepth)
    );
    assert_eq!(
        ctx.finish_session().unwrap_err().to_string(),
        error.to_string()
    );

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let budget = WorkBudget::new(0);
    let bound = crate::eval::nurbs_surface_parameter_segment_chord_bound(
        &ctx,
        &surface,
        parameters,
        chord,
        Some(&budget),
    )
    .expect("an exhausted caller budget is not a session refusal");
    assert!(bound.is_none());
    assert!(budget.exhausted());
    ctx.finish_session().unwrap();
}

#[test]
fn surface_patches_extract_split_and_bound_the_bilinear_net() {
    let surface = bilinear_surface();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let budget = WorkBudget::new(1_000_000);
    let patches =
        crate::eval::rational_surface_patches_with_budget(&surface, &budget).expect("active patch");
    assert_eq!(patches.len(), 1);
    let patch = &patches[0];
    assert_eq!(patch.u_domain.endpoints(), [0.0, 1.0]);
    assert_eq!(patch.v_domain.endpoints(), [0.0, 1.0]);
    assert_eq!(
        patch.controls,
        [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
        ]
    );
    for split_u in [false, true] {
        let children = crate::eval::split_rational_surface_patch(patch, split_u, &budget)
            .expect("divisible patch");
        for (side, child) in children.iter().enumerate() {
            let range = if side == 0 { [0.0, 0.5] } else { [0.5, 1.0] };
            assert_eq!(
                child.u_domain.endpoints(),
                if split_u { range } else { [0.0, 1.0] }
            );
            assert_eq!(
                child.v_domain.endpoints(),
                if split_u { [0.0, 1.0] } else { range }
            );
            let u = child.u_domain.endpoints();
            let v = child.v_domain.endpoints();
            for (index, control) in child.controls.iter().enumerate() {
                assert_eq!(*control, [u[index / 2], v[index % 2], 0.0, 1.0]);
            }
        }
    }
    let (lower, diameter) = crate::eval::rational_patch_distance_bounds_with_budget(patch, &budget)
        .expect("finite hull");
    assert_eq!(lower, 0.0);
    assert!((diameter - 2.0_f64.sqrt()).abs() <= 4.0 * f64::EPSILON);
    let exhausted = WorkBudget::new(0);
    assert!(crate::eval::rational_surface_patches_with_budget(&surface, &exhausted).is_none());
    ctx.finish_session()
        .expect("local exhaustion is not a session refusal");
}

fn surface_of_many_spans(rational: bool) -> NurbsSurface {
    let pole = |u: u8, v: u8| {
        let (u, v) = (f64::from(u), f64::from(v));
        Point3::new(3.0 * u, 2.0 * v + 0.3 * u, (1.7 * u + 0.9 * v).sin())
    };
    let weight = |u: u8, v: u8| 1.0 + f64::from((2 * u + 3 * v) % 5);
    let grid = |rows: u8, columns: u8| (0..rows).map(move |u| (0..columns).map(move |v| (u, v)));
    let poles = grid(8, 6)
        .map(|row| row.map(|(u, v)| pole(u, v)).collect())
        .collect();
    let weights = rational.then(|| {
        grid(8, 6)
            .map(|row| row.map(|(u, v)| weight(u, v)).collect())
            .collect()
    });
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.5, 4.0, 5.0, 5.0, 5.0, 5.0],
            false,
        ),
        NurbsSurfaceAxis::new(
            2,
            vec![-2.0, -1.0, 0.0, 1.0, 3.0, 3.5, 5.0, 6.0, 8.0],
            false,
        ),
        NurbsSurfaceLanes::new(poles, weights),
        false,
    )
    .expect("surface of many spans")
}

#[test]
fn patches_near_a_point_are_those_of_the_complete_split() {
    let point = Point3::new(8.0, 5.0, 0.5);
    let positions = |patch: &RationalBezierSurfacePatch| -> Vec<Point3> {
        patch
            .controls
            .iter()
            .map(|&[x, y, z, weight]| Point3::new(x / weight, y / weight, z / weight))
            .collect()
    };
    for rational in [false, true] {
        let surface = surface_of_many_spans(rational);
        let budget = WorkBudget::new(1_000_000);
        let complete = crate::eval::rational_surface_residual_patches(&surface, point, &budget)
            .expect("complete split");
        assert_eq!(complete.len(), 16);
        let near = |reach| {
            crate::eval::rational_surface_residual_patches_near(&surface, point, reach, &budget)
                .expect("patches near the point")
        };
        let every = near(100.0);
        assert_eq!(every.len(), complete.len());
        for (patch, expected) in every.iter().zip(&complete) {
            assert_eq!(patch.u_domain, expected.u_domain);
            assert_eq!(patch.v_domain, expected.v_domain);
            for (at, expected) in positions(patch).into_iter().zip(positions(expected)) {
                assert!(at.distance(expected) < 1.0e-12, "{at:?} {expected:?}");
            }
        }
        let close = near(0.5);
        assert!(!close.is_empty() && close.len() < complete.len());
        for patch in &complete {
            let (distance, _) =
                crate::eval::rational_patch_distance_bounds_with_budget(patch, &budget)
                    .expect("hull");
            let kept = close
                .iter()
                .any(|near| near.u_domain == patch.u_domain && near.v_domain == patch.v_domain);
            assert!(kept || distance > 0.5, "{patch:?}");
        }
    }
}

#[test]
fn surface_start_search_lands_on_the_projected_parameter_for_both_contracts() {
    let surface = bilinear_surface();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for tolerance in [None, Some(0.0)] {
        let budget = WorkBudget::new(1_000_000);
        let point = Point3::new(0.3, 0.7, if tolerance.is_some() { 0.0 } else { 0.2 });
        let starts = crate::eval::complete_nurbs_surface_starts(
            &ctx, &surface, point, None, tolerance, &budget,
        )
        .expect("no session refusal")
        .expect("surface starts");
        assert!(!starts.is_empty());
        for start in &starts {
            assert!((start.u - 0.3).abs() <= 64.0 * f64::EPSILON);
            assert!((start.v - 0.7).abs() <= 64.0 * f64::EPSILON);
        }
    }
    ctx.finish_session().unwrap();
}

#[test]
fn split_rational_surface_patch_bit_identical() {
    use crate::math::portable::Portable;
    use cadmpeg_core::convert::f64_from_index;

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let budget = WorkBudget::new(1 << 24);
    for degree in (1..=5).chain([17]) {
        let count = degree + 1;
        let v_degree = 2_usize;
        let v_count = v_degree + 1;
        let patch_controls: Vec<[f64; 4]> = (0..count)
            .flat_map(|u| {
                (0..v_count).map(move |v| {
                    let fu = f64_from_index(u).unwrap() / f64_from_index(degree).unwrap();
                    let fv = f64_from_index(v).unwrap() / f64_from_index(v_degree).unwrap();
                    let w = 1.0 + 0.2 * f64_from_index((u + v) % 4).unwrap();
                    [w * fu, w * fv, w * (fu * fv + 0.1), w]
                })
            })
            .collect();
        let patch = crate::eval::RationalBezierSurfacePatch {
            u_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
            v_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
            u_degree: degree,
            v_degree,
            controls: patch_controls,
        };
        for split_u in [false, true] {
            let children =
                crate::eval::split_rational_surface_patch(&patch, split_u, &budget).unwrap();
            assert_eq!(children[0].controls.len(), count * v_count);
            assert_eq!(children[1].controls.len(), count * v_count);
            assert!(
                crate::eval::rational_patch_distance_bounds_with_budget(&children[0], &budget)
                    .is_some()
            );
        }
    }

    let coords = [
        0.0_f64,
        -0.0,
        f64::MIN_POSITIVE / 8.0,
        1.0e-200,
        -3.5,
        4.25,
        1.0e200,
        f64::MAX * 0.25,
    ];
    for &x in &coords {
        for &y in &coords {
            for &z in &coords {
                let seeded = 0.0_f64
                    .portable_hypot(x)
                    .portable_hypot(y)
                    .portable_hypot(z);
                let direct = x.abs().portable_hypot(y).portable_hypot(z);
                assert_eq!(seeded.to_bits(), direct.to_bits());
            }
        }
    }
    ctx.finish_session().unwrap();
}

#[test]
fn separating_plane_bound_cuts_grazing_rational_patch_search() {
    let radius = 2.0_f64;
    let gap = 2.0e-5_f64;
    let tolerance = radius + 1.0e-5_f64;
    let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
    // Symmetric cubic curve with exact minimum 0.0 at t = 0.5:
    // (c0 + 3 * c1) / 4 = (0.25 + 3 * (-1/12)) / 4 = 0.0.
    let g = [0.25_f64, -1.0 / 12.0, -1.0 / 12.0, 0.25];
    let poles: Vec<Vec<Point3>> = (0_u8..4)
        .map(|u| {
            let su = -0.5 + f64::from(u) / 3.0;
            (0_u8..4)
                .map(|v| {
                    let sv = -0.5 + f64::from(v) / 3.0;
                    // Tilted bowl whose exact minimum at (0.5, 0.5) sits
                    // `radius + gap` from origin (0.00001mm past tolerance).
                    let n_dist = radius + gap + g[usize::from(u)] + g[usize::from(v)];
                    let x = n_dist * inv_s2 - su * inv_s2;
                    let y = n_dist * inv_s2 + su * inv_s2;
                    Point3::new(x, y, sv)
                })
                .collect()
        })
        .collect();
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(poles, None),
        false,
    )
    .expect("valid tilted grazing patch");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let initial = 2_000_000_usize;
    let budget = WorkBudget::new(initial);
    let found = crate::eval::nurbs_surface_parameter_within_tolerance(
        &ctx,
        &surface,
        Point3::new(0.0, 0.0, 0.0),
        None,
        tolerance,
        Some(&budget),
    )
    .expect("no session refusal");
    assert!(found.is_none(), "patch stays strictly outside tolerance");
    let consumed = initial - budget.remaining();
    assert!(
        consumed < 100_000,
        "expected separating plane bound to prune grazing patch cheaply, consumed {consumed}"
    );
    ctx.finish_session().unwrap();
}

#[test]
fn separating_plane_bound_handles_large_coords_straddle_tight_hit_and_bad_weight() {
    let budget = WorkBudget::new(1_000_000);
    // 1. Large coordinates with tilted plane strictly away from origin.
    let offset = 1.0e6_f64;
    let large_patch = crate::eval::RationalBezierSurfacePatch {
        u_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        v_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        u_degree: 1,
        v_degree: 1,
        controls: vec![
            [offset, offset, -50.0, 1.0],
            [offset, offset, 50.0, 1.0],
            [offset + 100.0, offset - 100.0, -50.0, 1.0],
            [offset + 100.0, offset - 100.0, 50.0, 1.0],
        ],
    };
    let (lower, _) = crate::eval::rational_patch_distance_bounds_with_budget(&large_patch, &budget)
        .expect("finite large patch");
    let true_dist = (offset * offset + offset * offset).sqrt();
    assert!(
        lower <= true_dist,
        "lower bound {lower} exceeded true distance {true_dist}"
    );
    assert!(lower > true_dist - 1.0);

    // 2. Patch straddling origin must keep lower bound == 0.0.
    let straddle = crate::eval::RationalBezierSurfacePatch {
        u_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        v_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        u_degree: 1,
        v_degree: 1,
        controls: vec![
            [-1.0, -1.0, 0.0, 1.0],
            [-1.0, 1.0, 0.0, 1.0],
            [1.0, -1.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
        ],
    };
    let (straddle_lb, _) =
        crate::eval::rational_patch_distance_bounds_with_budget(&straddle, &budget)
            .expect("finite straddle patch");
    assert_eq!(straddle_lb, 0.0);

    // 3. Non-positive weight falls back to None without panicking.
    let bad_weight = crate::eval::RationalBezierSurfacePatch {
        u_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        v_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        u_degree: 1,
        v_degree: 1,
        controls: vec![
            [1.0, 1.0, 0.0, 0.0],
            [1.0, 2.0, 0.0, 1.0],
            [2.0, 1.0, 0.0, 1.0],
            [2.0, 2.0, 0.0, 1.0],
        ],
    };
    assert!(
        crate::eval::rational_patch_distance_bounds_with_budget(&bad_weight, &budget).is_none()
    );

    // 4. Tight tolerance where a tilted bowl's true surface minimum dips 1e-9 below tolerance.
    let radius = 2.0_f64;
    let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
    let g = [0.25_f64, -1.0 / 12.0, -1.0 / 12.0, 0.25];
    let poles: Vec<Vec<Point3>> = (0_u8..4)
        .map(|u| {
            let su = -0.5 + f64::from(u) / 3.0;
            (0_u8..4)
                .map(|v| {
                    let sv = -0.5 + f64::from(v) / 3.0;
                    let n_dist = (radius - 1.0e-9) + g[usize::from(u)] + g[usize::from(v)];
                    Point3::new(
                        n_dist * inv_s2 - su * inv_s2,
                        n_dist * inv_s2 + su * inv_s2,
                        sv,
                    )
                })
                .collect()
        })
        .collect();
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(poles, None),
        false,
    )
    .expect("valid dipping tilted patch");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let hit = crate::eval::complete_nurbs_surface_starts(
        &ctx,
        &surface,
        Point3::new(0.0, 0.0, 0.0),
        None,
        Some(radius),
        &budget,
    )
    .expect("no session refusal");
    assert!(
        hit.is_some(),
        "dipping patch within 1e-9 of tolerance must be found"
    );
    ctx.finish_session().unwrap();
}

#[test]
fn separating_plane_bound_is_sound_for_subnormal_and_near_max_controls() {
    use crate::math::portable::Portable;

    let budget = WorkBudget::new(1_000_000);
    // Exact subnormal counterexample where dividing by a subnormal m_norm
    // would yield ||n|| > 1 and overshoot the true distance.
    let min_sub = f64::from_bits(1);
    for scale in [1.0_f64, 2.0_f64.powi(41)] {
        let y = 2.0 * min_sub * scale;
        let z = 4.0 * min_sub * scale;
        let patch = crate::eval::RationalBezierSurfacePatch {
            u_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
            v_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
            u_degree: 0,
            v_degree: 0,
            controls: vec![[0.0, y, z, 1.0]],
        };
        let (lower, _) = crate::eval::rational_patch_distance_bounds_with_budget(&patch, &budget)
            .expect("finite subnormal patch");
        let exact = y.portable_hypot(z);
        assert!(
            lower <= exact,
            "scale={scale}: lower {lower:e} exceeded exact {exact:e}"
        );
    }
    // Check surface_clearance on the exact subnormal patch with radius 4.6 * MIN_SUB.
    let sub_surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![
                    Point3::new(0.0, 2.0 * min_sub, 4.0 * min_sub),
                    Point3::new(0.0, 2.0 * min_sub, 4.0 * min_sub),
                ],
                vec![
                    Point3::new(0.0, 2.0 * min_sub, 4.0 * min_sub),
                    Point3::new(0.0, 2.0 * min_sub, 4.0 * min_sub),
                ],
            ],
            None,
        ),
        false,
    )
    .expect("subnormal surface");
    assert_eq!(
        crate::eval::surface_clearance::nurbs_surface_clears_point_with_budget(
            &sub_surface,
            Point3::new(0.0, 0.0, 0.0),
            4.6 * min_sub,
            &budget,
        ),
        Some(false)
    );
    // Near-f64::MAX patch must stay finite and sound without overflowing.
    let big = f64::MAX * 0.25;
    let max_patch = crate::eval::RationalBezierSurfacePatch {
        u_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        v_domain: IncreasingParameterInterval::new([0.0, 1.0]).unwrap(),
        u_degree: 0,
        v_degree: 0,
        controls: vec![[big, big, 0.0, 1.0]],
    };
    let (max_lb, _) = crate::eval::rational_patch_distance_bounds_with_budget(&max_patch, &budget)
        .expect("finite near-max patch");
    let exact_big = big.portable_hypot(big);
    assert!(max_lb.is_finite() && max_lb <= exact_big);
}
