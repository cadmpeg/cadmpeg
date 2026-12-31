// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::Sense;

use super::{face_sides, rational_line, turn_arc, LoopSpan, Slope};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;

const ON_LINE: f64 = 1.0e-9;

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
    use cadmpeg_ir::eval::decode::surface_point;
    use cadmpeg_ir::geometry::analytic::{CircleCurve, TorusSurface};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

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
    let form = RevolvedForm::of(&reversed).expect("a revolved form");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    for (u, v) in [(0.0, 0.0), (0.7, 1.9), (-2.5, 2.8), (3.0, -0.4)] {
        let point = surface_point(&ctx, &reversed, u, v)
            .expect("a point on the torus")
            .get();
        let height = point.vector_from(form.origin).dot(form.z);
        let center = form.origin + form.z.scale(height);
        let radial = point.vector_from(center);
        let parallel = SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                center,
                form.z,
                radial.unit().expect("a point off the axis"),
                radial.norm(),
            )
            .expect("the parallel of the point"),
        );
        let image = form.image(&parallel, 0.0).expect("a parameter line");
        let PcurveGeometry::Line(line) = image.pcurve else {
            panic!("{:?} is not a line", image.pcurve);
        };
        let read = line.origin().get();
        assert!(
            (read.u - u).abs() <= ON_LINE && (read.v - v).abs() <= ON_LINE,
            "({u}, {v}) reads as {read:?}"
        );
    }
}

fn circular_form(offset: f64, radius: f64) -> RevolvedForm {
    RevolvedForm {
        origin: Point3::new(1.0, -2.0, 0.5),
        x: Vector3::new(1.0, 0.0, 0.0),
        y: Vector3::new(0.0, 1.0, 0.0),
        z: Vector3::new(0.0, 0.0, 1.0),
        profile: RevolvedProfile::Circular { offset, radius },
    }
}

fn parallel_loop(turn: i32, v: f64) -> LoopSpan {
    LoopSpan {
        winding: [turn, 0],
        extent: [[0.0, TAU], [v, v]],
    }
}

#[test]
fn a_cap_reaches_the_pole_that_the_sense_of_its_face_states() {
    for radius in [5.0, -5.0] {
        let form = circular_form(0.0, radius);
        for (sense, turn, pole) in [
            (Sense::Forward, 1, FRAC_PI_2),
            (Sense::Forward, -1, -FRAC_PI_2),
            (Sense::Reversed, 1, -FRAC_PI_2),
            (Sense::Reversed, -1, FRAC_PI_2),
        ] {
            let (_, reach, band_assumed) =
                face_sides(&form, sense, &[parallel_loop(turn, 0.3)]).expect("one cap");
            assert!(!band_assumed);
            assert_eq!(
                reach,
                [vec![], vec![pole]],
                "radius {radius}, {sense:?}, turn {turn}"
            );
        }
    }
}

#[test]
fn two_loops_of_a_torus_at_one_height_bound_the_whole_tube() {
    let form = circular_form(20.0, 5.0);
    for rise in [0.0, 1e-12, -1e-12] {
        let loops = [parallel_loop(1, 0.5), parallel_loop(-1, 0.5 + rise)];
        let (shifts, _, band_assumed) =
            face_sides(&form, Sense::Forward, &loops).expect("one band");
        assert!(!band_assumed);
        assert_eq!(
            shifts,
            [Point2::new(0.0, 0.0), Point2::new(0.0, TAU)],
            "rise {rise}"
        );
    }
}

#[test]
fn a_band_on_a_torus_lies_between_its_loops_for_either_parameter_frame() {
    for offset in [20.0, -20.0] {
        let form = circular_form(offset, 5.0);
        let loops = [parallel_loop(1, 0.5), parallel_loop(-1, 1.5)];
        let (shifts, _, band_assumed) =
            face_sides(&form, Sense::Forward, &loops).expect("one band");
        assert!(!band_assumed);
        assert_eq!(shifts, [Point2::new(0.0, 0.0); 2], "offset {offset}");
        let (shifts, _, band_assumed) =
            face_sides(&form, Sense::Reversed, &loops).expect("one band");
        assert!(!band_assumed);
        assert_eq!(
            shifts,
            [Point2::new(0.0, TAU), Point2::new(0.0, 0.0)],
            "offset {offset}"
        );
    }
}

#[test]
fn undecided_torus_ring_band_keeps_stated_band_and_flags_assumption() {
    let form = circular_form(20.0, 5.0);
    let loops = [parallel_loop(1, f64::NAN), parallel_loop(-1, 0.5)];
    let (shifts, _, band_assumed) = face_sides(&form, Sense::Forward, &loops).expect("kept band");
    assert_eq!(shifts, [Point2::new(0.0, 0.0); 2]);
    assert!(band_assumed);
}
