// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::transform::Transform;

use super::{settle, Element, Extruded, Form, Frames, Refusal, Side, SurfaceType, Unresolved};

/// The rows of a rotation whose z axis is z, reversed z, or x.
const UP: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
const DOWN: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];
const ACROSS: [[f64; 3]; 3] = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

fn at(origin: [f64; 3], rows: [[f64; 3]; 3]) -> Transform {
    let row = |index: usize| {
        let [x, y, z] = rows[index];
        [x, y, z, origin[index]]
    };
    Transform::affine([row(0), row(1), row(2)]).expect("finite frame")
}

fn frames(first: Transform, second: Transform) -> Frames {
    Frames {
        stored: [first, second],
        exchanged: [second, first],
        symmetric: true,
    }
}

/// The frames of a first connector at the origin and a second at `origin`
/// with axes `axes`.
fn from_origin(origin: [f64; 3], axes: [[f64; 3]; 3]) -> Frames {
    frames(at([0.0; 3], UP), at(origin, axes))
}

fn unread(kind: &str) -> Side {
    Side {
        kind: kind.to_owned(),
        element: Err(Unresolved),
        extruded: None,
    }
}

fn extrusion_end() -> Side {
    Side {
        extruded: Some(Extruded::End),
        ..unread("Face")
    }
}

fn extrusion_side() -> Side {
    Side {
        extruded: Some(Extruded::Side),
        ..unread("Face")
    }
}

fn vertex() -> Side {
    Side {
        element: Ok(None),
        ..unread("Vertex")
    }
}

#[test]
fn an_extrusion_end_and_a_face_beside_it_are_planar() {
    for second in [extrusion_end(), unread("Face")] {
        let sides = [&extrusion_end(), &second];
        for axes in [UP, DOWN] {
            assert_eq!(
                settle(sides, &from_origin([70.0, 0.0, 5.0], axes), 5.0),
                Ok((false, Form::Planar))
            );
            assert_eq!(
                settle(sides, &from_origin([70.0, 0.0, 0.0], axes), 0.0),
                Ok((false, Form::Planar))
            );
        }
    }
}

#[test]
fn a_distance_the_frames_contradict_has_no_form() {
    let frames = from_origin([70.0, 0.0, 5.0], UP);
    assert_eq!(
        settle([&extrusion_end(), &extrusion_end()], &frames, 4.0),
        Err(Refusal::Contradicted)
    );
    assert_eq!(
        settle([&extrusion_end(), &unread("Edge")], &frames, 4.0),
        Err(Refusal::Contradicted)
    );
}

