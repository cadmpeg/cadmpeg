// SPDX-License-Identifier: Apache-2.0
//! Synthetic C3D Labs (`.c3d`) and foreign-format fixtures for unit and
//! integration tests.

use std::io::{Cursor, Write as _};

use flate2::write::ZlibEncoder;
use flate2::Compression;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub(crate) fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("zlib write");
    encoder.finish().expect("zlib finish")
}

pub(crate) fn encode_utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2 + 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&[0, 0]);
    out
}

fn push_u16(out: &mut Vec<u8>, val: u16, big_endian: bool) {
    if big_endian {
        out.extend_from_slice(&val.to_be_bytes());
    } else {
        out.extend_from_slice(&val.to_le_bytes());
    }
}

fn push_u32(out: &mut Vec<u8>, val: u32, big_endian: bool) {
    if big_endian {
        out.extend_from_slice(&val.to_be_bytes());
    } else {
        out.extend_from_slice(&val.to_le_bytes());
    }
}

fn append_c3ds_section(
    out: &mut Vec<u8>,
    kind_code: u16,
    zlib_flag: bool,
    payload: &[u8],
    big_endian: bool,
) {
    out.extend_from_slice(b"C3DS");
    push_u16(out, kind_code, big_endian);
    push_u16(out, u16::from(zlib_flag), big_endian);
    let len = u32::try_from(payload.len()).expect("section fits u32");
    push_u32(out, len, big_endian);
    out.extend_from_slice(payload);
}

/// Canonical little-endian versioned binary `.c3d` model stream with extended
/// build tag, framed `C3DS` sections (both raw and zlib-compressed), metadata,
/// and all C3D object families.
pub(crate) fn synthetic_binary_le_model() -> Vec<u8> {
    let build_tag = b"C3D-Modeler-2024.1-r12";
    let mut out = Vec::new();
    out.extend_from_slice(b"C3D\0");
    // flags: LE (0) | zlib (0x02) | double (0) | extended header (0x08) = 0x0A
    out.push(0x0A);
    // encoding mode: 0x01 = binary
    out.push(0x01);
    push_u16(&mut out, 2024, false); // major
    push_u16(&mut out, 1, false); // minor
    push_u16(&mut out, 12, false); // patch
    push_u16(&mut out, 5, false); // section count hint
    push_u16(
        &mut out,
        u16::try_from(build_tag.len()).expect("tag len"),
        false,
    );
    out.extend_from_slice(build_tag);

    let mut meta_sec = Vec::new();
    meta_sec.extend_from_slice(b"MbModel\0Name=Gearbox Housing\0Author=C3D Test Bench\0");
    meta_sec.extend_from_slice(b"Application=C3D Modeler\0Units=mm\0Schema=C3D-2024\0");
    meta_sec.extend_from_slice(&encode_utf16le(
        "Comments=Synthetic clean-room test fixture",
    ));
    append_c3ds_section(&mut out, 1, false, &meta_sec, false);

    let brep_z = zlib_compress(b"MbSolid\0MbFaceShell\0MbFace\0MbSurface\0MbPlane\0MbLoop\0");
    append_c3ds_section(&mut out, 2, true, &brep_z, false);

    let curves_z = zlib_compress(b"MbWireFrame\0MbCurve3D\0MbNurbs3D\0MbContour\0");
    append_c3ds_section(&mut out, 3, true, &curves_z, false);

    let asm_z = zlib_compress(b"MbAssembly\0MbInstance\0MbPlacement3D\0");
    append_c3ds_section(&mut out, 4, true, &asm_z, false);

    let mesh_attr = b"MbMesh\0MbGrid\0MbAttribute\0MbColor\0MbPmi\0";
    append_c3ds_section(&mut out, 5, false, mesh_attr, false);

    out
}

/// Canonical big-endian `C3DB` versioned binary stream with single precision
/// and an unframed embedded zlib stream.
pub(crate) fn synthetic_binary_be_model() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"C3DB");
    // flags: BE (0x01) | zlib (0x02) | float (0x04) = 0x07
    out.push(0x07);
    out.push(0x01); // binary
    push_u16(&mut out, 2023, true);
    push_u16(&mut out, 2, true);
    push_u16(&mut out, 4, true);
    push_u16(&mut out, 0, true);
    push_u16(&mut out, 0, true);

    out.extend_from_slice(b"Name=BigEndianBracket\0Units=m\0");
    let compressed = zlib_compress(b"MbModel\0MbSolid\0MbFace\0MbAttribute\0");
    out.extend_from_slice(&compressed);
    out
}

/// Canonical labeled binary `.c3d` stream (`c3d:binary ...`).
pub(crate) fn synthetic_labeled_binary_stream() -> Vec<u8> {
    let mut out =
        b"c3d:binary version=2024.0 endian=le precision=double build=c3d-release zlib\n".to_vec();
    out.extend_from_slice(b"Name=Shaft Assembly\0Application=KOMPAS-3D\0");
    out.extend_from_slice(&zlib_compress(
        b"MbModel\0MbSolid\0MbCylinderSurface\0MbAssembly\0MbInstance\0",
    ));
    out
}

