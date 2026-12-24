// SPDX-License-Identifier: Apache-2.0
//! Each edit keeps the points of the spline, and states the asked parameters.

use super::{HomogeneousSpline, RestrictionError, RANGE_ROUNDING};
use crate::eval::admission::EvaluationAdmission;
use crate::eval::decode::{nurbs_curve_point_at, nurbs_surface_point};
use crate::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::{Point2, Point3};

const EPS_POINT: f64 = 1.0e-12;

fn curve(
    degree: u32,
    knots: &[f64],
    points: &[[f64; 3]],
    weights: Option<&[f64]>,
    periodic: bool,
) -> NurbsCurve {
    NurbsCurve::from_lanes(
        degree,
        knots.to_vec(),
        points
            .iter()
            .map(|[x, y, z]| Point3::new(*x, *y, *z))
            .collect(),
        weights.map(<[f64]>::to_vec),
        periodic,
    )
    .expect("a valid spline")
}

fn at(curve: &NurbsCurve, parameter: f64) -> Point3 {
    nurbs_curve_point_at(EvaluationAdmission::Standard, curve, parameter)
        .expect("the spline has a point")
        .get()
}

/// `part` at each parameter is `source` at the parameter that `source_at` gives.
#[track_caller]
fn assert_follows(
    source: &NurbsCurve,
    part: &NurbsCurve,
    parameters: &[f64],
    source_at: impl Fn(f64) -> f64,
) {
    for &parameter in parameters {
        let gap = at(source, source_at(parameter)).distance(at(part, parameter));
        assert!(gap <= EPS_POINT, "{gap} at {parameter}");
    }
}

#[track_caller]
fn assert_clamped(part: &NurbsCurve, [lo, hi]: [f64; 2]) {
    let degree = usize::try_from(part.degree()).unwrap();
    let knots = part.knots();
    assert!(knots[..=degree].iter().all(|knot| *knot == lo));
    assert!(knots[part.pole_count()..].iter().all(|knot| *knot == hi));
    assert!(!part.periodic());
}

fn rational_quadratic() -> NurbsCurve {
    curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0],
        &[
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [2.0, -1.0, 0.0],
            [4.0, 0.0, 0.0],
        ],
        Some(&[1.0, 0.5, 2.0, 1.0]),
        false,
    )
}

/// A closed cubic with uniform knots over the period `[0, 5]`.
fn periodic_cubic() -> NurbsCurve {
    let ring = [
        [2.0, 0.0, 0.0],
        [1.0, 2.0, 1.0],
        [-1.5, 1.0, 0.0],
        [-1.0, -1.5, 2.0],
        [1.0, -2.0, 0.5],
    ];
    let points = (0..8).map(|index| ring[index % 5]).collect::<Vec<_>>();
    let knots = (-3..=8).map(f64::from).collect::<Vec<_>>();
    curve(3, &knots, &points, None, true)
}

#[test]
fn a_cut_of_a_rational_spline_keeps_its_points() {
    let source = rational_quadratic();
    for range in [[0.25, 1.5], [0.0, 1.0], [1.0, 2.0], [0.3, 0.4], [0.0, 2.0]] {
        let part = source.restricted(range, 0.0).unwrap();
        assert_clamped(&part, range);
        assert_eq!(
            part.weights().map(|lane| lane.len()),
            Some(part.pole_count())
        );
        let samples = [0.0, 0.2, 0.5, 0.9, 1.0].map(|t| range[0] + (range[1] - range[0]) * t);
        assert_follows(&source, &part, &samples, |parameter| parameter);
    }
}

#[test]
fn a_cut_takes_splines_of_degree_zero_and_open_knot_vectors() {
    let constant = curve(
        0,
        &[0.0, 1.0, 2.0],
        &[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]],
        None,
        false,
    );
    let part = constant.restricted([0.5, 1.5], 0.0).unwrap();
    assert_eq!(part.knots().as_slice(), [0.5, 1.0, 1.5]);
    assert_follows(&constant, &part, &[0.75, 1.25], |parameter| parameter);

    let open = curve(
        2,
        &[0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0],
        &[
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [2.0, -1.0, 0.0],
            [4.0, 0.0, 0.0],
        ],
        None,
        false,
    );
    for range in [[1.0, 3.0], [1.25, 2.0], [2.0, 2.75]] {
        let part = open.restricted(range, 0.0).unwrap();
        assert_clamped(&part, range);
        assert_follows(&open, &part, &[range[0], range[1]], |parameter| parameter);
    }
}

