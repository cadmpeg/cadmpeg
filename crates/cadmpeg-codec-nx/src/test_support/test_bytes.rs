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

/// A construction lane holding one pair of fixed-point atoms.
pub(crate) const FIXED_LANE_BYTES: [u8; 36] = [
    0xff, 0x25, 0x25, 0x41, 0x00, 0x04, 0x01, 0x07, 0x01, 0xc0, 0x45, 0x10, 0x00, 0x80, 0x86, 0x02,
    0x00, 0x01, 0x00, 0x30, 0x40, 0, 0, 0, 0, 0, 0, 0xb0, 0xc0, 0, 0, 0, 0, 0, 0, 0,
];

/// A minimal JPEG stream: start of image, one APP0 and a frame header for a
/// 247 by 185 pixel image, end of image.
pub(crate) const JPEG_PREVIEW: [u8; 29] = [
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0xb9, 0x00,
    0xf7, 0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00, 0xff, 0xd9,
];

pub(crate) const MAGIC: &[u8; 8] = b"SPLMSSTR";

/// `bytes` with the byte at `offset` replaced by `value`.
pub(crate) fn with_byte(bytes: &[u8], offset: usize, value: u8) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes[offset] = value;
    bytes
}

/// Build the counted description and schema fields of a transmit header.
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
        ir.geometry.bodies.push(Body {
            id: body_id.clone(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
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
    ir.geometry.faces.push(Face {
        id: face_id,
        shell: shell_id,
        surface,
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
}

/// The fields every base-schema record starts with: the type `code`, the XMT,
/// the node id, then `references`.
pub(crate) fn base_record(code: u8, xmt: u32, node_id: u32, references: &[u32]) -> Vec<u8> {
    let mut bytes = u16::from(code).to_be_bytes().to_vec();
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(node_id.to_be_bytes());
    for &reference in references {
        bytes.extend(encoded_xmt(reference));
    }
    bytes
}

/// Rewrite the two-byte pointer cell at each site offset to the cell of its
/// value. Offsets index `stream` before the rewrite.
pub(crate) fn rewrite_cells(stream: &mut Vec<u8>, sites: &[(usize, u32)]) {
    let mut sites = sites.to_vec();
    sites.sort_unstable_by_key(|&(at, _)| std::cmp::Reverse(at));
    for (at, value) in sites {
        stream.splice(at..at + 2, encoded_xmt(value));
    }
}

/// The offset of the fixed record with type `tag` and two-byte identity `xmt`.
pub(crate) fn record_offset(stream: &[u8], tag: u8, xmt: u8) -> usize {
    find(stream, &[0, tag, 0, xmt]).expect("fixed record")
}

pub(crate) fn zlib_compress(raw: &[u8]) -> Vec<u8> {
    // Level 1 emits the `78 01` zlib header NX/Parasolid streams use.
    zlib_compress_at_level(raw, 1)
}

pub(crate) fn zlib_compress_at_level(raw: &[u8], level: u32) -> Vec<u8> {
    let mut e = ZlibEncoder::new(Vec::new(), Compression::new(level));
    e.write_all(raw).unwrap();
    e.finish().unwrap()
}
