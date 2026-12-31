// SPDX-License-Identifier: Apache-2.0
//! Synthetic Autodesk Navisworks (`.nwd`, `.nwc`) and foreign-format fixtures
//! for unit and integration tests.

use std::io::Write as _;

use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::compound::{compound_fixture, directory_entry};
use flate2::write::ZlibEncoder;
use flate2::Compression;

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

/// Canonical `#LcUStream-V1.1` Navisworks Document (`.nwd`) with publish
/// metadata, protection/expiry flags, and multiple embedded zlib streams
/// covering scene graph, geometry, viewpoints, clash tests, and properties.
pub(crate) fn synthetic_nwd_document() -> Vec<u8> {
    let mut out =
        b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n".to_vec();

    // Uncompressed publish preamble with ASCII and UTF-16LE metadata.
    out.extend_from_slice(b"LcOpPublish\0");
    out.extend_from_slice(b"Title=Hospital Wing Federated Model\0");
    out.extend_from_slice(b"Author=BIM Coordination Team\0");
    out.extend_from_slice(b"Publisher=Example AEC Studio\0");
    out.extend_from_slice(&encode_utf16le(
        "Copyright=Copyright 2026 Example AEC Studio",
    ));
    out.extend_from_slice(b"Subject=MEP and Structural Review\0");
    out.extend_from_slice(b"PublishedFor=Design Review Milestone\0");
    out.extend_from_slice(b"MayBeResaved=false\0");
    out.extend_from_slice(b"PreventObjectPropertyExport=true\0");

    // Embedded zlib streams for opaque subsystems.
    let scene_payload = zlib_compress(b"LcOaPartition\0RootModel\0LcOaNode\0Level01\0");
    let geom_payload = zlib_compress(b"LcOaGeometry\0FragStream\0\x01\x02\x03\x04\x05\x06");
    let view_payload = zlib_compress(b"LcOpViewpoint\0SavedViewpoints\0Entry Lobby\0");
    let clash_payload = zlib_compress(b"LcClTest\0ClashDetective\0HVAC vs Beams\0");
    let props_payload = zlib_compress(b"LcOaProperty\0PropertyTable\0FireRating=2HR\0");

    for payload in [
        &scene_payload,
        &geom_payload,
        &view_payload,
        &clash_payload,
        &props_payload,
    ] {
        out.extend_from_slice(b"\x00\x00\x00\x00");
        out.extend_from_slice(payload);
    }
    out
}

/// Password-protected and expiry-dated `.nwd` document fixture.
pub(crate) fn synthetic_protected_nwd() -> Vec<u8> {
    let mut out =
        b"#LcUStream-V1.1 binary double release C lichunk-008 navisworks:502 lizlib\n".to_vec();
    out.extend_from_slice(b"LcOpPublish\0");
    out.extend_from_slice(b"Title=Confidential Tower\0");
    out.extend_from_slice(b"Author=Lead Coordinator\0");
    out.extend_from_slice(b"PasswordProtected=true\0");
    out.extend_from_slice(b"DisplayAtPassword=true\0");
    out.extend_from_slice(b"Expires=2027-06-30\0");
    let opaque = zlib_compress(b"LcOaPartition\0LcOaGeometry\0encrypted-envelope");
    out.extend_from_slice(&opaque);
    out
}

/// Canonical `#LcUStream-V1.1` Navisworks Cache (`.nwc`) fixture.
pub(crate) fn synthetic_nwc_cache() -> Vec<u8> {
    let mut out = b"#LcUStream-V1.1 binary double release C lichunk-007 nwc:448 lizlib\n".to_vec();
    out.extend_from_slice(b"LcNwc\0CacheValidity\0SourceFile=structural_frame.rvt\0");
    let cache_stream = zlib_compress(b"LcOaPartition\0LcOaGeometry\0LcOaProperty\0SteelFrame\0");
    out.extend_from_slice(&cache_stream);
    out
}

