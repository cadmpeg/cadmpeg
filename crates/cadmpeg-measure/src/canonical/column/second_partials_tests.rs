// SPDX-License-Identifier: Apache-2.0
//! Parity and `WorkBudget` tests for fast binary64 NURBS second partials and basis paths.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, Sense};

use super::{
    basis_order, curve_second_nominal_work, eval_basis_fixed, nurbs_curve_second_derivative_cached,
    nurbs_surface_second_partials_fast, second_partials_nominal_work,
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
            let (nu, nv) = (du + 2, dv + 2);
            let make_knots = |d: usize, n: usize| {
                let mut k = vec![0.0; d + 1];
                let interior = n - d - 1;
                for j in 1..=interior {
                    k.push(
                        f64::from(u32::try_from(j).unwrap())
                            / f64::from(u32::try_from(interior + 1).unwrap()),
                    );
                }
                k.extend(std::iter::repeat_n(1.0, d + 1));
                k
            };
            let (uk, vk) = (make_knots(du, nu), make_knots(dv, nv));
            let rows: Vec<Vec<([f64; 3], f64)>> = (0..nu)
                .map(|i| {
                    (0..nv)
                        .map(|j| {
                            let x =
                                f64::from(u32::try_from(i).unwrap()) * 1.3 + (next() - 0.5) * 0.4;
                            let y =
                                f64::from(u32::try_from(j).unwrap()) * 1.1 + (next() - 0.5) * 0.4;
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
            for _ in 0..20 {
                let (u, v) = (0.08 + next() * 0.84, 0.08 + next() * 0.84);
                let before = eval.work.slice().consumed();
                let fast =
                    nurbs_surface_second_partials_fast(&eval, surf, u, v, Placement::identity())
                        .unwrap()
                        .expect("fast second partials");
                let charged = eval.work.slice().consumed() - before;
                assert_eq!(charged, second_partials_nominal_work(du, dv));
                let exact = cadmpeg_ir::eval::nurbs_surface_second_partials(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    surf,
                    u,
                    v,
                )
                .unwrap();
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
    for rational in [false, true] {
        for deg in 1_usize..=3 {
            let count = deg + 2;
            let mut knots = vec![0.0; deg + 1];
            knots.push(0.45);
            knots.extend(std::iter::repeat_n(1.0, deg + 1));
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
            for _ in 0..20 {
                let t = 0.05 + next() * 0.9;
                let before = eval.work.slice().consumed();
                let fast = nurbs_curve_second_derivative_cached(
                    &eval,
                    &curve,
                    t,
                    Placement::identity(),
                    Some(&cache),
                )
                .unwrap()
                .expect("cached curve second derivative");
                let charged = eval.work.slice().consumed() - before;
                assert_eq!(charged, curve_second_nominal_work(deg));
                let exact = cadmpeg_ir::eval::curve_second_derivative(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &geom,
                    t,
                )
                .unwrap();
                assert!(
                    vec_rel_err([fast.x, fast.y, fast.z], [exact.x, exact.y, exact.z]) <= 1.0e-12
                );
            }
        }
    }
}
