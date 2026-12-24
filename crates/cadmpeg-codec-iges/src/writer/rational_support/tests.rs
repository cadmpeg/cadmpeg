// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::math::Point2;

use super::{rational_line, turn_arc, Slope};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;

/// Bound on the distance of an image angle from the parameter line.
const ON_LINE: f64 = 1.0e-9;

/// The angle of the point at arc parameter `parameter`.
fn angle(arc: &RationalArc, parameter: f64) -> f64 {
    let [start, end] = arc.span_at(parameter);
    let sweep = end - start;
    let fraction = (parameter - start) / sweep;
    let half = (2.0 * fraction - 1.0) * (0.25 * sweep).tan();
    2.0f64.mul_add(half.atan(), start + 0.5 * sweep)
}

#[test]
fn the_image_of_a_parameter_line_of_whole_slope_stays_on_the_line() {
    let u_arc = turn_arc([0.0, 2.5]).expect("a u arc");
    let v_arc = turn_arc([-FRAC_PI_2, FRAC_PI_2]).expect("a v arc");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let range = [3.0, 5.0];
    for (p, q, start, end) in [
        (1, 1, [0.2, -1.2], [1.2, -0.2]),
        (-2, 1, [2.3, -1.0], [0.3, 0.0]),
        (1, 3, [0.5, -1.4], [1.3, 1.0]),
    ] {
        let (start, end) = (Point2::new(start[0], start[1]), Point2::new(end[0], end[1]));
        let nurbs = rational_line(&u_arc, &v_arc, start, end, Slope { p, q }, range)
            .expect("the line has an exact image");
        let geometry = PcurveGeometry::Nurbs { nurbs };
        for step in 0..=32 {
            let parameter = (f64::from(step) / 32.0).mul_add(range[1] - range[0], range[0]);
            let point = pcurve_uv(&ctx, &geometry, parameter)
                .expect("a parameter point")
                .get();
            let (u, v) = (angle(&u_arc, point.u), angle(&v_arc, point.v));
            let off_line =
                (u - start.u).mul_add(end.v - start.v, -(v - start.v) * (end.u - start.u));
            assert!(
                off_line.abs() <= ON_LINE,
                "slope {p}/{q}: angles ({u}, {v}) at {parameter} lie off the line"
            );
            for (label, at, expected) in [("start", 0, start), ("end", 32, end)] {
                if step == at {
                    assert!(
                        (u - expected.u).abs() <= ON_LINE && (v - expected.v).abs() <= ON_LINE,
                        "slope {p}/{q}: the image {label} ({u}, {v}) differs from {expected:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_image_of_a_parameter_line_meets_the_line_parameter_at_its_knots_and_piece_middles() {
    let u_arc = turn_arc([0.0, 2.5]).expect("a u arc");
    let v_arc = turn_arc([-FRAC_PI_2, FRAC_PI_2]).expect("a v arc");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let range = [3.0, 5.0];
    let mut largest_piece_count = 0;
    for (p, q, start, end) in [
        (1, 1, [0.2, -1.2], [1.2, -0.2]),
        (-2, 1, [2.3, -1.0], [0.3, 0.0]),
        (1, 3, [0.5, -1.4], [1.3, 1.0]),
    ] {
        let (start, end) = (Point2::new(start[0], start[1]), Point2::new(end[0], end[1]));
        let nurbs = rational_line(&u_arc, &v_arc, start, end, Slope { p, q }, range)
            .expect("the line has an exact image");
        let mut knots = nurbs.knots().as_slice().to_vec();
        knots.dedup();
        largest_piece_count = largest_piece_count.max(knots.len() - 1);
        let middles = knots
            .windows(2)
            .map(|pair| 0.5 * (pair[0] + pair[1]))
            .collect::<Vec<_>>();
        let geometry = PcurveGeometry::Nurbs { nurbs };
        for parameter in knots.into_iter().chain(middles) {
            let point = pcurve_uv(&ctx, &geometry, parameter)
                .expect("a parameter point")
                .get();
            let s = (parameter - range[0]) / (range[1] - range[0]);
            let expected = Point2::new(
                (end.u - start.u).mul_add(s, start.u),
                (end.v - start.v).mul_add(s, start.v),
            );
            let (u, v) = (angle(&u_arc, point.u), angle(&v_arc, point.v));
            assert!(
                (u - expected.u).abs() <= ON_LINE && (v - expected.v).abs() <= ON_LINE,
                "slope {p}/{q}: the image at {parameter} is ({u}, {v}), the line {expected:?}"
            );
        }
    }
    assert!(largest_piece_count > 1, "no image has a second piece");
}

#[test]
fn a_reversed_torus_form_reads_the_stated_parameters_of_its_points() {
    use cadmpeg_ir::eval::decode::surface_point_solved;
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::{Point3, Vector3};

    let standard = TorusSurface::try_new(
        Point3::new(1.0, -2.0, 0.5),
        Vector3::new(0.0, 0.6, 0.8),
        Vector3::new(1.0, 0.0, 0.0),
        20.0,
        5.0,
    )
    .expect("a torus");
    let reversed = SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
        standard.center(),
        *standard.frame(),
        standard.major_radius(),
        standard.minor_radius(),
        true,
    ));
    let form = super::Revolved::of(&reversed).expect("a revolved form");
    assert!(form.orientation() < 0.0);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    for (u, v) in [(0.0, 0.0), (0.7, 1.9), (-2.5, 2.8), (3.0, -0.4)] {
        let point = surface_point_solved(&ctx, &reversed, u, v)
            .expect("a point on the torus")
            .get();
        let read = form.parameters(point).expect("the point is off the axis");
        assert!(
            (read.u - u).abs() <= ON_LINE && (read.v - v).abs() <= ON_LINE,
            "({u}, {v}) reads as {read:?}"
        );
    }
}