/// Canonical `#C3D-V...` ASCII `.c3d` stream with structured `SECTION` blocks.
pub(crate) fn synthetic_ascii_model() -> Vec<u8> {
    concat!(
        "#C3D-V2024.1 ascii double build=C3D-ASCII-Test\n",
        "SECTION HEADER\n",
        "Name: Flange Plate\n",
        "Author: Clean Room\n",
        "Application: C3D Viewer\n",
        "Units: mm\n",
        "Created: 2026-01-15\n",
        "END_SECTION\n",
        "SECTION TOPOLOGY\n",
        "MbModel 1\n",
        "MbSolid 10\n",
        "MbFace 11\n",
        "MbSurface 12\n",
        "MbCurve3D 13\n",
        "END_SECTION\n",
        "SECTION ATTRIBUTES\n",
        "MbAttribute 20\n",
        "MbColor 21\n",
        "END_SECTION\n",
    )
    .as_bytes()
    .to_vec()
}

/// Canonical `c3d:ascii` and `C3D V...` and `MbModel C3D` header variants.
pub(crate) fn synthetic_c3d_space_ascii() -> Vec<u8> {
    b"C3D V2022.4 ascii MbModel\nName=SpacedHeader\nMbSolid\nMbFace\n".to_vec()
}

pub(crate) fn synthetic_mbmodel_header_binary() -> Vec<u8> {
    b"MbModel C3D binary V2024.2 le\nName=MbModelRoot\0MbSolid\0MbSurface\0".to_vec()
}

/// Builds a ZIP archive containing arbitrary `(name, payload, deflate)` members.
pub(crate) fn build_zip(members: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for &(name, data, deflate) in members {
            let method = if deflate {
                CompressionMethod::Deflated
            } else {
                CompressionMethod::Stored
            };
            let opts = SimpleFileOptions::default().compression_method(method);
            writer.start_file(name, opts).expect("zip start file");
            writer.write_all(data).expect("zip write");
        }
        writer.finish().expect("zip finish");
    }
    cursor.into_inner()
}

/// Canonical ZIP-wrapped `.c3d` container with a deflated primary `.c3d` member
/// and a sidecar metadata member.
pub(crate) fn synthetic_zip_c3d_package() -> Vec<u8> {
    let inner = synthetic_binary_le_model();
    build_zip(&[
        ("readme.txt", b"C3D package metadata\n", false),
        ("models/housing.c3d", &inner, true),
    ])
}

/// Refused `c3d:unknown` variants.
pub(crate) fn synthetic_unknown_binary_mode() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"C3D\0");
    out.push(0x00); // flags ok
    out.push(0x7F); // unsupported encoding mode
    out.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out
}

pub(crate) fn synthetic_unknown_reserved_flags() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"C3D\0");
    out.push(0x80); // reserved high flag bit set
    out.push(0x01);
    out.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out
}

pub(crate) fn synthetic_unknown_scheme_mode() -> Vec<u8> {
    b"c3d:xml version=2024.1\n<MbModel/>\n".to_vec()
}

pub(crate) fn synthetic_truncated_binary_magic() -> Vec<u8> {
    b"C3D\0\x00\x01\x01".to_vec()
}

/// Unrelated biomechanics / motion-capture `.c3d` (c3d.org) 512-byte header.
pub(crate) fn foreign_biomechanics_c3d() -> Vec<u8> {
    let mut buf = vec![0u8; 1024];
    buf[0] = 0x02; // parameter section starts at block 2
    buf[1] = 0x50; // motion-capture C3D magic byte (0x50 = 'P')
    buf[2] = 0x20; // 32 markers
    buf[512] = 0x01;
    buf[513] = 0x50;
    buf
}

/// Corrupt zlib & truncated `C3DS` section fixture.
pub(crate) fn synthetic_corrupt_sections_and_zlib() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"C3D\0");
    out.push(0x02); // LE + zlib declared
    out.push(0x01); // binary
    push_u16(&mut out, 2024, false);
    push_u16(&mut out, 1, false);
    push_u16(&mut out, 0, false);
    push_u16(&mut out, 1, false);
    push_u16(&mut out, 0, false);

    // Truncated C3DS section claiming 9999 bytes when only 12 remain.
    out.extend_from_slice(b"C3DS");
    push_u16(&mut out, 2, false);
    push_u16(&mut out, 0, false);
    push_u32(&mut out, 9999, false);
    // Corrupt zlib header (0x78 0x9C) followed by garbage bytes.
    out.extend_from_slice(
        b"\x78\x9c\xff\xff\xee\xdd\xcc\xbb\xaa\x99\x88\x77\x66\x55\x44\x33\x22\x11",
    );
    out
}
