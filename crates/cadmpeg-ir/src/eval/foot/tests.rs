// SPDX-License-Identifier: Apache-2.0

use std::convert::Infallible;
use std::f64::consts::FRAC_PI_2;

use super::*;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::Point2;
use cadmpeg_core::decode::test_support::service_decode_context;

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

fn search<const N: usize>(axes: [FootAxis; N]) -> FootSearch<N> {
    FootSearch {
        axes,
        steps: 32,
        trials: 13,
        reach: 0.0,
    }
}

fn jet(at: [f64; 3], along: [f64; 3]) -> FootJet<1> {
    let [x, y, z] = at;
    let [dx, dy, dz] = along;
    FootJet {
        partials: Some([FiniteVector3::new(Vector3::new(dx, dy, dz)).unwrap()]),
        ..FootJet::new(FinitePoint3::new(Point3::new(x, y, z)).unwrap())
    }
}

fn on_parabola(t: f64) -> FootJet<1> {
    jet([t, t * t, 0.0], [1.0, 2.0 * t, 0.0])
}

fn foot_on(
    curve: impl Fn(f64) -> FootJet<1>,
    search: &FootSearch<1>,
    target: Point3,
    seed: f64,
) -> Foot<1> {
    curve_foot(search, target, real(seed), |t| {
        Ok::<_, Infallible>(Some(curve(t.get())))
    })
    .unwrap()
    .unwrap()
}

#[test]
fn a_curve_foot_is_perpendicular_to_the_tangent() {
    let target = Point3::new(2.0, 1.0, 0.5);
    let foot = foot_on(on_parabola, &search([FootAxis::Free]), target, 0.0);
    assert!(foot.settled);
    let t = foot.parameters[0].get();
    let gap = foot.point.get().vector_from(target);
    let along = gap.dot(Vector3::new(1.0, 2.0 * t, 0.0));
    assert!(along.abs() < 1.0e-12, "{t} {along}");
    assert_eq!(foot.distance, foot.point.get().distance(target));
}

#[test]
fn a_bounded_search_stops_at_the_end_of_its_interval() {
    let domain = ParameterInterval::new([0.0, 0.5]).unwrap();
    let foot = foot_on(
        on_parabola,
        &search([FootAxis::Within(domain)]),
        Point3::new(2.0, 4.0, 0.0),
        0.0,
    );
    assert!(foot.settled);
    assert_eq!(foot.parameters, [real(0.5)]);
}

#[test]
fn a_search_around_a_period_crosses_its_seam() {
    use crate::math::portable::Portable;
    let turn = ParameterInterval::new([0.0, std::f64::consts::TAU]).unwrap();
    let angle = std::f64::consts::TAU - 0.1;
    let foot = foot_on(
        |t| {
            let (sine, cosine) = (t.portable_sin(), t.portable_cos());
            jet([cosine, sine, 0.0], [-sine, cosine, 0.0])
        },
        &search([FootAxis::Around(turn)]),
        Point3::new(angle.portable_cos(), angle.portable_sin(), 0.0),
        0.2,
    );
    assert!((foot.parameters[0].get() - angle).abs() < 1.0e-9);
}

#[test]
fn a_search_that_runs_out_of_steps_is_not_settled() {
    let short = FootSearch {
        steps: 1,
        ..search([FootAxis::Free])
    };
    let target = Point3::new(2.0, 1.0, 0.0);
    let foot = foot_on(on_parabola, &short, target, 0.0);
    assert!(!foot.settled);
    assert!(foot.distance < Point3::new(0.0, 0.0, 0.0).distance(target));
}

/// The unit sphere by longitude and latitude. Its poles have no first partial.
fn sphere_foot(target: Point3, seed: [f64; 2]) -> Foot<2> {
    surface_foot(
        &search([FootAxis::Free, FootAxis::Free]),
        target,
        seed.map(|value| FiniteReal::new(value).unwrap()),
        |[u, v], _| {
            let ((su, cu), (sv, cv)) = (u.get().sin_cos(), v.get().sin_cos());
            let cv = if v.get() == FRAC_PI_2 { 0.0 } else { cv };
            let finite = |x, y, z| FiniteVector3::new(Vector3::new(x, y, z)).unwrap();
            Ok::<_, Infallible>(Some(FootJet {
                partials: Some([
                    finite(-cv * su, cv * cu, 0.0),
                    finite(-sv * cu, -sv * su, cv),
                ]),
                ..FootJet::new(FinitePoint3::new(Point3::new(cv * cu, cv * su, sv)).unwrap())
            }))
        },
    )
    .unwrap()
    .unwrap()
}

