// SPDX-License-Identifier: Apache-2.0
use super::ParameterRelation::{Affine, Equal};
use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use crate::math::Point2;
use crate::topology::Sense::{Forward, Reversed};

const TOLERANCE: f64 = 1.0e-12;

fn curve(knots: [f64; 7], poles: [[f64; 2]; 4], weights: Option<[f64; 4]>) -> PcurveNurbs {
    let points = poles.map(|[u, v]| Point2::new(u, v)).to_vec();
    PcurveNurbs::new(
        2,
        knots.to_vec(),
        PcurveNurbsPoles::from_lanes(points, weights.map(|weights| weights.to_vec()))
            .expect("one weight for each pole"),
        false,
    )
    .expect("a spline")
}

const POLES: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 2.0], [3.0, 1.0], [4.0, 0.0]];

fn equal(first: Point2, second: Point2) -> bool {
    first == second
}

#[test]
fn a_reversed_spline_is_the_same_curve_only_where_its_knots_are_reflected() {
    let mut poles = POLES;
    poles.reverse();
    let curve_a = curve([0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0], POLES, None);
    let reflected = curve([0.0, 0.0, 0.0, 2.0, 3.0, 3.0, 3.0], poles, None);
    let unreflected = curve([0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0], poles, None);
    for parameters in [Equal, Affine] {
        let same =
            |second, sense| curve_a.is_same_curve(second, sense, parameters, TOLERANCE, equal);
        assert!(same(&curve_a, Forward));
        assert!(same(&reflected, Reversed));
        assert!(!same(&reflected, Forward));
        assert!(!same(&unreflected, Reversed));
    }
}

#[test]
fn a_shift_and_a_scale_of_the_knots_keep_the_curve_and_change_its_parameters() {
    let first = curve([0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0], POLES, None);
    let second = curve([5.0, 5.0, 5.0, 7.0, 11.0, 11.0, 11.0], POLES, None);
    assert!(first.is_same_curve(&second, Forward, Affine, TOLERANCE, equal));
    assert!(!first.is_same_curve(&second, Forward, Equal, TOLERANCE, equal));
}

#[test]
fn a_common_factor_of_the_weights_keeps_the_curve() {
    let knots = [0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0];
    let polynomial = curve(knots, POLES, None);
    let uniform = curve(knots, POLES, Some([2.0; 4]));
    let first = curve(knots, POLES, Some([1.0, 0.5, 0.75, 1.0]));
    let second = curve(knots, POLES, Some([4.0, 2.0, 3.0, 4.0]));
    let same = |first: &PcurveNurbs, second| {
        first.is_same_curve(second, Forward, Affine, TOLERANCE, equal)
    };
    assert!(same(&first, &second));
    assert!(same(&polynomial, &uniform));
    assert!(!same(&polynomial, &first));
}

#[test]
fn extreme_weight_scales_match_self_and_distinguish_unequal_ratios() {
    let knots = [0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0];
    let wide = curve(knots, POLES, Some([1.0e-308, 1.0e10, 1.0, 1.0]));
    assert!(wide.is_same_curve(&wide, Forward, Equal, 1.0e-9, equal));
    let shifted = curve(knots, POLES, Some([2.0e-308, 1.0e10, 1.0, 1.0]));
    assert!(!wide.is_same_curve(&shifted, Forward, Equal, 1.0e-9, equal));
    let first = curve(knots, POLES, Some([1.0e200, 1.0e-200, 1.0, 1.0]));
    let second = curve(knots, POLES, Some([1.0e200, 2.0e-200, 1.0, 1.0]));
    assert!(!first.is_same_curve(&second, Forward, Equal, 1.0e-9, equal));
}
