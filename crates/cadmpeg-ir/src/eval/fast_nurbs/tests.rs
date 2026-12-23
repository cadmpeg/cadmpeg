// SPDX-License-Identifier: Apache-2.0
use super::{
    curve_lanes, surface_bases, surface_first_lanes, surface_jet_lanes_hinted,
    surface_point_lanes_hinted, CurveLanes, SurfaceJetLanes,
};
use crate::eval::admission::EvaluationAdmission;
use crate::eval::surface_local::nurbs_surface_parameters;
use crate::eval::EvaluationFailure;
use crate::eval::{basis, decode, SurfaceSecondPartials};
use crate::geometry::nurbs::{
    NurbsCurve, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use crate::geometry::SolvedCurveGeometry;
use crate::math::Point3;
use crate::scalar::{FiniteReal, NonZeroReal};
use crate::units::{FinitePoint3, FiniteVector3};
use cadmpeg_core::decode::WorkBudget;

type AxisBasis = super::AxisBasis<{ decode::INLINE_SUPPORT }>;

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

/// A double-double value: an unevaluated sum of two binary64 values.
#[derive(Clone, Copy)]
struct Dd(f64, f64);

impl Dd {
    fn new(value: f64) -> Self {
        Self(value, 0.0)
    }

    fn sum(a: f64, b: f64) -> Self {
        let s = a + b;
        let v = s - a;
        Self(s, (a - (s - v)) + (b - v))
    }

    fn quick(a: f64, b: f64) -> Self {
        let s = a + b;
        Self(s, b - (s - a))
    }

    fn split(a: f64) -> (f64, f64) {
        let c = 134_217_729.0 * a;
        let high = c - (c - a);
        (high, a - high)
    }

    fn product(a: f64, b: f64) -> Self {
        let p = a * b;
        let (a_high, a_low) = Self::split(a);
        let (b_high, b_low) = Self::split(b);
        Self(
            p,
            ((a_high * b_high - p) + a_high * b_low + a_low * b_high) + a_low * b_low,
        )
    }

    fn add(self, other: Self) -> Self {
        let s = Self::sum(self.0, other.0);
        Self::quick(s.0, s.1 + self.1 + other.1)
    }

    fn sub(self, other: Self) -> Self {
        self.add(Self(-other.0, -other.1))
    }

    fn mul(self, other: Self) -> Self {
        let p = Self::product(self.0, other.0);
        Self::quick(p.0, p.1 + (self.0 * other.1 + self.1 * other.0))
    }

    fn div(self, other: Self) -> Self {
        let first = self.0 / other.0;
        let rest = self.sub(other.mul(Self::new(first)));
        let second = rest.0 / other.0;
        let rest = rest.sub(other.mul(Self::new(second)));
        let third = rest.0 / other.0;
        Self::quick(first, second).add(Self::new(third))
    }
}

/// The point and the partials `u`, `v`, `uu`, `uv` and `vv` of `surface`
/// over the supplied bases, in double-double arithmetic.
fn truth(surface: &NurbsSurface, bases: &[AxisBasis; 2]) -> [[f64; 3]; 6] {
    let [u_basis, v_basis] = bases;
    let mut sums = [[Dd::new(0.0); 4]; 6];
    for a in 0..=u_basis.degree {
        for b in 0..=v_basis.degree {
            let (i, j) = (u_basis.first() + a, v_basis.first() + b);
            let pole = surface.pole(i, j).unwrap();
            let weight = surface.weight(i, j).map_or(1.0, NonZeroReal::get);
            for (sum, [u_level, v_level]) in sums.iter_mut().zip(super::LEVELS) {
                let blend = Dd::product(u_basis.levels[u_level][a], v_basis.levels[v_level][b])
                    .mul(Dd::new(weight));
                for (lane, factor) in [pole.x, pole.y, pole.z, 1.0].into_iter().enumerate() {
                    sum[lane] = sum[lane].add(blend.mul(Dd::new(factor)));
                }
            }
        }
    }
    let weight = |sum: usize| sums[sum][3];
    let mut result = [[0.0; 3]; 6];
    for axis in 0..3 {
        let lane = |sum: usize| sums[sum][axis];
        let point = lane(0).div(weight(0));
        let du = lane(1).sub(weight(1).mul(point)).div(weight(0));
        let dv = lane(2).sub(weight(2).mul(point)).div(weight(0));
        // Each correction is a weight derivative and the partial it scales.
        let second = |sum: usize, corrections: [(usize, Dd); 2]| {
            corrections
                .into_iter()
                .fold(
                    lane(sum).sub(weight(sum).mul(point)),
                    |numerator, (at, partial)| numerator.sub(weight(at).mul(partial)),
                )
                .div(weight(0))
        };
        let duu = second(3, [(1, du), (1, du)]);
        let duv = second(4, [(1, dv), (2, du)]);
        let dvv = second(5, [(2, dv), (2, dv)]);
        for (order, value) in [point, du, dv, duu, duv, dvv].into_iter().enumerate() {
            result[order][axis] = value.0 + value.1;
        }
    }
    result
}

/// The exact path's point and partials, unsliced.
fn exact_jet(surface: &NurbsSurface, at: [f64; 2]) -> Option<[[f64; 3]; 6]> {
    EXACT_ONLY.set(true);
    let jet = crate::eval::nurbs_surface_second_partials(
        EvaluationAdmission::Standard,
        surface,
        at[0],
        at[1],
    );
    EXACT_ONLY.set(false);
    jet.ok().map(|jet| jet_values(&jet))
}

fn jet_values(jet: &SurfaceSecondPartials<FinitePoint3, FiniteVector3>) -> [[f64; 3]; 6] {
    [
        [jet.point.x, jet.point.y, jet.point.z],
        [jet.du.x, jet.du.y, jet.du.z],
        [jet.dv.x, jet.dv.y, jet.dv.z],
        [jet.duu.x, jet.duu.y, jet.duu.z],
        [jet.duv.x, jet.duv.y, jet.duv.z],
        [jet.dvv.x, jet.dvv.y, jet.dvv.z],
    ]
}

/// The point and the partials the fast path accepted, by order.
fn fast_jet(lanes: &SurfaceJetLanes) -> Vec<[f64; 3]> {
    let mut jet = vec![lanes.point];
    if let Some(([du, dv], _)) = lanes.first {
        jet.extend([du, dv]);
        if let Some(([duu, duv, dvv], _)) = lanes.second {
            jet.extend([duu, duv, dvv]);
        }
    }
    jet.into_iter()
        .map(|vector| vector.map(FiniteReal::get))
        .collect()
}

/// Whether every pole in the support of `bases` has one coordinate on `axis`.
fn constant_axis(surface: &NurbsSurface, bases: &[AxisBasis; 2], axis: usize) -> bool {
    let [u_basis, v_basis] = bases;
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

/// The difference of vector `order` of a jet from that vector of the
/// reference jet, relative to the largest coordinate of that reference
/// vector, or of any reference second partial for a second partial.
fn relative(jet: &[[f64; 3]], reference: &[[f64; 3]], order: usize) -> f64 {
    let offsets = [0, 1, 2].map(|axis| jet[order][axis] - reference[order][axis]);
    if largest(offsets) == 0.0 {
        return 0.0;
    }
    let norm = if order < 3 {
        largest(reference[order])
    } else {
        reference[3..]
            .iter()
            .fold(0.0, |norm, vector| largest(*vector).max(norm))
    };
    largest(offsets) / norm
}

/// The differences and shares of [`compare`].
#[derive(Debug, Default)]
struct Comparison {
    /// The largest relative difference of an accepted vector from the
    /// double-double evaluation, by order.
    from_truth: [f64; 3],
    /// The largest relative difference of an accepted vector from the exact
    /// path, by order.
    from_exact: [f64; 3],
    /// The shares of evaluations whose point, first partials and second
    /// partials were accepted.
    accepted: [f64; 3],
}

/// Compare `count` random fast evaluations with the double-double
/// evaluation and with the exact path.
fn compare(seed: u64, count: usize, extent: f64, offset: f64) -> Comparison {
    let mut random = Lcg(seed);
    let mut comparison = Comparison::default();
    let mut accepted = [0_usize; 3];
    for _ in 0..count {
        let surface = random_surface(&mut random, extent, offset);
        let at = [
            random_parameter(&mut random, surface.u_knots()),
            random_parameter(&mut random, surface.v_knots()),
        ];
        let at = nurbs_surface_parameters(&surface, at[0], at[1]).unwrap();
        let mut unused_basis = None;
        let Some(lanes) = surface_jet_lanes_hinted(&surface, at, None, true, &mut unused_basis)
        else {
            continue;
        };
        let lower0 = surface_point_lanes_hinted(&surface, at, None, true).unwrap();
        assert_eq!(lower0.point, lanes.point, "{surface:?} at {at:?}");
        assert_eq!(lower0.point_work, lanes.point_work);
        let lower1 = surface_first_lanes(&surface, at, true).unwrap();
        assert_eq!(lower1.point, lanes.point, "{surface:?} at {at:?}");
        assert_eq!(lower1.point_work, lanes.point_work);
        assert_eq!(lower1.first, lanes.first);
        let fast = fast_jet(&lanes);
        let mut bases = [AxisBasis::EMPTY; 2];
        surface_bases::<2, _>(&surface, at, &mut bases, None, true).unwrap();
        let truth = truth(&surface, &bases);
        let exact = exact_jet(&surface, at).expect("the exact path has partials");
        accepted[0] += 1;
        accepted[1] += usize::from(fast.len() > 1);
        accepted[2] += usize::from(fast.len() > 3);
        for (order, vector) in fast.iter().enumerate() {
            for (axis, coordinate) in vector.iter().enumerate() {
                if constant_axis(&surface, &bases, axis) && order > 0 {
                    assert_eq!(*coordinate, 0.0, "{surface:?} at {at:?}");
                }
            }
            let rank = [0, 1, 1, 2, 2, 2][order];
            let from_truth = relative(&fast, &truth, order);
            comparison.from_truth[rank] = comparison.from_truth[rank].max(from_truth);
            comparison.from_exact[rank] =
                comparison.from_exact[rank].max(relative(&fast, &exact, order));
        }
    }
    let share = |count: usize| f64::from(u32::try_from(count).unwrap());
    comparison.accepted = accepted.map(|accepted| share(accepted) / share(count));
    comparison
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
        let mut fast = AxisBasis::EMPTY;
        let Some(()) = fast.fill::<2>(&knots, degree, count, t, None, true) else {
            continue;
        };
        let values = basis::bspline_basis(&scratch, &knots, degree, fast.span, t).unwrap();
        let slopes =
            basis::bspline_basis_derivative(&scratch, &knots, degree, fast.span, t).unwrap();
        let curvatures =
            basis::bspline_basis_second_derivative(&scratch, &knots, degree, fast.span, t).unwrap();
        let bits = |values: &[f64]| {
            values
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>()
        };
        if degree < super::CUBIC_SUPPORT {
            let mut compact = super::AxisBasis::<{ super::CUBIC_SUPPORT }>::EMPTY;
            compact
                .fill::<2>(&knots, degree, count, t, None, true)
                .unwrap();
            assert_eq!(compact.span, fast.span);
            assert_eq!(compact.value_work(), fast.value_work());
            for level in 0..=2 {
                assert_eq!(bits(compact.level(level)), bits(fast.level(level)));
            }
        }
        assert_eq!(bits(fast.values()), bits(&values), "{knots:?} at {t}");
        assert_eq!(bits(fast.level(1)), bits(&slopes), "{knots:?} at {t}");
        assert_eq!(bits(fast.level(2)), bits(&curvatures), "{knots:?} at {t}");
    }
}

#[test]
fn fast_surface_stays_within_the_relative_bound() {
    let comparison = compare(11, 6000, 2.0, 0.0);
    assert!(
        comparison
            .from_truth
            .iter()
            .all(|difference| *difference < EPS_FAST_RELATIVE),
        "{comparison:?}"
    );
    assert!(
        comparison
            .from_exact
            .iter()
            .all(|difference| *difference < EPS_FAST_RELATIVE),
        "{comparison:?}"
    );
    assert!(comparison.accepted[2] > 0.5, "{comparison:?}");
}

/// The exact path's partials of a small patch far from the origin keep a
/// rounding error of that distance, so only its points are compared.
#[test]
fn fast_surface_far_from_the_origin_stays_within_the_relative_bound() {
    let comparison = compare(13, 4000, 1.0, 500.0);
    assert!(
        comparison
            .from_truth
            .iter()
            .all(|difference| *difference < EPS_FAST_RELATIVE),
        "{comparison:?}"
    );
    assert!(
        comparison.from_exact[0] < EPS_FAST_RELATIVE,
        "{comparison:?}"
    );
    assert!(comparison.accepted[2] > 0.5, "{comparison:?}");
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
                let mut unused_basis = None;
                surface_jet_lanes_hinted(&surface, at, None, true, &mut unused_basis).map(|lanes| {
                    fast_jet(&lanes)
                        .into_iter()
                        .map(|vector| vector.map(f64::to_bits))
                        .collect::<Vec<_>>()
                })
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

/// A bicubic patch with the poles of `pole` and one weight.
fn bicubic(pole: impl Fn(f64, f64) -> Point3, weight: Option<f64>) -> NurbsSurface {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let points = (0..4)
        .map(|i| (0..4).map(|j| pole(index(i), index(j))).collect())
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

fn index(index: usize) -> f64 {
    f64::from(u32::try_from(index).unwrap())
}

#[test]
fn fast_surface_keeps_a_constant_axis() {
    for weight in [None, Some(0.7)] {
        let surface = bicubic(
            |i, j| Point3::new(i * i + j, j * j - i * j, 10.000_000_000_000_002),
            weight,
        );
        let mut unused_basis = None;
        let lanes =
            surface_jet_lanes_hinted(&surface, [0.3, 0.6], None, true, &mut unused_basis).unwrap();
        assert!(lanes.second.is_some());
        let jet = fast_jet(&lanes);
        assert_eq!(jet[0][2], 10.000_000_000_000_002);
        for partial in &jet[1..] {
            assert_eq!(partial[2], 0.0);
        }
    }
}

#[test]
fn fast_surface_accepts_the_second_partials_of_a_ruled_patch() {
    for weight in [None, Some(0.7)] {
        let surface = bicubic(|i, j| Point3::new(i, j, i * i), weight);
        let at = [0.3, 0.6];
        let mut unused_basis = None;
        let lanes = surface_jet_lanes_hinted(&surface, at, None, true, &mut unused_basis).unwrap();
        let jet = fast_jet(&lanes);
        let mut bases = [AxisBasis::EMPTY; 2];
        surface_bases::<2, _>(&surface, at, &mut bases, None, true).unwrap();
        let truth = truth(&surface, &bases);
        assert_eq!(jet.len(), 6);
        for order in 0..6 {
            assert!(relative(&jet, &truth, order) < EPS_FAST_RELATIVE);
        }
    }
}

#[test]
fn fast_surface_refuses_cancellation_and_extreme_scales() {
    // A point that cancels to the origin at the parameter.
    let centred = bicubic(|i, j| Point3::new(i - 1.5, j - 1.5, 0.0), None);
    assert!(surface_point_lanes_hinted(&centred, [0.5, 0.5], None, true).is_none());
    assert!(surface_point_lanes_hinted(&centred, [0.3, 0.5], None, true).is_some());
    for (scale, weight) in [
        (1.0e300, None),
        (1.0e-310, None),
        (1.0, Some(1.0e-250)),
        (1.0, Some(1.0e250)),
    ] {
        let surface = bicubic(
            |i, j| Point3::new(scale * i, scale * j, scale * (i + j)),
            weight,
        );
        assert!(
            surface_point_lanes_hinted(&surface, [0.3, 0.6], None, true).is_none(),
            "{scale} {weight:?}"
        );
    }
}

/// The outcome of `nurbs_surface_partials`, or of
/// `nurbs_surface_second_partials` for a `jet`, under a slice of `budget`
/// steps, and the budget it leaves.
fn sliced(
    surface: &NurbsSurface,
    at: [f64; 2],
    budget: usize,
    exact: bool,
    jet: bool,
) -> (Option<Vec<[f64; 3]>>, String, usize) {
    EXACT_ONLY.set(exact);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let parent = WorkBudget::new(budget);
    let outcome = EvaluationAdmission::Decode(&ctx).within_work_slice(&parent, |admission| {
        if jet {
            crate::eval::nurbs_surface_second_partials(admission, surface, at[0], at[1])
                .map(|jet| jet_values(&jet).to_vec())
        } else {
            crate::eval::nurbs_surface_partials(admission, surface, at[0], at[1]).map(|partials| {
                vec![
                    [partials.point.x, partials.point.y, partials.point.z],
                    [partials.du.x, partials.du.y, partials.du.z],
                    [partials.dv.x, partials.dv.y, partials.dv.z],
                ]
            })
        }
    });
    EXACT_ONLY.set(false);
    let kind = match &outcome {
        Ok(_) => "value".to_owned(),
        Err(failure) => format!("{failure:?}"),
    };
    (outcome.ok(), kind, parent.remaining())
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
        let mapped = nurbs_surface_parameters(&surface, at[0], at[1]).unwrap();
        let mut unused_basis = None;
        let Some(fast) = surface_jet_lanes_hinted(&surface, mapped, None, true, &mut unused_basis)
        else {
            continue;
        };
        let (Some((_, first_work)), Some((_, second_work))) = (fast.first, fast.second) else {
            continue;
        };
        checked += 1;
        for (jet, work) in [
            (false, fast.point_work + first_work),
            (true, fast.point_work + first_work + second_work),
        ] {
            let unlimited = 1 << 40;
            let (exact_values, _, remaining) = sliced(&surface, at, unlimited, true, jet);
            let charged = unlimited - remaining;
            assert_eq!(work, charged, "jet {jet}");
            for budget in (0..=charged + 1).chain([unlimited]) {
                let fast = sliced(&surface, at, budget, false, jet);
                let exact = sliced(&surface, at, budget, true, jet);
                assert_eq!(
                    (&fast.1, fast.2),
                    (&exact.1, exact.2),
                    "jet {jet}, budget {budget} of {charged}"
                );
                if budget < charged {
                    assert_eq!(fast.0, exact.0);
                }
            }
            let (fast_values, _, _) = sliced(&surface, at, unlimited, false, jet);
            let (fast_values, exact_values) = (fast_values.unwrap(), exact_values.unwrap());
            for order in 0..fast_values.len() {
                assert!(relative(&fast_values, &exact_values, order) <= EPS_FAST_RELATIVE);
            }
        }
    }
}

/// A random curve of degree in `1..=7`, polynomial or rational, whose poles
/// sit in a box of side `extent` at `offset` from the origin.
fn random_curve(random: &mut Lcg, extent: f64, offset: f64) -> NurbsCurve {
    let degree = 1 + random.below(7);
    let count = degree + 1 + random.below(5);
    let knots = clamped_knots(random, degree, count);
    let points = (0..count)
        .map(|_| {
            let mut coordinate = || offset + random.between(-0.5 * extent, 0.5 * extent);
            Point3::new(coordinate(), coordinate(), coordinate())
        })
        .collect();
    let weights =
        (random.below(2) == 0).then(|| (0..count).map(|_| random.between(0.2, 5.0)).collect());
    NurbsCurve::new(
        u32::try_from(degree).unwrap(),
        knots,
        NurbsPoles3::from_lanes(points, weights).unwrap(),
        false,
    )
    .unwrap()
}

/// The fast point and tangent of `curve` at `t`, through `ORDER`.
fn fast_curve<const ORDER: usize>(curve: &NurbsCurve, t: f64) -> Option<CurveLanes> {
    let poles = curve.pole_rows();
    if matches!(poles, crate::geometry::nurbs::NurbsPoles3::Rational { .. }) {
        curve_lanes::<ORDER, true>(
            usize::try_from(curve.degree()).ok()?,
            curve.knots(),
            poles.count(),
            |index| poles.point_at(index),
            |index| poles.weight_at(index),
            t,
            true,
        )
    } else {
        curve_lanes::<ORDER, false>(
            usize::try_from(curve.degree()).ok()?,
            curve.knots(),
            poles.count(),
            |index| poles.point_at(index),
            |_| None,
            t,
            true,
        )
    }
}

/// The point and tangent of `curve` at `t` over the basis of the fast
/// path, in double-double arithmetic.
fn curve_truth(curve: &NurbsCurve, t: f64) -> [[f64; 3]; 2] {
    let degree = usize::try_from(curve.degree()).unwrap();
    let count = curve.pole_rows().count();
    let mut basis = AxisBasis::EMPTY;
    basis
        .fill::<1>(curve.knots(), degree, count, t, None, true)
        .unwrap();
    let poles = curve.pole_rows();
    let mut sums = [[Dd::new(0.0); 4]; 2];
    for local in 0..=degree {
        let index = basis.first() + local;
        let pole = poles.point_at(index).unwrap();
        let weight = poles.weight_at(index).unwrap_or(1.0);
        for (level, sum) in sums.iter_mut().enumerate() {
            let blend = Dd::product(basis.levels[level][local], weight);
            for (lane, factor) in [pole.x, pole.y, pole.z, 1.0].into_iter().enumerate() {
                sum[lane] = sum[lane].add(blend.mul(Dd::new(factor)));
            }
        }
    }
    let mut result = [[0.0; 3]; 2];
    for axis in 0..3 {
        let point = sums[0][axis].div(sums[0][3]);
        let tangent = sums[1][axis].sub(sums[1][3].mul(point)).div(sums[0][3]);
        result[0][axis] = point.0 + point.1;
        result[1][axis] = tangent.0 + tangent.1;
    }
    result
}

/// The point, or the `tangent`, of `curve` at `t` under `admission`.
fn exact_curve(
    admission: EvaluationAdmission<'_, '_>,
    curve: &NurbsCurve,
    t: f64,
    tangent: bool,
) -> Result<[f64; 3], EvaluationFailure<()>> {
    if tangent {
        let geometry = SolvedCurveGeometry::Nurbs(curve.clone());
        let tangent = crate::eval::curve_tangent_solved(admission, &geometry, t)?;
        return Ok([tangent.x, tangent.y, tangent.z]);
    }
    let point = crate::eval::decode::nurbs_curve_point_at(admission, curve, t)
        .map_err(|failure| failure.map(|_| ()))?;
    Ok([point.x, point.y, point.z])
}

/// A parameter of `knots` inside the domain or at a knot.
fn curve_parameter(random: &mut Lcg, knots: &[f64]) -> f64 {
    match random.below(4) {
        0 => knots[random.below(knots.len())],
        _ => random.between(knots[0], *knots.last().unwrap()),
    }
}

#[test]
fn fast_curve_stays_within_the_relative_bound() {
    for (seed, extent, offset) in [(23, 2.0, 0.0), (29, 1.0, 500.0)] {
        let mut random = Lcg(seed);
        let mut accepted = 0;
        let mut from_truth = [0.0_f64; 2];
        let mut from_exact = [0.0_f64; 2];
        for _ in 0..6000 {
            let curve = random_curve(&mut random, extent, offset);
            let t = curve_parameter(&mut random, curve.knots());
            let Some(lanes) = fast_curve::<1>(&curve, t) else {
                continue;
            };
            let point_only = fast_curve::<0>(&curve, t).unwrap();
            assert_eq!(point_only.point, lanes.point);
            assert_eq!(point_only.point_work, lanes.point_work);
            let Some((tangent, _)) = lanes.tangent else {
                continue;
            };
            accepted += 1;
            let fast = [lanes.point, tangent].map(|vector| vector.map(FiniteReal::get));
            let truth = curve_truth(&curve, t);
            EXACT_ONLY.set(true);
            let exact = [false, true].map(|tangent| {
                exact_curve(EvaluationAdmission::Standard, &curve, t, tangent)
                    .expect("the exact path has a tangent")
            });
            EXACT_ONLY.set(false);
            for order in 0..2 {
                from_truth[order] = from_truth[order].max(relative(&fast, &truth, order));
                from_exact[order] = from_exact[order].max(relative(&fast, &exact, order));
            }
        }
        assert!(accepted > 5000, "{accepted}");
        assert!(
            from_truth
                .iter()
                .all(|difference| *difference < EPS_FAST_RELATIVE),
            "{from_truth:?}"
        );
        // The exact path's tangent far from the origin keeps a rounding error
        // of that distance.
        assert!(from_exact[0] < EPS_FAST_RELATIVE, "{from_exact:?}");
        if offset == 0.0 {
            assert!(from_exact[1] < EPS_FAST_RELATIVE, "{from_exact:?}");
        }
    }
}

#[test]
fn fast_curve_charges_and_refuses_as_the_exact_path() {
    let mut random = Lcg(31);
    let mut checked = 0;
    while checked < 60 {
        let curve = random_curve(&mut random, 2.0, 0.5);
        let t = curve_parameter(&mut random, curve.knots());
        let Some(CurveLanes {
            point_work,
            tangent: Some((_, tangent_work)),
            ..
        }) = fast_curve::<1>(&curve, t)
        else {
            continue;
        };
        checked += 1;
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        for (tangent, work) in [(false, point_work), (true, tangent_work)] {
            let sliced = |budget: usize, exact: bool| {
                EXACT_ONLY.set(exact);
                let parent = WorkBudget::new(budget);
                let outcome = EvaluationAdmission::Decode(&ctx)
                    .within_work_slice(&parent, |admission| {
                        exact_curve(admission, &curve, t, tangent)
                    });
                EXACT_ONLY.set(false);
                (
                    outcome.map_err(|failure| format!("{failure:?}")),
                    parent.remaining(),
                )
            };
            let unlimited = 1 << 40;
            let (exact_value, remaining) = sliced(unlimited, true);
            let charged = unlimited - remaining;
            assert_eq!(work, charged, "tangent {tangent}");
            for budget in (0..=charged + 1).chain([unlimited]) {
                let (fast, fast_remaining) = sliced(budget, false);
                let (exact, exact_remaining) = sliced(budget, true);
                assert_eq!(
                    fast_remaining, exact_remaining,
                    "budget {budget} of {charged}"
                );
                assert_eq!(fast.is_ok(), exact.is_ok(), "budget {budget} of {charged}");
                if fast.is_err() {
                    assert_eq!(fast, exact, "budget {budget} of {charged}");
                }
            }
            let fast = sliced(unlimited, false).0.unwrap();
            let exact = exact_value.unwrap();
            assert!(relative(&[fast], &[exact], 0) <= EPS_FAST_RELATIVE);
        }
    }
}

#[test]
fn axis_basis_const_order_is_bit_identical_to_exact() {
    let mut random = Lcg(41);
    let scratch = decode::Scratch::new(EvaluationAdmission::Standard);
    for degree in 0..=3 {
        for _ in 0..400 {
            let count = degree + 1 + random.below(5);
            let knots = if degree == 0 {
                let mut k = vec![0.0];
                let mut at = 0.0;
                for _ in 0..count {
                    at += random.between(0.05, 1.0);
                    k.push(at);
                }
                k
            } else {
                clamped_knots(&mut random, degree, count)
            };
            let t = random_parameter(&mut random, &knots);
            let exact_span = basis::bspline_span(scratch.admission, &knots, degree, count, t)
                .unwrap()
                .unwrap();
            let exact_values =
                basis::bspline_basis(&scratch, &knots, degree, exact_span, t).unwrap();
            let exact_slopes =
                basis::bspline_basis_derivative(&scratch, &knots, degree, exact_span, t).unwrap();
            let exact_curvatures =
                basis::bspline_basis_second_derivative(&scratch, &knots, degree, exact_span, t)
                    .unwrap();
            let bits = |values: &[f64]| values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();

            let hints = [
                None,
                Some(exact_span),
                Some(degree),
                Some(count - 1),
                Some(exact_span + 1),
            ];
            for hint in hints {
                assert_eq!(
                    basis::bspline_span_hinted(&knots, degree, count, t, hint),
                    Some(exact_span),
                    "degree={degree} hint={hint:?} t={t}"
                );
            }

            for charged in [false, true] {
                let mut b0 = super::AxisBasis::<4>::EMPTY;
                b0.fill::<0>(&knots, degree, count, t, Some(exact_span), charged)
                    .unwrap();
                assert_eq!(b0.span, exact_span);
                assert_eq!(bits(b0.values()), bits(&exact_values));

                let mut b1 = super::AxisBasis::<4>::EMPTY;
                b1.fill::<1>(&knots, degree, count, t, Some(exact_span), charged)
                    .unwrap();
                assert_eq!(b1.span, exact_span);
                assert_eq!(bits(b1.values()), bits(&exact_values));
                assert_eq!(bits(b1.level(1)), bits(&exact_slopes));

                let mut b2 = super::AxisBasis::<4>::EMPTY;
                b2.fill::<2>(&knots, degree, count, t, Some(exact_span), charged)
                    .unwrap();
                assert_eq!(b2.span, exact_span);
                assert_eq!(bits(b2.values()), bits(&exact_values));
                assert_eq!(bits(b2.level(1)), bits(&exact_slopes));
                assert_eq!(bits(b2.level(2)), bits(&exact_curvatures));
            }
        }
    }
}
#[test]
fn polynomial_grid_keeps_unit_weight_rounding_and_charges() {
    use crate::geometry::nurbs::NurbsPoleGrid;
    fn compare<const ORDER: usize, const S: usize, const L: usize>(
        surface: &NurbsSurface,
        at: [f64; 2],
    ) {
        let NurbsPoleGrid::Polynomial { rows } = surface.pole_grid() else {
            panic!("expected a polynomial grid")
        };
        let mut bases = [super::AxisBasis::<4>::EMPTY; 2];
        surface_bases::<2, 4>(surface, at, &mut bases, None, true).unwrap();
        let read = |lanes: SurfaceJetLanes| {
            let bits = fast_jet(&lanes)
                .into_iter()
                .map(|v| v.map(f64::to_bits))
                .collect::<Vec<_>>();
            (
                bits,
                lanes.point_work,
                lanes.first.map(|x| x.1),
                lanes.second.map(|x| x.1),
            )
        };
        let polynomial = super::grid_lanes::<_, false, ORDER, S, L, 4, true, SurfaceJetLanes>(
            rows, &bases, true, None,
        )
        .unwrap();
        let weighted = super::grid_lanes::<_, true, ORDER, S, L, 4, true, SurfaceJetLanes>(
            rows, &bases, true, None,
        )
        .unwrap();
        assert_eq!(read(polynomial), read(weighted));
    }
    fn compare_all(surface: &NurbsSurface, at: [f64; 2]) {
        compare::<0, 1, 1>(surface, at);
        compare::<1, 3, 2>(surface, at);
        compare::<2, 6, 3>(surface, at);
    }
    let surface = bicubic(
        |u, v| Point3::new(u * u + v, v * v - u * v, u + v + 5.0),
        None,
    );
    for at in [[0.0, 0.0], [0.3, 0.6], [0.5, 0.5], [1.0, 1.0]] {
        compare_all(&surface, at);
    }
}

#[test]
fn fast_first_from_cached_is_bit_identical_to_surface_lanes_1() {
    let mut random = Lcg(53);
    for _ in 0..400 {
        let u_deg = random.below(4);
        let v_deg = random.below(4);
        let u_count = u_deg + 1 + random.below(4);
        let v_count = v_deg + 1 + random.below(4);
        let mk_knots = |random: &mut Lcg, deg: usize, count: usize| {
            if deg == 0 {
                let mut k = vec![0.0];
                let mut at = 0.0;
                for _ in 0..count {
                    at += random.between(0.05, 1.0);
                    k.push(at);
                }
                k
            } else {
                clamped_knots(random, deg, count)
            }
        };
        let u_knots = mk_knots(&mut random, u_deg, u_count);
        let v_knots = mk_knots(&mut random, v_deg, v_count);
        let points = (0..u_count)
            .map(|_| {
                (0..v_count)
                    .map(|_| {
                        Point3::new(
                            random.between(-2.0, 2.0),
                            random.between(-2.0, 2.0),
                            random.between(-2.0, 2.0),
                        )
                    })
                    .collect()
            })
            .collect();
        let weights = (random.below(2) == 0).then(|| {
            (0..u_count)
                .map(|_| (0..v_count).map(|_| random.between(0.2, 5.0)).collect())
                .collect()
        });
        let surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(u32::try_from(u_deg).unwrap(), u_knots, false),
            NurbsSurfaceAxis::new(u32::try_from(v_deg).unwrap(), v_knots, false),
            NurbsSurfaceLanes::new(points, weights),
            false,
        )
        .unwrap();
        let at = [
            random_parameter(&mut random, surface.u_knots()),
            random_parameter(&mut random, surface.v_knots()),
        ];
        let at = nurbs_surface_parameters(&surface, at[0], at[1]).unwrap();
        for charged in [false, true] {
            let Some(lanes0) = surface_point_lanes_hinted(&surface, at, None, charged) else {
                continue;
            };
            let cache = lanes0.point_cache.unwrap();
            let cached = super::surface_first_from_cached(&surface, &cache, charged);
            let direct = surface_first_lanes(&surface, at, charged).and_then(|l| l.first);
            assert_eq!(
                cached.map(|(v, w)| (v.map(|vec| vec.map(|x| x.get().to_bits())), w)),
                direct.map(|(v, w)| (v.map(|vec| vec.map(|x| x.get().to_bits())), w)),
                "u_deg={u_deg} v_deg={v_deg} charged={charged}"
            );
        }
    }
}

#[test]
fn exact_second_with_bases_is_bit_identical_to_local_second() {
    // Near-cancelling rational bicubic surface that accepts point and first
    // partials in S=6 while rejecting second partials.
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let points = (0..4)
        .map(|i| {
            (0..4)
                .map(|j| {
                    let u = f64::from(i) / 3.0;
                    let v = f64::from(j) / 3.0;
                    Point3::new(u + 100.0, v - 50.0, 1.0e-11 * (u * u - v * v))
                })
                .collect()
        })
        .collect();
    let weights = Some(
        (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| if (i + j) % 2 == 0 { 1.0 } else { 1.5 })
                    .collect()
            })
            .collect(),
    );
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, knots.clone(), false),
        NurbsSurfaceAxis::new(3, knots, false),
        NurbsSurfaceLanes::new(points, weights),
        false,
    )
    .unwrap();
    let at = [0.37, 0.61];
    let mut basis_pair = None;
    let lanes = surface_jet_lanes_hinted(&surface, at, None, true, &mut basis_pair).unwrap();
    assert!(lanes.first.is_some());
    assert!(lanes.second.is_none());
    let bases = basis_pair.as_ref().unwrap();

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let unlimited = 1_usize << 24;
    let base_budget = WorkBudget::new(unlimited);
    let base_res = EvaluationAdmission::Decode(&ctx).within_work_slice(
        &base_budget,
        |admission| -> Result<_, EvaluationFailure<()>> {
            let scratch = decode::Scratch::new(admission);
            let local =
                crate::eval::surface_local::nurbs_surface_local(&scratch, &surface, at[0], at[1])
                    .map_err(|e| e.map(|_| ()))?;
            let exact = local.first(&decode::Scratch::new(EvaluationAdmission::Standard))?;
            local.second(&scratch, &exact)
        },
    );
    let total_work = unlimited - base_budget.remaining();

    for charge_each in [false, true] {
        crate::eval::tests::CHARGE_EACH_STEP.set(charge_each);
        for budget in (0..=total_work + 5).chain([unlimited]) {
            let b_fast = WorkBudget::new(budget);
            let r_fast = EvaluationAdmission::Decode(&ctx).within_work_slice(
                &b_fast,
                |admission| -> Result<_, EvaluationFailure<()>> {
                    let scratch = decode::Scratch::new(admission);
                    let mut unused = None;
                    let l =
                        surface_jet_lanes_hinted(&surface, at, None, true, &mut unused).unwrap();
                    let (_, fw) = l.first.unwrap();
                    crate::eval::pay_at_once(&scratch, l.point_work + fw)
                        .ok_or(EvaluationFailure::WorkExhausted)?;
                    crate::eval::surface_local::exact_second_with_bases(&scratch, &surface, bases)
                        .unwrap_or_else(|| {
                            let local = crate::eval::surface_local::nurbs_surface_local(
                                &decode::Scratch::new(EvaluationAdmission::Standard),
                                &surface,
                                at[0],
                                at[1],
                            )
                            .map_err(|e| e.map(|_| ()))?;
                            let exact = local
                                .first(&decode::Scratch::new(EvaluationAdmission::Standard))?;
                            local.second(&scratch, &exact)
                        })
                },
            );

            let b_exact = WorkBudget::new(budget);
            let r_exact = EvaluationAdmission::Decode(&ctx).within_work_slice(
                &b_exact,
                |admission| -> Result<_, EvaluationFailure<()>> {
                    let scratch = decode::Scratch::new(admission);
                    let mut unused = None;
                    let l =
                        surface_jet_lanes_hinted(&surface, at, None, true, &mut unused).unwrap();
                    let (_, fw) = l.first.unwrap();
                    crate::eval::pay_at_once(&scratch, l.point_work + fw)
                        .ok_or(EvaluationFailure::WorkExhausted)?;
                    let local = crate::eval::surface_local::nurbs_surface_local(
                        &decode::Scratch::new(EvaluationAdmission::Standard),
                        &surface,
                        at[0],
                        at[1],
                    )
                    .map_err(|e| e.map(|_| ()))?;
                    let exact =
                        local.first(&decode::Scratch::new(EvaluationAdmission::Standard))?;
                    local.second(&scratch, &exact)
                },
            );

            assert_eq!(
                b_fast.remaining(),
                b_exact.remaining(),
                "budget={budget} charge_each={charge_each}"
            );
            assert_eq!(b_fast.exhausted(), b_exact.exhausted());
            match (r_fast, r_exact) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(
                        a.map(|v| v.map(|x| x.get().to_bits())),
                        b.map(|v| v.map(|x| x.get().to_bits()))
                    );
                }
                (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
                _ => panic!("mismatch at budget={budget}"),
            }
        }
    }
    crate::eval::tests::CHARGE_EACH_STEP.set(false);
    assert!(base_res.is_ok());
}

