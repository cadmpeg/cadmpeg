// SPDX-License-Identifier: Apache-2.0
//! The keypoint selector `0x100` as an extreme point of a curve (§5.5).
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, Planar, SketchRelation};

use super::projected::{
    keypoint_body, line_proxy, reading, related, witness, Reading, ARC, LINE, PROXY_ID,
};
use super::projected_dimensions::{
    assert_point, assert_witness_point, both_orders, dimension, distance, split, Form, ALIGNED,
    CURRENT, CURVE, DIM, DIMENSION, FIRST, HORIZONTAL, LINEAR, SLOPED, VERTICAL,
};
use super::sketch_dimensions::charges;
use super::{arc_body, assert_checks, build_doc, circle_body, line_body, put_u32, FRAC_PI_2};
use crate::loss::SolidEdgeLossCode;
use crate::test_support::{decode, spline_body};

const EXTREME: u32 = 0x100;
const ROUND: u32 = 201;
const CIRCLE: &str = "CLSID_JCircle2d";

type Curve = (&'static str, Vec<u8>);

/// A circle about (20, 10) mm with the radius 4 mm.
fn circle() -> Curve {
    (CIRCLE, circle_body(0.02, 0.01, 0.004))
}

/// The half of [`circle`] with the larger x.
fn right_arc() -> Curve {
    let body = arc_body(0.02, 0.01, 0.004, 1, -FRAC_PI_2, FRAC_PI_2);
    (ARC, body)
}

/// The half of [`circle`] with the smaller x, stored clockwise.
fn left_arc() -> Curve {
    let body = arc_body(0.02, 0.01, 0.004, 0, -FRAC_PI_2, FRAC_PI_2);
    (ARC, body)
}

fn spline() -> Curve {
    let poles = [[0.024, 0.01], [0.022, 0.02], [0.03, 0.03]];
    (
        "CLSID_JBspCurve2d",
        spline_body(&poles, &[(3, 0.0), (3, 1.0)]),
    )
}

/// The curve [`ROUND`], a line and one relation.
fn sketch(
    line: [f64; 4],
    (round, body): Curve,
    (class, relation): (&'static str, Vec<u8>),
) -> DecodeResult {
    let [u0, v0, u1, v1] = line;
    decode(build_doc(
        &[CURVE, ROUND, DIMENSION],
        vec![
            (CURVE, LINE, line_body(u0, v0, u1, v1)),
            (ROUND, round, body),
            (DIMENSION, class, relation),
        ],
    ))
}

fn extreme_assumed(result: &DecodeResult) -> bool {
    charges(result, SolidEdgeLossCode::SketchExtremePointAssumed)
}

/// The start (1, 3) mm of the line is 19 mm along x and 7 mm along y from the
/// centre.
#[test]
fn an_axis_distance_to_an_extreme_point_states_the_center() {
    let line = [0.001, 0.003, 0.005, -0.002];
    for round in [circle(), right_arc(), left_arc()] {
        for operands in [
            [(CURVE, FIRST), (ROUND, EXTREME)],
            [(ROUND, EXTREME), (CURVE, FIRST)],
        ] {
            let state = |orientation, value| {
                let body = dimension(CURRENT, (LINEAR, orientation), operands, value, 0);
                sketch(line, round.clone(), (DIM, body))
            };
            for (orientation, value, axis) in [
                (VERTICAL, 0.007, DistanceAxis::Vertical),
                (HORIZONTAL, 0.019, DistanceAxis::Horizontal),
            ] {
                let result = state(orientation, value);
                let (stated, length, [a, b]) = distance(&result);
                assert_eq!(stated, axis);
                assert!((length - value * 1000.0).abs() < 1e-9);
                assert_point(&result, a, [1.0, 3.0]);
                assert_point(&result, b, [20.0, 10.0]);
                assert!(extreme_assumed(&result));
            }
            for (orientation, value) in [
                (HORIZONTAL, 0.023),
                (HORIZONTAL, 0.015),
                (VERTICAL, 0.011),
                (VERTICAL, 0.003),
                (ALIGNED, 0.019_f64.hypot(0.007)),
                (ALIGNED, 0.023_f64.hypot(0.007)),
                (ALIGNED | VERTICAL, 0.019_f64.hypot(0.007)),
            ] {
                let result = state(orientation, value);
                assert_eq!(reading(&result), Reading::Unread, "{orientation} {value}");
                assert!(!extreme_assumed(&result));
            }
        }
    }
}

/// The point indices `1` and `0` of the arc select its start (20, 6) mm and its
/// centre (20, 10) mm.
#[test]
fn an_extreme_point_that_gives_the_value_charges_another_point_index() {
    const END: u32 = 0x2;
    let (start, center) = ([20.0, 6.0], [20.0, 10.0]);
    let level = [0.0, 0.0, 0.01, 0.0];
    // The end of this line is as far from the start of the arc as from the centre.
    let between = [0.0, 0.0, 0.01, 0.008];
    let (low, high) = ([10.0, 0.0], [10.0, 8.0]);
    let diagonal = 0.01_f64.hypot(0.002);
    for (line, orientation, value, arc_index, points, assumed) in [
        (level, HORIZONTAL, 0.01, 1, [low, start], true),
        (level, HORIZONTAL, 0.01, 0, [low, center], false),
        (level, VERTICAL, 0.006, 1, [low, start], false),
        (between, VERTICAL, 0.002, 1, [start, high], true),
        (between, ALIGNED, diagonal, 1, [high, start], false),
    ] {
        let operands = [(CURVE, END), (ROUND, EXTREME)];
        let mut body = dimension((112, 38), (LINEAR, orientation), operands, value, 0);
        body[17 - 8] = u8::from(orientation != ALIGNED);
        put_u32(&mut body, 116 + 18, 1);
        put_u32(&mut body, 116 + 38 + 18, arc_index);
        let result = sketch(line, right_arc(), (DIM, body));
        let (_, length, [a, b]) = distance(&result);
        assert!((length - value * 1000.0).abs() < 1e-9);
        assert_point(&result, a, points[0]);
        assert_point(&result, b, points[1]);
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SketchDimensionPointsAssumed),
            assumed,
            "{orientation} {value} {arc_index}"
        );
        assert!(!extreme_assumed(&result));
        assert_checks(&result);
    }
}

