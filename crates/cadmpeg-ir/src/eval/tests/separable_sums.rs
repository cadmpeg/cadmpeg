// SPDX-License-Identifier: Apache-2.0
//! Surfaces evaluated one parameter direction at a time against the
//! homogeneous sums: each lane within the relative difference that the
//! rounding bound allows, and the same work charged and refused.

use super::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes, Point3, WorkBudget};
use crate::eval::admission::EvaluationAdmission;
use proptest::prelude::{prop_assert, prop_assert_eq, Just, Strategy};
use proptest::proptest;

/// The largest difference between the two forms, relative to the
/// homogeneous value.
const EPS_SEPARABLE_RELATIVE_DIFFERENCE: f64 = 1.0e-12;

/// The lanes of a second-order evaluation, or its failure.
type Answer = Result<Vec<f64>, String>;

fn evaluate(
    surface: &NurbsSurface,
    at: [f64; 2],
    budget: usize,
    homogeneous: bool,
) -> (Answer, Option<usize>) {
    super::HOMOGENEOUS_SUMS.set(homogeneous);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let parent = WorkBudget::new(budget);
    let first = EvaluationAdmission::Decode(&ctx).within_work_slice(&parent, |admission| {
        crate::eval::nurbs_surface_partials(admission, surface, at[0], at[1])
    });
    let second = EvaluationAdmission::Decode(&ctx).within_work_slice(&parent, |admission| {
        crate::eval::nurbs_surface_second_partials(admission, surface, at[0], at[1])
    });
    super::HOMOGENEOUS_SUMS.set(false);
    let finished = ctx.finish_session().is_ok();
    let answer = match (first, second) {
        (Ok(first), Ok(second)) => {
            let mut lanes = Vec::new();
            for point in [first.point.get(), second.point.get()] {
                lanes.extend([point.x, point.y, point.z]);
            }
            for vector in [
                first.du.get(),
                first.dv.get(),
                second.du.get(),
                second.dv.get(),
                second.duu.get(),
                second.duv.get(),
                second.dvv.get(),
            ] {
                lanes.extend([vector.x, vector.y, vector.z]);
            }
            Ok(lanes)
        }
        (first, second) => Err(format!("{:?} {:?} {finished}", first.err(), second.err())),
    };
    (answer, (!parent.exhausted()).then(|| parent.remaining()))
}

fn within_bound(separable: &Answer, homogeneous: &Answer) -> bool {
    match (separable, homogeneous) {
        (Ok(separable), Ok(homogeneous)) => separable.iter().zip(homogeneous).all(|(a, b)| {
            a.to_bits() == b.to_bits()
                || (a - b).abs() <= EPS_SEPARABLE_RELATIVE_DIFFERENCE * b.abs()
        }),
        (separable, homogeneous) => separable == homogeneous,
    }
}

/// A clamped knot vector of `count` poles of degree `degree` over
/// `interior` knots, which may repeat.
fn knots(degree: usize, mut interior: Vec<f64>, start: f64, length: f64) -> Vec<f64> {
    interior.sort_by(f64::total_cmp);
    let mut knots = vec![start; degree + 1];
    knots.extend(interior.iter().map(|at| start + at * length));
    knots.extend(vec![start + length; degree + 1]);
    knots
}

/// A pole index as a coordinate.
fn small(index: usize) -> f64 {
    f64::from(u8::try_from(index).expect("a pole index below 256"))
}

#[derive(Debug, Clone)]
struct Case {
    degrees: [usize; 2],
    interior: [Vec<f64>; 2],
    origin: [f64; 3],
    scale: f64,
    offsets: Vec<f64>,
    weights: Option<Vec<f64>>,
    flat: bool,
    at: [f64; 2],
}

fn any_case() -> impl Strategy<Value = Case> {
    let interior = || {
        proptest::collection::vec(
            proptest::prop_oneof![Just(0.5), Just(0.25), 0.01_f64..0.99],
            0..3,
        )
    };
    (
        [1_usize..5, 1_usize..5],
        [interior(), interior()],
        [
            -2000.0_f64..2000.0,
            -2000.0_f64..2000.0,
            -2000.0_f64..2000.0,
        ],
        proptest::prop_oneof![Just(1.0e-3), Just(1.0), 0.01_f64..300.0],
        proptest::collection::vec(-1.0_f64..1.0, 3 * 64),
        proptest::option::of(proptest::collection::vec(0.2_f64..5.0, 64)),
        proptest::bool::weighted(0.25),
        [
            proptest::prop_oneof![Just(0.0), Just(0.25), Just(1.0), 0.0_f64..1.0],
            proptest::prop_oneof![Just(0.0), Just(0.5), Just(1.0), 0.0_f64..1.0],
        ],
    )
        .prop_map(
            |(degrees, interior, origin, scale, offsets, weights, flat, at)| Case {
                degrees,
                interior,
                origin,
                scale,
                offsets,
                weights,
                flat,
                at,
            },
        )
}

