// SPDX-License-Identifier: Apache-2.0
//! Parity and `WorkBudget` tests for fast binary64 NURBS second partials and basis paths.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, Sense};

use super::{
    basis_order, curve_second_work, eval_basis_fixed, nurbs_curve_second_derivative_cached,
    nurbs_surface_second_partials_fast, second_partials_work,
};
use crate::budget::{PassAllowance, WorkProfile};
use crate::canonical::placement::Placement;
use crate::context::Eval;
use crate::test_support::builders::{service_context, Builder};

fn vec_rel_err(a: [f64; 3], b: [f64; 3]) -> f64 {
    let scale = a.iter().chain(&b).fold(1.0_f64, |m, v| m.max(v.abs()));
    let diff = (0..3).fold(0.0_f64, |m, i| m.max((a[i] - b[i]).abs()));
    diff / scale
}

#[test]
fn bezier_basis_fixed_matches_cox_de_boor_within_1e12() {
    for (p, n, knots, span_idx, t) in [
        (
            2_usize,
            3_usize,
            vec![-1.5, -1.5, -1.5, 2.75, 2.75, 2.75],
            2_usize,
            0.37,
        ),
        (
            3,
            4,
            vec![-2.5, -2.5, -2.5, -2.5, 3.75, 3.75, 3.75, 3.75],
            3,
            1.13,
        ),
    ] {
        let (mut fv, mut fs, mut cv, mut cs) = ([0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4]);
        let ok_fast = if p == 2 {
            eval_basis_fixed::<3, 2>(&knots, span_idx, t, &mut fv[..n], &mut fs[..n])
        } else {
            eval_basis_fixed::<4, 3>(&knots, span_idx, t, &mut fv[..n], &mut fs[..n])
        };
        let ok_ref = if p == 2 {
            basis_order::<3, 2>(&knots, span_idx, t, &mut cv[..n], &mut cs[..n])
        } else {
            basis_order::<4, 3>(&knots, span_idx, t, &mut cv[..n], &mut cs[..n])
        };
        assert!(ok_fast && ok_ref);
        for i in 0..n {
            let s = 1.0_f64.max(cv[i].abs());
            assert!((fv[i] - cv[i]).abs() <= 1.0e-12 * s);
            let sd = 1.0_f64.max(cs[i].abs());
            assert!((fs[i] - cs[i]).abs() <= 1.0e-12 * sd);
        }
    }
}