#[test]
fn the_selector_on_a_line_or_a_spline_is_unread() {
    let line = [0.001, 0.003, 0.005, -0.002];
    // The start of the spline is 7 mm from the start of the line along y.
    let other = (LINE, line_body(0.024, 0.01, 0.03, 0.03));
    for curve in [spline(), other] {
        let operands = [(CURVE, FIRST), (ROUND, EXTREME)];
        let body = dimension(CURRENT, (LINEAR, VERTICAL), operands, 0.007, 0);
        let result = sketch(line, curve, (DIM, body));
        assert_eq!(reading(&result), Reading::Unread);
        assert!(!extreme_assumed(&result));
    }
}

/// The distance from the sketch line that the reference word names.
fn from_line(form: Form, line: [f64; 4], value: f64) -> DecodeResult {
    let operands = [(CURVE, 0), (ROUND, EXTREME)];
    let body = dimension(form, (LINEAR, ALIGNED), operands, value, CURVE);
    sketch(line, circle(), (DIM, body))
}

#[test]
fn a_reference_line_along_an_axis_measures_to_the_center() {
    let level = [0.0, 0.003, 0.008, 0.003];
    let upright = [0.001, 0.0, 0.001, 0.005];
    // The line through the origin with the slope 3/4 is 4 mm from the centre.
    let slanted = [0.0, 0.0, 0.008, 0.006];
    for (form, by_reference) in [((92, 30), false), ((100, 38), true), (CURRENT, true)] {
        for (line, value) in [(level, 0.007), (upright, 0.019)] {
            let result = from_line(form, line, value);
            let (axis, _, [_, center]) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned);
            assert_point(&result, center, [20.0, 10.0]);
            assert!(extreme_assumed(&result));
            assert_eq!(
                charges(&result, SolidEdgeLossCode::SketchDimensionReferenceAssumed),
                by_reference
            );
        }
        for (line, value) in [(level, 0.011), (upright, 0.023), (slanted, 0.004)] {
            let result = from_line(form, line, value);
            assert_eq!(reading(&result), Reading::Unread);
            assert!(!extreme_assumed(&result));
        }
    }
}

/// The distance between [`right_arc`] and a projected line, whose first point is
/// selected.
fn to_projected(
    projected: [f64; 4],
    orientation: u8,
    value: f64,
    reference: u32,
) -> [DecodeResult; 2] {
    let (class, arc) = right_arc();
    both_orders(EXTREME, FIRST).map(|operands| {
        let body = dimension(CURRENT, (LINEAR, orientation), operands, value, reference);
        let curves = vec![(CURVE, class, arc.clone())];
        related(curves, (DIM, body), line_proxy(projected))
    })
}

