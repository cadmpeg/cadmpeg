// SPDX-License-Identifier: Apache-2.0
use super::{surface_lanes, AxisBasis, SurfaceLanes};
use crate::eval::admission::EvaluationAdmission;
use crate::eval::{basis, decode, nurbs_surface_local_exact, nurbs_surface_parameters};
use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use crate::math::Point3;
use crate::scalar::FiniteReal;
use cadmpeg_core::decode::WorkBudget;

thread_local! {
    /// While set, every NURBS surface evaluation takes the exact path.
    pub(in crate::eval) static EXACT_ONLY: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// The relative difference the fast path may keep from the exact path.
const EPS_FAST_RELATIVE: f64 = 1.0e-12;

/// A deterministic generator of test surfaces and parameters.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    /// A value in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        f64::from(u32::try_from(self.next() >> 21).unwrap()) / 4_294_967_296.0
    }

    fn below(&mut self, count: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(count).unwrap()).unwrap()
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }
}

/// A clamped knot vector for `count` poles of `degree`, with repeated
/// interior knots where `repeat` draws them.
fn clamped_knots(random: &mut Lcg, degree: usize, count: usize) -> Vec<f64> {
    let interior = count - degree - 1;
    let mut knots = vec![0.0; degree + 1];
    let mut at = 0.0;
    let mut index = 0;
    while index < interior {
        at += random.between(0.05, 1.0);
        let multiplicity = if random.below(4) == 0 {
            (1 + random.below(degree)).min(interior - index)
        } else {
            1
        };
        knots.extend(std::iter::repeat_n(at, multiplicity));
        index += multiplicity;
    }
    at += random.between(0.05, 1.0);
    knots.extend(std::iter::repeat_n(at, degree + 1));
    knots
}

/// A random surface of degrees in `1..=7`, polynomial or rational, whose
/// poles sit in a box of side `extent` at `offset` from the origin.
fn random_surface(random: &mut Lcg, extent: f64, offset: f64) -> NurbsSurface {
    let degree = |random: &mut Lcg| 1 + random.below(7);
    let [u_degree, v_degree] = [degree(random), degree(random)];
    let [u_count, v_count] = [
        u_degree + 1 + random.below(4),
        v_degree + 1 + random.below(4),
    ];
    let u_knots = clamped_knots(random, u_degree, u_count);
    let v_knots = clamped_knots(random, v_degree, v_count);
    let flat = random.below(3);
    let points = (0..u_count)
        .map(|_| {
            (0..v_count)
                .map(|_| {
                    let mut coordinate = || offset + random.between(-0.5 * extent, 0.5 * extent);
                    let (x, y) = (coordinate(), coordinate());
                    let z = if flat == 0 { offset } else { coordinate() };
                    Point3::new(x, y, z)
                })
                .collect()
        })
        .collect();
    let weights = (random.below(2) == 0).then(|| {
        (0..u_count)
            .map(|_| (0..v_count).map(|_| random.between(0.2, 5.0)).collect())
            .collect()
    });
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(u32::try_from(u_degree).unwrap(), u_knots, false),
        NurbsSurfaceAxis::new(u32::try_from(v_degree).unwrap(), v_knots, false),
        NurbsSurfaceLanes::new(points, weights),
        false,
    )
    .unwrap()
}

/// A parameter of `knots`: inside the domain, at a knot, or past an end.
fn random_parameter(random: &mut Lcg, knots: &[f64]) -> f64 {
    let (start, end) = (knots[0], *knots.last().unwrap());
    match random.below(8) {
        0 => knots[random.below(knots.len())],
        1 => end + random.between(0.0, 0.2) * (end - start),
        _ => random.between(start, end),
    }
}

/// The exact path's point and first partials, unsliced.
fn exact_first_order(surface: &NurbsSurface, at: [f64; 2]) -> Option<[[f64; 3]; 3]> {
    let scratch = decode::Scratch::new(EvaluationAdmission::Standard);
    let local = nurbs_surface_local_exact(&scratch, surface, at).ok()?;
    let order = local.first_order_exact(&scratch);
    let [du, dv] = order.first.ok()?;
    Some([
        [order.point.x, order.point.y, order.point.z],
        [du.x, du.y, du.z],
        [dv.x, dv.y, dv.z],
    ])
}

fn fast_first_order(lanes: &SurfaceLanes) -> Option<[[f64; 3]; 3]> {
    let ([du, dv], _) = lanes.first?;
    Some([lanes.point, du, dv].map(|lanes| lanes.map(FiniteReal::get)))
}

/// Whether every local pole of `surface` at `at` has one coordinate on `axis`.
fn constant_axis(surface: &NurbsSurface, lanes: &SurfaceLanes, axis: usize) -> bool {
    let [u_basis, v_basis] = &lanes.bases;
    let coordinate = |i, j| {
        let pole = surface.pole(i, j).unwrap();
        [pole.x, pole.y, pole.z][axis]
    };
    let first = coordinate(u_basis.first(), v_basis.first());
    (u_basis.first()..=u_basis.span)
        .all(|i| (v_basis.first()..=v_basis.span).all(|j| coordinate(i, j) == first))
}