#[test]
fn a_search_leaves_a_pole_along_the_partial_that_it_has() {
    let target = Point3::new(0.72, 0.96, 0.3);
    let foot = sphere_foot(target, [0.0, FRAC_PI_2]);
    let nearest = target
        .vector_from(Point3::new(0.0, 0.0, 0.0))
        .unit()
        .unwrap();
    assert!(foot.settled);
    assert!(
        foot.point
            .get()
            .vector_from(Point3::new(0.0, 0.0, 0.0))
            .cross(nearest)
            .norm()
            < 1.0e-9
    );
    assert!((foot.distance - (target.x.hypot(target.y).hypot(target.z) - 1.0)).abs() < 1.0e-12);
}

#[test]
fn a_search_from_far_outside_a_sphere_does_not_run_to_and_fro() {
    let target = Point3::new(1.2, 1.6, 0.5);
    let foot = sphere_foot(target, [0.0, 0.0]);
    let reach = target.x.hypot(target.y).hypot(target.z);
    assert!(foot.settled);
    assert!((foot.distance - (reach - 1.0)).abs() < 1.0e-12, "{foot:?}");
}

#[test]
fn a_pole_without_a_nearer_place_along_its_partial_is_not_settled() {
    let foot = sphere_foot(Point3::new(0.0, 2.0, 0.0), [0.0, FRAC_PI_2]);
    assert!(!foot.settled);
    assert_eq!(foot.parameters.map(FiniteReal::get), [0.0, FRAC_PI_2]);
}

#[test]
fn a_step_to_an_equal_distance_does_not_end_the_search() {
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(4.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };
    let on_plane = |uv: FinitePoint2| Point3::new(uv.u, uv.v, 0.0);
    let unit = |x, y| FiniteVector3::new(Vector3::new(x, y, 0.0)).unwrap();
    let foot = pcurve_foot(
        &service_decode_context(),
        &pcurve,
        Point3::new(2.0, 0.0, 0.0),
        FiniteReal::ZERO,
        1.0e-9,
        |uv| Ok(FinitePoint3::new(on_plane(uv))),
        |uv| {
            Ok(
                FinitePoint3::new(on_plane(uv)).map(|point| SurfacePartials {
                    point,
                    du: unit(1.0, 0.0),
                    dv: unit(0.0, 1.0),
                }),
            )
        },
    )
    .unwrap()
    .unwrap();
    assert!(foot.settled);
    assert!((foot.parameters[0].get() - 4.0 / 3.0).abs() < 1.0e-9);
}

#[test]
fn a_search_past_an_edge_finds_the_foot_on_that_edge() {
    let unit = ParameterInterval::new([0.0, 1.0]).unwrap();
    let along = |x, y| FiniteVector3::new(Vector3::new(x, y, 0.0)).unwrap();
    for flipped in [false, true] {
        let ordered = |pair: [f64; 2]| if flipped { [pair[1], pair[0]] } else { pair };
        let foot = surface_foot(
            &search([FootAxis::Within(unit), FootAxis::Within(unit)]),
            Point3::new(1.9, 0.3, 0.0),
            [real(0.5); 2],
            |parameters, _| {
                let [u, v] = ordered(parameters.map(FiniteReal::get));
                let (du, dv) = (along(1.0, 0.0), along(0.8, 0.6));
                Ok::<_, Infallible>(Some(FootJet {
                    partials: Some(if flipped { [dv, du] } else { [du, dv] }),
                    ..FootJet::new(
                        FinitePoint3::new(Point3::new(u + 0.8 * v, 0.6 * v, 0.0)).unwrap(),
                    )
                }))
            },
        )
        .unwrap()
        .unwrap();
        assert!(foot.settled);
        let [u, v] = ordered(foot.parameters.map(FiniteReal::get));
        assert_eq!(u, 1.0);
        assert!((v - 0.9).abs() < 1.0e-12, "{v}");
    }
}

