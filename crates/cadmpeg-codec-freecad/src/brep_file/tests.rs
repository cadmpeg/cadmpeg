// SPDX-License-Identifier: Apache-2.0
//! B-rep files written and read back.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use super::{encoding, BrepCodec, Encoding};

fn cube(at: f64) -> CadIr {
    let corners = [0.0, 10.0]
        .into_iter()
        .flat_map(|z| {
            [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|[x, y]| [x + at, y, z])
        })
        .collect::<Vec<_>>();
    cadmpeg_test_support::polyhedron::polyhedron(
        &corners,
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
    )
    .expect("cube")
}

fn write(ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    BrepCodec
        .plan(EncodeInput::new(ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("write B-rep file");
    bytes
}

#[test]
fn a_solid_survives_the_file() {
    let bytes = write(&cube(5.0));
    let ir = BrepCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("read B-rep file")
        .into_parts()
        .0;
    assert_eq!(ir.source.as_ref().expect("source").format(), "brep");
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert!(ir.native.namespace_any("fcstd").is_none());
    assert_eq!(write(&ir).len(), write(&ir).len());
}

#[test]
fn the_version_line_names_the_encoding() {
    assert!(matches!(
        encoding(b"DBRep_DrawableShape\n\nCASCADE Topology V1, (c) Matra-Datavision\n"),
        Some((Encoding::Text, 21))
    ));
    assert!(matches!(
        encoding(b"\nOpen CASCADE Topology V4, (c) Open Cascade\n"),
        Some((Encoding::Binary, 1))
    ));
    assert!(encoding(b"text about CASCADE Topology V1").is_none());
}
