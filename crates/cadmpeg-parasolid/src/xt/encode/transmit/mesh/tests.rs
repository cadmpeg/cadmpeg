// SPDX-License-Identifier: Apache-2.0
//! MESH record writer tests.

use cadmpeg_ir::math::Point3;

use super::super::write_transmit_stream;
use super::{declaration, tooth_len, MESH};
use crate::records::PrimaryRecords;
use crate::test_support::mesh::{mesh_body, profile, tetrahedron};
use crate::xt::carrier::mesh;

#[test]
fn a_polygonal_face_writes_an_embedded_mesh_that_reads_back() {
    let (vertices, triangles) = tetrahedron();
    let stream = write_transmit_stream(&mesh_body(vertices.clone(), triangles.clone()), &profile())
        .expect("the mesh body states a transmit stream");
    let records = PrimaryRecords::read(&stream)
        .expect("printable field names")
        .expect("an embedded-schema transmit stream");
    assert!(records.is_terminated());
    let parsed = mesh::parse(&records, None);
    assert!(parsed.refusals.is_empty());
    let [surface] = parsed.surfaces.as_slice() else {
        panic!("one mesh surface");
    };
    assert!(!surface.received);
    assert_eq!(surface.triangles, triangles);
    assert_eq!(surface.vertices.len(), vertices.len());
    for (read, written) in surface.vertices.iter().zip(&vertices) {
        let read = read.get();
        assert!((read.x - written.x).abs() <= 1.0e-9);
        assert!((read.y - written.y).abs() <= 1.0e-9);
        assert!((read.z - written.z).abs() <= 1.0e-9);
    }
    let mesh = records
        .nodes()
        .find(|node| node.kind() == MESH)
        .expect("one MESH record");
    let bounds = mesh
        .field_range("mesh_box")
        .and_then(|range| stream.get(range))
        .expect("a mesh box");
    let bounds = bounds
        .chunks_exact(8)
        .map(|bytes| f64::from_be_bytes(bytes.try_into().expect("eight bytes")))
        .collect::<Vec<_>>();
    assert_eq!(bounds, [0.0, 0.01, 0.0, 0.02, 0.0, 0.03]);
}

#[test]
fn a_mesh_larger_than_one_tooth_spans_several_teeth() {
    let count = tooth_len() + 2;
    let vertices = (0..count)
        .map(|index| {
            Point3::new(
                f64::from(u32::try_from(index).expect("small index")),
                1.0,
                2.0,
            )
        })
        .collect::<Vec<_>>();
    let last = u32::try_from(count - 1).expect("small index");
    let triangles = (0..last - 1)
        .map(|index| [index, index + 1, last])
        .collect::<Vec<_>>();
    let stream = write_transmit_stream(&mesh_body(vertices, triangles.clone()), &profile())
        .expect("the mesh body states a transmit stream");
    let records = PrimaryRecords::read(&stream).unwrap().unwrap();
    let parsed = mesh::parse(&records, None);
    let [surface] = parsed.surfaces.as_slice() else {
        panic!("one mesh surface");
    };
    assert_eq!(surface.vertices.len(), count);
    assert_eq!(surface.triangles, triangles);
}

#[test]
fn only_mesh_types_have_a_declaration() {
    assert!(declaration(MESH).is_some());
    assert!(declaration(crate::records::node_type::FACE).is_none());
}

#[test]
fn a_shading_tessellation_writes_per_vertex_normals_that_read_back_exactly() {
    let source = crate::test_support::mesh::mesh_only_body(cadmpeg_ir::topology::BodyKind::General)
        .expect("the mesh fixture");
    let meshed = crate::xt::encode::mesh_bodies(&source).expect("the mesh body is stated");
    let stream =
        write_transmit_stream(&meshed.ir, &profile()).expect("the mesh body states a stream");
    let records = PrimaryRecords::read(&stream).unwrap().unwrap();
    let parsed = mesh::parse(&records, None);
    let [surface] = parsed.surfaces.as_slice() else {
        panic!("one mesh surface");
    };
    let written = source.model.tessellations[0].vertex_normals();
    assert_eq!(surface.normals.as_deref(), Some(written.as_slice()));
    let psm = records
        .nodes()
        .find(|node| node.kind() == super::PSM_MESH)
        .expect("one PSM mesh");
    assert_eq!(psm.byte("normal_type"), Some(super::VERTEX_NORMALS));
}

#[test]
fn a_polygonal_face_without_a_tessellation_states_no_normals() {
    let (vertices, triangles) = tetrahedron();
    let stream = write_transmit_stream(&mesh_body(vertices, triangles), &profile())
        .expect("the mesh body states a transmit stream");
    let records = PrimaryRecords::read(&stream).unwrap().unwrap();
    let parsed = mesh::parse(&records, None);
    let [surface] = parsed.surfaces.as_slice() else {
        panic!("one mesh surface");
    };
    assert!(surface.normals.is_none());
}