/// The largest coordinate magnitude of a vector.
fn largest(vector: [f64; 3]) -> f64 {
    vector
        .iter()
        .fold(0.0, |largest, value| largest.max(value.abs()))
}

/// Over `count` random evaluations: the largest difference of an accepted
/// fast point or partial from the exact one, relative to the exact one's
/// largest coordinate; the share of evaluations accepted; and the largest
/// relative magnitude of an exact partial's coordinate on an axis whose
/// local poles share one coordinate.
fn compare_with_exact(seed: u64, count: usize, extent: f64, offset: f64) -> (f64, f64, f64) {
    let mut random = Lcg(seed);
    let mut difference = 0.0_f64;
    let mut constant_noise = 0.0_f64;
    let mut accepted = 0_usize;
    for _ in 0..count {
        let surface = random_surface(&mut random, extent, offset);
        let at = [
            random_parameter(&mut random, surface.u_knots()),
            random_parameter(&mut random, surface.v_knots()),
        ];
        let at = nurbs_surface_parameters(&surface, at[0], at[1]).unwrap();
        let Some(lanes) = surface_lanes::<true>(&surface, at, true) else {
            continue;
        };
        let point_only = surface_lanes::<false>(&surface, at, true).unwrap();
        assert_eq!(point_only.point, lanes.point, "{surface:?} at {at:?}");
        assert_eq!(point_only.point_work, lanes.point_work);
        let Some(fast) = fast_first_order(&lanes) else {
            continue;
        };
        let exact = exact_first_order(&surface, at).expect("the exact path has partials");
        accepted += 1;
        for order in 0..3 {
            let mut offsets = [0.0; 3];
            for axis in 0..3 {
                if constant_axis(&surface, &lanes, axis) {
                    if order == 0 {
                        assert_eq!(fast[0][axis], exact[0][axis], "{surface:?} at {at:?}");
                    } else {
                        assert_eq!(fast[order][axis], 0.0);
                        constant_noise =
                            constant_noise.max(exact[order][axis].abs() / largest(exact[order]));
                    }
                } else {
                    offsets[axis] = fast[order][axis] - exact[order][axis];
                }
            }
            if largest(offsets) != 0.0 {
                difference = difference.max(largest(offsets) / largest(exact[order]));
            }
        }
    }
    let share = |count: usize| f64::from(u32::try_from(count).unwrap());
    (difference, share(accepted) / share(count), constant_noise)
}

#[test]
fn fast_basis_is_the_exact_basis() {
    let mut random = Lcg(7);
    let scratch = decode::Scratch::new(EvaluationAdmission::Standard);
    for _ in 0..4000 {
        let degree = random.below(9);
        let count = degree + 1 + random.below(5);
        let knots = clamped_knots(&mut random, degree.max(1), count.max(2));
        let degree = degree.min(knots.len() / 2 - 1);
        let count = knots.len() - degree - 1;
        let t = random_parameter(&mut random, &knots);
        let Some(fast) = AxisBasis::at(&knots, degree, count, t) else {
            continue;
        };
        let values = basis::bspline_basis(&scratch, &knots, degree, fast.span, t).unwrap();
        let slopes =
            basis::bspline_basis_derivative(&scratch, &knots, degree, fast.span, t).unwrap();
        let bits = |values: &[f64]| {
            values
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(fast.values()), bits(&values), "{knots:?} at {t}");
        assert_eq!(bits(fast.slopes()), bits(&slopes), "{knots:?} at {t}");
    }
}

#[test]
fn fast_surface_stays_within_the_relative_bound() {
    let (difference, accepted, _) = compare_with_exact(11, 6000, 2.0, 0.0);
    assert!(difference < EPS_FAST_RELATIVE, "{difference}");
    assert!(accepted > 0.5, "{accepted}");
}

#[test]
fn fast_surface_far_from_the_origin_stays_within_the_relative_bound() {
    let (difference, _, _) = compare_with_exact(13, 4000, 1.0, 500.0);
    assert!(difference < EPS_FAST_RELATIVE, "{difference}");
}

#[test]
fn fast_surface_is_the_same_on_every_thread() {
    let evaluate = || {
        let mut random = Lcg(17);
        (0..500)
            .map(|_| {
                let surface = random_surface(&mut random, 3.0, 1.0);
                let at = [
                    random_parameter(&mut random, surface.u_knots()),
                    random_parameter(&mut random, surface.v_knots()),
                ];
                surface_lanes::<true>(&surface, at, true)
                    .and_then(|lanes| fast_first_order(&lanes))
                    .map(|lanes| lanes.map(|lanes| lanes.map(f64::to_bits)))
            })
            .collect::<Vec<_>>()
    };
    let serial = evaluate();
    let threads = (0..16)
        .map(|_| std::thread::spawn(evaluate))
        .collect::<Vec<_>>();
    for thread in threads {
        assert_eq!(thread.join().unwrap(), serial);
    }
}

