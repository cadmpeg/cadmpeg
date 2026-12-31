// SPDX-License-Identifier: Apache-2.0
//! Accuracy and `WorkBudget` tests for fast binary64 NURBS second partials and basis paths.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, Sense};

use super::{
    nurbs_curve_second_derivative_cached, nurbs_surface_second_partials_fast, CurveSpanCache,
};
use crate::budget::{PassAllowance, WorkProfile};
use crate::cached_values::Placement;
use crate::context::Eval;
use crate::test_support::builders::{service_context, Builder};

fn vec_rel_err(a: [f64; 3], b: [f64; 3]) -> f64 {
    let scale = a.iter().chain(&b).fold(1.0_f64, |m, v| m.max(v.abs()));
    let diff = (0..3).fold(0.0_f64, |m, i| m.max((a[i] - b[i]).abs()));
    diff / scale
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
                        &Placement::identity(),
                    )
                    .unwrap()
                    .expect("fast second partials");
                    let fast_charged = eval.work.slice().consumed() - before_fast;

                    let before_ir = eval.work.slice().consumed();
                    let exact = eval
                        .work
                        .evaluate(eval.ctx, |admission| {
                            cadmpeg_ir::eval::nurbs_surface_second_partials(
                                admission, surf, u, v, None,
                            )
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
                (
                    {
                        let mut k = vec![-2.0; deg + 1];
                        k.extend(std::iter::repeat_n(1.5, deg + 1));
                        k
                    },
                    vec![-2.0, -0.35, 1.5],
                ),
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
fn canceled_weight_is_refused_by_fast_surface_paths() {
    use super::{
        nurbs_surface_fast_in_domain_with_hint, nurbs_surface_partials_fast_in_domain_patched,
        PartialsContraction, PointContraction,
    };
    use crate::canonical::surface::{Chart, NurbsChart};

    let knots = |degree: u32| {
        [0.0, 1.0]
            .into_iter()
            .flat_map(|end| std::iter::repeat_n(end, usize::try_from(degree).unwrap() + 1))
            .collect::<Vec<_>>()
    };
    let left = 2.0_f64.powi(-20);
    for (curved, along_u) in [(2_u32, false), (2, true), (4, false), (4, true)] {
        let row = |z: f64| {
            (0..=curved)
                .map(|i| {
                    let weight = if i % 2 == 0 { 1.0 } else { left - 1.0 };
                    ([f64::from(i), f64::from(i * i), z], weight)
                })
                .collect::<Vec<_>>()
        };
        let mut builder = Builder::new();
        let across = [row(0.0), row(1.0)];
        let id = if along_u {
            let columns = (0..=usize::try_from(curved).unwrap())
                .map(|i| vec![across[0][i], across[1][i]])
                .collect::<Vec<_>>();
            builder.nurbs((curved, knots(curved)), (1, knots(1)), &columns)
        } else {
            builder.nurbs((1, knots(1)), (curved, knots(curved)), &across)
        };
        let ir = builder.finish(BodyKind::Sheet);
        let ctx = service_context();
        let owners = crate::owners::Owners::new(&ir);
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &ir
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == id)
            .unwrap()
            .geometry
        else {
            panic!("nurbs");
        };
        let placement = Placement::identity();
        let chart = Chart::Nurbs(NurbsChart::new(surface, placement).expect("chart"));
        let exact = cadmpeg_ir::eval::nurbs_surface_partials(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            0.5,
            0.5,
            None,
        )
        .expect("exact ir partials");
        let mut hint = None;
        assert!(
            nurbs_surface_fast_in_domain_with_hint::<PartialsContraction>(
                &eval,
                surface,
                [0.5, 0.5],
                [[0.0, 1.0], [0.0, 1.0]],
                &placement,
                &mut hint,
            )
            .unwrap()
            .is_none(),
            "fast partials accepted canceled weight"
        );
        assert!(
            nurbs_surface_fast_in_domain_with_hint::<PointContraction>(
                &eval,
                surface,
                [0.5, 0.5],
                [[0.0, 1.0], [0.0, 1.0]],
                &placement,
                &mut hint,
            )
            .unwrap()
            .is_none(),
            "fast point accepted canceled weight"
        );
        let mut patch = None;
        assert!(
            nurbs_surface_partials_fast_in_domain_patched(
                &eval,
                surface,
                [0.5, 0.5],
                [[0.0, 1.0], [0.0, 1.0]],
                &placement,
                &mut hint,
                &mut patch,
            )
            .unwrap()
            .is_none(),
            "fast patched partials accepted canceled weight"
        );
        if curved <= 3 {
            assert!(
                nurbs_surface_second_partials_fast(&eval, surface, 0.5, 0.5, &placement)
                    .unwrap()
                    .is_none(),
                "fast second partials accepted canceled weight"
            );
        }
        let got = chart.partials(&eval, 0.5, 0.5).expect("exact chart");
        assert_eq!(got.point.x.to_bits(), exact.point.get().x.to_bits());
        assert_eq!(got.point.y.to_bits(), exact.point.get().y.to_bits());
    }
}

#[test]
fn affine_span_refuses_canceled_weight_below_weight_floor() {
    use super::Column;
    use crate::canonical::surface::{Chart, NurbsChart};

    let knots = |degree: u32| {
        [0.0, 1.0]
            .into_iter()
            .flat_map(|end| std::iter::repeat_n(end, usize::try_from(degree).unwrap() + 1))
            .collect::<Vec<_>>()
    };
    let left = 2.0_f64.powi(-20);
    let row = |z: f64| {
        (0..=2_u32)
            .map(|i| {
                let weight = if i % 2 == 0 { 1.0 } else { left - 1.0 };
                ([f64::from(i), f64::from(i * i), z], weight)
            })
            .collect::<Vec<_>>()
    };
    let across = [row(0.0), row(1.0)];
    let columns = (0..=2_usize)
        .map(|i| vec![across[0][i], across[1][i]])
        .collect::<Vec<_>>();
    let mut builder = Builder::new();
    let id = builder.nurbs((2, knots(2)), (1, knots(1)), &columns);
    let ir = builder.finish(BodyKind::Sheet);
    let ctx = service_context();
    let owners = crate::owners::Owners::new(&ir);
    let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == id)
        .unwrap()
        .geometry
    else {
        panic!("nurbs");
    };
    let chart = Chart::Nurbs(NurbsChart::new(surface, Placement::identity()).expect("chart"));
    let column = Column::new(&eval, &chart, 0.5).expect("column");
    let affine = column.affine(&eval).expect("affine eval").expect("affine");
    assert!(
        affine.area(0.0, 1.0).is_none(),
        "AffineSpan::of accepted a canceled weight below isoline.weight_floor"
    );
}
