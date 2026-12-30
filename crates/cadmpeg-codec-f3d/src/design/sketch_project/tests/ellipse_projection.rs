// SPDX-License-Identifier: Apache-2.0
use crate::design::sketch_project::planar_ellipse;
use crate::design::sketches::SketchGeometry;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};

const LINEAR_TOLERANCE: f64 = 1.0e-6;

fn radii() -> [PositiveLength; 2] {
    [
        PositiveLength::new(20.0).expect("major radius"),
        PositiveLength::new(10.0).expect("minor radius"),
    ]
}

fn ellipse_range(geometry: Option<&SketchGeometry>) -> Option<[f64; 2]> {
    let Some(SketchGeometry::Curve(PlanarCurve::Ellipse {
        major,
        radii,
        range,
        ..
    })) = geometry
    else {
        panic!("planar ellipse");
    };
    assert_eq!(major.get(), [1.0, 0.0]);
    assert_eq!(radii.map(PositiveLength::get), [20.0, 10.0]);
    range.map(|range| range.map(Angle::get))
}

#[test]
fn a_counterclockwise_elliptical_arc_keeps_its_parameter_range() {
    let geometry = planar_ellipse(
        Point3::new(1.0, 2.0, 0.0),
        [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)],
        radii(),
        [0.5, 1.5],
        LINEAR_TOLERANCE,
    );
    assert_eq!(ellipse_range(geometry.as_ref()), Some([0.5, 1.5]));
}

#[test]
fn a_clockwise_elliptical_arc_takes_the_negated_parameter_range() {
    let geometry = planar_ellipse(
        Point3::new(1.0, 2.0, 0.0),
        [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0)],
        radii(),
        [0.5, 1.5],
        LINEAR_TOLERANCE,
    );
    assert_eq!(ellipse_range(geometry.as_ref()), Some([-1.5, -0.5]));
}

#[test]
fn a_full_turn_projects_the_whole_ellipse() {
    let geometry = planar_ellipse(
        Point3::new(0.0, 0.0, 0.0),
        [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0)],
        radii(),
        [0.0, std::f64::consts::TAU],
        LINEAR_TOLERANCE,
    );
    assert_eq!(ellipse_range(geometry.as_ref()), None);
}

#[test]
fn an_ellipse_off_the_sketch_plane_has_no_planar_geometry() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    for (center, major, minor) in [
        (
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(half, 0.0, half),
            Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(half, half, -1.0e-9),
            Vector3::new(-half, half, 1.0e-9),
        ),
    ] {
        assert!(planar_ellipse(
            center,
            [major, minor],
            radii(),
            [0.0, 1.0],
            LINEAR_TOLERANCE
        )
        .is_none());
    }
}

#[test]
fn an_elliptical_arc_that_runs_down_states_the_same_piece_from_its_other_end() {
    for (minor, expected) in [(1.0, [0.5, 1.5]), (-1.0, [-1.5, -0.5])] {
        let geometry = planar_ellipse(
            Point3::new(1.0, 2.0, 0.0),
            [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, minor, 0.0)],
            radii(),
            [1.5, 0.5],
            LINEAR_TOLERANCE,
        );
        assert_eq!(ellipse_range(geometry.as_ref()), Some(expected));
    }
}