#[test]
fn nurbs_surface_second_partials_fast_matches_ir_within_1e12_and_preserves_work_budget() {
    let ir = Builder::new().finish(BodyKind::Sheet);
    let ctx = service_context();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &index,
        work: &slice,
    };
    let mut seed: u64 = 0x51a7_c0de_1234_5678;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        f64::from(u32::try_from(seed >> 32).unwrap()) / 4_294_967_296.0
    };
    let mut saw_steps = false;
    let mut saw_replay = false;
    for rational in [false, true] {
        for (du, dv) in [
            (3_usize, 3_usize),
            (3, 2),
            (2, 3),
            (2, 2),
            (3, 1),
            (1, 3),
            (1, 1),
        ] {
            type SurfaceCase = (Vec<f64>, Vec<f64>, Vec<(f64, f64)>);
            let knot_cases: Vec<SurfaceCase> = vec![
                // Single-span clamped Bezier with non-unit interval width.
                (
                    {
                        let mut k = vec![-1.5; du + 1];
                        k.extend(std::iter::repeat_n(2.75, du + 1));
                        k
                    },
                    {
                        let mut k = vec![0.0; dv + 1];
                        k.extend(std::iter::repeat_n(3.5, dv + 1));
                        k
                    },
                    vec![(-1.5, 0.0), (0.37, 1.4), (2.75, 3.5)],
                ),
                // Multi-span non-uniform clamped knots (exercises span-search steps and knot boundaries).
                (
                    {
                        let mut k = vec![0.0; du + 1];
                        k.extend([0.15, 0.42, 0.85, 1.3, 1.9]);
                        k.extend(std::iter::repeat_n(2.5, du + 1));
                        k
                    },
                    {
                        let mut k = vec![-1.0; dv + 1];
                        k.extend([-0.4, 0.1, 0.7, 1.2]);
                        k.extend(std::iter::repeat_n(2.0, dv + 1));
                        k
                    },
                    vec![
                        (-0.0_f64, -1.0),
                        (0.15, -0.4),
                        (0.42, 0.35),
                        (1.05, 0.7),
                        (1.9, 1.55),
                        (2.5, 2.0),
                    ],
                ),
            ];
            for (uk, vk, mut params) in knot_cases {
                let (nu, nv) = (uk.len() - du - 1, vk.len() - dv - 1);
                let (u0, u1) = (uk[du], uk[nu]);
                let (v0, v1) = (vk[dv], vk[nv]);
                for _ in 0..8 {
                    params.push((
                        u0 + (0.04 + next() * 0.92) * (u1 - u0),
                        v0 + (0.04 + next() * 0.92) * (v1 - v0),
                    ));
                }
                let rows: Vec<Vec<([f64; 3], f64)>> = (0..nu)
                    .map(|i| {
                        (0..nv)
                            .map(|j| {
                                let x = f64::from(u32::try_from(i).unwrap()) * 1.3
                                    + (next() - 0.5) * 0.4;
                                let y = f64::from(u32::try_from(j).unwrap()) * 1.1
                                    + (next() - 0.5) * 0.4;
                                let z = (x * 0.5).sin() + (y * 0.4).cos() + (next() - 0.5) * 0.2;
                                let w = if rational { 0.6 + next() * 2.0 } else { 1.0 };
                                ([x, y, z], w)
                            })
                            .collect()
                    })
                    .collect();
                let mut b = Builder::new();
                let id = b.nurbs(
                    (u32::try_from(du).unwrap(), uk),
                    (u32::try_from(dv).unwrap(), vk),
                    &rows,
                );
                b.face(&id, Sense::Forward, &[], false);
                let surf_ir = b.finish(BodyKind::Sheet);
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surf)) =
                    &surf_ir.geometry.surfaces[0].geometry
                else {
                    panic!("nurbs");
                };
                let base_no_steps_no_replay = second_partials_work(du, dv, 0, 0, 0);
                for (u, v) in params {
                    let before_fast = eval.work.slice().consumed();
                    let fast = nurbs_surface_second_partials_fast(
                        &eval,
                        surf,
                        u,
                        v,
                        Placement::identity(),
                    )
                    .unwrap()
                    .expect("fast second partials");
                    let fast_charged = eval.work.slice().consumed() - before_fast;

                    let before_ir = eval.work.slice().consumed();
                    let exact = eval
                        .work
                        .evaluate(eval.ctx, |admission| {
                            cadmpeg_ir::eval::nurbs_surface_second_partials(admission, surf, u, v)
                        })
                        .unwrap();
                    let ir_charged = eval.work.slice().consumed() - before_ir;

                    assert_eq!(
                        fast_charged, ir_charged,
                        "surface work mismatch for ({du},{dv}) rational={rational} at ({u},{v})"
                    );
                    if fast_charged > base_no_steps_no_replay {
                        saw_steps = true;
                    }
                    assert!(
                        vec_rel_err(
                            [fast.first.point.x, fast.first.point.y, fast.first.point.z],
                            [exact.point.x, exact.point.y, exact.point.z]
                        ) <= 1.0e-12
                    );
                    assert!(
                        vec_rel_err(
                            [fast.first.du.x, fast.first.du.y, fast.first.du.z],
                            [exact.du.x, exact.du.y, exact.du.z]
                        ) <= 1.0e-12
                    );
                    assert!(
                        vec_rel_err(
                            [fast.first.dv.x, fast.first.dv.y, fast.first.dv.z],
                            [exact.dv.x, exact.dv.y, exact.dv.z]
                        ) <= 1.0e-12
                    );
                    for (got, want) in fast.second.iter().zip([exact.duu, exact.duv, exact.dvv]) {
                        assert!(
                            vec_rel_err([got.x, got.y, got.z], [want.x, want.y, want.z]) <= 1.0e-12
                        );
                    }
                }
            }
        }
    }
    // Symmetric cancelling bicubic patch to exercise exact replay counting on surfaces.
    {
        let uk = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let vk = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let x = f64::from(i) - 1.5;
                        let y = f64::from(j) - 1.5;
                        ([x, y, 0.0], 1.0)
                    })
                    .collect()
            })
            .collect();
        let mut b = Builder::new();
        let id = b.nurbs((3, uk), (3, vk), &rows);
        b.face(&id, Sense::Forward, &[], false);
        let surf_ir = b.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surf)) =
            &surf_ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs");
        };
        let before_fast = eval.work.slice().consumed();
        let _ = nurbs_surface_second_partials_fast(&eval, surf, 0.5, 0.5, Placement::identity())
            .unwrap()
            .expect("symmetric fast second partials");
        let fast_charged = eval.work.slice().consumed() - before_fast;

        let before_ir = eval.work.slice().consumed();
        let _ = eval
            .work
            .evaluate(eval.ctx, |admission| {
                cadmpeg_ir::eval::nurbs_surface_second_partials(admission, surf, 0.5, 0.5)
            })
            .unwrap();
        let ir_charged = eval.work.slice().consumed() - before_ir;
        assert_eq!(fast_charged, ir_charged);
        if fast_charged > second_partials_work(3, 3, 0, 0, 0) {
            saw_replay = true;
        }
    }
    assert!(
        saw_steps,
        "expected multi-span test to observe span-search step charges"
    );
    assert!(
        saw_replay,
        "expected symmetric patch to observe replay charges"
    );
}

