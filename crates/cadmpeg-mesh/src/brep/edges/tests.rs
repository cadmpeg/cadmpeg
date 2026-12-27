// SPDX-License-Identifier: Apache-2.0
//! Curves between two surfaces.

use super::{fit, near, EdgeCurve, FIT_TOLERANCE_MM};
use crate::brep::shape::Shape;

const UPRIGHT: Shape = Shape::Cylinder {
    origin: [0.0; 3],
    axis: [0.0, 0.0, 1.0],
    radius: 10.0,
};

#[test]
fn crossing_cylinders_meet_in_a_spline_on_both() {
    let across = Shape::Cylinder {
        origin: [0.0; 3],
        axis: [1.0, 0.0, 0.0],
        radius: 4.0,
    };
    let chain: Vec<[f64; 3]> = (0..=12)
        .map(|k| {
            let (sin, cos) = (std::f64::consts::PI * f64::from(k) / 12.0).sin_cos();
            let y = 4.0 * cos;
            [(100.0 - y * y).sqrt(), y, 4.0 * sin]
        })
        .collect();
    let Some(EdgeCurve::Spline { knots, poles }) = fit(&chain, [&UPRIGHT, &across]) else {
        panic!("a spline")
    };
    assert_eq!(knots.len(), poles.len() + 4);
    assert_eq!(poles.first(), chain.first());
    assert_eq!(poles.last(), chain.last());
}

#[test]
fn an_edge_that_leaves_a_surface_has_no_curve() {
    let flat = Shape::Plane {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
    };
    let chain = [[10.0, 0.0, 0.0], [0.0, 9.0, 0.0], [-10.0, 0.0, 0.0]];
    assert!(UPRIGHT.distance(chain[1]).abs() > FIT_TOLERANCE_MM);
    assert!(fit(&chain, [&UPRIGHT, &flat]).is_none());
    let chain: Vec<[f64; 3]> = (0..=6)
        .map(|k| {
            let (sin, cos) = (f64::from(k) * std::f64::consts::FRAC_PI_6).sin_cos();
            [10.0 * cos, 10.0 * sin, 0.0]
        })
        .collect();
    assert!(matches!(
        fit(&chain, [&UPRIGHT, &flat]),
        Some(EdgeCurve::Arc { radius, .. }) if (radius - 10.0).abs() < 1.0e-9
    ));
}

#[test]
fn an_edge_beside_a_curve_states_its_distance() {
    let flat = Shape::Plane {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
    };
    let chord = |angle: f64| {
        [
            [10.0, 0.0, 0.0],
            [10.0 * angle.cos(), 10.0 * angle.sin(), 0.0],
        ]
    };
    let Some((EdgeCurve::Line, distance)) = near(&chord(0.08), [&UPRIGHT, &flat]) else {
        panic!("a line near the cylinder")
    };
    assert!((distance - 10.0 * (1.0 - 0.04_f64.cos())).abs() < 1.0e-6);
    assert!(near(&chord(0.2), [&UPRIGHT, &flat]).is_none());
}