#[test]
fn an_end_that_misses_a_knot_by_rounding_is_that_knot() {
    let source = rational_quadratic();
    let over = 2.0_f64.next_up();
    let part = source.restricted([-1.0e-13, over], RANGE_ROUNDING).unwrap();
    assert_clamped(&part, [-1.0e-13, over]);
    assert_eq!(part.control_points(), source.control_points());
    assert!(matches!(
        source.restricted([0.0, over], 0.0),
        Err(RestrictionError::OutsideDomain { .. })
    ));

    // An inner knot makes no span as wide as the rounding.
    let near = 1.0 + 1.0e-13;
    let part = source.restricted([0.0, near], RANGE_ROUNDING).unwrap();
    assert_clamped(&part, [0.0, near]);
    assert_eq!(part.pole_count(), 3);
    assert_eq!(source.restricted([0.0, near], 0.0).unwrap().pole_count(), 4);

    // A range that is narrower than the slack keeps its own ends.
    let narrow = [1.0 - 1.0e-13, 1.0 + 1.0e-13];
    assert_clamped(&source.restricted(narrow, 1.0e-9).unwrap(), narrow);
}

#[test]
fn an_end_at_a_break_takes_the_value_from_inside_the_range() {
    let broken = curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [5.0, 0.0, 0.0],
        ],
        None,
        false,
    );
    let last = |range| {
        let points = broken.restricted(range, 0.0).unwrap().control_points();
        [points[0].x, points[points.len() - 1].x]
    };
    assert_eq!(last([0.0, 1.0]), [0.0, 2.0]);
    assert_eq!(last([1.0, 2.0]), [3.0, 5.0]);
    let through = broken.restricted([0.5, 1.5], 0.0).unwrap();
    assert_eq!(
        through.knots().as_slice(),
        [0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.5, 1.5, 1.5]
    );
}

#[test]
fn a_cut_at_a_full_knot_keeps_the_poles_of_the_spans_inside() {
    let knots = [0.0, 1.0, 2.0, 3.0].map(|knot| [knot; 6]).concat();
    let points = (0..18_i32)
        .map(|index| [f64::from(index), f64::from(index) * 2.0, 0.0])
        .collect::<Vec<_>>();
    let source = curve(5, &knots, &points, None, false);
    let part = source.restricted([1.0, 3.0], 0.0).unwrap();
    assert_clamped(&part, [1.0, 3.0]);
    assert_eq!(part.control_points(), source.control_points()[6..]);
}

#[test]
fn a_periodic_spline_is_cut_in_every_period_and_across_its_seam() {
    let source = periodic_cubic();
    for range in [
        [0.5, 4.25],
        [3.5, 6.75],
        [4.0, 9.0],
        [-7.25, -3.5],
        [5.0, 8.0],
        [12.5, 17.5],
        [0.0, 5.0],
        [7.0, 7.0 + 1.0e-13],
        [10.0, 10.0 + 1.0e-13],
        [-3.0, -3.0 + 1.0e-13],
        [10.0 - 1.0e-13, 10.0],
        [10.0 - 1.0e-13, 10.0 + 1.0e-13],
    ] {
        let part = source.restricted(range, RANGE_ROUNDING).unwrap();
        assert_clamped(&part, range);
        let samples = (0..=16)
            .map(|step| range[0] + (range[1] - range[0]) * f64::from(step) / 16.0)
            .collect::<Vec<_>>();
        assert_follows(&source, &part, &samples, |t| t.rem_euclid(5.0));
        // The seam is a knot with fewer copies than a break has.
        let degree = usize::try_from(part.degree()).unwrap();
        assert!(part.knots()[degree + 1..part.pole_count()]
            .chunk_by(|a, b| a == b)
            .all(|run| run.len() <= degree));
    }
    assert!(matches!(
        source.restricted([1.0, 6.5], RANGE_ROUNDING),
        Err(RestrictionError::ExceedsPeriod { .. })
    ));
}

#[test]
fn a_short_range_of_a_clamped_periodic_spline_keeps_its_points() {
    let whole = periodic_cubic()
        .restricted([0.0, 5.0], RANGE_ROUNDING)
        .unwrap();
    let mut source = HomogeneousSpline::from(&whole);
    source.periodic = true;
    let source = source.into_curve().unwrap();
    assert!(source.periodic());
    for start in [7.0, 10.0, -3.0, -5.0] {
        let range = [start, start + 1.0e-13];
        let part = source.restricted(range, RANGE_ROUNDING).unwrap();
        assert_clamped(&part, range);
        assert_follows(&source, &part, &range, |t| t.rem_euclid(5.0));
    }
}