#[test]
fn a_miss_too_small_to_rule_a_form_out_proves_none() {
    let tilted = [[1.0, 0.0, 1.0e-6], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let sides = [&extrusion_end(), &extrusion_end()];
    for frames in [
        from_origin([70.0, 0.0, 5.0], tilted),
        from_origin([70.0, 0.0, 5.000_001], UP),
    ] {
        assert_eq!(settle(sides, &frames, 5.0), Err(Refusal::Contradicted));
    }
}

#[test]
fn unread_faces_are_planar_only_where_no_radius_fits() {
    let sides = [&unread("Face"), &unread("Face")];
    // Two cylinders of radii that add up to 65 fit the first frames.
    assert_eq!(
        settle(sides, &from_origin([70.0, 0.0, 5.0], UP), 5.0),
        Err(Refusal::Open)
    );
    assert_eq!(
        settle(sides, &from_origin([0.0, 0.0, 5.0], UP), 5.0),
        Ok((false, Form::Planar))
    );
    assert_eq!(
        settle(sides, &from_origin([0.0; 3], DOWN), 0.0),
        Ok((false, Form::Planar))
    );
}

#[test]
fn a_plane_and_an_axis_across_its_normal_can_be_a_cylinder_or_a_sphere() {
    // A cylinder and a sphere of radius 3 both fit.
    assert_eq!(
        settle(
            [&extrusion_end(), &unread("Face")],
            &from_origin([0.0, 0.0, 5.0], ACROSS),
            2.0
        ),
        Err(Refusal::Open)
    );
}

#[test]
fn the_axes_tell_a_line_in_a_plane_from_another_edge_and_face() {
    for face in [extrusion_end(), unread("Face")] {
        let line = from_origin([1.0, 0.0, 3.0], ACROSS);
        assert_eq!(
            settle([&face, &unread("Edge")], &line, 3.0),
            Ok((false, Form::LineInPlane { extra: 0.0 }))
        );
        // The names alone put the face first.
        assert_eq!(
            settle(
                [&unread("Edge"), &face],
                &frames(at([1.0, 0.0, 3.0], ACROSS), at([0.0; 3], UP)),
                3.0
            ),
            Ok((true, Form::LineInPlane { extra: 0.0 }))
        );
        assert_eq!(
            settle(
                [&face, &unread("Edge")],
                &from_origin([1.0, 0.0, 3.0], UP),
                3.0
            ),
            Ok((false, Form::Planar))
        );
    }
}

#[test]
fn two_edges_are_lines_where_the_distance_is_the_gap_between_the_axes() {
    let sides = [&unread("Edge"), &unread("Edge")];
    assert_eq!(
        settle(sides, &from_origin([4.0, 0.0, 1.0], UP), 4.0),
        Ok((false, Form::RevCyl { extra: 0.0 }))
    );
    // A line and a circle of radius 2 fit.
    assert_eq!(
        settle(sides, &from_origin([6.0, 0.0, 1.0], UP), 4.0),
        Err(Refusal::Open)
    );
    // Two other curves fit as well as two lines.
    assert_eq!(
        settle(sides, &from_origin([4.0, 0.0, 4.0], UP), 4.0),
        Err(Refusal::Open)
    );
}

#[test]
fn a_vertex_is_at_the_distance_from_a_line_or_from_the_plane_of_a_curve() {
    let sides = [&unread("Edge"), &vertex()];
    let saved = from_origin([4.0, 0.0, 1.0], UP);
    assert_eq!(
        settle(sides, &saved, 4.0),
        Ok((false, Form::CylSph { extra: 0.0 }))
    );
    assert_eq!(
        settle(sides, &saved, 1.0),
        Ok((false, Form::PointInPlane { extra: 0.0 }))
    );
    assert_eq!(
        settle(sides, &from_origin([4.0, 0.0, 4.0], UP), 4.0),
        Err(Refusal::Open)
    );
}

#[test]
fn a_vertex_is_in_the_plane_of_an_extrusion_end() {
    let beside = from_origin([1.0, 0.0, 2.0], ACROSS);
    let point = Ok((false, Form::PointInPlane { extra: 0.0 }));
    assert_eq!(settle([&extrusion_end(), &vertex()], &beside, 2.0), point);
    // A sphere through the vertex fits an unread face.
    assert_eq!(
        settle([&unread("Face"), &vertex()], &beside, 2.0),
        Err(Refusal::Open)
    );
    assert_eq!(
        settle(
            [&unread("Face"), &vertex()],
            &from_origin([0.0, 0.0, 2.0], ACROSS),
            2.0
        ),
        point
    );
}

#[test]
fn an_order_that_only_an_unread_type_implies_is_not_stated() {
    // The planar relation holds only with the references exchanged, which an
    // unread first face other than a plane implies.
    let below = frames(at([0.0, 0.0, 5.0], UP), at([0.0; 3], UP));
    assert_eq!(
        settle([&unread("Face"), &extrusion_end()], &below, 5.0),
        Err(Refusal::Open)
    );
    // Both orders hold; slots that differ make them two relations.
    let coincident = from_origin([0.0; 3], UP);
    let sides = [&unread("Face"), &extrusion_end()];
    assert_eq!(settle(sides, &coincident, 0.0), Ok((false, Form::Planar)));
    let uneven = Frames {
        symmetric: false,
        ..coincident
    };
    assert_eq!(settle(sides, &uneven, 0.0), Err(Refusal::Open));
}

#[test]
fn a_side_face_across_a_plane_is_a_cylinder_with_the_radius_of_the_gap() {
    let read = Side {
        element: Ok(Some(Element::Face {
            surface: SurfaceType::Plane,
            radius: 0.0,
        })),
        ..unread("Face")
    };
    for plane in [extrusion_end(), read] {
        let sides = [&plane, &extrusion_side()];
        for (height, distance, radius) in [(2.5, 0.0, 2.5), (4.0, 1.5, 2.5), (1.0, -2.0, 3.0)] {
            assert_eq!(
                settle(sides, &from_origin([7.0, 0.0, height], ACROSS), distance),
                Ok((false, Form::LineInPlane { extra: radius }))
            );
        }
    }
}

#[test]
fn a_side_face_with_no_room_for_a_radius_has_no_form() {
    let sides = [&extrusion_end(), &extrusion_side()];
    for height in [1.0, 2.0] {
        assert_eq!(
            settle(sides, &from_origin([7.0, 0.0, height], ACROSS), 2.0),
            Err(Refusal::Contradicted)
        );
    }
    // The axis is 1e-6 out of the plane's direction.
    let tilted = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 1.0e-6]];
    assert_eq!(
        settle(sides, &from_origin([7.0, 0.0, 4.5], tilted), 2.0),
        Err(Refusal::Contradicted)
    );
}

#[test]
fn a_side_face_along_the_normal_of_a_plane_is_planar() {
    let sides = [&extrusion_end(), &extrusion_side()];
    assert_eq!(
        settle(sides, &from_origin([70.0, 0.0, 5.0], UP), 5.0),
        Ok((false, Form::Planar))
    );
    assert_eq!(
        settle(sides, &from_origin([70.0, 0.0, 5.0], UP), 4.0),
        Err(Refusal::Contradicted)
    );
}

#[test]
fn a_radius_is_not_stated_where_another_type_has_the_same_axes() {
    // Either side face can be the cylinder, and two parallel ones can be
    // planes that are not at the distance.
    let sides = [&extrusion_side(), &extrusion_side()];
    for axes in [ACROSS, UP] {
        assert_eq!(
            settle(sides, &from_origin([7.0, 0.0, 4.5], axes), 2.0),
            Err(Refusal::Open)
        );
    }
    // The cylinder is stored first, an order that no solve writes.
    assert_eq!(
        settle(
            [&extrusion_side(), &extrusion_end()],
            &frames(at([7.0, 0.0, 4.5], ACROSS), at([0.0; 3], UP)),
            2.0
        ),
        Err(Refusal::Open)
    );
    // A vertex can be off a plane that is not at the distance.
    assert_eq!(
        settle(
            [&extrusion_side(), &vertex()],
            &from_origin([7.0, 0.0, 4.5], UP),
            2.0
        ),
        Err(Refusal::Open)
    );
}