#[test]
fn exact_second_with_bases_bit_identical_to_exact_path() {
    use cadmpeg_core::convert::f64_from_index;

    let make_poly = |u_deg: u32, v_deg: u32, u_count: usize, v_count: usize, cancel: bool| {
        let make_knots = |deg: u32, count: usize| {
            let deg_u = usize::try_from(deg).unwrap();
            let mut knots = vec![0.0; deg_u + 1];
            let internal = count - deg_u - 1;
            for k in 1..=internal {
                knots.push(f64_from_index(k).unwrap() / f64_from_index(internal + 1).unwrap());
            }
            knots.extend(std::iter::repeat_n(1.0, deg_u + 1));
            knots
        };
        let points = (0..u_count)
            .map(|i| {
                (0..v_count)
                    .map(|j| {
                        let u = if u_count > 1 {
                            f64_from_index(i).unwrap() / f64_from_index(u_count - 1).unwrap()
                        } else {
                            0.0
                        };
                        let v = if v_count > 1 {
                            f64_from_index(j).unwrap() / f64_from_index(v_count - 1).unwrap()
                        } else {
                            0.0
                        };
                        let z = if cancel {
                            1.0e-11 * (u * u - v * v)
                        } else {
                            0.3 * u * u + 0.7 * u * v - 0.2 * v * v
                        };
                        let off = if cancel { 100.0 } else { 0.0 };
                        Point3::new(u + off, v - off * 0.5, z)
                    })
                    .collect()
            })
            .collect();
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(u_deg, make_knots(u_deg, u_count), false),
            NurbsSurfaceAxis::new(v_deg, make_knots(v_deg, v_count), false),
            NurbsSurfaceLanes::new(points, None),
            false,
        )
        .unwrap()
    };

    let poly_1x1 = make_poly(0, 0, 1, 1, false);
    let poly_1x3 = make_poly(0, 2, 1, 3, false);
    let poly_lin_1x1 = make_poly(1, 1, 2, 2, true);
    let poly_lin_1x3 = make_poly(1, 3, 2, 4, true);
    let poly_3x3 = make_poly(2, 2, 3, 3, true);
    let poly_4x4 = make_poly(3, 3, 4, 4, true);

    let rational_4x4 = {
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let points = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let u = f64::from(i) / 3.0;
                        let v = f64::from(j) / 3.0;
                        Point3::new(u + 100.0, v - 50.0, 1.0e-11 * (u * u - v * v))
                    })
                    .collect()
            })
            .collect();
        let weights = Some(
            (0..4)
                .map(|i| {
                    (0..4)
                        .map(|j| if (i + j) % 2 == 0 { 1.0 } else { 1.75 })
                        .collect()
                })
                .collect(),
        );
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(3, knots.clone(), false),
            NurbsSurfaceAxis::new(3, knots, false),
            NurbsSurfaceLanes::new(points, weights),
            false,
        )
        .unwrap()
    };

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let at = [0.37, 0.61];
    for surface in [
        &poly_1x1,
        &poly_1x3,
        &poly_lin_1x1,
        &poly_lin_1x3,
        &poly_3x3,
        &poly_4x4,
        &rational_4x4,
    ] {
        let mut hint = None;
        let a_budget = WorkBudget::new(1 << 20);
        let b_budget = WorkBudget::new(1 << 20);
        let direct = EvaluationAdmission::Decode(&ctx)
            .within_work_slice(&a_budget, |adm| {
                crate::eval::nurbs_surface_second_partials(adm, surface, at[0], at[1])
            })
            .unwrap();
        let hinted = EvaluationAdmission::Decode(&ctx)
            .within_work_slice(&b_budget, |adm| {
                crate::eval::nurbs_surface_second_partials_with_hint(
                    adm, surface, at[0], at[1], &mut hint,
                )
            })
            .unwrap();
        assert_eq!(a_budget.remaining(), b_budget.remaining());
        let hinted_again = EvaluationAdmission::Decode(&ctx)
            .within_work_slice(&b_budget, |adm| {
                crate::eval::nurbs_surface_second_partials_with_hint(
                    adm, surface, at[0], at[1], &mut hint,
                )
            })
            .unwrap();
        for (x, y) in [
            (direct.point.x, hinted.point.x),
            (direct.point.y, hinted.point.y),
            (direct.point.z, hinted.point.z),
            (direct.du.x, hinted.du.x),
            (direct.dv.y, hinted.dv.y),
            (direct.duu.x, hinted.duu.x),
            (direct.duv.y, hinted.duv.y),
            (direct.dvv.z, hinted.dvv.z),
            (direct.duu.x, hinted_again.duu.x),
            (direct.duv.y, hinted_again.duv.y),
            (direct.dvv.z, hinted_again.dvv.z),
        ] {
            assert_eq!(x.to_bits(), y.to_bits());
        }

        let mut basis_pair = None;
        let _lanes = surface_jet_lanes_hinted(surface, at, None, true, &mut basis_pair).unwrap();
        if let Some(bases) = basis_pair.as_ref() {
            let unlimited = 1_usize << 20;
            let exact_budget = WorkBudget::new(unlimited);
            let exact_res = EvaluationAdmission::Decode(&ctx).within_work_slice(
                &exact_budget,
                |adm| -> Result<_, EvaluationFailure<()>> {
                    let scratch = decode::Scratch::new(adm);
                    let mut unused = None;
                    let l = surface_jet_lanes_hinted(surface, at, None, true, &mut unused).unwrap();
                    let (_, fw) = l.first.unwrap();
                    crate::eval::pay_at_once(&scratch, l.point_work + fw)
                        .ok_or(EvaluationFailure::WorkExhausted)?;
                    let local = crate::eval::surface_local::nurbs_surface_local(
                        &decode::Scratch::new(EvaluationAdmission::Standard),
                        surface,
                        at[0],
                        at[1],
                    )
                    .map_err(|e| e.map(|_| ()))?;
                    let exact =
                        local.first(&decode::Scratch::new(EvaluationAdmission::Standard))?;
                    local.second(&scratch, &exact)
                },
            );
            let total_work = unlimited - exact_budget.remaining();
            for budget in (0..=total_work + 5)
                .step_by(31)
                .chain([total_work, unlimited])
            {
                let exact_b = WorkBudget::new(budget);
                let exact_r = EvaluationAdmission::Decode(&ctx).within_work_slice(
                    &exact_b,
                    |adm| -> Result<_, EvaluationFailure<()>> {
                        let scratch = decode::Scratch::new(adm);
                        let mut unused = None;
                        let l =
                            surface_jet_lanes_hinted(surface, at, None, true, &mut unused).unwrap();
                        let (_, fw) = l.first.unwrap();
                        crate::eval::pay_at_once(&scratch, l.point_work + fw)
                            .ok_or(EvaluationFailure::WorkExhausted)?;
                        let local = crate::eval::surface_local::nurbs_surface_local(
                            &decode::Scratch::new(EvaluationAdmission::Standard),
                            surface,
                            at[0],
                            at[1],
                        )
                        .map_err(|e| e.map(|_| ()))?;
                        let exact =
                            local.first(&decode::Scratch::new(EvaluationAdmission::Standard))?;
                        local.second(&scratch, &exact)
                    },
                );
                let fused_b = WorkBudget::new(budget);
                let fused_r = EvaluationAdmission::Decode(&ctx).within_work_slice(
                    &fused_b,
                    |adm| -> Result<_, EvaluationFailure<()>> {
                        let scratch = decode::Scratch::new(adm);
                        let mut unused = None;
                        let l =
                            surface_jet_lanes_hinted(surface, at, None, true, &mut unused).unwrap();
                        let (_, fw) = l.first.unwrap();
                        crate::eval::pay_at_once(&scratch, l.point_work + fw)
                            .ok_or(EvaluationFailure::WorkExhausted)?;
                        crate::eval::surface_local::exact_second_with_bases(
                            &scratch, surface, bases,
                        )
                        .unwrap_or_else(|| {
                            let local = crate::eval::surface_local::nurbs_surface_local(
                                &decode::Scratch::new(EvaluationAdmission::Standard),
                                surface,
                                at[0],
                                at[1],
                            )
                            .map_err(|e| e.map(|_| ()))?;
                            let exact = local
                                .first(&decode::Scratch::new(EvaluationAdmission::Standard))?;
                            local.second(&scratch, &exact)
                        })
                    },
                );
                assert_eq!(fused_b.remaining(), exact_b.remaining(), "budget={budget}");
                assert_eq!(fused_b.exhausted(), exact_b.exhausted(), "budget={budget}");
                match (fused_r, exact_r) {
                    (Ok(a), Ok(b)) => assert_eq!(
                        a.map(|v| v.map(|x| x.get().to_bits())),
                        b.map(|v| v.map(|x| x.get().to_bits()))
                    ),
                    (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
                    _ => panic!("mismatch at budget={budget}"),
                }
            }
            assert!(exact_res.is_ok());
        }
    }
}

