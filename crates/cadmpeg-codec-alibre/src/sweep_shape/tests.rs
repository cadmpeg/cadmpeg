// SPDX-License-Identifier: Apache-2.0
//! Sweeps of a circle or a square on the YZ plane along a path on the XY
//! plane, with one condition of the comparison changed in each.

use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{prove, SweepShape};
use crate::history::{Curve, Feature, Frame, History, Operation, Primitive, Sketch, Support, Vec2};
use crate::stored_body::{StoredFace, Unproven};

const RADIUS: f64 = 2.0;
const BEND: f64 = 10.0;
const RESOLUTION: f64 = 1.0e-6;

type Surface = SolvedSurfaceGeometry;

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// A direction across one of the three axes.
fn across([x, y, z]: [f64; 3]) -> Vector3 {
    Vector3::new(z, x, y)
}

fn plane(at: [f64; 3], normal: [f64; 3]) -> Surface {
    Surface::Plane(
        PlaneSurface::try_new(Point3::from(at), Vector3::from(normal), across(normal)).unwrap(),
    )
}

fn cylinder(at: [f64; 3], axis: [f64; 3], radius: f64) -> Surface {
    Surface::Cylinder(
        CylinderSurface::try_new(Point3::from(at), Vector3::from(axis), across(axis), radius)
            .unwrap(),
    )
}

fn torus(at: [f64; 3], major: f64, minor: f64) -> Surface {
    Surface::Torus(
        TorusSurface::try_new(Point3::from(at), Vector3::from(Z), across(Z), major, minor).unwrap(),
    )
}

fn sketch([origin, x, y, z]: [[f64; 3]; 4], curves: Vec<Curve>) -> Operation {
    Operation::Sketch(Box::new(Sketch {
        record: 1,
        name: "S".to_owned(),
        frame: Frame { origin, x, y, z },
        support: Support::Plane(0),
        primitives: curves
            .into_iter()
            .map(|curve| Primitive {
                record: 2,
                curve,
                number: None,
            })
            .collect(),
        points: Vec::new(),
        constraints: Vec::new(),
    }))
}

/// The YZ plane through the origin: the start of each path here.
const START: [[f64; 3]; 4] = [[0.0; 3], Y, Z, X];

fn circle(center: Vec2) -> Vec<Curve> {
    vec![Curve::Circle {
        center,
        radius: RADIUS,
    }]
}

fn square() -> Vec<Curve> {
    let half = RADIUS;
    let corners = [[half, half], [-half, half], [-half, -half], [half, -half]];
    (0..4)
        .map(|at| Curve::Line {
            start: corners[at],
            end: corners[(at + 1) % 4],
        })
        .collect()
}

const FIRST: Curve = Curve::Line {
    start: [0.0, 0.0],
    end: [30.0, 0.0],
};
const TURN: Curve = Curve::Arc {
    center: [30.0, BEND],
    radius: BEND,
    start: [30.0, 0.0],
    end: [40.0, BEND],
};
const LAST: Curve = Curve::Line {
    start: [40.0, BEND],
    end: [40.0, 30.0],
};
const SHARP: Curve = Curve::Line {
    start: [30.0, 0.0],
    end: [30.0, 30.0],
};

fn compare(
    profile: Operation,
    path: Vec<Curve>,
    surfaces: &[Surface],
) -> Result<SweepShape, Unproven> {
    let history = History {
        features: [profile, sketch([[0.0; 3], X, Y, Z], path)]
            .into_iter()
            .map(|operation| Feature {
                record: 1,
                name: "F".to_owned(),
                operation,
            })
            .collect(),
        ..History::default()
    };
    let faces = surfaces
        .iter()
        .map(|surface| StoredFace { surface, fit: 0.0 })
        .collect::<Vec<_>>();
    prove(&faces, &history, 0, &[1], RESOLUTION)
}

