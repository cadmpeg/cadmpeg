// SPDX-License-Identifier: Apache-2.0
//! Mesh files through the public codec.

use std::io::Cursor;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::{Codec, DecodeOptions};
use cadmpeg_mesh::Mesh;

use crate::ThreeMfCodec;

#[test]
fn a_written_file_keeps_each_mesh() {
    let mesh = Mesh {
        name: Some("a < b".to_owned()),
        positions: vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.5, 0.0),
        ],
        triangles: vec![[0, 1, 2]],
    };
    let bytes = crate::write::write(&[mesh.clone(), mesh.clone()]).expect("write mesh file");
    let (ir, ..) = ThreeMfCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode mesh file")
        .into_parts();
    assert_eq!(ir.model.tessellations.len(), 2);
    for tessellation in &ir.model.tessellations {
        let points: Vec<Point3> = tessellation
            .vertices()
            .into_iter()
            .map(cadmpeg_ir::scalar::FinitePoint3::get)
            .collect();
        assert_eq!(points, mesh.positions);
        assert_eq!(tessellation.triangles(), mesh.triangles);
    }
}

#[test]
fn a_damaged_file_is_refused() {
    let read = ThreeMfCodec.decode(&mut Cursor::new(b"PK\x03\x04"), &DecodeOptions::default());
    let empty = read.map_or(true, |read| read.ir().model.tessellations.is_empty());
    assert!(empty);
}
