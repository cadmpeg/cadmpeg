// SPDX-License-Identifier: Apache-2.0
//! Bands between two circles on NURBS surfaces of revolution about Z, with
//! one turn in `u`, with expectations from geometry.

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use cadmpeg_ir::ids::{EdgeId, SurfaceId};
use cadmpeg_ir::topology::{BodyKind, Sense};

use crate::report::{FaceMeasures, LoopRole, MeasureReport};
use crate::select::Selection;
use crate::test_support::builders::{assert_measured, measure, Builder, Circle, Frame};

/// The poles and weights of a unit circle as a rational quadratic curve of
/// four quarter arcs, counterclockwise from `(1, 0)`.
const CIRCLE: [(f64, f64, f64); 9] = [
    (1.0, 0.0, 1.0),
    (1.0, 1.0, FRAC_1_SQRT_2),
    (0.0, 1.0, 1.0),
    (-1.0, 1.0, FRAC_1_SQRT_2),
    (-1.0, 0.0, 1.0),
    (-1.0, -1.0, FRAC_1_SQRT_2),
    (0.0, -1.0, 1.0),
    (1.0, -1.0, FRAC_1_SQRT_2),
    (1.0, 0.0, 1.0),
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

/// The surface that revolves the profile `(radius, z, weight)` of degree
/// `degree` and knots `knots` once about Z, starting at the X axis.
fn revolved(
    builder: &mut Builder,
    degree: u32,
    knots: Vec<f64>,
    profile: &[(f64, f64, f64)],
) -> SurfaceId {
    let rows: Vec<Vec<([f64; 3], f64)>> = CIRCLE
        .iter()
        .map(|(x, y, w)| {
            profile
                .iter()
                .map(|(radius, z, weight)| ([radius * x, radius * y, *z], w * weight))
                .collect()
        })
        .collect();
    builder.nurbs(
        (
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        ),
        (degree, knots),
        &rows,
    )
}

/// The band on [`revolved`] between the circles at its first and last
/// profile points, each from a vertex at angle `start`, with `hole` as a
/// second ring when it has one.
fn band(
    degree: u32,
    knots: Vec<f64>,
    profile: &[(f64, f64, f64)],
    start: f64,
    hole: impl FnOnce(&mut Builder) -> Option<Vec<(EdgeId, Sense)>>,
) -> FaceMeasures {
    let mut builder = Builder::new();
    let surface = revolved(&mut builder, degree, knots, profile);
    let (first, last) = (profile[0], profile[profile.len() - 1]);
    let at = |radius: f64, z: f64| [radius * start.cos(), radius * start.sin(), z];
    let low = builder.vertex(at(first.0, first.1));
    let high = builder.vertex(at(last.0, last.1));
    let up = [0.0, 0.0, 1.0];
    let x = [1.0, 0.0, 0.0];
    let bottom = builder.circle([0.0, 0.0, first.1], up, x, first.0, &low);
    let top = builder.circle([0.0, 0.0, last.1], up, x, last.0, &high);
    let mut rings = vec![vec![(top, Sense::Reversed)], vec![(bottom, Sense::Forward)]];
    rings.extend(hole(&mut builder));
    builder.face(&surface, Sense::Forward, &rings, true);
    let report = measure(&builder.finish(BodyKind::Sheet), &faces());
    only_face(&report).clone()
}

fn revolved_band(degree: u32, knots: Vec<f64>, profile: &[(f64, f64, f64)]) -> FaceMeasures {
    band(degree, knots, profile, 0.0, |_| None)
}

fn assert_band(face: &FaceMeasures, area: f64, scale: f64) {
    let measures = face.measures();
    assert_measured(measures.area(), area, scale);
    let roles: Vec<Option<LoopRole>> = measures.loops().iter().map(|entry| *entry.role()).collect();
    assert_eq!(
        roles,
        [Some(LoopRole::BandUpper), Some(LoopRole::BandLower)]
    );
    assert_eq!(*face.orientation().consistent(), Some(true));
}

#[test]
fn a_band_on_a_nurbs_cylinder_measures_its_area() {
    let (radius, height) = (10.0, 30.0);
    let face = revolved_band(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        &[(radius, 0.0, 1.0), (radius, height, 1.0)],
    );
    assert_band(&face, TAU * radius * height, radius * height);
}

#[test]
fn a_band_on_a_nurbs_cone_measures_its_area() {
    let (low, high, height) = (10.0, 4.0, 8.0);
    let face = revolved_band(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        &[(low, 0.0, 1.0), (high, height, 1.0)],
    );
    let slant = (low - high).hypot(height);
    assert_band(&face, PI * (low + high) * slant, low * height);
}

#[test]
fn a_band_on_a_nurbs_torus_section_measures_its_area() {
    let (major, minor) = (7.0, 2.0);
    let face = revolved_band(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[
            (major + minor, 0.0, 1.0),
            (major + minor, minor, FRAC_1_SQRT_2),
            (major, minor, 1.0),
        ],
    );
    let area = TAU * minor * (major * FRAC_PI_2 + minor);
    assert_band(&face, area, major * minor);
}

#[test]
fn a_band_whose_loops_start_past_the_seam_measures_its_area() {
    let (radius, height) = (10.0, 30.0);
    let face = band(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        &[(radius, 0.0, 1.0), (radius, height, 1.0)],
        PI,
        |_| None,
    );
    assert_band(&face, TAU * radius * height, radius * height);
}

#[test]
fn a_band_with_a_hole_measures_the_area_around_it() {
    let (radius, height) = (10.0, 30.0);
    let (start, span, levels) = (FRAC_PI_2 / 2.0, FRAC_PI_2, [10.0, 20.0]);
    let face = band(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        &[(radius, 0.0, 1.0), (radius, height, 1.0)],
        0.0,
        |builder| {
            let point = |u: f64, z: f64| [radius * u.cos(), radius * u.sin(), z];
            let circle = |z: f64| Circle {
                frame: Frame::z_up([0.0, 0.0, z]),
                radius,
            };
            let a = builder.vertex(point(start, levels[0]));
            let b = builder.vertex(point(start + span, levels[0]));
            let c = builder.vertex(point(start + span, levels[1]));
            let d = builder.vertex(point(start, levels[1]));
            let range = [start, start + span];
            let low = builder.arc(circle(levels[0]), range, &a, &b);
            let right = builder.line(&b, &c);
            let high = builder.arc(circle(levels[1]), range, &d, &c);
            let left = builder.line(&a, &d);
            Some(vec![
                (left, Sense::Forward),
                (high, Sense::Forward),
                (right, Sense::Reversed),
                (low, Sense::Reversed),
            ])
        },
    );
    let area = TAU * radius * height - radius * span * (levels[1] - levels[0]);
    assert_measured(face.measures().area(), area, radius * height);
    assert_eq!(*face.orientation().consistent(), Some(true));
}
