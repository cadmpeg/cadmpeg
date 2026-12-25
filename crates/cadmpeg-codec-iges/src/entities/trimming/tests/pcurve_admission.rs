// SPDX-License-Identifier: Apache-2.0

use super::super::restricted_pcurve_spans;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;

/// A clamped quadratic pcurve with `count` controls, control `i` at `u = i`,
/// and a knot at every integer.
fn unit_interval_quadratic(count: u32) -> PcurveNurbs {
    let mut knots = vec![0.0; 3];
    knots.extend((1..count - 2).map(f64::from));
    knots.extend([f64::from(count - 2); 3]);
    let points = (0..count)
        .map(|index| Point2::new(f64::from(index), 0.0))
        .collect();
    PcurveNurbs::from_lanes(2, knots, points, None, false).unwrap()
}

#[test]
fn pcurve_spans_of_a_long_pcurve_insert_each_knot_near_its_span() {
    let count = 1_u32 << 17;
    let spans =
        restricted_pcurve_spans(&unit_interval_quadratic(count), [0.0, f64::from(count - 2)])
            .unwrap();
    assert_eq!(spans.len(), usize::try_from(count - 2).unwrap());
    assert_eq!(
        spans[1].controls,
        [
            [1.5, 0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
            [2.5, 0.0, 0.0, 1.0]
        ]
    );
}

#[test]
fn pcurve_many_internal_knots_split_into_one_span_per_knot_interval() {
    const CONTROL_COUNT: u32 = 1000;
    let spans = restricted_pcurve_spans(
        &unit_interval_quadratic(CONTROL_COUNT),
        [0.0, f64::from(CONTROL_COUNT - 2)],
    )
    .unwrap();
    assert_eq!(spans.len(), usize::try_from(CONTROL_COUNT - 2).unwrap());
    assert_eq!(spans.first().unwrap().controls[0], [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(
        spans.last().unwrap().controls[2],
        [f64::from(CONTROL_COUNT - 1), 0.0, 0.0, 1.0]
    );
}

#[test]
fn a_pcurve_has_no_spans_over_an_empty_reversed_or_outside_range() {
    let nurbs = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
        vec![
            Point2::new(0.0, 0.5),
            Point2::new(3.0, 0.9),
            Point2::new(3.0, 0.1),
        ],
        None,
        false,
    )
    .unwrap();
    for range in [
        [0.5, 0.5],
        [0.75, 0.25],
        [-0.5, 0.5],
        [0.5, 1.5],
        [1.5, 1.5],
        [f64::NAN, 0.5],
    ] {
        assert!(
            restricted_pcurve_spans(&nurbs, range).is_none(),
            "{range:?}"
        );
    }
    assert_eq!(
        restricted_pcurve_spans(&nurbs, [0.5, 1.0]).unwrap().len(),
        1
    );
}

#[test]
fn a_pcurve_with_a_weight_that_is_not_positive_has_no_spans() {
    let nurbs = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        Some(vec![1.0, -1.0]),
        false,
    )
    .unwrap();
    assert!(restricted_pcurve_spans(&nurbs, [0.0, 0.25]).is_none());
}