#[test]
fn foot_jet_with_hint_matches_exact_first_order_and_bounds_second() {
    use crate::eval::{
        nurbs_surface_foot_jet_with_hint, nurbs_surface_partials, nurbs_surface_partials_with_hint,
        nurbs_surface_second_partials,
    };
    let surface = bicubic(
        |u, v| {
            Point3::new(
                2.0 * u + 0.5 * v * v,
                3.0 * v - 0.25 * u * u,
                0.7 * u * v + 0.3 * u * u * u - 0.1 * v * v * v + 4.0,
            )
        },
        None,
    );
    let mut partials_hint = None;
    let mut foot_hint = None;
    for [u, v] in [[0.15, 0.2], [0.35, 0.45], [0.6, 0.8], [0.9, 0.25]] {
        let exact = nurbs_surface_second_partials(EvaluationAdmission::Standard, &surface, u, v)
            .expect("exact jet");
        let p_plain = nurbs_surface_partials(EvaluationAdmission::Standard, &surface, u, v)
            .expect("plain partials");
        let p_hint = nurbs_surface_partials_with_hint(
            EvaluationAdmission::Standard,
            &surface,
            u,
            v,
            &mut partials_hint,
        )
        .expect("hinted partials");
        assert!(partials_hint.is_some());
        assert_eq!(p_plain, p_hint);

        let jet = nurbs_surface_foot_jet_with_hint(
            EvaluationAdmission::Standard,
            &surface,
            u,
            v,
            &mut foot_hint,
        )
        .expect("foot jet");
        assert!(foot_hint.is_some());
        let rel = |a: f64, b: f64| {
            let scale = a.abs().max(b.abs()).max(1.0);
            (a - b).abs() / scale
        };
        for (a, b) in [
            (jet.point.get().x, exact.point.get().x),
            (jet.point.get().y, exact.point.get().y),
            (jet.point.get().z, exact.point.get().z),
            (jet.du.get().x, exact.du.get().x),
            (jet.du.get().y, exact.du.get().y),
            (jet.du.get().z, exact.du.get().z),
            (jet.dv.get().x, exact.dv.get().x),
            (jet.dv.get().y, exact.dv.get().y),
            (jet.dv.get().z, exact.dv.get().z),
        ] {
            assert!(
                rel(a, b) <= 1.0e-12,
                "first-order rel diff {} ({a} vs {b})",
                rel(a, b)
            );
        }
        if let Some([duu, duv, dvv]) = jet.second {
            let exact_second = [exact.duu.get(), exact.duv.get(), exact.dvv.get()];
            for (got, want) in [duu.get(), duv.get(), dvv.get()]
                .into_iter()
                .zip(exact_second)
            {
                for (a, b) in [(got.x, want.x), (got.y, want.y), (got.z, want.z)] {
                    assert!(a.is_finite());
                    assert!(
                        rel(a, b) <= 1.0e-3,
                        "second-order rel diff {} ({a} vs {b})",
                        rel(a, b)
                    );
                }
            }
        }
    }
    // Also verify a planar bilinear patch accepts zero second partials cleanly.
    let planar = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 2.0), Point3::new(0.0, 3.0, 2.0)],
                vec![Point3::new(4.0, 0.0, 2.0), Point3::new(4.0, 3.0, 2.0)],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    let mut planar_hint = None;
    let planar_jet = nurbs_surface_foot_jet_with_hint(
        EvaluationAdmission::Standard,
        &planar,
        0.4,
        0.7,
        &mut planar_hint,
    )
    .expect("planar foot jet");
    let planar_second = planar_jet
        .second
        .expect("planar twist-free patch accepts zero second");
    for v in planar_second {
        let raw = v.get();
        assert_eq!([raw.x, raw.y, raw.z], [0.0, 0.0, 0.0]);
    }
}

