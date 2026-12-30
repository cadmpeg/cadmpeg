// SPDX-License-Identifier: Apache-2.0
use super::placement_deviations;
use crate::dimension_check::DimensionAnnotation;
use crate::frame::{Frame, Vec2, Vec3};
use crate::sketch::{Curve, Primitive, Sketch, Support};

const PROFILE: Frame = Frame {
    origin: [0.0, 0.0, 5.0],
    x: [1.0, 0.0, 0.0],
    y: [0.0, 1.0, 0.0],
    z: [0.0, 0.0, 1.0],
};

/// The plane y = 0 with its x axis along the profile normal.
const UPRIGHT: Frame = Frame {
    origin: [0.0, 0.0, 0.0],
    x: [0.0, 0.0, 1.0],
    y: [1.0, 0.0, 0.0],
    z: [0.0, 1.0, 0.0],
};

fn dimension(
    points: [Vec2; 3],
    direction: Option<Vec2>,
    length: Option<f64>,
) -> DimensionAnnotation {
    DimensionAnnotation {
        feature: 0,
        parameter: 0,
        plane: UPRIGHT,
        points,
        direction,
        length,
        font: None,
    }
}

fn sketch(curve: Curve, origin: Vec3) -> Sketch {
    Sketch {
        record: 1,
        name: "S".to_owned(),
        frame: Frame { origin, ..PROFILE },
        support: Support::Plane(0),
        primitives: vec![Primitive {
            record: 2,
            curve,
            number: None,
        }],
        points: Vec::new(),
        constraints: Vec::new(),
    }
}

const FEET: [Vec2; 3] = [[5.0, 10.0], [25.0, 10.0], [15.0, 18.0]];
const AXIS: Option<Vec2> = Some([1.0, 0.0]);

fn deviations(dimension: &DimensionAnnotation, curve: Curve) -> usize {
    placement_deviations(dimension, Some(&sketch(curve, PROFILE.origin))).len()
}

#[test]
fn a_dimension_that_starts_on_a_profile_curve_agrees() {
    let stored = dimension(FEET, AXIS, Some(20.0));
    let half = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    for curve in [
        Curve::Point([10.0, 0.0]),
        Curve::Line {
            start: [10.0, -3.0],
            end: [10.0, 3.0],
        },
        Curve::Circle {
            center: [0.0, 0.0],
            radius: 10.0,
        },
        Curve::Arc {
            center: [0.0, 0.0],
            radius: 10.0,
            start: [half, -half],
            end: [half, half],
        },
    ] {
        assert_eq!(deviations(&stored, curve), 0, "{curve:?}");
    }
}

#[test]
fn a_foot_off_the_profile_deviates() {
    let stored = dimension(FEET, AXIS, Some(20.0));
    let half = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    for curve in [
        Curve::Point([10.0, 1.0]),
        Curve::Line {
            start: [10.0, 1.0],
            end: [10.0, 3.0],
        },
        Curve::Line {
            start: [9.0, 0.0],
            end: [9.0, 0.0],
        },
        Curve::Circle {
            center: [0.0, 0.0],
            radius: 9.0,
        },
        Curve::Arc {
            center: [0.0, 0.0],
            radius: 10.0,
            start: [half, half],
            end: [half, -half],
        },
    ] {
        assert_eq!(deviations(&stored, curve), 1, "{curve:?}");
    }
}

#[test]
fn a_foot_off_the_profile_plane_or_a_slanted_dimension_deviates() {
    let point = Curve::Point([10.0, 0.0]);
    let stored = dimension(FEET, AXIS, Some(20.0));
    let lifted = sketch(point, [0.0, 0.0, 6.0]);
    assert_eq!(placement_deviations(&stored, Some(&lifted)).len(), 1);
    let across = dimension(
        [[5.0, 10.0], [5.0, 30.0], [8.0, 20.0]],
        Some([0.0, 1.0]),
        Some(20.0),
    );
    assert_eq!(deviations(&across, point), 1);
}

#[test]
fn each_other_disagreement_is_one_deviation() {
    let point = Curve::Point([10.0, 0.0]);
    let off_middle = [FEET[0], FEET[1], [16.0, 18.0]];
    for (stored, what) in [
        (dimension(FEET, AXIS, Some(19.0)), "length"),
        (dimension(FEET, AXIS, None), "no length"),
        (dimension(FEET, None, Some(20.0)), "no axis"),
        (dimension(off_middle, AXIS, Some(20.0)), "third point"),
    ] {
        assert_eq!(deviations(&stored, point), 1, "{what}");
    }
    let stored = dimension(FEET, AXIS, Some(20.0));
    assert_eq!(placement_deviations(&stored, None).len(), 1, "no profile");
}