#[test]
fn a_search_on_a_skew_patch_finds_the_nearest_place_from_everywhere() {
    const ENDS: [f64; 2] = [0.1, 3.0];
    let (du, dv) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.8, 0.6, 0.0));
    let at = |[u, v]: [f64; 2]| Point3::new(u + 0.8 * v, 0.6 * v, 0.0);
    let nearest = |target: Point3| {
        let v = target.y / 0.6;
        let inside = [target.x - 0.8 * v, v];
        if inside.iter().all(|value| (0.1..=3.0).contains(value)) {
            return 0.0;
        }
        let edges = ENDS.into_iter().flat_map(|end| {
            let along = |fixed: [f64; 2], way: Vector3| {
                target.vector_from(at(fixed)).dot(way).clamp(0.1, 3.0)
            };
            [[end, along([end, 0.0], dv)], [along([0.0, end], du), end]]
        });
        edges
            .map(|place| at(place).distance(target))
            .fold(f64::INFINITY, f64::min)
    };
    let search = search([FootAxis::between(ENDS); 2]);
    let starts = [0.1, 0.1_f64.next_up(), 0.7, 2.9, 3.0_f64.next_down(), 3.0];
    for u in starts {
        for v in starts {
            for step in 0..64 {
                let angle = f64::from(step) * std::f64::consts::TAU / 64.0;
                for reach in [0.3, 2.0, 5.0, 40.0] {
                    let middle = at([1.55, 1.55]);
                    let target = middle
                        .translated(du, reach * angle.cos())
                        .translated(Vector3::new(0.0, 1.0, 0.0), reach * angle.sin());
                    let foot =
                        surface_foot(&search, target, [real(u), real(v)], |parameters, _| {
                            Ok::<_, Infallible>(Some(FootJet {
                                partials: Some(
                                    [du, dv].map(|way| FiniteVector3::new(way).unwrap()),
                                ),
                                ..FootJet::new(
                                    FinitePoint3::new(at(parameters.map(FiniteReal::get))).unwrap(),
                                )
                            }))
                        })
                        .unwrap()
                        .unwrap();
                    assert!(foot.settled);
                    let miss = foot.distance - nearest(target);
                    assert!(
                        miss < 1.0e-12,
                        "from {u}, {v} to {target:?}: {miss} too far"
                    );
                }
            }
        }
    }
}

#[test]
fn a_curve_foot_damps_overshooting_steps_in_the_distance_rounding_zone() {
    let foot = foot_on(
        on_parabola,
        &search([FootAxis::between([-1.0, 1.0])]),
        Point3::new(0.0, -5.0, 0.0),
        0.01,
    );
    assert!(foot.settled);
    assert!(
        foot.parameters[0].get().abs() < 1.0e-12,
        "got {}",
        foot.parameters[0].get()
    );
}

#[test]
fn a_curve_foot_settles_when_target_offset_dominates_distance_rounding() {
    let domain = 1.0e200;
    let foot = foot_on(
        |t| jet([t / domain, 0.0, 0.0], [1.0 / domain, 0.0, 0.0]),
        &search([FootAxis::between([0.0, domain])]),
        Point3::new(0.5, 1.0e200, 0.0),
        0.0,
    );
    assert!(foot.settled);
    assert!((foot.parameters[0].get() / domain - 0.5).abs() < 16.0 * f64::EPSILON);
}

#[test]
fn definitely_farther_never_false_positives() {
    let origin = Point3::new(0.0, 0.0, 0.0);
    let scales = [
        0.0,
        f64::MIN_POSITIVE * 0.25,
        1.0e-120,
        1.0e-10,
        1.0,
        1.0e120,
        1.0e200,
    ];
    for scale in scales {
        for (dx, dy, dz) in [
            (scale, 0.0, 0.0),
            (scale, scale, 0.0),
            (scale, scale, scale),
            (0.5 * scale, 0.8 * scale, 0.9 * scale),
            (
                scale * 0.577_350_269_189_625_8,
                scale * 0.577_350_269_189_625_8,
                scale * 0.577_350_269_189_625_8,
            ),
        ] {
            let candidate = Point3::new(dx, dy, dz);
            let dist = candidate.distance(origin);
            if dist.is_finite() {
                for threshold in [
                    dist.next_down().next_down(),
                    dist.next_down(),
                    dist,
                    dist.next_up(),
                    dist.next_up().next_up(),
                ] {
                    if threshold >= 0.0 && definitely_farther(candidate, origin, threshold) {
                        assert!(
                            dist > threshold,
                            "false positive at scale={scale} dist={dist:e} threshold={threshold:e}"
                        );
                    }
                }
            }
            for special in [f64::INFINITY, f64::NAN] {
                assert!(!definitely_farther(candidate, origin, special));
            }
        }
    }
    let overflow = Point3::new(1.0e308, 1.0e308, 1.0e308);
    assert!(definitely_farther(overflow, origin, 1.0e300));
    assert!(!definitely_farther(overflow, origin, f64::INFINITY));
    assert!(!definitely_farther(overflow, origin, f64::NAN));
}

