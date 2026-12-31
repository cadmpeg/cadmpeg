// SPDX-License-Identifier: Apache-2.0
//! Mesh files through the public codec.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::StlCodec;

const SAMPLE: &[u8] = b"solid s\nfacet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 0 1 0\nvertex 1 0 0\nendloop\nendfacet\nfacet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 0 1\nendloop\nendfacet\nfacet normal 0 0 0\nouter loop\nvertex 1 0 0\nvertex 0 1 0\nvertex 0 0 1\nendloop\nendfacet\nfacet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 0 0 1\nvertex 0 1 0\nendloop\nendfacet\nendsolid s\n";

fn decode(bytes: &[u8]) -> CadIr {
    StlCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode mesh file")
        .into_parts()
        .0
}

fn write(ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    StlCodec
        .plan(EncodeInput::new(ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("write mesh file");
    bytes
}

#[test]
fn a_written_file_keeps_the_mesh() {
    let source = decode(SAMPLE);
    let read = decode(&write(&source));
    let [before, after] = [&source, &read].map(|ir| &ir.model.tessellations[0]);
    assert_eq!(before.triangles().len(), 4);
    assert_eq!(before.triangles(), after.triangles());
    assert_eq!(before.vertices(), after.vertices());
}

#[test]
fn an_ascii_file_keeps_the_mesh() {
    let source = decode(SAMPLE);
    let meshes = [cadmpeg_mesh::Mesh {
        name: None,
        positions: source.model.tessellations[0]
            .vertices()
            .into_iter()
            .map(cadmpeg_ir::scalar::FinitePoint3::get)
            .collect(),
        triangles: source.model.tessellations[0].triangles(),
    }];
    let read = decode(&crate::write::ascii(&meshes));
    let [before, after] = [&source, &read].map(|ir| &ir.model.tessellations[0]);
    assert_eq!(before.triangles(), after.triangles());
    assert_eq!(before.vertices(), after.vertices());
}

#[test]
fn a_damaged_file_is_refused() {
    let read = StlCodec.decode(
        &mut Cursor::new(b"solid x\nfacet"),
        &DecodeOptions::default(),
    );
    let empty = read.map_or(true, |read| read.ir().model.tessellations.is_empty());
    assert!(empty);
}