impl Case {
    fn surface(&self) -> Option<NurbsSurface> {
        let counts = [0, 1].map(|axis| self.degrees[axis] + 1 + self.interior[axis].len());
        let rows = (0..counts[0])
            .map(|i| {
                (0..counts[1])
                    .map(|j| {
                        let at = 3 * ((i * counts[1] + j) % 64);
                        Point3::new(
                            self.origin[0] + self.scale * (small(i) + self.offsets[at]),
                            self.origin[1] + self.scale * (small(j) + self.offsets[at + 1]),
                            if self.flat {
                                0.0
                            } else {
                                self.origin[2] + self.scale * self.offsets[at + 2]
                            },
                        )
                    })
                    .collect()
            })
            .collect();
        let weights = self.weights.as_ref().map(|weights| {
            (0..counts[0])
                .map(|i| {
                    (0..counts[1])
                        .map(|j| weights[(i * counts[1] + j) % 64])
                        .collect()
                })
                .collect()
        });
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(
                u32::try_from(self.degrees[0]).ok()?,
                knots(self.degrees[0], self.interior[0].clone(), -1.0, 3.0),
                false,
            ),
            NurbsSurfaceAxis::new(
                u32::try_from(self.degrees[1]).ok()?,
                knots(self.degrees[1], self.interior[1].clone(), 2.0, 0.5),
                false,
            ),
            NurbsSurfaceLanes::new(rows, weights),
            false,
        )
        .ok()
    }

    fn parameters(&self) -> [f64; 2] {
        [-1.0 + 3.0 * self.at[0], 2.0 + 0.5 * self.at[1]]
    }
}

proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(96))]
    #[test]
    fn separable_surface_lanes_stay_within_the_bound_and_charge_as_the_homogeneous_sums(
        case in any_case(),
    ) {
        let Some(surface) = case.surface() else {
            return Ok(());
        };
        let at = case.parameters();
        let unlimited = 1 << 30;
        let (homogeneous, remaining) = evaluate(&surface, at, unlimited, true);
        let (separable, separable_remaining) = evaluate(&surface, at, unlimited, false);
        prop_assert!(within_bound(&separable, &homogeneous), "{:?} {:?}", separable, homogeneous);
        prop_assert_eq!(separable_remaining, remaining);
        let charged = unlimited - remaining.expect("an unlimited budget remains");
        let stride = (charged / 64).max(1);
        for budget in (0..=charged + 1).step_by(stride).chain([charged]) {
            let (homogeneous, remaining) = evaluate(&surface, at, budget, true);
            let (separable, separable_remaining) = evaluate(&surface, at, budget, false);
            prop_assert!(within_bound(&separable, &homogeneous), "budget {}", budget);
            prop_assert_eq!(separable_remaining, remaining, "budget {}", budget);
        }
    }
}

/// The separable forms answer for an ordinary rational surface, in space and
/// in the plane `z = 0`: over a grid of parameters, some lane rounds
/// otherwise than the homogeneous sums.
#[test]
fn an_ordinary_rational_surface_is_evaluated_one_direction_at_a_time() {
    for flat in [false, true] {
        let surface = Case {
            degrees: [3, 2],
            interior: [vec![0.5], vec![]],
            origin: [120.0, -40.0, 7.0],
            scale: 2.0,
            offsets: (0..192)
                .map(|index| f64::from(index % 7) / 9.0 - 0.3)
                .collect(),
            weights: Some(
                (0..64)
                    .map(|index| 1.0 + f64::from(index % 5) / 10.0)
                    .collect(),
            ),
            flat,
            at: [0.0, 0.0],
        }
        .surface()
        .expect("a consistent surface");
        let mut differs = false;
        for u in [0.1, 0.3, 0.45, 0.7, 0.9] {
            for v in [0.15, 0.4, 0.6, 0.85] {
                let at = [-1.0 + 3.0 * u, 2.0 + 0.5 * v];
                let (homogeneous, _) = evaluate(&surface, at, 1 << 30, true);
                let (separable, _) = evaluate(&surface, at, 1 << 30, false);
                assert!(homogeneous.is_ok());
                assert!(within_bound(&separable, &homogeneous));
                differs |= separable != homogeneous;
            }
        }
        assert!(differs, "flat {flat}");
    }
}