#[test]
fn definitely_ge_norm_never_false_positives_and_is_nonfinite_safe() {
    let scales = [
        0.0,
        f64::MIN_POSITIVE * 0.25,
        1.0e-120,
        1.0e-10,
        1.0,
        1.0e120,
        1.0e200,
    ];
    for scale in scales {
        for (x, y, z) in [
            (scale, 0.0, 0.0),
            (scale, -scale, 0.0),
            (-scale, scale, -scale),
            (0.5 * scale, 0.8 * scale, 0.9 * scale),
            (
                scale * 0.577_350_269_189_625_8,
                scale * 0.577_350_269_189_625_8,
                scale * 0.577_350_269_189_625_8,
            ),
        ] {
            let v = Vector3::new(x, y, z);
            let norm = v.norm();
            if norm.is_finite() {
                for threshold in [
                    -1.0,
                    0.0,
                    norm.next_down().next_down(),
                    norm.next_down(),
                    norm,
                    norm.next_up(),
                    norm.next_up().next_up(),
                ] {
                    if definitely_ge_norm(v, threshold) {
                        assert!(
                            norm >= threshold,
                            "false positive at scale={scale} norm={norm:e} threshold={threshold:e}"
                        );
                    }
                }
            }
            for special in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
                assert!(!definitely_ge_norm(v, special));
            }
        }
    }
    for bad in [
        Vector3::new(f64::NAN, 1.0, 1.0),
        Vector3::new(1.0, f64::INFINITY, 1.0),
        Vector3::new(1.0, 1.0, f64::NEG_INFINITY),
    ] {
        assert!(!definitely_ge_norm(bad, 0.5));
        assert!(!definitely_ge_norm(bad, f64::NAN));
    }
}

#[test]
fn surface_foot_flat_zone_contraction_and_fair_share_parity() {
    let paraboloid = |[u, v]: [FiniteReal; 2]| -> FootJet<2> {
        let (u, v) = (u.get(), v.get());
        FootJet {
            partials: Some([
                FiniteVector3::new(Vector3::new(1.0, 0.0, u)).unwrap(),
                FiniteVector3::new(Vector3::new(0.0, 1.0, v)).unwrap(),
            ]),
            ..FootJet::new(FinitePoint3::new(Point3::new(u, v, 0.5 * (u * u + v * v))).unwrap())
        }
    };
    let cfg = FootSearch {
        axes: [FootAxis::between([-2.0, 2.0]); 2],
        steps: 24,
        trials: 8,
        reach: 0.0,
    };
    // Off-surface target triggers flat-zone contraction; far side-offset triggers FAIR_SHARE halving;
    // outside-domain target triggers clamped boundary step.
    let cases = [
        (Point3::new(0.0, 0.0, -5.0), [0.02, -0.015]),
        (Point3::new(0.15, -0.25, -2.5), [0.9, -0.8]),
        (Point3::new(0.8, 0.6, 3.0), [-1.2, 1.1]),
        (Point3::new(4.0, 3.5, 0.5), [0.5, 0.5]),
    ];
    for (target, seed) in cases {
        let seed = seed.map(real);
        let fast = surface_foot(&cfg, target, seed, |uv, _| {
            Ok::<_, Infallible>(Some(paraboloid(uv)))
        })
        .unwrap()
        .unwrap();
        let general = surface_foot(&cfg, target, seed, |uv, _| {
            Ok::<_, Infallible>(Some(SecondOrderJet::from(paraboloid(uv))))
        })
        .unwrap()
        .unwrap();
        assert_eq!(fast.settled, general.settled);
        assert_eq!(fast.distance.to_bits(), general.distance.to_bits());
        assert_eq!(
            fast.parameters.map(|p| p.get().to_bits()),
            general.parameters.map(|p| p.get().to_bits())
        );
        for noise in [1.0e-9, 1.0e-6, f64::NAN] {
            let noisy = surface_foot(&cfg, target, seed, |uv, _| {
                let first = paraboloid(uv);
                Ok::<_, Infallible>(Some(NoisyFootJet {
                    point: first.point,
                    partials: first.partials,
                    noise,
                }))
            })
            .unwrap()
            .unwrap();
            let second_noisy = surface_foot(&cfg, target, seed, |uv, _| {
                let first = paraboloid(uv);
                Ok::<_, Infallible>(Some(SecondOrderJet {
                    point: first.point,
                    partials: first.partials,
                    second: None,
                    noise,
                }))
            })
            .unwrap()
            .unwrap();
            assert_eq!(noisy.settled, second_noisy.settled);
            assert_eq!(noisy.distance.to_bits(), second_noisy.distance.to_bits());
            assert_eq!(
                noisy.parameters.map(|p| p.get().to_bits()),
                second_noisy.parameters.map(|p| p.get().to_bits())
            );
        }
    }
}

