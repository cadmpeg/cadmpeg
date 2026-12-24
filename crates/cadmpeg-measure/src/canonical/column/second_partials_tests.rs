// SPDX-License-Identifier: Apache-2.0
//! Accuracy and `WorkBudget` tests for fast binary64 NURBS second partials and basis paths.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, Sense};

use super::{
    basis_order, eval_basis_fixed, nurbs_curve_second_derivative_cached,
    nurbs_surface_second_partials_fast, CurveSpanCache,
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
fn nurbs_surface_second_partials_fast_matches_ir_within_1e12_for_no_more_work() {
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

                    assert!(
                        0 < fast_charged && fast_charged <= ir_charged,
                        "({du},{dv}) rational={rational} at ({u},{v}): {fast_charged} {ir_charged}"
                    );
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
}

#[test]
fn curve_span_power_second_derivative_matches_ir_within_1e12_for_no_more_work() {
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
                let cache = CurveSpanCache::for_nurbs(&curve);
                let mut local = None;
                for t in params {
                    let before_fast = eval.work.slice().consumed();
                    let fast = nurbs_curve_second_derivative_cached(
                        &eval,
                        &curve,
                        t,
                        Placement::identity(),
                        &cache,
                        &mut local,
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

                    assert!(
                        0 < fast_charged && fast_charged <= ir_charged,
                        "deg={deg} rational={rational} at t={t}: {fast_charged} {ir_charged}"
                    );
                    assert!(
                        vec_rel_err([fast.x, fast.y, fast.z], [exact.x, exact.y, exact.z])
                            <= 1.0e-12
                    );
                }
            }
        }
    }
}

#[test]
fn curve_span_cache_variants_match_reference_bit_for_bit() {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};

    let make_curve_with_spans = |span_count: usize| {
        let degree = 3_usize;
        let pole_count = degree + span_count;
        let mut knots = vec![0.0; degree + 1];
        for i in 1..span_count {
            knots.push(f64::from(u32::try_from(i).unwrap()));
        }
        knots.extend(std::iter::repeat_n(
            f64::from(u32::try_from(span_count).unwrap()),
            degree + 1,
        ));
        let points = (0..pole_count)
            .map(|i| {
                let x = f64::from(u32::try_from(i).unwrap());
                Point3::new(x, (x * 0.3).sin() * 2.0, (x * 0.2).cos())
            })
            .collect();
        NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).expect("curve")
    };

    let single = make_curve_with_spans(1);
    let table = make_curve_with_spans(4);
    let unindexed = make_curve_with_spans(super::CURVE_SPAN_CACHE_LIMIT + 2);

    let single_cache = CurveSpanCache::for_nurbs(&single);
    let table_cache = CurveSpanCache::for_nurbs(&table);
    let unindexed_cache = CurveSpanCache::for_nurbs(&unindexed);
    assert!(matches!(single_cache, CurveSpanCache::Single(_)));
    assert!(matches!(table_cache, CurveSpanCache::Table(_)));
    assert!(matches!(unindexed_cache, CurveSpanCache::Unindexed));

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

    for (curve, cache, params) in [
        (&single, &single_cache, [0.1, 0.5, 0.9]),
        (&table, &table_cache, [0.25, 1.5, 3.75]),
        (&unindexed, &unindexed_cache, [0.25, 12.5, 65.75]),
    ] {
        let mut local = None;
        let mut power_hits = 0_usize;
        for t in params {
            let (cp, ct) = super::nurbs_curve_point_and_tangent_cached(
                &eval,
                curve,
                t,
                Placement::identity(),
                cache,
                &mut local,
            )
            .expect("cached ok")
            .expect("cached some");
            let (cp2, ct2) = super::nurbs_curve_point_and_tangent_cached(
                &eval,
                curve,
                t,
                Placement::identity(),
                cache,
                &mut local,
            )
            .expect("cached repeat ok")
            .expect("cached repeat some");
            assert_eq!(cp.x.to_bits(), cp2.x.to_bits());
            assert_eq!(cp.y.to_bits(), cp2.y.to_bits());
            assert_eq!(cp.z.to_bits(), cp2.z.to_bits());
            assert_eq!(ct.x.to_bits(), ct2.x.to_bits());
            assert_eq!(ct.y.to_bits(), ct2.y.to_bits());
            assert_eq!(ct.z.to_bits(), ct2.z.to_bits());

            let (fp, ft) =
                super::nurbs_curve_point_and_tangent_fast(&eval, curve, t, Placement::identity())
                    .expect("fast ok")
                    .expect("fast some");

            let knots = curve.knots();
            let count = curve.pole_count();
            let span_idx = super::span(knots, 3, count, t).expect("span");
            let ref_power = super::CurveSpanPower::of(curve, span_idx).expect("ref power");
            if let Some((rp, rt)) = ref_power.sample_local(t) {
                power_hits += 1;
                assert_eq!(cp.x.to_bits(), rp.x.to_bits());
                assert_eq!(cp.y.to_bits(), rp.y.to_bits());
                assert_eq!(cp.z.to_bits(), rp.z.to_bits());
                assert_eq!(ct.x.to_bits(), rt.x.to_bits());
                assert_eq!(ct.y.to_bits(), rt.y.to_bits());
                assert_eq!(ct.z.to_bits(), rt.z.to_bits());
            } else {
                assert_eq!(cp.x.to_bits(), fp.x.to_bits());
                assert_eq!(cp.y.to_bits(), fp.y.to_bits());
                assert_eq!(cp.z.to_bits(), fp.z.to_bits());
                assert_eq!(ct.x.to_bits(), ft.x.to_bits());
                assert_eq!(ct.y.to_bits(), ft.y.to_bits());
                assert_eq!(ct.z.to_bits(), ft.z.to_bits());
            }

            let rel_err = |a: f64, b: f64| {
                if a == b {
                    0.0
                } else {
                    (a - b).abs() / b.abs().max(1.0e-300)
                }
            };
            for (got, want) in [
                (cp.x, fp.x),
                (cp.y, fp.y),
                (cp.z, fp.z),
                (ct.x, ft.x),
                (ct.y, ft.y),
                (ct.z, ft.z),
            ] {
                assert!(rel_err(got, want) <= 1.0e-12, "got={got} want={want}");
            }
        }
        assert!(power_hits > 0, "expected at least one power-basis hit");
    }
}
