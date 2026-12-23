// SPDX-License-Identifier: Apache-2.0
//! Elliptical arc members (`docs/formats/solidedge.md` §5.2).

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

use super::{codes, curves, decode, messages, EPS_MM, EXTRUDE, XY};
use crate::test_support::{extent_document, Member2d, Slot, Slots};

const ASSUMED: &str = "sketch.elliptical-arc-assumed";

fn with_arc(values: [f64; 7], direction: u8) -> DecodeResult {
    decode(extent_document(
        EXTRUDE,
        &XY,
        &[Member2d::EllipticalArc(values, direction)],
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(2.0),
            third: Slot::Dim(0.007),
            angle: Slot::Empty,
        },
    ))
}

/// The major axis, the radii and the ends of the range of the one curve.
fn ellipse(result: &DecodeResult) -> ([f64; 2], [f64; 2], [f64; 2]) {
    let [PlanarCurve::Ellipse {
        center,
        major,
        radii: [first, second],
        range: Some([start, end]),
    }] = curves(result)[..]
    else {
        panic!("expected one elliptical arc");
    };
    assert!((center.get().u - 10.0).abs() <= EPS_MM);
    assert!((center.get().v - 20.0).abs() <= EPS_MM);
    (
        major.get(),
        [first.get(), second.get()],
        [start.get(), end.get()],
    )
}

fn assert_near(actual: [f64; 2], expected: [f64; 2]) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!((a - b).abs() <= EPS_MM, "{actual:?} {expected:?}");
    }
}

#[test]
fn an_elliptical_arc_runs_from_its_stored_axis() {
    for (direction, range, directions) in [
        (1, [0.0, FRAC_PI_2], 0),
        (0, [FRAC_PI_2 - TAU, 0.0], 0),
        (2, [0.0, FRAC_PI_2], 1),
    ] {
        let result = with_arc([0.01, 0.02, 0.0, 0.004, 0.5, 0.0, FRAC_PI_2], direction);
        let (major, radii, ends) = ellipse(&result);
        assert_near(major, [0.0, 1.0]);
        assert_near(radii, [4.0, 2.0]);
        assert_near(ends, range);
        assert_eq!(messages(&result, ASSUMED).len(), 1);
        assert_eq!(
            messages(&result, "sketch.arc-direction-assumed").len(),
            directions
        );
    }
}

#[test]
fn a_longer_second_radius_becomes_the_major_radius() {
    // The arc runs from (14, 20) to (10, 28) mm.
    let result = with_arc([0.01, 0.02, 0.004, 0.0, 2.0, 0.0, FRAC_PI_2], 1);
    let (major, radii, ends) = ellipse(&result);
    assert_near(major, [0.0, 1.0]);
    assert_near(radii, [8.0, 4.0]);
    assert_near(ends, [-FRAC_PI_2, 0.0]);
}

#[test]
fn an_elliptical_arc_through_angle_zero_starts_below_its_end() {
    // Both members run the short way between the angles 6 and 0.25 radians.
    for (stored, direction) in [([6.0, 0.25], 1), ([0.25, 6.0], 0)] {
        let [first, last] = stored;
        let result = with_arc([0.01, 0.02, 0.0, 0.004, 0.5, first, last], direction);
        let (_, _, ends) = ellipse(&result);
        assert_near(ends, [6.0 - TAU, 0.25]);
    }
}

#[test]
fn an_ellipse_without_two_radii_is_unread() {
    for (axis, ratio) in [(0.0, 0.5), (0.004, 0.0), (0.004, -0.5), (f64::NAN, 0.5)] {
        let result = with_arc([0.01, 0.02, axis, 0.0, ratio, 0.0, FRAC_PI_2], 1);
        assert!(curves(&result).is_empty());
        assert!(codes(&result).contains(&"sketch.unread".to_owned()));
        assert!(!codes(&result).contains(&ASSUMED.to_owned()));
    }
}
