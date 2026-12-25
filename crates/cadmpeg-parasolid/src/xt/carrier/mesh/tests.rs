// SPDX-License-Identifier: Apache-2.0
//! Embedded mesh surface tests.

use cadmpeg_ir::math::Vector3;

use super::{triangles, Placement};

#[test]
fn a_placement_rotates_translates_and_then_scales_each_position() {
    let placement = Placement {
        rotation: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        translation: [1.0, 2.0, 3.0],
        scale: 2.0,
    };
    let placed = placement.apply([1.0, 0.0, 0.0]);
    assert!((placed[0] - 2.0).abs() <= 1.0e-12);
    assert!((placed[1] - 6.0).abs() <= 1.0e-12);
    assert!((placed[2] - 6.0).abs() <= 1.0e-12);
}

#[test]
fn one_based_position_indices_become_zero_based_triangles() {
    let triangles = triangles(&[1, 2, 3, 1, 3, 4], 4).expect("indices resolve");
    assert_eq!(triangles, [[0, 1, 2], [0, 2, 3]]);
}

#[test]
fn an_index_outside_the_position_pool_is_refused() {
    assert!(triangles(&[1, 2, 5], 4).is_err());
    assert!(triangles(&[0, 1, 2], 4).is_err());
}

#[test]
fn a_partial_triangle_is_refused() {
    assert!(triangles(&[1, 2], 3).is_err());
    assert!(triangles(&[], 3).is_err());
}

#[test]
fn a_null_psm_mesh_is_received_from_the_following_mesh_file() {
    let (transmit, mesh_file) = crate::test_support::mesh::received_pair();
    let records = super::PrimaryRecords::read(&transmit).unwrap().unwrap();
    let parsed = super::parse(&records, Some(&mesh_file));
    assert!(parsed.refusals.is_empty());
    let [surface] = parsed.surfaces.as_slice() else {
        panic!("one received mesh surface");
    };
    assert!(surface.received);
    let (vertices, triangles) = crate::test_support::mesh::tetrahedron();
    assert_eq!(surface.triangles, triangles);
    for (read, written) in surface.vertices.iter().zip(&vertices) {
        let read = read.get();
        assert!((read.x - written.x).abs() <= 1.0e-9);
        assert!((read.y - written.y).abs() <= 1.0e-9);
        assert!((read.z - written.z).abs() <= 1.0e-9);
    }
}

#[test]
fn a_received_mesh_without_its_mesh_file_is_refused() {
    let (transmit, _) = crate::test_support::mesh::received_pair();
    let records = super::PrimaryRecords::read(&transmit).unwrap().unwrap();
    let parsed = super::parse(&records, None);
    assert!(parsed.surfaces.is_empty());
    let [refusal] = parsed.refusals.as_slice() else {
        panic!("one refused mesh");
    };
    assert_eq!(
        refusal.cause,
        "states a receive index and no MESH FILE follows"
    );
}

#[test]
fn a_placement_rotates_a_normal_and_keeps_its_length_under_a_positive_scale() {
    let placement = Placement {
        rotation: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        translation: [1.0, 2.0, 3.0],
        scale: 2.0,
    };
    assert_eq!(placement.orient([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
}

#[test]
fn a_negative_scale_reverses_a_normal() {
    let placement = Placement {
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        translation: [0.0; 3],
        scale: -1.0,
    };
    assert_eq!(placement.orient([0.0, 0.0, 1.0]), [-0.0, -0.0, -1.0]);
}

#[test]
fn an_identity_placement_keeps_the_sign_of_a_zero_normal_component() {
    let placement = Placement {
        rotation: super::IDENTITY_ROTATION,
        translation: [0.0; 3],
        scale: 1.0,
    };
    let oriented = placement.orient([-0.0, 0.6, -0.8]);
    assert_eq!(
        oriented.map(f64::to_bits),
        [-0.0, 0.6, -0.8].map(f64::to_bits)
    );
}

#[test]
fn a_mirrored_placement_turns_the_corners_with_the_normal() {
    let mirror = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0];
    let turn = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    for (rotation, scale, turns) in [
        (turn, 2.0, false),
        (turn, -1.0, true),
        (mirror, 1.0, true),
        (mirror, -2.0, false),
    ] {
        let placement = Placement {
            rotation,
            translation: [3.0, 4.0, 5.0],
            scale,
        };
        assert_eq!(placement.turns_triangles(), turns);
        let mut corners = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        if turns {
            corners.swap(1, 2);
        }
        let [a, b, c] = corners.map(|corner| Vector3::from(placement.apply(corner)));
        let normal = Vector3::from(placement.orient([0.0, 0.0, 1.0]));
        assert!((b - a).cross(c - a).dot(normal) > 0.0);
    }
}