#[test]
fn a_periodic_curve_is_clamped_across_its_seam() {
    let points = [
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.5),
        Point3::new(-1.0, 0.0, 0.0),
        Point3::new(0.0, -1.0, -0.5),
    ];
    let poles = points
        .iter()
        .chain(&points[..2])
        .copied()
        .collect::<Vec<_>>();
    let knots = (0..9).map(f64::from).collect::<Vec<_>>();
    let periodic =
        NurbsCurve::from_lanes(2, knots, poles, None, true).expect("periodic curve fixture");
    let range = [5.0, 7.0];
    let clamped = periodic
        .restricted(range, RANGE_ROUNDING)
        .expect("the range spans one period");
    assert_eq!(clamped.knots().first(), Some(&range[0]));
    assert_eq!(clamped.knots().last(), Some(&range[1]));
    for step in 0..=8 {
        let parameter = range[0] + (range[1] - range[0]) * f64::from(step) / 8.0;
        let wrapped = if parameter > 6.0 {
            parameter - 4.0
        } else {
            parameter
        };
        let expected = at(&periodic, wrapped);
        let actual = at(&clamped, parameter);
        assert!(actual.distance(expected) <= 1e-9, "{parameter}");
    }
}

/// The B-spline basis function `index` of `degree` over `knots` at
/// `parameter`, from its recursive definition.
fn basis(knots: &[f64], index: usize, degree: usize, parameter: f64) -> f64 {
    if degree == 0 {
        return f64::from(knots[index] <= parameter && parameter < knots[index + 1]);
    }
    let ratio = |part: f64, width: f64| if width > 0.0 { part / width } else { 0.0 };
    let end = index + degree;
    ratio(parameter - knots[index], knots[end] - knots[index])
        * basis(knots, index, degree - 1, parameter)
        + ratio(
            knots[end + 1] - parameter,
            knots[end + 1] - knots[index + 1],
        ) * basis(knots, index + 1, degree - 1, parameter)
}

