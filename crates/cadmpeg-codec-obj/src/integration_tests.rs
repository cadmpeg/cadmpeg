// SPDX-License-Identifier: Apache-2.0
//! Mesh files through the public codec.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};
use cadmpeg_mesh::MeshLossCode;

use crate::ObjCodec;

const SAMPLE: &[u8] = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 2 3 4\nf 1 4 3\n";

fn decode(bytes: &[u8]) -> CadIr {
    ObjCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode mesh file")
        .into_parts()
        .0
}

fn write(ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    ObjCodec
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

fn reports(text: &str, code: MeshLossCode) -> bool {
    let read = ObjCodec
        .decode(&mut Cursor::new(text.as_bytes()), &DecodeOptions::default())
        .expect("decode mesh file");
    let losses = &read.report().losses;
    losses.iter().any(|loss| loss.code == code.note("").code)
}

#[test]
fn a_material_and_a_broken_facet_are_reported() {
    let plain = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let painted = format!("usemtl red\n{plain}");
    let broken = format!("{plain}f 1 2 99\n");
    for (text, material, facet) in [
        (plain, false, false),
        (painted.as_str(), true, false),
        (broken.as_str(), false, true),
    ] {
        assert_eq!(reports(text, MeshLossCode::SourceMaterialOmitted), material);
        assert_eq!(reports(text, MeshLossCode::SourceFacetSkipped), facet);
        assert!(reports(text, MeshLossCode::SourceUnitAssumed));
    }
}
