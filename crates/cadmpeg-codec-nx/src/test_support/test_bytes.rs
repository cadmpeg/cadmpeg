// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic byte-fixture builders for the crate's `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.prt` byte images and embedded-stream payloads. They
//! construct raw bytes only; no native record type crosses in here.

use cadmpeg_core::bytes::find;
use cadmpeg_parasolid::test_support::encoded_xmt;
use cadmpeg_parasolid::test_support::transmit::transmit_prefix;
use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;

pub(crate) const JPEG_PREVIEW: [u8; 29] = [
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0xb9, 0x00,
    0xf7, 0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00, 0xff, 0xd9,
];

pub(crate) const MAGIC: &[u8; 8] = b"SPLMSSTR";

pub(crate) fn with_byte(bytes: &[u8], offset: usize, value: u8) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes[offset] = value;
    bytes
}

pub(crate) fn transmit_preamble(description: &str, schema: &str) -> Vec<u8> {
    let mut bytes = transmit_prefix(description.as_bytes(), schema.as_bytes());
    bytes.push(0);
    bytes
}

pub(crate) fn shifted_f64_bytes(value: f64) -> [u8; 8] {
    let mut bytes = value.to_be_bytes();
    bytes[0] -= 0x10;
    bytes
}

pub(crate) fn attach_test_body_surface(
    ir: &mut cadmpeg_ir::document::CadIr,
    body_id: &cadmpeg_ir::ids::BodyId,
    surface: cadmpeg_ir::ids::SurfaceId,
) {
    use cadmpeg_ir::ids::{FaceId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Face, Region, Sense, Shell};

    let region_id = RegionId::mint(format!("{body_id}:region")).expect("identity grammar");
    let shell_id = ShellId::mint(format!("{body_id}:shell")).expect("identity grammar");
    if !ir.geometry.bodies.iter().any(|body| body.id == *body_id) {
        ir.geometry
            .bodies
            .push(Body::new(body_id.clone(), BodyKind::Solid));
        ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id.clone(),
            vec![shell_id.clone()],
        ));
    }
    let face_id = FaceId::mint(format!("{body_id}:face:{}", ir.geometry.faces.len()))
        .expect("identity grammar");
    if !ir.geometry.shells.iter().any(|shell| shell.id == shell_id) {
        ir.geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id));
    }
    ir.geometry.faces.push(Face::new(
        face_id,
        shell_id,
        surface,
        Sense::Forward,
        cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
    ));
}

pub(crate) fn base_record(code: u8, xmt: u32, node_id: u32, references: &[u32]) -> Vec<u8> {
    let mut bytes = u16::from(code).to_be_bytes().to_vec();
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(node_id.to_be_bytes());
    for &reference in references {
        bytes.extend(encoded_xmt(reference));
    }
    bytes
}

pub(crate) fn rewrite_cells(stream: &mut Vec<u8>, sites: &[(usize, u32)]) {
    let mut sites = sites.to_vec();
    sites.sort_unstable_by_key(|&(at, _)| std::cmp::Reverse(at));
    for (at, value) in sites {
        stream.splice(at..at + 2, encoded_xmt(value));
    }
}

pub(crate) fn record_offset(stream: &[u8], tag: u8, xmt: u8) -> usize {
    find(stream, &[0, tag, 0, xmt]).expect("fixed record")
}

pub(crate) fn zlib_compress(raw: &[u8]) -> Vec<u8> {
    zlib_compress_at_level(raw, 1)
}

pub(crate) fn zlib_compress_at_level(raw: &[u8], level: u32) -> Vec<u8> {
    let mut e = ZlibEncoder::new(Vec::new(), Compression::new(level));
    e.write_all(raw).unwrap();
    e.finish().unwrap()
}

/// A PNG image with an empty data chunk.
pub(crate) fn png_image(width: u32, height: u32) -> Vec<u8> {
    let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
    let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
    for (kind, data) in [
        (b"IHDR", [size.as_slice(), &[8, 2, 0, 0, 0]].concat()),
        (b"IDAT", Vec::new()),
        (b"IEND", Vec::new()),
    ] {
        image.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
        image.extend(kind);
        image.extend(data);
        image.extend([0; 4]);
    }
    image
}
