// SPDX-License-Identifier: Apache-2.0
//! Pole boxes against dense evaluation of synthetic NURBS carriers.

use super::{PoleBox, SurfaceBoxes};
use crate::eval::admission::EvaluationAdmission;
use crate::eval::decode::{nurbs_curve_point_at, nurbs_surface_point};
use crate::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use crate::math::Point3;

const TOLERANCE: f64 = 1.0e-3;
const SAMPLES: u32 = 40;

/// A surface over a 6 by 4 grid with three knot spans along u and two along v,
/// each over 0 to 1.
pub(in crate::eval) fn multi_span_surface(weights: Option<Vec<Vec<f64>>>) -> NurbsSurface {
    let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.7, 1.0, 1.0, 1.0, 1.0];
    let v_knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
    let pole = |i: i32, j: i32| {
        Point3::new(
            f64::from(i) * 2.1,
            f64::from(j) * 1.7,
            f64::from(i + j).sin(),
        )
    };
    let points = (0..6)
        .map(|i| (0..4).map(|j| pole(i, j)).collect())
        .collect();
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, u_knots, false),
        NurbsSurfaceAxis::new(2, v_knots, false),
        NurbsSurfaceLanes::new(points, weights),
        false,
    )
    .unwrap()
}

pub(in crate::eval) fn positive_weights() -> Vec<Vec<f64>> {
    (0..6)
        .map(|i| (0..4).map(|j| 0.5 + 0.25 * f64::from(i + j)).collect())
        .collect()
}

/// A cubic over seven poles that wind about the x axis.
fn wavy_curve(weights: Option<Vec<f64>>) -> NurbsCurve {
    let poles = (0..7_u32)
        .map(|index| {
            let t = f64::from(index);
            Point3::new(10.0 * t, 15.0 * (1.3 * t).sin(), 4.0 * (0.7 * t).cos())
        })
        .collect();
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0];
    NurbsCurve::from_lanes(3, knots, poles, weights, false).unwrap()
}

fn surface_samples(surface: &NurbsSurface) -> Vec<Point3> {
    let mut points = Vec::new();
    for u in 0..=SAMPLES {
        for v in 0..=SAMPLES {
            points.push(
                nurbs_surface_point(
                    EvaluationAdmission::Standard,
                    surface,
                    f64::from(u) / f64::from(SAMPLES),
                    f64::from(v) / f64::from(SAMPLES),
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
        let surface = multi_span_surface(weights);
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

/// The open corner of an L is in the box of the whole surface and outside the
/// box of each leg.
#[test]
fn the_patch_boxes_refuse_more_than_the_whole_grid_box() {
    let rows = [[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]]
        .map(|[x, z]| vec![Point3::new(x, 0.0, z), Point3::new(x, 1.0, z)])
        .to_vec();
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .unwrap();
    let boxes = SurfaceBoxes::of(&surface).expect("boxes");
    let corner = Point3::new(1.0, 0.5, 4.0);
    assert!(!boxes.whole.excludes(corner, TOLERANCE));
    assert!(boxes.excludes(corner, TOLERANCE));
}

#[test]
fn a_weight_of_zero_or_less_gives_no_surface_boxes() {
    let mut weights = positive_weights();
    weights[2][3] = -0.5;
    let surface = multi_span_surface(Some(weights));
    assert!(SurfaceBoxes::of(&surface).is_none());
    assert!(PoleBox::of_surface(&surface).is_none());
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
            let hull = PoleBox::of_curve_span(&curve, span).expect("span box");
            let samples = (0..=200_u32)
                .map(|step| {
                    let t = window[0] + (window[1] - window[0]) * f64::from(step) / 200.0;
                    nurbs_curve_point_at(EvaluationAdmission::Standard, &curve, t)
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
    assert!(PoleBox::of_curve_span(&curve, 4).is_none());
}

/// A closed axis states each pole of its turn, so the boxes hold its surface.
#[test]
fn a_periodic_surface_stays_inside_its_boxes() {
    let ring = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let rows = (0..6)
        .map(|u| {
            let [x, y] = ring[u % 4];
            vec![Point3::new(x, y, 0.0), Point3::new(x, y, 1.0)]
        })
        .collect();
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, (0..9).map(f64::from).collect::<Vec<_>>(), true),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .unwrap();
    let boxes = SurfaceBoxes::of(&surface).expect("boxes of a periodic surface");
    for step in 0..=80 {
        let u = f64::from(step) / 10.0;
        let point = nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, 0.5);
        assert!(!boxes.excludes(point.unwrap().get(), 0.0), "{u}");
    }
    assert!(boxes.excludes(Point3::new(1.5, 0.0, 0.5), TOLERANCE));
}