/// A bicubic patch with poles `scale` apart in `x` and `y` from `origin`,
/// and `z` from `height`.
fn bicubic(
    height: impl Fn(usize, usize) -> f64,
    scale: f64,
    origin: f64,
    weight: Option<f64>,
) -> NurbsSurface {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let points = (0..4)
        .map(|i| {
            (0..4)
                .map(|j| {
                    Point3::new(
                        scale * f64::from(u32::try_from(i).unwrap()) + origin,
                        scale * f64::from(u32::try_from(j).unwrap()) + origin,
                        height(i, j),
                    )
                })
                .collect()
        })
        .collect();
    let weights = weight.map(|weight| vec![vec![weight; 4]; 4]);
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, knots.clone(), false),
        NurbsSurfaceAxis::new(3, knots, false),
        NurbsSurfaceLanes::new(points, weights),
        false,
    )
    .unwrap()
}

#[test]
fn fast_surface_keeps_a_constant_axis() {
    for weight in [None, Some(0.7)] {
        let surface = bicubic(|_, _| 10.000_000_000_000_002, 1.0, 0.0, weight);
        let lanes = surface_lanes::<true>(&surface, [0.3, 0.6], true).unwrap();
        let ([du, dv], _) = lanes.first.unwrap();
        assert_eq!(lanes.point[2].get(), 10.000_000_000_000_002);
        assert_eq!(du[2].get(), 0.0);
        assert_eq!(dv[2].get(), 0.0);
    }
}

#[test]
fn fast_surface_refuses_cancellation_and_extreme_scales() {
    // A point that cancels to the origin at the parameter.
    let centred = bicubic(|_, _| 0.0, 1.0, -1.5, None);
    assert!(surface_lanes::<false>(&centred, [0.5, 0.5], true).is_none());
    assert!(surface_lanes::<false>(&centred, [0.3, 0.5], true).is_some());
    for (scale, weight) in [
        (1.0e300, None),
        (1.0e-310, None),
        (1.0, Some(1.0e-250)),
        (1.0, Some(1.0e250)),
    ] {
        let surface = bicubic(
            |i, j| scale * f64::from(u32::try_from(i + j).unwrap()),
            scale,
            0.0,
            weight,
        );
        assert!(
            surface_lanes::<false>(&surface, [0.3, 0.6], true).is_none(),
            "{scale} {weight:?}"
        );
    }
}

/// The outcome of `nurbs_surface_partials` under a slice of `budget`
/// steps, and the budget it leaves.
fn sliced_partials(
    surface: &NurbsSurface,
    at: [f64; 2],
    budget: usize,
    exact: bool,
) -> (Option<[[f64; 3]; 3]>, String, usize) {
    EXACT_ONLY.set(exact);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let parent = WorkBudget::new(budget);
    let outcome = EvaluationAdmission::Decode(&ctx).within_work_slice(&parent, |admission| {
        crate::eval::nurbs_surface_partials(admission, surface, at[0], at[1])
    });
    EXACT_ONLY.set(false);
    let values = outcome.as_ref().ok().map(|partials| {
        [
            [partials.point.x, partials.point.y, partials.point.z],
            [partials.du.x, partials.du.y, partials.du.z],
            [partials.dv.x, partials.dv.y, partials.dv.z],
        ]
    });
    let kind = match &outcome {
        Ok(_) => "value".to_owned(),
        Err(failure) => format!("{failure:?}"),
    };
    (values, kind, parent.remaining())
}

#[test]
fn fast_surface_charges_and_refuses_as_the_exact_path() {
    let mut random = Lcg(19);
    let mut checked = 0;
    while checked < 40 {
        let surface = random_surface(&mut random, 2.0, 0.5);
        let at = [
            random_parameter(&mut random, surface.u_knots()),
            random_parameter(&mut random, surface.v_knots()),
        ];
        let unlimited = 1 << 40;
        let (exact_values, _, remaining) = sliced_partials(&surface, at, unlimited, true);
        let charged = unlimited - remaining;
        let mapped = nurbs_surface_parameters(&surface, at[0], at[1]).unwrap();
        let fast = surface_lanes::<true>(&surface, mapped, true);
        let Some((_, first_work)) = fast.as_ref().and_then(|lanes| lanes.first) else {
            continue;
        };
        assert_eq!(fast.as_ref().unwrap().point_work + first_work, charged);
        checked += 1;
        for budget in (0..=charged + 1).chain([unlimited]) {
            let fast = sliced_partials(&surface, at, budget, false);
            let exact = sliced_partials(&surface, at, budget, true);
            assert_eq!(
                (&fast.1, fast.2),
                (&exact.1, exact.2),
                "budget {budget} of {charged}"
            );
            if budget < charged {
                assert_eq!(fast.0, exact.0);
            }
        }
        let (fast_values, _, _) = sliced_partials(&surface, at, unlimited, false);
        let (fast_values, exact_values) = (fast_values.unwrap(), exact_values.unwrap());
        for (fast, exact) in fast_values.iter().zip(&exact_values) {
            let offsets = [0, 1, 2].map(|axis| fast[axis] - exact[axis]);
            assert!(largest(offsets) <= EPS_FAST_RELATIVE * largest(*exact));
        }
    }
}
