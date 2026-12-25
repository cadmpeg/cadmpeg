// SPDX-License-Identifier: Apache-2.0
//! Embedded mesh surface tests.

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
