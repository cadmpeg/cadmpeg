// SPDX-License-Identifier: Apache-2.0
//! Pole boxes against dense evaluation of synthetic NURBS carriers.

use super::{curve_span_box, SurfaceBoxes};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::Point3;

const TOLERANCE: f64 = 1.0e-3;
const SAMPLES: u32 = 40;

fn index_f64(index: usize) -> f64 {
    cadmpeg_core::convert::f64_from_index(index).expect("small index is exact")
}

/// A cubic surface over a 6 by 6 grid with three knot spans per axis.
fn wavy_surface(weights: Option<Vec<Vec<f64>>>) -> NurbsSurface {
    let knots = || vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0];
    let rows = (0..6)
        .map(|u| {
            (0..6)
                .map(|v| {
                    let (u, v) = (index_f64(u), index_f64(v));
                    Point3::new(3.1 * u, 2.7 * v, 2.2 * (0.9 * u).sin() * (0.7 * v).cos())
                })
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, knots(), false),
        NurbsSurfaceAxis::new(3, knots(), false),
        NurbsSurfaceLanes::new(rows, weights),
        false,
    )
    .expect("valid test NURBS surface")
}

fn positive_weights() -> Vec<Vec<f64>> {
    (0..6)
        .map(|u| {
            (0..6)
                .map(|v| 0.5 + 0.15 * index_f64(u) + 0.1 * index_f64(v))
                .collect()
        })
        .collect()
}

fn surface_samples(surface: &NurbsSurface) -> Vec<Point3> {
    let mut points = Vec::new();
    for u in 0..=SAMPLES {
        for v in 0..=SAMPLES {
            points.push(
                cadmpeg_ir::eval::decode::nurbs_surface_point(
                    EvaluationAdmission::Standard,
                    surface,
                    3.0 * f64::from(u) / f64::from(SAMPLES),
                    3.0 * f64::from(v) / f64::from(SAMPLES),
                )
                .expect("surface point")
                .get(),
            );
        }
    }
    points
}

fn probe_points() -> Vec<Point3> {
    let mut points = Vec::new();
    for x in -2..=18 {
        for y in -2..=16 {
            for z in -4..=4 {
                points.push(Point3::new(
                    f64::from(x) * 0.97,
                    f64::from(y) * 0.93,
                    f64::from(z) * 0.61,
                ));
            }
        }
    }
    points
}

#[test]
fn a_surface_box_refusal_leaves_every_surface_sample_out_of_tolerance() {
    for weights in [None, Some(positive_weights())] {
        let surface = wavy_surface(weights);
        let boxes = SurfaceBoxes::of(&surface).expect("boxes of a positive-weight surface");
        let samples = surface_samples(&surface);
        let mut excluded = 0_usize;
        let mut kept = 0_usize;
        for point in probe_points() {
            let nearest = samples
                .iter()
                .map(|sample| sample.distance(point))
                .fold(f64::INFINITY, f64::min);
            if boxes.excludes(point, TOLERANCE) {
                excluded += 1;
                assert!(nearest > TOLERANCE, "{point:?}");
            } else {
                kept += 1;
            }
        }
        assert!(excluded > 0 && kept > 0);
        for sample in samples.iter().step_by(37) {
            assert!(!boxes.excludes(*sample, TOLERANCE));
        }
    }
}

#[test]
fn the_patch_boxes_refuse_more_than_the_whole_grid_box() {
    let surface = wavy_surface(None);
    let boxes = SurfaceBoxes::of(&surface).expect("boxes");
    let refused_by_whole = probe_points()
        .into_iter()
        .filter(|point| boxes.whole.excludes(*point, TOLERANCE))
        .count();
    let refused = probe_points()
        .into_iter()
        .filter(|point| boxes.excludes(*point, TOLERANCE))
        .count();
    assert!(refused > refused_by_whole);
}

#[test]
fn a_weight_of_zero_or_less_gives_no_surface_boxes() {
    let mut weights = positive_weights();
    weights[2][3] = -0.5;
    assert!(SurfaceBoxes::of(&wavy_surface(Some(weights))).is_none());
}

fn wavy_curve(weights: Option<Vec<f64>>) -> NurbsCurve {
    let poles = (0..7)
        .map(|index| {
            let t = index_f64(index);
            Point3::new(10.0 * t, 15.0 * (1.3 * t).sin(), 4.0 * (0.7 * t).cos())
        })
        .collect();
    NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0],
        poles,
        weights,
        false,
    )
    .expect("valid test NURBS curve")
}

#[test]
fn a_curve_span_box_refusal_leaves_every_span_sample_out_of_tolerance() {
    for weights in [None, Some(vec![1.0, 0.6, 2.0, 1.5, 0.8, 1.2, 1.0])] {
        let curve = wavy_curve(weights);
        let knots = curve.knots().as_slice().to_vec();
        for (span, window) in knots.windows(2).enumerate() {
            if window[0] >= window[1] {
                continue;
            }
            let hull = curve_span_box(&curve, span).expect("span box");
            let samples = (0..=200_u32)
                .map(|step| {
                    let t = window[0] + (window[1] - window[0]) * f64::from(step) / 200.0;
                    cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                        EvaluationAdmission::Standard,
                        &curve,
                        t,
                    )
                    .expect("curve point")
                    .get()
                })
                .collect::<Vec<_>>();
            let mut excluded = 0_usize;
            for point in probe_points() {
                let nearest = samples
                    .iter()
                    .map(|sample| sample.distance(point))
                    .fold(f64::INFINITY, f64::min);
                if hull.excludes(point, TOLERANCE) {
                    excluded += 1;
                    assert!(nearest > TOLERANCE, "span {span} {point:?}");
                }
            }
            assert!(excluded > 0);
            for sample in samples.iter().step_by(23) {
                assert!(!hull.excludes(*sample, TOLERANCE));
            }
        }
    }
}

#[test]
fn a_weight_of_zero_or_less_gives_no_curve_span_box() {
    let curve = wavy_curve(Some(vec![1.0, 0.6, -2.0, 1.5, 0.8, 1.2, 1.0]));
    assert!(curve_span_box(&curve, 4).is_none());
}