#[test]
fn bezier_span_fast_matches_exact_within_1e12() {
    for degree in [2_usize, 3] {
        for knots in [
            [vec![0.0; degree + 1], vec![1.0; degree + 1]].concat(),
            [vec![-2.5; degree + 1], vec![3.75; degree + 1]].concat(),
            [vec![0.0; degree + 1], vec![0.4], vec![1.0; degree + 1]].concat(),
        ] {
            let count = knots.len() - degree - 1;
            let (t0, t1) = (knots[0], *knots.last().unwrap());
            for step in 0..=40 {
                let u = f64::from(step) / 40.0;
                let t = t0 + (t1 - t0) * u;
                let mut exact = super::AxisBasis::<4>::EMPTY;
                exact
                    .fill::<2>(&knots, degree, count, t, None, true)
                    .unwrap();
                let mut fast = super::AxisBasis::<4>::EMPTY;
                fast.fill_fast::<2, false>(&knots, degree, count, t, None, true)
                    .unwrap();
                assert_eq!(fast.span, exact.span);
                assert_eq!(fast.value_work(), exact.value_work());
                for level in 0..=2 {
                    let scale = exact
                        .level(level)
                        .iter()
                        .fold(1.0_f64, |acc, v| acc.max(v.abs()));
                    for (&f, &e) in fast.level(level).iter().zip(exact.level(level)) {
                        assert!(
                            (f - e).abs() / scale <= EPS_FAST_RELATIVE,
                            "deg={degree} knots={knots:?} t={t} level={level}: fast={f} exact={e}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn fast_curve_second_derivative_matches_exact_within_1e12() {
    let mut random = Lcg(97);
    let mut checked = 0;
    for _ in 0..800 {
        let curve = random_curve(&mut random, 2.0, 0.5);
        let t = curve_parameter(&mut random, curve.knots());
        let poles = curve.pole_rows();
        let fast = if matches!(poles, crate::geometry::nurbs::NurbsPoles3::Rational { .. }) {
            super::curve_second_derivative_fast::<true>(
                usize::try_from(curve.degree()).unwrap(),
                curve.knots(),
                poles.count(),
                |i| poles.point_at(i),
                |i| poles.weight_at(i),
                t,
                true,
            )
        } else {
            super::curve_second_derivative_fast::<false>(
                usize::try_from(curve.degree()).unwrap(),
                curve.knots(),
                poles.count(),
                |i| poles.point_at(i),
                |_| None,
                t,
                true,
            )
        };
        let Some((fast, _)) = fast else {
            continue;
        };
        let geometry =
            crate::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve.clone()));
        EXACT_ONLY.set(true);
        let exact =
            crate::eval::curve_second_derivative(EvaluationAdmission::Standard, &geometry, t)
                .expect("exact curve second derivative");
        EXACT_ONLY.set(false);
        let fast = fast.map(FiniteReal::get);
        let exact = [exact.x, exact.y, exact.z];
        let diff = relative(&[fast], &[exact], 0);
        assert!(
            diff <= EPS_FAST_RELATIVE,
            "curve second derivative rel diff {diff}: fast={fast:?} exact={exact:?}"
        );
        checked += 1;
    }
    assert!(checked > 200, "checked={checked}");
}

#[test]
fn curve_second_fast_polynomial_low_curvature_and_linear_matches_exact_within_1e12() {
    let linear = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::from_lanes(
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, -4.0, 5.0)],
            None,
        )
        .unwrap(),
        false,
    )
    .unwrap();
    let poles = linear.pole_rows();
    let (d2, _) = super::curve_second_derivative_fast::<false>(
        1,
        linear.knots(),
        poles.count(),
        |i| poles.point_at(i),
        |_| None,
        0.37,
        true,
    )
    .expect("linear polynomial second derivative");
    assert_eq!(d2.map(FiniteReal::get), [0.0, 0.0, 0.0]);

    let gentle = NurbsCurve::new(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        NurbsPoles3::from_lanes(
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.1, 0.0),
                Point3::new(3.0, 0.0, 0.1),
            ],
            None,
        )
        .unwrap(),
        false,
    )
    .unwrap();
    let poles = gentle.pole_rows();
    let (fast, _) = super::curve_second_derivative_fast::<false>(
        3,
        gentle.knots(),
        poles.count(),
        |i| poles.point_at(i),
        |_| None,
        0.42,
        true,
    )
    .expect("gentle polynomial second derivative");
    let geometry = crate::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(gentle));
    EXACT_ONLY.set(true);
    let exact =
        crate::eval::curve_second_derivative(EvaluationAdmission::Standard, &geometry, 0.42)
            .expect("exact gentle second derivative");
    EXACT_ONLY.set(false);
    let diff = relative(
        &[fast.map(FiniteReal::get)],
        &[[exact.x, exact.y, exact.z]],
        0,
    );
    assert!(diff <= EPS_FAST_RELATIVE, "gentle rel diff {diff}");
}

