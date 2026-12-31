// SPDX-License-Identifier: Apache-2.0
//! Synthetic test fixtures for [`crate::CoCreateCodec`].

use std::io::Write as _;

use cadmpeg_test_support::zip_fixture::{archive, stored_archive, RawEntry};
use flate2::write::{DeflateEncoder, GzEncoder};
use flate2::Compression;

use crate::lzw::encode_lzw_for_test;

pub(crate) const PKG_STREAM: &[u8] = b"\
SD-Package 3.0\n\
product: Creo Elements/Direct Modeling 20.5\n\
release: 20.5.0.0\n\
units: mm\n\
author: Ada Lovelace\n\
created: 2026-01-15\n\
model_name: HousingBlock\n\
part_number: PN-1042\n\
revision: B\n\
BEGIN contents\n\
member body_01.sdpc type=part size=16\n\
member features.dat type=feature size=8\n\
END contents\n\
part P1 name=\"HousingBlock\"\n\
BREP solid_01\n\
DIRECT_MODELING blend_01\n\
BEGIN_BINARY\n\
\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f";

pub(crate) const BDL_STREAM: &[u8] = b"\
SD-Bundle 2.1\n\
product: CoCreate OneSpace Designer 2007\n\
release: 15.0\n\
units: inches\n\
title: GearBox Bundle\n\
contents:\n\
main_asm.sdac | assembly | 128\n\
gear_part.sdpc | part | 64\n\
sheet_01.mi | drawing | 32\n\
thumb.png | preview | 16\n\
assembly A1 name=\"GearBox\"\n\
part P1 name=\"Gear\" parent=\"A1\"\n\
instance I1 ref=\"P1\" parent=\"A1\" translate=\"10.0 20.0 30.0\"\n\
RELATION align_shaft_axis\n\
FEATURE workplane_top\n";

pub(crate) const SDPC_STREAM: &[u8] = b"\
SD-PartContent 4.2\n\
product: PESD SolidDesigner\n\
units: mm\n\
model_name: Flange\n\
BEGIN_MEMBER flange.brep type=brep size=12\n\
\x00\xde\xad\xbe\xef\x01\x02\x03\x04\x05\x06\x07\n\
END_MEMBER\n\
FEATURE chamfer_01\n";

pub(crate) const SDAC_STREAM: &[u8] = b"\
(SD-AssemblyContent 20.4)\n\
(:product \"Creo Elements/Direct Modeling\")\n\
(:units \"millimeters\")\n\
(:model_name \"PumpAssembly\")\n\
(assembly :id \"A0\" :name \"PumpAssembly\")\n\
(part :id \"P1\" :name \"Impeller\" :parent \"A0\")\n\
(instance :id \"I1\" :ref \"P1\" :parent \"A0\" :transform \"1 0 0 15 0 1 0 25 0 0 1 5\")\n\
(relation mate_coaxial)\n";

pub(crate) fn gzip_bytes(payload: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload).expect("write gzip");
    encoder.finish().expect("finish gzip")
}

pub(crate) fn lzw_bytes(payload: &[u8]) -> Vec<u8> {
    encode_lzw_for_test(payload)
}

fn deflated_entry(name: &str, plain: &[u8]) -> RawEntry {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(plain).expect("write deflate");
    let compressed = encoder.finish().expect("finish deflate");
    RawEntry::compressed(name, 8, &compressed, plain)
}

pub(crate) fn zip_bundle_archive() -> Vec<u8> {
    let gzipped_part = gzip_bytes(SDPC_STREAM);
    archive(&[
        RawEntry::stored(
            "contents",
            b"contents\nproduct: Creo Elements/Direct Modeling 20.5\ntype: bundle\nunits: mm\n",
        ),
        deflated_entry("main.sdac", SDAC_STREAM),
        RawEntry::stored("parts/flange.sdpc", &gzipped_part),
        RawEntry::stored("drawings/sheet1.mi", b"MI 3.20 drawing placeholder"),
        RawEntry::stored("preview_thumb.png", b"\x89PNG\r\n\x1a\n"),
    ])
}

pub(crate) fn zip_single_sdpc_archive() -> Vec<u8> {
    stored_archive(&[("flange.sdpc", SDPC_STREAM)])
}

pub(crate) fn zip_single_pkg_archive() -> Vec<u8> {
    archive(&[deflated_entry("housing.pkg", PKG_STREAM)])
}

pub(crate) fn corrupt_central_directory_pkg_zip() -> Vec<u8> {
    let mut bytes = stored_archive(&[("housing.pkg", PKG_STREAM)]);
    if let Some(pos) = bytes.windows(4).rposition(|w| w == b"PK\x05\x06") {
        bytes.truncate(pos);
    }
    bytes
}

pub(crate) fn generic_tar_archive() -> Vec<u8> {
    let mut block = vec![0_u8; 1024];
    block[..9].copy_from_slice(b"hello.txt");
    block[257..262].copy_from_slice(b"ustar");
    block[263..265].copy_from_slice(b"00");
    block
}
