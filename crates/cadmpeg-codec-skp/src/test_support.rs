// SPDX-License-Identifier: Apache-2.0
//! Synthetic `SketchUp` `.skp` fixture builders for unit and integration tests.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::classic::{CDIB_MARKER, VERSION_MAP_MARKER, VERSION_MAP_TERMINATOR};
use crate::mfc::MFC_UTF16_MARKER;
use crate::thumbnail::PNG_SIGNATURE;
use crate::vff::VFF_MAGIC;

pub(crate) fn push_mfc_utf16(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend_from_slice(&MFC_UTF16_MARKER);
    if let Ok(len) = u8::try_from(units.len()) {
        if len < 0xFF {
            out.push(len);
        } else {
            out.push(0xFF);
            out.extend_from_slice(&u16::from(len).to_le_bytes());
        }
    } else if let Ok(len) = u16::try_from(units.len()) {
        out.push(0xFF);
        out.extend_from_slice(&len.to_le_bytes());
    } else {
        out.push(0xFF);
        out.extend_from_slice(&0xFFFF_u16.to_le_bytes());
        let len = u32::try_from(units.len()).expect("test string length fits u32");
        out.extend_from_slice(&len.to_le_bytes());
    }
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

pub(crate) fn skp_preamble(version: &str) -> Vec<u8> {
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, &format!("{{{version}}}"));
    out
}

pub(crate) fn minimal_png() -> Vec<u8> {
    let mut png = Vec::from(PNG_SIGNATURE);
    png.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE,
    ]);
    png
}

pub(crate) struct ClassicFixture<'a> {
    pub(crate) version: &'a str,
    pub(crate) saved_path: &'a str,
    pub(crate) timestamp: u32,
    pub(crate) class_entries: &'a [(&'a str, u32)],
    pub(crate) include_terminator: bool,
    pub(crate) include_v18_prefix: bool,
    pub(crate) thumbnail_format: Option<u32>,
    pub(crate) thumbnail_bytes: Option<&'a [u8]>,
    pub(crate) trailing_bytes: &'a [u8],
}

pub(crate) fn build_classic_skp(fixture: &ClassicFixture<'_>) -> Vec<u8> {
    let mut out = skp_preamble(fixture.version);
    out.extend_from_slice(&[
        0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x47, 0x80, 0x90, 0xA0, 0xB0, 0xC0, 0xD0, 0xE0, 0xF0,
        0x01,
    ]);
    push_mfc_utf16(&mut out, fixture.saved_path);
    out.extend_from_slice(&fixture.timestamp.to_le_bytes());
    out.extend_from_slice(&VERSION_MAP_MARKER);
    for (name, version) in fixture.class_entries {
        push_mfc_utf16(&mut out, name);
        out.extend_from_slice(&version.to_le_bytes());
    }
    if fixture.include_terminator {
        push_mfc_utf16(&mut out, VERSION_MAP_TERMINATOR);
        out.extend_from_slice(&0_u32.to_le_bytes());
    }
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&1200_u32.to_le_bytes());
    if let (Some(fmt_id), Some(bytes)) = (fixture.thumbnail_format, fixture.thumbnail_bytes) {
        out.extend_from_slice(&2_u32.to_le_bytes());
        if fixture.include_v18_prefix {
            out.extend_from_slice(&0x0000_0000_0000_1234_u64.to_le_bytes());
        }
        out.extend_from_slice(&CDIB_MARKER);
        out.extend_from_slice(&fmt_id.to_le_bytes());
        let len = u32::try_from(bytes.len()).expect("thumbnail fits u32");
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(bytes);
    } else {
        out.extend_from_slice(&0_u32.to_le_bytes());
    }
    out.extend_from_slice(fixture.trailing_bytes);
    out
}

pub(crate) fn push_tlv(out: &mut Vec<u8>, tag: u16, payload: &[u8]) {
    out.extend_from_slice(&tag.to_le_bytes());
    let len = u32::try_from(payload.len()).expect("tlv payload fits u32");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
}

pub(crate) fn vff_header_bytes(vff_major: u16, vff_minor: u16, field: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&VFF_MAGIC);
    out.extend_from_slice(&8_u16.to_le_bytes());
    out.extend_from_slice(&vff_major.to_le_bytes());
    out.extend_from_slice(&vff_minor.to_le_bytes());
    out.extend_from_slice(&field.to_le_bytes());
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_meta_dat(
    version: &str,
    schema_major: u16,
    schema_minor: u16,
    vff_major: u16,
    vff_minor: u16,
    units: &str,
    preview_path: Option<&str>,
    history_entry: Option<(&str, u32)>,
) -> Vec<u8> {
    let mut body = Vec::new();
    push_tlv(&mut body, 0x0075, version.as_bytes());
    push_tlv(&mut body, 0x0076, &schema_major.to_le_bytes());
    push_tlv(&mut body, 0x0077, &schema_minor.to_le_bytes());
    push_tlv(&mut body, 0x0073, &vff_major.to_le_bytes());
    push_tlv(&mut body, 0x0074, &vff_minor.to_le_bytes());
    push_tlv(
        &mut body,
        0x0066,
        &[
            0xAA, 0xBB, 0xCC, 0xDD, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0x00,
            0xAB, 0xCD,
        ],
    );
    if let Some(path) = preview_path {
        let mut inner = Vec::new();
        push_tlv(&mut inner, 0x2329, &4_u32.to_le_bytes());
        push_tlv(&mut inner, 0x232A, path.as_bytes());
        let mut rec = Vec::new();
        push_tlv(&mut rec, 0x2328, &inner);
        push_tlv(&mut body, 0x0068, &rec);
    }
    push_tlv(&mut body, 0x006D, units.as_bytes());
    push_tlv(&mut body, 0x006F, b"synthetic/model.skp");
    if let Some((client, ts)) = history_entry {
        let mut entry = Vec::new();
        push_tlv(&mut entry, 0x00CB, client.as_bytes());
        push_tlv(&mut entry, 0x00CC, &ts.to_le_bytes());
        let mut list = Vec::new();
        push_tlv(&mut list, 0x00CA, &entry);
        let mut wrapper = Vec::new();
        push_tlv(&mut wrapper, 0x00C9, &list);
        let mut outer = Vec::new();
        push_tlv(&mut outer, 0x00C8, &wrapper);
        push_tlv(&mut body, 0x0078, &outer);
    }
    let mut root = Vec::new();
    push_tlv(&mut root, 0x0064, &body);
    root
}

pub(crate) fn build_model_dat(sections: &[(u16, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (tag, payload) in sections {
        push_tlv(&mut body, *tag, payload);
    }
    let mut root = Vec::new();
    push_tlv(&mut root, 0x01F4, &body);
    root
}

pub(crate) fn build_vff_skp(
    version: &str,
    vff_major: u16,
    vff_minor: u16,
    entries: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut out = skp_preamble(version);
    out.extend_from_slice(&vff_header_bytes(vff_major, vff_minor, 0x5566_7788));
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer.start_file(*name, options).expect("start zip member");
            writer.write_all(bytes).expect("write zip member");
        }
        writer.finish().expect("finish zip archive");
    }
    out.extend_from_slice(&cursor.into_inner());
    out
}