#[test]
fn a_clamped_range_keeps_the_points_of_the_spline() {
    for (degree, knots) in [
        (1, vec![0.0, 0.0, 0.3, 0.7, 1.0, 1.0]),
        (
            2,
            vec![0.0, 0.0, 0.0, 0.1, 0.4, 0.4, 0.45, 0.9, 1.0, 1.0, 1.0],
        ),
        (
            3,
            vec![
                0.0, 0.0, 0.0, 0.0, 0.2, 0.3, 0.3, 0.3, 0.55, 0.6, 0.6, 0.8, 1.0, 1.0, 1.0, 1.0,
            ],
        ),
        (3, (0..14).map(|knot| 0.1 * f64::from(knot)).collect()),
    ] {
        let poles = (0..knots.len() - degree - 1)
            .map(|index| {
                let at = f64::from(u32::try_from(index).expect("a small index"));
                [at.sin(), (1.3 * at).cos(), 0.7 * at, 1.0 + 0.1 * at.sin()]
            })
            .collect();
        let spline = HomogeneousSpline::new(
            u32::try_from(degree).expect("a small degree"),
            knots,
            poles,
            true,
        )
        .expect("a valid spline");
        let [start, end] = spline.domain();
        let mut breaks = spline.knots.clone();
        breaks.retain(|knot| start <= *knot && *knot <= end);
        breaks.dedup();
        assert!(breaks.len() > 2);
        let middles: Vec<f64> = breaks
            .windows(2)
            .map(|pair| f64::midpoint(pair[0], pair[1]))
            .collect();
        breaks.extend(middles);
        breaks.sort_by(f64::total_cmp);
        let point = |spline: &HomogeneousSpline, parameter: f64| -> [f64; 4] {
            std::array::from_fn(|lane| {
                (0..spline.poles.len())
                    .map(|index| {
                        basis(&spline.knots, index, degree, parameter) * spline.poles[index][lane]
                    })
                    .sum()
            })
        };
        for (at, &lo) in breaks.iter().enumerate() {
            for &hi in &breaks[at + 1..] {
                let piece = spline
                    .restricted([lo, hi], 0.0)
                    .expect("a range of the domain");
                assert_eq!(piece.domain(), [lo, hi], "degree {degree}");
                for share in [0.0, 0.2, 0.5, 0.9] {
                    let parameter = lo + share * (hi - lo);
                    let (expected, found) = (point(&spline, parameter), point(&piece, parameter));
                    assert!(
                        (0..4).all(|lane| (expected[lane] - found[lane]).abs() <= 1e-12),
                        "degree {degree}, [{lo}, {hi}] at {parameter}: {found:?} for {expected:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_range_without_a_part_is_refused_by_its_cause() {
    let source = rational_quadratic();
    for range in [
        [1.0, 1.0],
        [1.5, 0.5],
        [0.0, f64::NAN],
        [f64::NEG_INFINITY, 1.0],
    ] {
        assert!(matches!(
            source.restricted(range, 0.0),
            Err(RestrictionError::Empty { .. })
        ));
    }
    assert!(matches!(
        source.restricted([-0.5, 1.0], RANGE_ROUNDING),
        Err(RestrictionError::OutsideDomain { .. })
    ));
    // The period of this spline is wider than the finite numbers.
    let endless = curve(
        1,
        &[-1.0e308, -1.0e308, 1.0e308, 1.0e308],
        &[[1.0, 0.0, 0.0]; 2],
        None,
        true,
    );
    assert!(matches!(
        endless.restricted([1.5e308, 1.6e308], RANGE_ROUNDING),
        Err(RestrictionError::OutsideDomain { .. })
    ));
    let open = curve(
        1,
        &[0.0, 0.0, 1.0, 1.0],
        &[[0.0; 3], [1.0, 0.0, 0.0]],
        None,
        true,
    );
    assert!(matches!(
        open.restricted([0.5, 1.5], RANGE_ROUNDING),
        Err(RestrictionError::OpenSeam { gap }) if gap == 1.0
    ));
}

/// Scaling all weights keeps the points of a raised spline whose weighted
/// coordinates overflow.
#[test]
fn audit_regression_degree_elevation_normalizes_large_common_weights() {
    let line = |weight| {
        curve(
            1,
            &[0., 0., 1., 1.],
            &[[1e200, 0., 0.], [1e200, 1., 0.]],
            Some(&[weight, weight]),
            false,
        )
    };
    for degree in [1, 2] {
        let normalized = raised(&line(1.), degree);
        let rescaled = raised(&line(1e200), degree);
        for (a, b) in normalized
            .control_points()
            .iter()
            .zip(rescaled.control_points())
        {
            assert!((a.x / b.x - 1.).abs() <= 8. * f64::EPSILON);
            assert!((a.y - b.y).abs() <= 8. * f64::EPSILON);
        }
    }
}

#[test]
fn a_higher_degree_keeps_active_spans_and_breaks() {
    let open = curve(
        2,
        &[-1.0, -1.0, 0.0, 1.0, 2.0, 2.0],
        &[[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]],
        None,
        false,
    );
    let points = (0..6).map(|x| [f64::from(x), 0.0, 0.0]).collect::<Vec<_>>();
    let broken = curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        &points,
        None,
        false,
    );
    for (source, end) in [(open, 1.0), (broken, 2.0), (rational_quadratic(), 2.0)] {
        for degree in [2, 3, 5] {
            let raised = HomogeneousSpline::from(&source)
                .elevated(degree)
                .unwrap()
                .into_curve()
                .unwrap();
            assert_eq!(raised.degree(), degree);
            assert_clamped(&raised, [0.0, end]);
            let samples = [0.0, 0.125, 0.25, 0.5, 0.625, 0.875, 1.0].map(|t| end * t);
            assert_follows(&source, &raised, &samples, |parameter| parameter);
        }
    }
    let raised = HomogeneousSpline::from(&rational_quadratic());
    assert!(raised.elevated(1).is_none());
}

#[test]
fn a_higher_degree_of_a_long_spline_takes_linear_time() {
    let spans = 1_u32 << 14;
    let mut knots = vec![0.0; 4];
    knots.extend((1..spans).map(f64::from));
    knots.extend([f64::from(spans); 4]);
    let points = (0..spans + 3)
        .map(|index| [f64::from(index), (f64::from(index) * 0.5).sin(), 0.0])
        .collect::<Vec<_>>();
    let source = curve(3, &knots, &points, None, false);
    let raised = HomogeneousSpline::from(&source).elevated(4).unwrap();
    assert_eq!(
        raised.poles().len(),
        usize::try_from(4 * spans + 1).unwrap()
    );
    assert_eq!(raised.knots().len(), raised.poles().len() + 5);
}

fn raised(source: &NurbsCurve, degree: u32) -> NurbsCurve {
    HomogeneousSpline::from(source)
        .elevated(degree)
        .unwrap()
        .into_curve()
        .unwrap()
}

#[test]
fn a_higher_degree_keeps_domain_ends_that_are_not_zero() {
    let interval = [-29.063_334_917_342_4, 2.000_000_000_000_02];
    let line = curve(
        1,
        &[interval[0], interval[0], interval[1], interval[1]],
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
        None,
        false,
    );
    let raised = raised(&line, 3);
    assert_eq!(&raised.knots()[..4], &[interval[0]; 4]);
    assert_eq!(&raised.knots()[4..], &[interval[1]; 4]);
}

#[test]
fn a_higher_degree_of_a_linear_spline_takes_all_its_spans() {
    let still = curve(
        1,
        &[0.5, 0.5, 1.5, 2.5, 2.5],
        &[[1.0, 2.0, 3.0]; 3],
        None,
        false,
    );
    let higher = raised(&still, 3);
    assert_eq!(higher.degree(), 3);
    assert_follows(&still, &higher, &[2.0], |parameter| parameter);
}

#[test]
fn a_higher_degree_of_a_piecewise_constant_spline_is_one_curve_where_it_does_not_jump() {
    let still = curve(0, &[0.0, 1.0, 2.0], &[[1.0, 2.0, 3.0]; 2], None, false);
    let higher = raised(&still, 2);
    assert_eq!(higher.pole_count(), 5);
    assert_follows(&still, &higher, &[0.25, 0.75, 1.25, 1.75], |t| t);
}

#[test]
fn a_higher_degree_of_a_rational_line_takes_the_blended_weight() {
    let line = curve(
        1,
        &[0.0, 0.0, 1.0, 1.0],
        &[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        Some(&[1.0, 3.0]),
        false,
    );
    let raised = raised(&line, 2);
    assert_follows(&line, &raised, &[0.25], |parameter| parameter);
    assert_eq!(raised.control_points()[1], Point3::new(1.5, 0.0, 0.0));
    assert_eq!(raised.pole_rows().weights(), Some(vec![1.0, 2.0, 3.0]));
}

#[test]
fn a_higher_degree_keeps_the_points_of_a_rational_spline_over_two_spans() {
    let source = curve(
        2,
        &[0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        &[
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [2.0, -1.0, 0.0],
            [3.0, 0.0, 0.0],
        ],
        Some(&[1.0, 2.0, 1.0, 3.0]),
        false,
    );
    let raised = raised(&source, 3);
    assert_eq!(raised.weights().map(|weights| weights.len()), Some(7));
    assert_follows(&source, &raised, &[0.0, 0.125, 0.5, 0.75, 1.0], |t| t);
}

#[test]
fn an_appended_spline_keeps_its_points_and_takes_the_weight_of_the_joint() {
    let source = rational_quadratic();
    let part = |range| HomogeneousSpline::from(&source).restricted(range, 0.0);
    let mut joined = part([0.0, 1.0]).unwrap();
    let mut next = part([1.0, 2.0]).unwrap().starting_at(40.0);
    for lane in next.poles_mut().iter_mut().flatten() {
        *lane *= 8.0;
    }
    joined.append(next).unwrap();
    assert_eq!(joined.domain(), [0.0, 2.0]);
    let joined = joined.into_curve().unwrap();
    assert_eq!(
        joined.knots().as_slice(),
        [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0]
    );
    assert_follows(&source, &joined, &[0.0, 0.5, 1.0, 1.25, 2.0], |t| t);
}

#[test]
fn an_appended_spline_takes_a_weight_ratio_outside_the_number_range() {
    let segment = |x: f64, weight: f64| {
        HomogeneousSpline::from(&curve(
            1,
            &[0.0, 0.0, 1.0, 1.0],
            &[[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0]],
            Some(&[weight, weight]),
            false,
        ))
    };
    let mut joined = segment(0.0, 1e200);
    joined.append(segment(1.0, 1e-200)).unwrap();
    let joined = joined.without_equal_weights();
    assert_eq!(
        joined.points().map(|point| point.x).collect::<Vec<_>>(),
        [0.0, 1.0, 2.0]
    );
    assert_eq!(joined.into_curve().unwrap().weights(), None);
}

#[test]
fn splines_of_unequal_degree_do_not_append() {
    let mut joined = HomogeneousSpline::from(&rational_quadratic());
    let kept = joined.clone();
    let line = HomogeneousSpline::line(
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(5.0, 0.0, 0.0),
        [0.0, 1.0],
    );
    assert!(joined.append(line).is_none());
    assert_eq!(joined, kept);
}

#[test]
fn poles_whose_weighted_coordinates_overflow_keep_their_points() {
    let source = curve(
        1,
        &[0.0, 0.0, 1.0, 1.0],
        &[[1.0e200, 0.0, 0.0], [2.0e200, 0.0, 0.0]],
        Some(&[1.0e200, 2.0e200]),
        false,
    );
    let back = HomogeneousSpline::from(&source).into_curve().unwrap();
    for (actual, expected) in back.control_points().iter().zip(source.control_points()) {
        assert!((actual.x / expected.x - 1.0).abs() <= EPS_POINT);
    }
    let weights = back.weights().unwrap();
    assert_eq!(weights[1].get(), 2.0 * weights[0].get());
}

#[test]
fn a_reversed_spline_runs_back_over_its_domain() {
    let source = rational_quadratic();
    let reversed = HomogeneousSpline::from(&source)
        .reversed()
        .into_curve()
        .unwrap();
    assert_follows(&source, &reversed, &[0.0, 0.25, 1.0, 1.75, 2.0], |t| {
        2.0 - t
    });
}

#[test]
fn a_parameter_curve_passes_through_the_plane_spline() {
    let source = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
        vec![
            Point2::new(0.0, 1.0),
            Point2::new(2.0, 3.0),
            Point2::new(4.0, 3.0),
        ],
        Some(vec![1.0, 2.0, 4.0]),
        false,
    )
    .unwrap();
    let spline = HomogeneousSpline::from(&source);
    assert_eq!(spline.poles()[1], [4.0, 6.0, 0.0, 2.0]);
    assert_eq!(spline.into_pcurve().unwrap(), source);
}

fn rational_surface() -> NurbsSurface {
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            (0..4)
                .map(|u| {
                    (0..3)
                        .map(|v| Point3::new(f64::from(u), f64::from(v), f64::from(u * v)))
                        .collect()
                })
                .collect(),
            Some(vec![
                vec![1.0, 1.5, 1.0],
                vec![2.0, 1.0, 0.5],
                vec![1.0, 2.0, 1.0],
                vec![0.5, 1.0, 2.0],
            ]),
        ),
        true,
    )
    .unwrap()
}

#[test]
fn a_cut_of_a_rational_surface_keeps_its_points_and_its_normal() {
    let source = rational_surface();
    let (whole_u, whole_v) = ([0.0, 1.0], [0.0, 1.0]);
    for (u_range, v_range) in [
        (Some([0.2, 0.8]), Some([0.1, 0.9])),
        (Some([0.2, 0.8]), None),
        (None, Some([0.1, 0.9])),
    ] {
        let part = source.restricted(u_range, v_range, 0.0).unwrap();
        assert!(part.normal_reversed());
        assert!(part.weights().is_some());
        let [u0, u1] = u_range.unwrap_or(whole_u);
        let [v0, v1] = v_range.unwrap_or(whole_v);
        assert_eq!(
            [part.u_knots()[2], part.u_knots()[part.u_count()]],
            [u0, u1]
        );
        assert_eq!(
            [part.v_knots()[2], part.v_knots()[part.v_count()]],
            [v0, v1]
        );
        for u in [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| u0 + (u1 - u0) * t) {
            for v in [0.0, 0.4, 0.7, 1.0].map(|t| v0 + (v1 - v0) * t) {
                let before = nurbs_surface_point(EvaluationAdmission::Standard, &source, u, v);
                let after = nurbs_surface_point(EvaluationAdmission::Standard, &part, u, v);
                let gap = before.unwrap().get().distance(after.unwrap().get());
                assert!(gap <= EPS_POINT, "{gap} at {u}, {v}");
            }
        }
    }
    assert_eq!(source.restricted(None, None, 0.0).unwrap(), source);
    for (u_range, v_range) in [
        ([0.0, 1.1], whole_v),
        (whole_u, [-0.1, 1.0]),
        ([0.4, 0.4], whole_v),
    ] {
        assert!(source
            .restricted(Some(u_range), Some(v_range), RANGE_ROUNDING)
            .is_err());
    }
}
