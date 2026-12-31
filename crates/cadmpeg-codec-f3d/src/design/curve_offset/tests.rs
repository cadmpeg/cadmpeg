// SPDX-License-Identifier: Apache-2.0

use super::curve_offset;
use crate::design::sketches::SketchGeometry;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};

const TEST_TOL: f64 = 1.0e-5;

fn cubic_nurbs(points: Vec<Point2>, weights: Option<Vec<f64>>) -> PcurveNurbs {
    PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points,
        weights,
        false,
    )
    .unwrap()
}

fn spline_offset(source: &PcurveNurbs, result: &PcurveNurbs) -> Option<f64> {
    let [source, result] =
        [source, result].map(|spline| SketchGeometry::Curve(PlanarCurve::Nurbs(spline.clone())));
    curve_offset(&source, &result, TEST_TOL)
}

#[test]
fn nurbs_and_ellipse_offset_endpoint_frames_cover_closed_quantized_and_ellipse_pairs() {
    // Closed clamped cubic loop and its inward offset preserve traversal order.
    let closed_src = cubic_nurbs(
        vec![
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(-10.0, 10.0),
            Point2::new(10.0, 0.0),
        ],
        None,
    );
    let closed_res = cubic_nurbs(
        vec![
            Point2::new(8.0, 0.0),
            Point2::new(8.0, 10.0),
            Point2::new(-8.0, 10.0),
            Point2::new(8.0, 0.0),
        ],
        None,
    );
    // Use matched smooth seam (parallel start and end tangents along +v).
    let smooth_src = PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0],
        vec![
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 5.0),
            Point2::new(0.0, 10.0),
            Point2::new(10.0, -5.0),
            Point2::new(10.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let smooth_res = PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0],
        vec![
            Point2::new(8.0, 0.0),
            Point2::new(8.0, 5.0),
            Point2::new(0.0, 8.0),
            Point2::new(8.0, -5.0),
            Point2::new(8.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    assert_eq!(spline_offset(&smooth_src, &smooth_res), Some(2.0));
    // Non-smooth seam is rejected.
    assert!(spline_offset(&closed_src, &closed_res).is_none());

    // Short-span quantized endpoint tangent (~5e-8 cross on span 0.1).
    let q_src = cubic_nurbs(
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(0.1, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(1.1, 0.0),
        ],
        None,
    );
    let q_res = cubic_nurbs(
        vec![
            Point2::new(0.0, 2.0),
            Point2::new(0.1, 2.0 + 5.0e-9),
            Point2::new(1.0, 2.0),
            Point2::new(1.1, 2.0),
        ],
        None,
    );
    let q_bad = cubic_nurbs(
        vec![
            Point2::new(0.0, 2.0),
            Point2::new(0.1, 2.0 + 1.0e-4),
            Point2::new(1.0, 2.0),
            Point2::new(1.1, 2.0),
        ],
        None,
    );
    assert!(spline_offset(&q_src, &q_res).is_some_and(|v| (v - 2.0).abs() <= TEST_TOL));
    assert!(spline_offset(&q_src, &q_bad).is_none());

    // Trimmed ellipse quarter-arc (t in [0, pi/2]) offset outward by 3.0.
    let center = FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap();
    let major = UnitVector2::new([1.0, 0.0]).unwrap();
    let radii = [
        PositiveLength::try_from(Length::new(10.0).unwrap()).unwrap(),
        PositiveLength::try_from(Length::new(6.0).unwrap()).unwrap(),
    ];
    let range = [
        Angle::new(0.0).unwrap(),
        Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
    ];
    let ellipse_res = cubic_nurbs(
        vec![
            Point2::new(13.0, 0.0),
            Point2::new(13.0, 4.0),
            Point2::new(4.0, 9.0),
            Point2::new(0.0, 9.0),
        ],
        None,
    );
    let ellipse_bad = cubic_nurbs(
        vec![
            Point2::new(13.0, 0.0),
            Point2::new(13.0, 4.0),
            Point2::new(4.0, 10.0),
            Point2::new(0.0, 10.0),
        ],
        None,
    );
    let ellipse = SketchGeometry::Curve(PlanarCurve::Ellipse {
        center,
        major,
        radii,
        range: Some(range),
    });
    let ellipse_offset = |result: PcurveNurbs| {
        curve_offset(
            &ellipse,
            &SketchGeometry::Curve(PlanarCurve::Nurbs(result)),
            TEST_TOL,
        )
    };
    assert!(ellipse_offset(ellipse_res).is_some_and(|v| (v + 3.0).abs() <= TEST_TOL));
    assert!(ellipse_offset(ellipse_bad).is_none());
}
