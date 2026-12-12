// SPDX-License-Identifier: Apache-2.0
//! Cylinder seam endpoint selection tests.

use cadmpeg_ir::math::{Point3, Vector3};

use super::ring_seam_points;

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
