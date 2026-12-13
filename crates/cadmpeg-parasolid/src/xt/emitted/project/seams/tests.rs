// SPDX-License-Identifier: Apache-2.0
//! Cylinder seam endpoint selection tests.

use cadmpeg_ir::math::{Point3, Vector3};

use super::{place_ring_seams, ring_seam_points, SeamRings};

const AXIS: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const REFERENCE: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

fn circles() -> [(Point3, f64); 2] {
    [
        (Point3::new(0.0, 0.0, 0.0), 2.0),
        (Point3::new(0.0, 0.0, 5.0), 2.0),
    ]
}

#[test]
fn free_ring_vertices_take_the_seam_opposite_the_reference() {
    assert_eq!(
        ring_seam_points(circles(), [None, None], AXIS, REFERENCE),
        Some([Point3::new(-2.0, 0.0, 0.0), Point3::new(-2.0, 0.0, 5.0)])
    );
}

#[test]
fn a_shared_ring_vertex_keeps_its_position_and_places_the_seam() {
    let shared = Point3::new(0.0, 2.0, 5.0);
    let [start, end] = ring_seam_points(circles(), [None, Some(shared)], AXIS, REFERENCE).unwrap();
    assert_eq!(end, shared);
    assert!(start.distance(Point3::new(0.0, 2.0, 0.0)) < 1e-12);
}

#[test]
fn two_shared_ring_vertices_off_one_axial_line_admit_no_seam() {
    assert_eq!(
        ring_seam_points(
            circles(),
            [
                Some(Point3::new(0.0, 2.0, 0.0)),
                Some(Point3::new(2.0, 0.0, 5.0))
            ],
            AXIS,
            REFERENCE,
        ),
        None
    );
    let aligned = [
        Some(Point3::new(0.0, -2.0, 0.0)),
        Some(Point3::new(0.0, -2.0, 5.0)),
    ];
    assert_eq!(
        ring_seam_points(circles(), aligned, AXIS, REFERENCE),
        Some([Point3::new(0.0, -2.0, 0.0), Point3::new(0.0, -2.0, 5.0)])
    );
}

fn ring_face(vertices: [u8; 2], z: f64, reference: Vector3) -> SeamRings<u8> {
    SeamRings {
        vertices,
        circles: [
            (Point3::new(0.0, 0.0, z), 2.0),
            (Point3::new(0.0, 0.0, z + 5.0), 2.0),
        ],
        stored: [None, None],
        axis: AXIS,
        reference,
    }
}

#[test]
fn faces_that_share_a_ring_vertex_take_one_seam_line() {
    let y = Vector3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    let minus_x = Vector3 {
        x: -1.0,
        y: 0.0,
        z: 0.0,
    };
    // The middle face is first. The faces after it share its ring vertices,
    // but their reference directions are different.
    let faces = [
        ring_face([1, 2], 5.0, y),
        ring_face([0, 1], 0.0, REFERENCE),
        ring_face([2, 3], 10.0, minus_x),
    ];
    let seams = place_ring_seams(&faces);
    let line = |z: f64| Point3::new(0.0, -2.0, z);
    for (seam, z) in seams.iter().zip([5.0, 0.0, 10.0]) {
        let [start, end] = seam.unwrap();
        assert!(start.distance(line(z)) < 1e-12, "{start:?}");
        assert!(end.distance(line(z + 5.0)) < 1e-12, "{end:?}");
    }
}

#[test]
fn a_stored_ring_vertex_places_the_seams_of_the_faces_that_share_it() {
    let stored = Point3::new(2.0, 0.0, 10.0);
    let mut last = ring_face([2, 3], 5.0, REFERENCE);
    last.stored = [None, Some(stored)];
    let faces = [ring_face([1, 2], 0.0, REFERENCE), last];
    let seams = place_ring_seams(&faces);
    let [start, end] = seams[0].unwrap();
    assert!(
        start.distance(Point3::new(2.0, 0.0, 0.0)) < 1e-12,
        "{start:?}"
    );
    assert!(end.distance(Point3::new(2.0, 0.0, 5.0)) < 1e-12, "{end:?}");
    assert_eq!(seams[1].unwrap()[1], stored);
}
