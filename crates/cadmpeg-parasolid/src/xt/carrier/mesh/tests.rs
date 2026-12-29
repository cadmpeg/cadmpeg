// SPDX-License-Identifier: Apache-2.0
//! Embedded mesh surface tests.

use cadmpeg_ir::math::Vector3;

use super::Placement;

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
fn a_mirrored_placement_turns_the_corners_with_the_normal() {
    let mirror = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0];
    let turn = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    for (rotation, scale, turns) in [
        (turn, 2.0, false),
        (turn, -1.0, true),
        (mirror, 1.0, true),
        (mirror, -2.0, false),
    ] {
        let placement = Placement::new(rotation, [3.0, 4.0, 5.0], scale).unwrap();
        assert_eq!(placement.turns_triangles(), turns);
        let mut corners = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        if turns {
            corners.swap(1, 2);
        }
        let [a, b, c] = corners.map(|corner| Vector3::from(placement.apply(corner).unwrap()));
        let normal = Vector3::from(placement.orient([0.0, 0.0, 1.0]).unwrap());
        assert!((b - a).cross(c - a).dot(normal) > 0.0);
    }
}

#[test]
fn non_uniform_scale_transforms_normals_by_normalized_cofactors() {
    let placement =
        Placement::new([2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], [0.0; 3], 1.0).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let out = placement.orient([s, s, 0.0]).unwrap();
    let inv_sqrt_5 = 5.0_f64.sqrt().recip();
    let expected = [inv_sqrt_5, 2.0 * inv_sqrt_5, 0.0];
    for (got, want) in out.into_iter().zip(expected) {
        assert!(
            (got - want).abs() <= 1.0e-12,
            "got {out:?}, want {expected:?}"
        );
    }
    assert_eq!(placement.orient([0.0; 3]), Some([0.0; 3]));
    assert!(Placement::new([0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], [0.0; 3], 1.0).is_err());
}

#[test]
fn mesh_and_assembly_share_transform_fact_with_their_translation_rules() {
    let rotation = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let translation = [1.0, 2.0, 3.0];
    let scale = 2.0;
    let mesh = Placement::new(rotation, translation, scale).unwrap();
    // parasolid.md §6.6: mesh places as scale * (R * p + t).
    assert_eq!(mesh.apply([1.0, 0.0, 0.0]), Some([4.0, 4.0, 6.0]));
    let fact = crate::xt::transfer::assembly::TransformFact {
        rotation,
        translation,
        scale,
        perspective: None,
    };
    // parasolid.md §5.4: assembly INSTANCE places as scale * R * p + t (mm).
    let placed = fact
        .placement()
        .unwrap()
        .apply_point(cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0))
        .unwrap()
        .get();
    assert_eq!([placed.x, placed.y, placed.z], [1002.0, 2000.0, 3000.0]);
}
