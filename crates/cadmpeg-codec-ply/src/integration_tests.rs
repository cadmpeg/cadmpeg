// SPDX-License-Identifier: Apache-2.0
//! Mesh files through the public codec.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::PlyCodec;

const SAMPLE: &[u8] = b"ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nelement face 4\nproperty list uchar uint vertex_indices\nend_header\n0 0 0\n1 0 0\n0 1 0\n0 0 1\n3 0 2 1\n3 0 1 3\n3 1 2 3\n3 0 3 2\n";

fn decode(bytes: &[u8]) -> CadIr {
    PlyCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode mesh file")
        .into_parts()
        .0
}

fn write(ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    PlyCodec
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
fn a_damaged_file_is_refused() {
    let read = PlyCodec.decode(
        &mut Cursor::new(b"ply\nformat ascii 1.0\nelement vertex 3\n"),
        &DecodeOptions::default(),
    );
    let empty = read.map_or(true, |read| read.ir().model.tessellations.is_empty());
    assert!(empty);
}
