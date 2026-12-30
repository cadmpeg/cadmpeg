// SPDX-License-Identifier: Apache-2.0
//! Synthetic ASCII and binary DXF fixtures for `cadmpeg-codec-dxf` tests.

use std::fmt::Write as _;

use crate::stream::BINARY_SENTINEL;

pub(crate) fn build_ascii_dxf(version_tag: Option<&str>, include_acis_sat: bool) -> Vec<u8> {
    let mut out = String::new();
    if let Some(ver) = version_tag {
        out.push_str("0\nSECTION\n2\nHEADER\n");
        out.push_str("9\n$ACADVER\n1\n");
        out.push_str(ver);
        out.push_str("\n9\n$DWGCODEPAGE\n3\nANSI_1252\n");
        out.push_str("9\n$INSUNITS\n70\n4\n");
        out.push_str("9\n$MEASUREMENT\n70\n1\n");
        out.push_str("9\n$EXTMIN\n10\n0.0\n20\n0.0\n30\n0.0\n");
        out.push_str("9\n$EXTMAX\n10\n10.0\n20\n20.0\n30\n5.0\n");
        out.push_str("0\nENDSEC\n");
        out.push_str(
            "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\n0\n0\nENDTAB\n0\nENDSEC\n",
        );
    }
    out.push_str("0\nSECTION\n2\nENTITIES\n");
    out.push_str("0\nLINE\n8\n0\n10\n0.0\n20\n0.0\n11\n10.0\n21\n0.0\n");
    if include_acis_sat {
        out.push_str("0\n3DSOLID\n8\n0\n70\n1\n");
        // "700 0 1 0" and "ACIS" encoded with AutoCAD's historical SAT mapping.
        out.push_str("1\nhoo o n o\n");
        out.push_str("1\n^ \\VL\n");
    }
    out.push_str("0\nENDSEC\n0\nEOF\n");
    out.into_bytes()
}

pub(crate) fn build_ascii_acds_dxf() -> Vec<u8> {
    let mut out = String::from(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$INSUNITS\n70\n6\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\n3DSOLID\n8\n0\n290\n1\n0\nENDSEC\n\
         0\nSECTION\n2\nACDSDATA\n\
         0\nACDSSCHEMA\n90\n1\n1\nAcDb3DSolid_ASM_Data\n\
         0\nACDSRECORD\n90\n1\n2\nASM_Data\n310\n",
    );
    // "ACIS BinaryFile" + 4 trailing bytes in uppercase hex.
    for b in b"ACIS BinaryFile\x00\x00\x00\x00" {
        write!(out, "{b:02X}").expect("writing to String cannot fail");
    }
    out.push_str("\n0\nENDSEC\n0\nEOF\n");
    out.into_bytes()
}

pub(crate) fn build_binary_dxf(two_byte: bool, version_tag: &str) -> Vec<u8> {
    let mut out = Vec::from(*BINARY_SENTINEL);
    push_code(&mut out, two_byte, 0);
    push_cstr(&mut out, "SECTION");
    push_code(&mut out, two_byte, 2);
    push_cstr(&mut out, "HEADER");
    push_code(&mut out, two_byte, 9);
    push_cstr(&mut out, "$ACADVER");
    push_code(&mut out, two_byte, 1);
    push_cstr(&mut out, version_tag);
    push_code(&mut out, two_byte, 9);
    push_cstr(&mut out, "$INSUNITS");
    push_code(&mut out, two_byte, 70);
    out.extend_from_slice(&4_i16.to_le_bytes());
    push_code(&mut out, two_byte, 9);
    push_cstr(&mut out, "$MEASUREMENT");
    push_code(&mut out, two_byte, 70);
    out.extend_from_slice(&1_i16.to_le_bytes());
    push_code(&mut out, two_byte, 0);
    push_cstr(&mut out, "ENDSEC");
    push_code(&mut out, two_byte, 0);
    push_cstr(&mut out, "SECTION");
    push_code(&mut out, two_byte, 2);
    push_cstr(&mut out, "ENTITIES");
    push_code(&mut out, two_byte, 0);
    push_cstr(&mut out, "LINE");
    push_code(&mut out, two_byte, 8);
    push_cstr(&mut out, "0");
    push_code(&mut out, two_byte, 10);
    out.extend_from_slice(&1.0_f64.to_le_bytes());
    push_code(&mut out, two_byte, 20);
    out.extend_from_slice(&2.0_f64.to_le_bytes());
    push_code(&mut out, two_byte, 280);
    out.push(3);
    push_code(&mut out, two_byte, 0);
    push_cstr(&mut out, "ENDSEC");
    push_code(&mut out, two_byte, 0);
    push_cstr(&mut out, "EOF");
    out
}

fn push_code(out: &mut Vec<u8>, two_byte: bool, code: i16) {
    if two_byte {
        out.extend_from_slice(&code.to_le_bytes());
    } else if let Ok(byte) = u8::try_from(code) {
        if byte < 0xFF {
            out.push(byte);
        } else {
            out.push(0xFF);
            out.extend_from_slice(&code.to_le_bytes());
        }
    } else {
        out.push(0xFF);
        out.extend_from_slice(&code.to_le_bytes());
    }
}

fn push_cstr(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(text.as_bytes());
    out.push(0);
}
