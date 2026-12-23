// SPDX-License-Identifier: Apache-2.0
//! Faces on horn tori, whose tube touches the axis at the center: the whole
//! torus, a band, an elbow through the center and the rounded corner of a
//! wedge that starts at the center, with expectations from the surface of
//! revolution.
//!
//! With `R = r` the area of a sweep by `φ` between `v0` and `v1` is
//! `φ·r²·∫ (1 + cos v) dv`. The tube quarter `v ∈ [π/2, π]` bounds a quarter
//! disk about `(r, 0)`, whose centroid lies at the distance `r − 4r/(3π)`
//! from the axis, so by Pappus its sweep by `φ` encloses `φ·r³·(π/4 − 1/3)`.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use cadmpeg_ir::ids::{EdgeId, VertexId};
use cadmpeg_ir::topology::{BodyKind, Sense};

use crate::reason::UnavailableReason;
use crate::report::{FaceMeasures, MeasureReport, RegionRule};
use crate::select::Selection;
use crate::test_support::builders::{
    assert_measured, assert_tight_box, measure, Builder, Circle, Frame,
};
use crate::value::Unavailable;

const RADIUS: f64 = 5.0;

/// The sweep angle of the wedges and elbows.
const SWEEP: f64 = PI / 18.0;

/// Major radii that equal the tube radius exactly and to rounding.
const MAJORS: [f64; 3] = [RADIUS, RADIUS + 9.0e-15, RADIUS - 9.0e-15];

const AREA_SCALE: f64 = RADIUS * RADIUS;
const VOLUME_SCALE: f64 = RADIUS * RADIUS * RADIUS;

/// The torus frames about `+z` and `−z`: the same surface with the corner at
/// `v ∈ [π/2, π]` and at `v ∈ [−π, −π/2]`.
const FRAMES: [Frame; 2] = [
    Frame::z_up([0.0; 3]),
    Frame {
        origin: [0.0; 3],
        axis: [0.0, 0.0, -1.0],
        reference: [1.0, 0.0, 0.0],
    },
];

fn faces() -> Selection {
    Selection {
        all_faces: true,
        ..Selection::default()
    }
}

fn only_face(report: &MeasureReport) -> &FaceMeasures {
    let [face] = report.faces().as_slice() else {
        panic!("one face row");
    };
    face
}

/// The meridian circle at the angle `u` about `+z`, whose parameter is the
/// tube angle from the outer equator toward `+z`.
fn meridian(u: f64) -> Circle {
    let (sine, cosine) = u.sin_cos();
    Circle {
        frame: Frame {
            origin: [RADIUS * cosine, RADIUS * sine, 0.0],
            axis: [sine, -cosine, 0.0],
            reference: [cosine, sine, 0.0],
        },
        radius: RADIUS,
    }
}

/// The edges of the wedge's rounded corner: the arc of the tube's top
/// circle from the angle 0 to `sweep`, and the meridians at both angles from
/// the top circle to the center.
struct Corner {
    center: VertexId,
    tops: [VertexId; 2],
    rim: EdgeId,
    meridians: [EdgeId; 2],
}

fn corner(builder: &mut Builder, sweep: f64) -> Corner {
    let center = builder.vertex([0.0; 3]);
    let tops =
        [0.0, sweep].map(|u: f64| builder.vertex([RADIUS * u.cos(), RADIUS * u.sin(), RADIUS]));
    let rim = builder.arc(
        Circle {
            frame: Frame::z_up([0.0, 0.0, RADIUS]),
            radius: RADIUS,
        },
        [0.0, sweep],
        &tops[0],
        &tops[1],
    );
    let first = builder.arc(meridian(0.0), [FRAC_PI_2, PI], &tops[0], &center);
    let second = builder.arc(meridian(sweep), [FRAC_PI_2, PI], &tops[1], &center);
    Corner {
        center,
        tops,
        rim,
        meridians: [first, second],
    }
}