#[test]
fn curve_span_power_second_derivative_matches_ir_within_1e12_and_preserves_work_budget() {
    let ir = Builder::new().finish(BodyKind::Sheet);
    let ctx = service_context();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &index,
        work: &slice,
    };
    let mut seed: u64 = 0xc0ff_ee12_3456_789a;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        f64::from(u32::try_from(seed >> 32).unwrap()) / 4_294_967_296.0
    };
    let mut saw_steps = false;
    let mut saw_replay = false;
    for rational in [false, true] {
        for deg in 1_usize..=3 {
            let knot_cases: Vec<(Vec<f64>, Vec<f64>)> = vec![
                // Single-span clamped Bezier with non-unit width.
                (
                    {
                        let mut k = vec![-2.0; deg + 1];
                        k.extend(std::iter::repeat_n(1.5, deg + 1));
                        k
                    },
                    vec![-2.0, -0.35, 1.5],
                ),
                // Multi-span non-uniform clamped knots (endpoints, interior knot boundaries, interior points).
                (
                    {
                        let mut k = vec![0.0; deg + 1];
                        k.extend([0.12, 0.35, 0.62, 0.85, 1.4]);
                        k.extend(std::iter::repeat_n(2.0, deg + 1));
                        k
                    },
                    vec![0.0, 0.12, 0.25, 0.62, 1.1, 1.4, 2.0],
                ),
            ];
            for (knots, mut params) in knot_cases {
                let count = knots.len() - deg - 1;
                let (t0, t1) = (knots[deg], knots[count]);
                for _ in 0..8 {
                    params.push(t0 + (0.04 + next() * 0.92) * (t1 - t0));
                }
                let points: Vec<Point3> = (0..count)
                    .map(|i| {
                        let x = f64::from(u32::try_from(i).unwrap()) * 1.4 + (next() - 0.5) * 0.5;
                        Point3::new(x, (x * 0.7).sin() * 2.0, (x * 0.5).cos() * 1.5)
                    })
                    .collect();
                let weights = rational.then(|| (0..count).map(|_| 0.7 + next() * 1.8).collect());
                let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                    u32::try_from(deg).unwrap(),
                    knots,
                    cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(points, weights).unwrap(),
                    false,
                )
                .unwrap();
                let geom = cadmpeg_ir::geometry::CurveGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(curve.clone()),
                );
                let cache = std::sync::Mutex::new(None);
                let base_no_steps_no_replay = curve_second_work(deg, 0, 0);
                for t in params {
                    let before_fast = eval.work.slice().consumed();
                    let fast = nurbs_curve_second_derivative_cached(
                        &eval,
                        &curve,
                        t,
                        Placement::identity(),
                        Some(&cache),
                    )
                    .unwrap()
                    .expect("cached curve second derivative");
                    let fast_charged = eval.work.slice().consumed() - before_fast;

                    let before_ir = eval.work.slice().consumed();
                    let exact = eval
                        .work
                        .evaluate(eval.ctx, |admission| {
                            cadmpeg_ir::eval::curve_second_derivative(admission, &geom, t)
                        })
                        .unwrap();
                    let ir_charged = eval.work.slice().consumed() - before_ir;

                    assert_eq!(
                        fast_charged, ir_charged,
                        "curve work mismatch for deg={deg} rational={rational} at t={t}"
                    );
                    if fast_charged > base_no_steps_no_replay {
                        saw_steps = true;
                    }
                    assert!(
                        vec_rel_err([fast.x, fast.y, fast.z], [exact.x, exact.y, exact.z])
                            <= 1.0e-12
                    );
                }
            }
        }
    }
    // Symmetric cancelling cubic curve to exercise exact replay counting.
    {
        let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![
                    Point3::new(-1.5, -1.0, 0.0),
                    Point3::new(-0.5, 1.0, 0.0),
                    Point3::new(0.5, 1.0, 0.0),
                    Point3::new(1.5, -1.0, 0.0),
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let geom = cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(curve.clone()),
        );
        let cache = std::sync::Mutex::new(None);
        let before_fast = eval.work.slice().consumed();
        let _ = nurbs_curve_second_derivative_cached(
            &eval,
            &curve,
            0.5,
            Placement::identity(),
            Some(&cache),
        )
        .unwrap()
        .expect("symmetric cached curve second derivative");
        let fast_charged = eval.work.slice().consumed() - before_fast;

        let before_ir = eval.work.slice().consumed();
        let _ = eval
            .work
            .evaluate(eval.ctx, |admission| {
                cadmpeg_ir::eval::curve_second_derivative(admission, &geom, 0.5)
            })
            .unwrap();
        let ir_charged = eval.work.slice().consumed() - before_ir;
        assert_eq!(fast_charged, ir_charged);
        if fast_charged > curve_second_work(3, 0, 0) {
            saw_replay = true;
        }
    }
    assert!(
        saw_steps,
        "expected multi-span curve test to observe span-search step charges"
    );
    assert!(
        saw_replay,
        "expected symmetric curve to observe replay charges"
    );
}
