// SPDX-License-Identifier: Apache-2.0

use super::{Direction, Joined};
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_test_support::splines::joined_quintics;

fn direction<'a>(
    poles: &'a [(Point3, f64)],
    knots: &'a [f64],
    degree: usize,
    periodic: bool,
    tolerance: f64,
) -> Direction<'a, impl Fn(usize, usize) -> Option<(Point3, f64)> + 'a> {
    Direction {
        knots,
        degree,
        periodic,
        rows: poles.len(),
        across: 1,
        tolerance,
        pole: |row: usize, _: usize| poles.get(row).copied(),
    }
}

fn curve_joins(poles: &[(Point3, f64)], knots: &[f64], degree: usize) -> Option<Joined> {
    direction(poles, knots, degree, false, 1.0e-3).joined()
}

#[test]
fn coincident_quintic_joins_preserve_polynomial_and_rational_parameterization() {
    let (points, references, knots) = joined_quintics();
    for rational in [false, true] {
        let weights = rational.then(|| {
            references
                .iter()
                .map(|r| 1.0 + f64::from(u32::try_from(r % 3).expect("small residue")) / 4.0)
                .collect::<Vec<_>>()
        });
        let source: Vec<_> = references.iter().map(|&at| points[at]).collect();
        let original =
            NurbsCurve::from_lanes(5, knots.clone(), source.clone(), weights.clone(), false)
                .expect("piecewise quintic source");
        let weighted: Vec<_> = original.weighted_poles().collect();
        let written = curve_joins(&weighted, &knots, 5).expect("the pieces meet");
        assert_eq!(written.knots, [-2.0, 0.0, 3.0, 7.0]);
        assert_eq!(written.multiplicities, [6, 5, 5, 6]);
        assert_eq!(written.poles.len(), 16);
        let values = written.knots;
        let joined_knots: Vec<f64> = values
            .iter()
            .zip(&written.multiplicities)
            .flat_map(|(&t, &count)| std::iter::repeat_n(t, count))
            .collect();
        let stated = |&(pole, factor): &(usize, f64)| (source[pole], weighted[pole].1 * factor);
        let (points, stated_weights): (Vec<_>, Vec<_>) = written.poles.iter().map(stated).unzip();
        let joined = NurbsCurve::from_lanes(
            5,
            joined_knots,
            points,
            weights.map(|_| stated_weights),
            false,
        )
        .expect("C0 quintic joins");
        for t in values
            .into_iter()
            .chain((0..=180).map(|i| -2.0 + f64::from(i) / 20.0))
        {
            let before =
                eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &original, t)
                    .expect("source point")
                    .get();
            let after =
                eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &joined, t)
                    .expect("joined point")
                    .get();
            assert!(before.distance(after) < 1.0e-11);
            if !rational {
                assert!(after.distance(Point3::new(t, t * t, 0.0)) < 1.0e-11);
            }
        }
    }
}

#[test]
fn a_join_of_pieces_apart_has_no_record() {
    let knots = [0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0];
    let line = |x: [f64; 6]| x.map(|x| (Point3::new(x, 0.0, 0.0), 1.0));
    assert!(curve_joins(&line([1.0, 2.0, 2.0, 3.0, 4.0, 5.0]), &knots, 1).is_none());
    let written = curve_joins(&line([1.0, 2.0, 2.0, 3.0, 3.0, 5.0]), &knots, 1);
    let written = written.expect("both joins meet");
    assert_eq!(written.multiplicities, [2, 1, 1, 2]);
    assert_eq!(written.poles, [(0, 1.0), (1, 1.0), (3, 1.0), (5, 1.0)]);
}

#[test]
fn a_join_of_one_point_with_two_weights_scales_the_second_piece() {
    let poles = [(0.0, 1.0), (1.0, 2.0), (1.0, 4.0), (2.0, 6.0)];
    let poles = poles.map(|(x, weight)| (Point3::new(x, 0.0, 0.0), weight));
    let written = curve_joins(&poles, &[0.0, 0.0, 1.0, 1.0, 2.0, 2.0], 1).expect("one curve");
    assert_eq!(written.poles, [(0, 1.0), (1, 1.0), (3, 0.5)]);
}

#[test]
fn periodic_curve_knots_and_poles_remain_in_their_native_convention() {
    let poles = [1.0, 2.0, 2.0, 3.0].map(|x| (Point3::new(x, 0.0, 0.0), 1.0));
    let knots = [0.0, 0.0, 1.0, 1.0, 2.0, 2.0];
    let written = direction(&poles, &knots, 1, true, 0.0).joined();
    let written = written.expect("a periodic direction");
    assert_eq!(written.multiplicities, [2, 2, 2]);
    assert_eq!(written.poles, [0, 1, 2, 3].map(|pole| (pole, 1.0)));
}

