// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic byte-fixture builders for the crate's `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.prt` byte images and embedded-stream payloads. They
//! construct raw bytes only; no native record type crosses in here.

use cadmpeg_core::bytes::find;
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
    let mut bytes = b"PS".to_vec();
    for field in [description, schema] {
        bytes.extend_from_slice(
            &u32::try_from(field.len())
                .expect("fixture field fits u32")
                .to_be_bytes(),
        );
        bytes.extend_from_slice(field.as_bytes());
    }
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

fn be_f64(v: f64) -> [u8; 8] {
    v.to_be_bytes()
}

/// Write three big-endian doubles into `rec` starting at `at`.
pub(crate) fn put_vec3(rec: &mut [u8], at: usize, xyz: [f64; 3]) {
    for (i, v) in xyz.iter().enumerate() {
        rec[at + 8 * i..at + 8 * i + 8].copy_from_slice(&be_f64(*v));
    }
}

pub(crate) fn put_f64(rec: &mut [u8], at: usize, v: f64) {
    rec[at..at + 8].copy_from_slice(&be_f64(v));
}

pub(crate) fn put_ref(rec: &mut [u8], at: usize, value: u16) {
    rec[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

/// A `FACE` record whose pointers are
/// `[next, previous, first loop, shell, surface]`, with sense `+`.
pub(crate) fn face_record(xmt: u16, tolerance: f64, pointers: [u16; 5]) -> Vec<u8> {
    let mut face = record(14, 39);
    put_ref(&mut face, 2, xmt);
    put_f64(&mut face, 10, tolerance);
    for (offset, pointer) in [18, 20, 22, 24, 26].into_iter().zip(pointers) {
        put_ref(&mut face, offset, pointer);
    }
    face[28] = b'+';
    face
}

/// A `LOOP` record whose pointers are `[first fin, face, next loop]`.
pub(crate) fn loop_record(xmt: u16, pointers: [u16; 3]) -> Vec<u8> {
    let mut loop_ = record(15, 16);
    put_ref(&mut loop_, 2, xmt);
    for (offset, pointer) in [10, 12, 14].into_iter().zip(pointers) {
        put_ref(&mut loop_, offset, pointer);
    }
    loop_
}

/// A `FIN` record whose pointers are
/// `[loop, forward, backward, vertex, other, edge, curve]`.
pub(crate) fn fin_record(xmt: u16, pointers: [u16; 7], sense: u8) -> Vec<u8> {
    let mut fin = record(17, 23);
    put_ref(&mut fin, 2, xmt);
    for (offset, pointer) in [6, 8, 10, 12, 14, 16, 18].into_iter().zip(pointers) {
        put_ref(&mut fin, offset, pointer);
    }
    fin[22] = sense;
    fin
}

pub(crate) fn encoded_xmt(value: u32) -> Vec<u8> {
    let mut out = Vec::new();
    cadmpeg_parasolid::pointer::write(&mut out, value).expect("fixture pointer is in range");
    out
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

/// One fixed-length analytic record: a `00 <tag>` header then zeroed payload the
/// caller fills at the documented offsets.
pub(crate) fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut r = vec![0u8; len];
    r[0] = 0x00;
    r[1] = tag;
    r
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