#[test]
fn pcurve_point_and_differential_fast_matches_exact_within_1e12_and_exact_work() {
    use crate::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use crate::math::Point2;

    let mut random = Lcg(131);
    let mut checked = 0;
    for rational in [false, true] {
        for _ in 0..250 {
            let degree = 1 + random.below(3);
            let count = degree + 1 + random.below(4);
            let knots = clamped_knots(&mut random, degree, count);
            let points: Vec<Point2> = (0..count)
                .map(|_| Point2::new(random.between(-10.0, 10.0), random.between(-10.0, 10.0)))
                .collect();
            let weights = rational.then(|| {
                (0..count)
                    .map(|_| random.between(0.5, 2.5))
                    .collect::<Vec<_>>()
            });
            let nurbs = PcurveNurbs::from_lanes(
                u32::try_from(degree).unwrap(),
                knots.clone(),
                points,
                weights,
                false,
            )
            .unwrap();
            let t = curve_parameter(&mut random, &knots);
            let geometry = PcurveGeometry::Nurbs {
                nurbs: nurbs.clone(),
            };
            let Some((pt_fast, _)) = super::pcurve_point_fast(&nurbs, t, true) else {
                continue;
            };
            let Some(diff_fast) = super::pcurve_differential_fast(&nurbs, t, true) else {
                continue;
            };
            let (dp_fast, dt_fast, da_fast) =
                (diff_fast.point, diff_fast.tangent.unwrap(), diff_fast.accel);
            EXACT_ONLY.set(true);
            let scratch = crate::eval::decode::Scratch::new(EvaluationAdmission::Standard);
            let exact = crate::eval::pcurve_uv_differential(
                &scratch,
                &geometry,
                FiniteReal::new(t).unwrap(),
                crate::eval::PcurveOrder::Differential,
            )
            .expect("exact pcurve eval");
            EXACT_ONLY.set(false);
            let ep = exact.point.unwrap().get();
            let et = exact.tangent.unwrap().get();
            let pt_f = [pt_fast[0].get(), pt_fast[1].get(), 0.0];
            let dp_f = [dp_fast[0].get(), dp_fast[1].get(), 0.0];
            let dt_f = [dt_fast[0].get(), dt_fast[1].get(), 0.0];
            let ep_a = [ep.u, ep.v, 0.0];
            let et_a = [et.u, et.v, 0.0];
            assert!(relative(&[pt_f], &[ep_a], 0) <= EPS_FAST_RELATIVE);
            assert!(relative(&[dp_f], &[ep_a], 0) <= EPS_FAST_RELATIVE);
            assert!(relative(&[dt_f], &[et_a], 0) <= EPS_FAST_RELATIVE);
            if let (Some(af), Some(ea)) = (da_fast, exact.acceleration) {
                let ea = ea.get();
                let af_a = [af[0].get(), af[1].get(), 0.0];
                let ea_a = [ea.u, ea.v, 0.0];
                assert!(relative(&[af_a], &[ea_a], 0) <= EPS_FAST_RELATIVE);
            }
            checked += 1;
        }
    }
    assert!(checked > 300, "checked={checked}");
}