fn refusal(profile: Operation, path: Vec<Curve>, surfaces: &[Surface]) -> &'static str {
    match compare(profile, path, surfaces) {
        Err(Unproven::Reason(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

/// The faces of a circle centred on the path of two lines and an arc.
fn tube() -> Vec<Surface> {
    vec![
        cylinder([0.0; 3], X, RADIUS),
        torus([30.0, BEND, 0.0], BEND, RADIUS),
        cylinder([40.0, 0.0, 0.0], Y, RADIUS),
        plane([0.0; 3], X),
        plane([40.0, 30.0, 0.0], Y),
    ]
}

fn centred() -> Operation {
    sketch(START, circle([0.0, 0.0]))
}

const BENT: [Curve; 3] = [FIRST, TURN, LAST];

#[test]
fn a_circle_about_a_smooth_path_shows_its_angle_to_the_path_and_no_twist() {
    assert_eq!(
        compare(centred(), BENT.to_vec(), &tube()),
        Ok(SweepShape {
            turns: true,
            twist_shows: false,
            corners: 0,
        })
    );
}

/// Two half circles about `center`.
fn half_circles(center: Vec2) -> Vec<Curve> {
    let [u, v] = center;
    let ends = [[u + RADIUS, v], [u - RADIUS, v]];
    [ends, [ends[1], ends[0]]]
        .into_iter()
        .map(|[start, end]| Curve::Arc {
            center,
            radius: RADIUS,
            start,
            end,
        })
        .collect()
}

/// The faces of two half circles lie on the surfaces of the whole circle, two
/// on each.
fn halves(surfaces: Vec<Surface>) -> Vec<Surface> {
    surfaces
        .into_iter()
        .flat_map(|surface| {
            let count = if matches!(surface, Surface::Plane(_)) {
                1
            } else {
                2
            };
            std::iter::repeat_n(surface, count)
        })
        .collect()
}

#[test]
fn arcs_about_the_path_do_not_show_a_twist() {
    let shape = compare(
        sketch(START, half_circles([0.0, 0.0])),
        vec![FIRST, TURN, LAST],
        &halves(tube()),
    )
    .unwrap();
    assert!(!shape.twist_shows);
}

#[test]
fn arcs_beside_the_path_show_that_the_section_does_not_twist() {
    let shape = compare(
        sketch(START, half_circles([0.0, 5.0])),
        vec![FIRST],
        &[
            cylinder([0.0, 0.0, 5.0], X, RADIUS),
            cylinder([0.0, 0.0, 5.0], X, RADIUS),
            plane([0.0; 3], X),
            plane([30.0, 0.0, 0.0], X),
        ],
    )
    .unwrap();
    assert!(shape.twist_shows);
}

#[test]
fn the_order_of_the_path_curves_does_not_matter() {
    assert!(compare(centred(), vec![LAST, FIRST, TURN], &tube()).is_ok());
}

#[test]
fn a_path_walked_against_its_curves_gives_the_same_shape() {
    let end = sketch([[40.0, 30.0, 0.0], Z, X, Y], circle([0.0, 0.0]));
    assert!(compare(end, BENT.to_vec(), &tube()).is_ok());
}

#[test]
fn a_circle_beside_the_path_shows_that_the_section_does_not_twist() {
    let surfaces = [
        cylinder([0.0, 1.0, 0.0], X, RADIUS),
        torus([30.0, BEND, 0.0], BEND - 1.0, RADIUS),
        cylinder([39.0, 0.0, 0.0], Y, RADIUS),
        plane([0.0; 3], X),
        plane([40.0, 30.0, 0.0], Y),
    ];
    let shape = compare(sketch(START, circle([1.0, 0.0])), BENT.to_vec(), &surfaces).unwrap();
    assert!(shape.twist_shows);
}

#[test]
fn a_straight_path_does_not_show_the_orientation() {
    let surfaces = [
        plane([0.0, RADIUS, 0.0], Y),
        plane([0.0, -RADIUS, 0.0], Y),
        plane([0.0, 0.0, RADIUS], Z),
        plane([0.0, 0.0, -RADIUS], Z),
        plane([0.0; 3], X),
        plane([30.0, 0.0, 0.0], X),
    ];
    assert_eq!(
        compare(sketch(START, square()), vec![FIRST], &surfaces),
        Ok(SweepShape {
            turns: false,
            twist_shows: true,
            corners: 0,
        })
    );
}

/// The profile stands at 30 degrees to the path, so its circle is an ellipse
/// along the path.
#[test]
fn a_circle_at_an_angle_to_the_path_gives_an_elliptic_cylinder() {
    let (sine, cosine) = 30.0_f64.to_radians().sin_cos();
    let path = Curve::Line {
        start: [0.0, 0.0],
        end: [40.0 * cosine, 40.0 * sine],
    };
    let side = |ratio: f64| {
        let along = Vector3::new(cosine, sine, 0.0);
        let cone = ConeSurface::try_new(
            Point3::from([0.0; 3]),
            along,
            Vector3::from(Z),
            RADIUS,
            ratio,
            0.0,
        );
        Surface::Cone(cone.unwrap())
    };
    let caps = [plane([0.0; 3], X), plane([40.0 * cosine, 0.0, 0.0], X)];
    let faces = |ratio: f64| [vec![side(ratio)], caps.to_vec()].concat();
    assert_eq!(
        compare(centred(), vec![path], &faces(cosine)),
        Ok(SweepShape {
            turns: false,
            twist_shows: true,
            corners: 0,
        })
    );
    assert!(refusal(centred(), vec![path], &faces(1.0)).contains("keeps its size"));
}

/// The faces of a circle on a path with one sharp corner, whose two pieces
/// meet.
fn elbow() -> Vec<Surface> {
    vec![
        cylinder([0.0; 3], X, RADIUS),
        cylinder([30.0, 0.0, 0.0], Y, RADIUS),
        plane([0.0; 3], X),
        plane([30.0, 30.0, 0.0], Y),
    ]
}

#[test]
fn pieces_that_meet_at_a_sharp_corner_are_a_mitre() {
    let shape = compare(centred(), vec![FIRST, SHARP], &elbow()).unwrap();
    assert_eq!(shape.corners, 1);
    assert!(shape.turns);
}

#[test]
fn a_rounded_sharp_corner_proves_nothing() {
    let mut surfaces = elbow();
    surfaces.push(Surface::Sphere(
        SphereSurface::try_new(
            Point3::new(30.0, 0.0, 0.0),
            Vector3::from(Z),
            across(Z),
            RADIUS,
        )
        .unwrap(),
    ));
    assert!(refusal(centred(), vec![FIRST, SHARP], &surfaces)
        .contains("a face that no curve of the profile gives"));
}

#[test]
fn a_section_that_changes_its_size_proves_nothing() {
    let mut surfaces = tube();
    surfaces[2] = cylinder([40.0, 0.0, 0.0], Y, RADIUS + 0.1);
    assert!(refusal(centred(), BENT.to_vec(), &surfaces).contains("keeps its size"));
}

#[test]
fn a_twisted_square_proves_nothing() {
    let surfaces = [
        plane([0.0, RADIUS, 0.0], Y),
        plane([0.0, -RADIUS, 0.0], Y),
        cylinder([0.0; 3], X, RADIUS),
        plane([0.0, 0.0, -RADIUS], Z),
        plane([0.0; 3], X),
        plane([30.0, 0.0, 0.0], X),
    ];
    assert!(refusal(sketch(START, square()), vec![FIRST], &surfaces).contains("without a twist"));
}

#[test]
fn an_end_that_is_not_across_the_path_proves_nothing() {
    let mut surfaces = tube();
    surfaces[4] = plane([40.0, 30.0, 0.0], X);
    assert!(refusal(centred(), BENT.to_vec(), &surfaces).contains("no flat stored face"));
}

#[test]
fn a_body_with_fewer_faces_than_the_sweep_proves_nothing() {
    let surfaces = tube();
    assert!(refusal(sketch(START, square()), BENT.to_vec(), &surfaces).contains("fewer faces than"));
}

#[test]
fn a_part_of_the_path_proves_nothing() {
    let mut surfaces = tube();
    surfaces[4] = plane([40.0, 25.0, 0.0], Y);
    assert!(refusal(centred(), BENT.to_vec(), &surfaces).contains("no flat stored face"));
}

#[test]
fn a_path_with_no_free_end_on_the_profile_proves_nothing() {
    let back = Curve::Line {
        start: [40.0, 30.0],
        end: [0.0, 0.0],
    };
    let branch = Curve::Line {
        start: [30.0, 0.0],
        end: [30.0, -20.0],
    };
    let away = vec![TURN, LAST];
    for path in [vec![FIRST, TURN, LAST, branch], away] {
        assert!(refusal(centred(), path, &tube()).contains("no free end and no closed loop"));
    }
    let closed = vec![FIRST, TURN, LAST, back];
    assert!(refusal(centred(), closed, &tube()).contains("keeps its size"));
}

/// A circle of 10 mm radius through the origin, which leaves it along x.
const RING: Curve = Curve::Circle {
    center: [0.0, BEND],
    radius: BEND,
};

#[test]
fn a_full_circle_as_a_path_needs_no_end_faces() {
    let surfaces = [torus([0.0, BEND, 0.0], BEND, RADIUS)];
    assert_eq!(
        compare(centred(), vec![RING], &surfaces),
        Ok(SweepShape {
            turns: true,
            twist_shows: false,
            corners: 0,
        })
    );
}

#[test]
fn an_arc_that_ends_where_it_starts_is_a_full_circle() {
    let round = Curve::Arc {
        center: [0.0, BEND],
        radius: BEND,
        start: [0.0, 0.0],
        end: [0.0, 0.0],
    };
    let surfaces = [torus([0.0, BEND, 0.0], BEND, RADIUS)];
    assert_eq!(
        compare(centred(), vec![round], &surfaces),
        compare(centred(), vec![RING], &surfaces)
    );
    assert!(compare(centred(), vec![round], &surfaces).is_ok());
}

/// The path of a square of 30 mm, from the profile along x.
fn frame_path() -> Vec<Curve> {
    let corners = [[0.0, 0.0], [30.0, 0.0], [30.0, 30.0], [0.0, 30.0]];
    (0..4)
        .map(|at| Curve::Line {
            start: corners[at],
            end: corners[(at + 1) % 4],
        })
        .collect()
}

#[test]
fn a_closed_path_counts_the_corner_at_its_start() {
    let surfaces = [
        cylinder([0.0; 3], X, RADIUS),
        cylinder([30.0, 0.0, 0.0], Y, RADIUS),
        cylinder([0.0, 30.0, 0.0], X, RADIUS),
        cylinder([0.0; 3], Y, RADIUS),
    ];
    let mut path = frame_path();
    path.rotate_left(1);
    assert_eq!(
        compare(centred(), path, &surfaces),
        Ok(SweepShape {
            turns: true,
            twist_shows: false,
            corners: 4,
        })
    );
}

#[test]
fn a_closed_path_with_end_faces_proves_nothing() {
    let surfaces = [
        torus([0.0, BEND, 0.0], BEND, RADIUS),
        plane([0.0; 3], X),
        plane([0.0; 3], X),
    ];
    assert!(refusal(centred(), vec![RING], &surfaces)
        .contains("a face that no curve of the profile gives"));
}

#[test]
fn a_path_that_starts_along_the_profile_plane_proves_nothing() {
    let along = Curve::Line {
        start: [0.0, 0.0],
        end: [0.0, 30.0],
    };
    assert!(refusal(centred(), vec![along], &tube()).contains("along the plane of the profile"));
}

#[test]
fn a_full_circle_off_the_profile_plane_proves_nothing() {
    let path = circle([30.0, 0.0]);
    assert!(refusal(centred(), path, &tube()).contains("does not meet the plane of the profile"));
}