/// `#LcUStream-V1.1` cache detected by body `CacheValidity` / `LcNwc` markers
/// when the header uses generic `navisworks:` schema token.
pub(crate) fn synthetic_nwc_by_body_markers() -> Vec<u8> {
    let mut out =
        b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n".to_vec();
    let payload =
        zlib_compress(b"LcNwc\0CacheValidity\0SourceFile=bridge_deck.dwg\0LcOaGeometry\0");
    out.extend_from_slice(&payload);
    out
}

/// Explicit labeled binary `NavisWorks NWD` fixture.
pub(crate) fn synthetic_labeled_nwd() -> Vec<u8> {
    let mut out = b"NavisWorks NWD V2024 lizlib\n".to_vec();
    let payload = zlib_compress(b"Title=Labeled Bridge\0LcOaPartition\0LcOaGeometry\0");
    out.extend_from_slice(&payload);
    out
}

/// Explicit NUL-framed `NavisWorks\0NWC\0V1.1\0` fixture.
pub(crate) fn synthetic_nul_labeled_nwc() -> Vec<u8> {
    let mut out = b"NavisWorks\0NWC\0V1.1\0".to_vec();
    out.extend_from_slice(b"SourceFile=ductwork.ifc\0LcOaGeometry\0");
    out
}

/// Truncated/noncanonical `#LcUStream` fixture that `detect()` rejects but
/// forced `open()`/`decode()` recovers under `nwd:unknown`.
pub(crate) fn synthetic_truncated_lcustream() -> Vec<u8> {
    b"#LcUStream-V1.1\n\x01\x02\x03\x04".to_vec()
}

/// `#LcUStream` fixture declaring `lizlib` with corrupt zlib bytes.
pub(crate) fn synthetic_corrupt_zlib_nwd() -> Vec<u8> {
    let mut out =
        b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n".to_vec();
    out.extend_from_slice(&[0x78, 0x9c, 0xff, 0xff, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x00]);
    out
}

/// Builds a minimal OLE2 `\x05SummaryInformation` property set with Title & Author.
fn ole_summary_info(title: &str, author: &str) -> Vec<u8> {
    let mut buf = vec![0u8; 48];
    put_u16(&mut buf, 0, 0xfffe); // byte order
    put_u16(&mut buf, 2, 0); // format
    put_u32(&mut buf, 24, 1); // section count
    put_u32(&mut buf, 44, 48); // section 0 offset

    // Section header (8 bytes) + 2 property descriptors (16 bytes) = 24 bytes
    let title_off = 24u32;
    let title_bytes = format!("{title}\0").into_bytes();
    let title_len = u32::try_from(title_bytes.len()).expect("title len");
    let author_off = title_off + 8 + title_len;
    let author_bytes = format!("{author}\0").into_bytes();
    let author_len = u32::try_from(author_bytes.len()).expect("author len");
    let section_size = author_off + 8 + author_len;

    let mut sec = Vec::new();
    sec.extend_from_slice(&section_size.to_le_bytes());
    sec.extend_from_slice(&2u32.to_le_bytes()); // prop_count
    sec.extend_from_slice(&2u32.to_le_bytes()); // PID_TITLE
    sec.extend_from_slice(&title_off.to_le_bytes());
    sec.extend_from_slice(&4u32.to_le_bytes()); // PID_AUTHOR
    sec.extend_from_slice(&author_off.to_le_bytes());

    sec.extend_from_slice(&30u32.to_le_bytes()); // VT_LPSTR
    sec.extend_from_slice(&title_len.to_le_bytes());
    sec.extend_from_slice(&title_bytes);

    sec.extend_from_slice(&30u32.to_le_bytes()); // VT_LPSTR
    sec.extend_from_slice(&author_len.to_le_bytes());
    sec.extend_from_slice(&author_bytes);

    buf.extend_from_slice(&sec);
    buf
}