/// The rounded corner's face covers its own share of the torus and not the
/// rest of it, in both senses and with the corner on either side of the
/// center in `v`.
#[test]
fn a_rounded_corner_that_starts_at_the_center_covers_its_share_of_the_torus() {
    for major in MAJORS {
        for frame in FRAMES {
            for sweep in [SWEEP, 1.5] {
                for sense in [Sense::Forward, Sense::Reversed] {
                    let mut builder = Builder::new();
                    let Corner { rim, meridians, .. } = corner(&mut builder, sweep);
                    let [first, second] = meridians;
                    let surface = builder.torus(frame, major, RADIUS);
                    let ring = match sense {
                        Sense::Forward => vec![
                            (rim, Sense::Forward),
                            (second, Sense::Forward),
                            (first, Sense::Reversed),
                        ],
                        Sense::Reversed => vec![
                            (first, Sense::Forward),
                            (second, Sense::Reversed),
                            (rim, Sense::Reversed),
                        ],
                    };
                    builder.face(&surface, sense, &[ring], false);
                    let report = measure(&builder.finish(BodyKind::Sheet), &faces());
                    let measures = only_face(&report).measures();
                    assert_eq!(*measures.region(), Some(RegionRule::DeclaredOrientation));
                    assert_measured(
                        measures.area(),
                        sweep * RADIUS * RADIUS * (FRAC_PI_2 - 1.0),
                        AREA_SCALE,
                    );
                    assert_tight_box(
                        measures.bbox(),
                        [0.0; 3],
                        [RADIUS, RADIUS * sweep.sin(), RADIUS],
                        RADIUS,
                    );
                    let angle = measures.angular_sweep().as_ref().expect("a sweep reading");
                    assert_eq!(
                        angle.unavailable().map(Unavailable::reason),
                        Some(UnavailableReason::SweepUnsupportedCarrier)
                    );
                }
            }
        }
    }
}