#[test]
fn rounding_at_preserves_nan_ignoring_max_semantics() {
    assert_eq!(
        rounding_at(Point3::new(10.0, 20.0, f64::NAN), 1.0).to_bits(),
        (64.0 * f64::EPSILON * 20.0).to_bits()
    );
    assert_eq!(
        rounding_at(Point3::new(10.0, f64::NAN, 5.0), 1.0).to_bits(),
        (64.0 * f64::EPSILON * 10.0).to_bits()
    );
    assert_eq!(
        rounding_at(Point3::new(10.0, 20.0, f64::NAN), f64::NAN).to_bits(),
        (64.0 * f64::EPSILON * 20.0).to_bits()
    );
}

#[test]
fn a_surface_foot_handles_max_width_residuals_and_partials() {
    let max = f64::MAX;
    let domain = ParameterInterval::new([-1.0, 1.0]).unwrap();
    let cfg = search([FootAxis::Within(domain), FootAxis::Within(domain)]);
    let target = Point3::new(-max / 3.0, -max / 3.0, 0.0);
    let seed = [real(0.9), real(0.9)];
    let foot = surface_foot(&cfg, target, seed, |[u, v], _| {
        let point = Point3::new(max * u.get(), max * v.get(), 0.0);
        let du = FiniteVector3::new(Vector3::new(max, 0.0, 0.0)).unwrap();
        let dv = FiniteVector3::new(Vector3::new(0.0, max, 0.0)).unwrap();
        Ok::<_, Infallible>(Some(FootJet {
            partials: Some([du, dv]),
            ..FootJet::new(FinitePoint3::new(point).unwrap())
        }))
    })
    .unwrap()
    .unwrap();
    assert!(foot.settled, "{foot:?}");
    assert!((foot.parameters[0].get() + 1.0 / 3.0).abs() < 1.0e-12);
    assert!((foot.parameters[1].get() + 1.0 / 3.0).abs() < 1.0e-12);
}

#[test]
fn curve_foot_plain_matches_curve_foot_on_parabola_and_distant_target() {
    let cfg = search([FootAxis::Free]);
    for (target, seed) in [
        (Point3::new(2.0, 1.0, 0.5), 0.0),
        (Point3::new(50.0, -20.0, 10.0), 1.0),
        (Point3::new(0.0, -5.0, 0.0), 0.01),
    ] {
        let exact = curve_foot(&cfg, target, real(seed), |t| {
            Ok::<_, Infallible>(Some(on_parabola(t.get())))
        })
        .unwrap()
        .unwrap();
        let plain = curve_foot_plain(&cfg, target, real(seed), |t| {
            Ok::<_, Infallible>(Some(on_parabola(t.get())))
        })
        .unwrap()
        .unwrap();
        assert_eq!(plain.settled, exact.settled);
        let t_exact = exact.parameters[0].get();
        let t_plain = plain.parameters[0].get();
        assert!(
            (t_plain - t_exact).abs() <= 1.0e-12 * (1.0 + t_exact.abs()),
            "target={target:?}: exact={t_exact:e} plain={t_plain:e}"
        );
    }
}

#[test]
fn curve_foot_plain_matches_curve_foot_at_interior_end_and_tangential_feet() {
    let cases = [
        ("interior", [-3.0, 3.0], Point3::new(2.0, 1.0, 0.5), 0.0),
        ("end", [0.0, 0.5], Point3::new(2.0, 4.0, 0.0), 0.0),
        ("tangential", [-2.0, 2.0], Point3::new(0.0, 0.5, 0.0), 0.3),
    ];
    for (label, bounds, target, seed) in cases {
        let domain = ParameterInterval::new(bounds).unwrap();
        let span = bounds[1] - bounds[0];
        let cfg = search([FootAxis::Within(domain)]);
        let exact = curve_foot(&cfg, target, real(seed), |t| {
            Ok::<_, Infallible>(Some(on_parabola(t.get())))
        })
        .unwrap()
        .unwrap();
        let plain = curve_foot_plain(&cfg, target, real(seed), |t| {
            Ok::<_, Infallible>(Some(on_parabola(t.get())))
        })
        .unwrap()
        .unwrap();
        assert_eq!(plain.settled, exact.settled, "{label}");
        let t_exact = exact.parameters[0].get();
        let t_plain = plain.parameters[0].get();
        assert!(
            (t_plain - t_exact).abs() <= 1.0e-12 * span,
            "{label}: exact={t_exact:e} plain={t_plain:e} span={span:e}"
        );
    }
}