/// Builds a canonical CFB v3 container holding two 4096-byte regular-FAT
/// streams (`NwdDocument` and `\x05SummaryInformation`).
pub(crate) fn synthetic_navisworks_cfb() -> Vec<u8> {
    const SECTOR: usize = 512;
    const FREE: u32 = 0xffff_ffff;
    const END: u32 = 0xffff_fffe;
    const FAT: u32 = 0xffff_fffd;

    // Layout: header (512B) + 18 sectors:
    //   sector 0     = directory
    //   sectors 1..9 = NwdDocument (4096 B)
    //   sectors 9..17 = \x05SummaryInformation (4096 B)
    //   sector 17    = FAT
    let mut cfb = vec![0u8; SECTOR * 19];
    cfb[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut cfb, 24, 0x003e);
    put_u16(&mut cfb, 26, 3);
    put_u16(&mut cfb, 28, 0xfffe);
    put_u16(&mut cfb, 30, 9);
    put_u16(&mut cfb, 32, 6);
    put_u32(&mut cfb, 44, 1); // 1 FAT sector
    put_u32(&mut cfb, 48, 0); // first dir sector = 0
    put_u32(&mut cfb, 56, 4096); // mini stream cutoff
    put_u32(&mut cfb, 60, END); // first mini FAT = ENDOFCHAIN
    put_u32(&mut cfb, 68, END); // first DIFAT = ENDOFCHAIN
    for idx in 0..109 {
        put_u32(&mut cfb, 76 + idx * 4, FREE);
    }
    put_u32(&mut cfb, 76, 17); // FAT sector index = 17

    // Directory in sector 0 (bytes 512..1024).
    let dir = &mut cfb[SECTOR..SECTOR * 2];
    for entry in dir.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    directory_entry(dir, 0, "Root Entry", 5, 1, END, 0);
    directory_entry(dir, 1, "NwdDocument", 2, FREE, 1, 4096);
    put_u32(dir, 128 + 72, 2); // right sibling -> entry 2
    directory_entry(dir, 2, "\x05SummaryInformation", 2, FREE, 9, 4096);

    // Write stream payloads into sectors 1..9 and 9..17.
    let mut padded_inner = synthetic_nwd_document();
    padded_inner.resize(4096, 0);
    cfb[SECTOR * 2..SECTOR * 10].copy_from_slice(&padded_inner);

    let mut padded_summary = ole_summary_info("CFB Wrapped Plant", "OLE Author");
    padded_summary.resize(4096, 0);
    cfb[SECTOR * 10..SECTOR * 18].copy_from_slice(&padded_summary);

    // FAT in sector 17 (bytes SECTOR*18..SECTOR*19).
    let fat = &mut cfb[SECTOR * 18..SECTOR * 19];
    fat.fill(0xff);
    put_u32(fat, 0, END); // sector 0: directory
    for s in 1u32..8 {
        let idx = usize::try_from(s).expect("sector index");
        put_u32(fat, idx * 4, s + 1);
    }
    put_u32(fat, 8 * 4, END); // end of NwdDocument
    for s in 9u32..16 {
        let idx = usize::try_from(s).expect("sector index");
        put_u32(fat, idx * 4, s + 1);
    }
    put_u32(fat, 16 * 4, END); // end of \x05SummaryInformation
    put_u32(fat, 17 * 4, FAT); // sector 17: FAT

    cfb
}

/// Foreign Revit CFB fixture (`BasicFileInfo` + `RevitPreview4.0`).
pub(crate) fn foreign_revit_cfb() -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, "BasicFileInfo", 2, 0xffff_ffff, 1, 4096);
    put_u32(dir, 128 + 72, 2);
    directory_entry(dir, 2, "RevitPreview4.0", 2, 0xffff_ffff, 0xffff_fffe, 0);
    cfb
}

/// Foreign `SolidWorks` CFB fixture (`SwXmlContents`).
pub(crate) fn foreign_solidworks_cfb() -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, "SwXmlContents", 2, 0xffff_ffff, 1, 4096);
    cfb
}

/// Foreign Inventor CFB fixture (`RSeStorage`).
pub(crate) fn foreign_inventor_cfb() -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, "RSeStorage", 2, 0xffff_ffff, 1, 4096);
    cfb
}