/// The solid inside the tube between the plane `z = 0`, the cylinder about
/// the axis through the tube's top circle and two meridian planes.
#[test]
fn a_wedge_with_a_rounded_corner_on_the_axis_encloses_its_volume() {
    for major in MAJORS {
        for frame in FRAMES {
            let mut builder = Builder::new();
            let Corner {
                center,
                tops,
                rim,
                meridians,
            } = corner(&mut builder, SWEEP);
            let [first, second] = meridians;
            let feet = [0.0, SWEEP]
                .map(|u: f64| builder.vertex([RADIUS * u.cos(), RADIUS * u.sin(), 0.0]));
            let foot = builder.arc(
                Circle {
                    frame: Frame::z_up([0.0; 3]),
                    radius: RADIUS,
                },
                [0.0, SWEEP],
                &feet[0],
                &feet[1],
            );
            let [near, far] = [&feet[0], &feet[1]].map(|end| builder.line(&center, end));
            let [near_side, far_side] = [0, 1].map(|at: usize| builder.line(&feet[at], &tops[at]));

            let tube = builder.torus(frame, major, RADIUS);
            builder.face(
                &tube,
                Sense::Forward,
                &[vec![
                    (rim.clone(), Sense::Forward),
                    (second.clone(), Sense::Forward),
                    (first.clone(), Sense::Reversed),
                ]],
                false,
            );
            let side = builder.cylinder(Frame::z_up([0.0; 3]), RADIUS);
            builder.face(
                &side,
                Sense::Forward,
                &[vec![
                    (foot.clone(), Sense::Forward),
                    (far_side.clone(), Sense::Forward),
                    (rim, Sense::Reversed),
                    (near_side.clone(), Sense::Reversed),
                ]],
                false,
            );
            let bottom = builder.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
            builder.face(
                &bottom,
                Sense::Forward,
                &[vec![
                    (far.clone(), Sense::Forward),
                    (foot, Sense::Reversed),
                    (near.clone(), Sense::Reversed),
                ]],
                false,
            );
            let near_plane = builder.plane([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
            builder.face(
                &near_plane,
                Sense::Forward,
                &[vec![
                    (near, Sense::Forward),
                    (near_side, Sense::Forward),
                    (first, Sense::Forward),
                ]],
                false,
            );
            let (sine, cosine) = SWEEP.sin_cos();
            let far_plane = builder.plane([0.0; 3], [-sine, cosine, 0.0], [cosine, sine, 0.0]);
            builder.face(
                &far_plane,
                Sense::Forward,
                &[vec![
                    (second, Sense::Reversed),
                    (far_side, Sense::Reversed),
                    (far, Sense::Reversed),
                ]],
                false,
            );

            let report = measure(&builder.finish(BodyKind::Solid), &Selection::default());
            let [body] = report.bodies().as_slice() else {
                panic!("one body row");
            };
            assert_measured(
                body.volume().as_ref().expect("volume"),
                SWEEP * VOLUME_SCALE * (FRAC_PI_4 - 1.0 / 3.0),
                VOLUME_SCALE,
            );
            assert_tight_box(
                body.bbox(),
                [0.0; 3],
                [RADIUS, RADIUS * SWEEP.sin(), RADIUS],
                RADIUS,
            );
        }
    }
}

/// The elbow between two whole meridians, which both pass through the
/// center.
#[test]
fn an_elbow_whose_meridians_pass_through_the_center_covers_its_sweep() {
    for major in MAJORS {
        let mut builder = Builder::new();
        let rings = [(0.0_f64, Sense::Reversed), (1.0_f64, Sense::Forward)].map(|(u, sense)| {
            let circle = meridian(u);
            let (sine, cosine) = u.sin_cos();
            let start = builder.vertex([2.0 * RADIUS * cosine, 2.0 * RADIUS * sine, 0.0]);
            let edge = builder.arc(circle, [0.0, TAU], &start, &start);
            vec![(edge, sense)]
        });
        let surface = builder.torus(Frame::z_up([0.0; 3]), major, RADIUS);
        builder.face(&surface, Sense::Forward, &rings, false);
        let report = measure(&builder.finish(BodyKind::Sheet), &faces());
        assert_measured(
            only_face(&report).measures().area(),
            TAU * RADIUS * RADIUS,
            AREA_SCALE,
        );
    }
}

/// The band about the outer equator between the planes `z = ±1`.
#[test]
fn a_band_on_a_horn_torus_covers_its_side() {
    let half = (1.0 / RADIUS).asin();
    let radius = RADIUS + RADIUS.mul_add(RADIUS, -1.0).sqrt();
    let mut builder = Builder::new();
    let [lower, upper] = [-1.0, 1.0].map(|z| {
        let vertex = builder.vertex([radius, 0.0, z]);
        builder.circle(
            [0.0, 0.0, z],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            radius,
            &vertex,
        )
    });
    let surface = builder.torus(Frame::z_up([0.0; 3]), RADIUS, RADIUS);
    builder.face(
        &surface,
        Sense::Forward,
        &[
            vec![(lower, Sense::Forward)],
            vec![(upper, Sense::Reversed)],
        ],
        false,
    );
    let report = measure(&builder.finish(BodyKind::Sheet), &faces());
    assert_measured(
        only_face(&report).measures().area(),
        TAU * RADIUS * RADIUS * 2.0 * (half + half.sin()),
        AREA_SCALE,
    );
}

/// The whole horn torus has the area `4π²·R·r` and encloses `2π²·R·r²`.
#[test]
fn a_whole_horn_torus_encloses_its_solid_of_revolution() {
    let mut builder = Builder::new();
    let surface = builder.torus(Frame::z_up([0.0; 3]), RADIUS, RADIUS);
    builder.face(&surface, Sense::Forward, &[], false);
    let report = measure(&builder.finish(BodyKind::Solid), &Selection::default());
    let [body] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    assert_measured(
        body.volume().as_ref().expect("volume"),
        TAU * PI * VOLUME_SCALE,
        VOLUME_SCALE,
    );
    let reach = 2.0 * RADIUS;
    assert_tight_box(
        body.bbox(),
        [-reach, -reach, -RADIUS],
        [reach, reach, RADIUS],
        reach,
    );
}