#[test]
fn a_spline_has_a_piece_on_each_side_of_a_gap() {
    let poles = [0.0, 1.0, 1.0, 2.0, 5.0, 6.0].map(|x| (Point3::new(x, 0.0, 0.0), 1.0));
    let knots = [0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0];
    let pieces = direction(&poles, &knots, 1, false, 1.0e-3).pieces();
    assert_eq!(pieces, [[0.0, 2.0], [2.0, 3.0]]);
}

/// The value at `t` by the Cox-de Boor recursion, which has a value for each
/// multiplicity.
fn value(knots: &[f64], degree: usize, poles: &[f64], t: f64) -> f64 {
    fn basis(knots: &[f64], index: usize, degree: usize, t: f64) -> f64 {
        if degree == 0 {
            return f64::from(u8::from(knots[index] <= t && t < knots[index + 1]));
        }
        let part = |from: usize, up: bool| {
            let width = knots[from + degree] - knots[from];
            if width == 0.0 {
                return 0.0;
            }
            let share = (t - knots[from]) / width;
            let share = if up { share } else { 1.0 - share };
            share * basis(knots, from, degree - 1, t)
        };
        part(index, true) + part(index + 1, false)
    }
    let each = poles.iter().enumerate();
    each.map(|(index, pole)| pole * basis(knots, index, degree, t))
        .sum()
}

#[test]
fn a_pole_of_no_span_is_left_out_and_the_curve_keeps_its_values() {
    for (runs, poles, written) in [
        // One spare pole at each end, and a join of the same poles.
        (
            vec![(0.0, 4), (1.0, 3), (2.0, 4)],
            vec![9.0, 1.0, 5.0, 2.0, 2.0, 7.0, 3.0, 9.0],
            vec![3, 2, 3],
        ),
        // Two spare poles between the same poles.
        (
            vec![(0.0, 3), (1.0, 5), (2.0, 3)],
            vec![1.0, 5.0, 2.0, 9.0, 9.0, 2.0, 7.0, 3.0],
            vec![3, 2, 3],
        ),
    ] {
        let expand = |values: &[f64], counts: &[usize]| {
            let runs = values.iter().zip(counts);
            runs.flat_map(|(value, count)| vec![*value; *count])
                .collect::<Vec<_>>()
        };
        let (values, counts): (Vec<_>, Vec<_>) = runs.into_iter().unzip();
        let knots = expand(&values, &counts);
        let points = poles.iter().map(|&x| (Point3::new(x, 0.0, 0.0), 1.0));
        let points = points.collect::<Vec<_>>();
        let joined = curve_joins(&points, &knots, 2).expect("one curve");
        assert_eq!(joined.multiplicities, written);
        let short = expand(&joined.knots, &joined.multiplicities);
        let kept = joined.poles.iter().map(|&(row, _)| poles[row]);
        let kept = kept.collect::<Vec<_>>();
        assert_eq!(kept.len() + 3, short.len());
        for t in [0.0, 0.25, 0.75, 1.0, 1.5, 1.9] {
            let (left, right) = (value(&knots, 2, &poles, t), value(&short, 2, &kept, t));
            assert!((left - right).abs() < 1.0e-12, "{t}: {left} {right}");
        }
    }
}

#[test]
fn a_spare_pole_inside_a_jump_joins_nothing() {
    let poles = [1.0, 5.0, 2.0, 9.0, 4.0, 7.0, 3.0].map(|x| (Point3::new(x, 0.0, 0.0), 1.0));
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0];
    assert!(curve_joins(&poles, &knots, 2).is_none());
}

#[test]
fn the_weight_of_a_pole_of_no_span_is_not_read() {
    let poles = [(9.0, -1.0), (1.0, 1.0), (2.0, 1.0)].map(|(x, w)| (Point3::new(x, 0.0, 0.0), w));
    let joined = curve_joins(&poles, &[0.0, 0.0, 0.0, 1.0, 1.0], 1).expect("one curve");
    assert_eq!(joined.poles, [(1, 1.0), (2, 1.0)]);
    let poles = [(1.0, 1.0), (2.0, -1.0)].map(|(x, w)| (Point3::new(x, 0.0, 0.0), w));
    assert!(curve_joins(&poles, &[0.0, 0.0, 1.0, 1.0], 1).is_none());
}