#[test]
fn a_projected_line_along_an_axis_measures_to_the_center_of_the_arc() {
    let level = [0.001, 0.003, 0.009, 0.003];
    for (orientation, reference) in [(VERTICAL, 0), (VERTICAL, PROXY_ID), (HORIZONTAL, PROXY_ID)] {
        for result in to_projected(level, orientation, 0.007, reference) {
            let (axis, length, operands) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned);
            assert!((length - 7.0).abs() < 1e-9);
            let (line, center) = split(operands);
            assert!(witness(line).point.is_none());
            assert_point(&result, center, [20.0, 10.0]);
            assert!(extreme_assumed(&result));
        }
    }
    // From the centre to the line of SLOPED.
    let slanted = 0.003 / 5.0_f64.sqrt();
    for (line, orientation, value) in [
        (level, HORIZONTAL, 0.007),
        (level, ALIGNED, 0.007),
        (level, VERTICAL, 0.011),
        (level, HORIZONTAL, 0.023),
        (SLOPED, VERTICAL, slanted),
    ] {
        for result in to_projected(line, orientation, value, 0) {
            assert_eq!(reading(&result), Reading::Unread, "{orientation} {value}");
            assert!(!extreme_assumed(&result));
        }
    }
}

/// The first point of the projected line is at (1, 2) mm.
#[test]
fn a_projected_point_measures_to_the_center_of_the_arc_along_an_axis() {
    for (orientation, value, axis) in [
        (VERTICAL, 0.008, DistanceAxis::Vertical),
        (HORIZONTAL, 0.019, DistanceAxis::Horizontal),
    ] {
        for result in to_projected(SLOPED, orientation, value, 0) {
            let (stated, _, operands) = distance(&result);
            assert_eq!(stated, axis);
            let (projected, center) = split(operands);
            assert_witness_point(projected, [1.0, 2.0]);
            assert_point(&result, center, [20.0, 10.0]);
            assert!(extreme_assumed(&result));
        }
    }
}

/// A line that starts at `(u, v)` mm and shares that point with the selector
/// `0x100` of `curve`, in both stored orders.
fn shared(curve: &Curve, [u, v]: [f64; 2]) -> [DecodeResult; 2] {
    let line = [u / 1000.0, v / 1000.0, 0.05, 0.06];
    let (first, second) = ((CURVE, FIRST), (ROUND, EXTREME));
    [[first, second], [second, first]].map(|points| {
        let relation = ("CLSID_JKeyPoint2d", keypoint_body(points));
        sketch(line, curve.clone(), relation)
    })
}

fn entity(operand: &Operand<Planar>) -> &SketchEntityId {
    let Operand::Entity(id) = operand else {
        panic!("the operand is not a sketch entity")
    };
    id
}

#[test]
fn a_shared_extreme_point_is_on_the_curve_at_the_height_of_the_center() {
    let (left, right) = ([16.0, 10.0], [24.0, 10.0]);
    for (curve, at) in [
        (circle(), left),
        (circle(), right),
        (left_arc(), left),
        (right_arc(), right),
    ] {
        for result in shared(&curve, at) {
            assert_checks(&result);
            assert!(extreme_assumed(&result));
            assert!(!charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
            let constraints = &result.ir().design.sketch_constraints;
            assert_eq!(constraints.len(), 2);
            let mut on_curve = None;
            let mut level = None;
            for constraint in constraints {
                match &constraint.relation {
                    SketchRelation::Coincident { a, b } => on_curve = Some((a, b)),
                    SketchRelation::Horizontal { a, b: Some(b) } => level = Some((a, b)),
                    other => panic!("unexpected relation {other:?}"),
                }
            }
            let (point, on) = on_curve.unwrap();
            let (level_point, center) = level.unwrap();
            assert_eq!(entity(point), entity(level_point));
            assert_point(&result, point, at);
            assert_point(&result, center, [20.0, 10.0]);
            assert!(entity(on).as_str().ends_with(&format!("#{ROUND}")));
        }
    }
}

#[test]
fn a_shared_point_that_is_at_no_extreme_point_of_the_curve_is_unread() {
    for (curve, at) in [
        // The top of the curve.
        (circle(), [20.0, 14.0]),
        (right_arc(), [20.0, 14.0]),
        // A point in the circle.
        (circle(), [22.0, 10.0]),
        // The arc does not reach the extreme point.
        (left_arc(), [24.0, 10.0]),
        (right_arc(), [16.0, 10.0]),
        // Both extreme points are within the tolerance.
        ((CIRCLE, circle_body(0.02, 0.01, 0.000_002)), [20.0, 10.0]),
        // The start of the spline.
        (spline(), [24.0, 10.0]),
    ] {
        for result in shared(&curve, at) {
            assert_eq!(reading(&result), Reading::Unread, "{at:?}");
            assert!(!extreme_assumed(&result));
        }
    }
}
