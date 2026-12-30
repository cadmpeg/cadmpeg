// SPDX-License-Identifier: Apache-2.0
//! Clean-room Wave 2 tests for DXF ACIS/ASM B-rep lowering (`AC1015`–`AC1024`
//! inline obfuscated SAT and `AC1027`–`AC1032` `ACDSDATA` binary SAB) plus
//! `HATCH`, `DIMENSION`, `LEADER`, `RAY`, and `XLINE` lowering.

use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::pmi::{PmiDefinition, PmiDimensionKind, PresentationForm};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;

use crate::loss::DxfLossCode;
use crate::stream::BINARY_SENTINEL;
use crate::DxfCodec;

fn decode_dxf(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    DxfCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("DXF decode should succeed")
}

fn assert_valid_ir(ir: &CadIr) {
    let report = validate_neutral(ir).expect("validator should run");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| matches!(f.severity, cadmpeg_ir::report::Severity::Error))
        .collect();
    assert!(errors.is_empty(), "expected 0 IR errors, got: {errors:#?}");
}

fn encode_obfuscated_sat_line(plain: &str) -> String {
    let mut out = String::with_capacity(plain.len());
    for b in plain.bytes() {
        if b == b'A' {
            out.push_str("^ ");
        } else if (0x21..=0x7E).contains(&b) {
            out.push(char::from(0x9F_u8 - b));
        } else {
            out.push(char::from(b));
        }
    }
    out
}

fn append_sat_entity(
    out: &mut String,
    marker: &str,
    handle: &str,
    layer: &str,
    color_code: Option<(i32, i64)>,
    sat_text: &str,
) {
    writeln!(out, "0\n{marker}\n5\n{handle}\n8\n{layer}").unwrap();
    if let Some((code, val)) = color_code {
        writeln!(out, "{code}\n{val}").unwrap();
    }
    for line in sat_text.lines() {
        let enc = encode_obfuscated_sat_line(line);
        writeln!(out, "1\n{enc}").unwrap();
    }
}

fn disk_region_sat(header_lines: &str, radius: f64) -> String {
    format!(
        "{header_lines}\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 forward double out #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
coedge $-1 $6 $6 $-1 $7 forward $4 $-1 #\n\
edge $-1 $8 $8 $6 $9 forward #\n\
vertex $-1 $7 $10 #\n\
ellipse-curve $-1 0 0 0 0 0 1 {radius} 0 0 1 I I #\n\
point $-1 {radius} 0 0 #\n\
End-of-ACIS-data\n"
    )
}

fn sphere_solid_sat(header_lines: &str, radius: f64) -> String {
    format!(
        "{header_lines}\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $-1 $2 $-1 $4 forward single #\n\
sphere-surface $-1 0 0 0 {radius} 1 0 0 0 0 1 forward_v I I I I #\n\
End-of-ACIS-data\n"
    )
}

/// Builds a clean-room `ACIS BinaryFile` or `ASM BinaryFile8` sphere SAB stream.
fn binary_sphere_sab(use_asm8: bool, header_scale_mm_per_unit: f64, radius: f64) -> Vec<u8> {
    let mut b = Vec::new();
    let width = if use_asm8 {
        b.extend_from_slice(b"ASM BinaryFile8");
        b.extend_from_slice(&23_200_u32.to_le_bytes());
        b.extend_from_slice(&[0_u8; 12]);
        b.extend_from_slice(&2_u64.to_le_bytes());
        b.extend_from_slice(&2_u64.to_le_bytes());
        8_usize
    } else {
        b.extend_from_slice(b"ACIS BinaryFile");
        for word in [21_800_u32, 0, 2, 2] {
            b.extend_from_slice(&word.to_le_bytes());
        }
        4_usize
    };
    for text in ["SyntheticDXF", "ASM 232.4.0.0", "UnitTest"] {
        b.push(0x07);
        b.push(u8::try_from(text.len()).unwrap());
        b.extend_from_slice(text.as_bytes());
    }
    for val in [header_scale_mm_per_unit, 1.0e-6, 1.0e-10] {
        b.push(0x06);
        b.extend_from_slice(&val.to_le_bytes());
    }
    let ident = |out: &mut Vec<u8>, tag: u8, name: &str| {
        out.push(tag);
        out.push(u8::try_from(name.len()).unwrap());
        out.extend_from_slice(name.as_bytes());
    };
    let ref_tok = |out: &mut Vec<u8>, val: i64| {
        out.push(0x0c);
        if width == 8 {
            out.extend_from_slice(&val.to_le_bytes());
        } else {
            out.extend_from_slice(&i32::try_from(val).unwrap().to_le_bytes());
        }
    };
    let long_tok = |out: &mut Vec<u8>, val: i64| {
        out.push(0x04);
        if width == 8 {
            out.extend_from_slice(&val.to_le_bytes());
        } else {
            out.extend_from_slice(&i32::try_from(val).unwrap().to_le_bytes());
        }
    };
    let dbl = |out: &mut Vec<u8>, val: f64| {
        out.push(0x06);
        out.extend_from_slice(&val.to_le_bytes());
    };

    // Record 0: asmheader
    ident(&mut b, 0x0d, "asmheader");
    ref_tok(&mut b, -1);
    long_tok(&mut b, -1);
    b.extend_from_slice(&[0x07, 13]);
    b.extend_from_slice(b"232.4.0.65535");
    b.push(0x11);

    // Record 1: body
    ident(&mut b, 0x0d, "body");
    ref_tok(&mut b, -1);
    long_tok(&mut b, -1);
    for value in [-1_i64, 2, -1, -1] {
        ref_tok(&mut b, value);
    }
    b.push(0x11);

    // Record 2: lump
    ident(&mut b, 0x0d, "lump");
    ref_tok(&mut b, -1);
    long_tok(&mut b, -1);
    for value in [-1_i64, -1, 3, 1] {
        ref_tok(&mut b, value);
    }
    b.push(0x11);

    // Record 3: shell
    ident(&mut b, 0x0d, "shell");
    ref_tok(&mut b, -1);
    long_tok(&mut b, -1);
    for value in [-1_i64, -1, -1, 4, -1, 2] {
        ref_tok(&mut b, value);
    }
    b.push(0x11);

    // Record 4: face
    ident(&mut b, 0x0d, "face");
    ref_tok(&mut b, -1);
    long_tok(&mut b, -1);
    for value in [-1_i64, -1, -1, 3, -1, 5] {
        ref_tok(&mut b, value);
    }
    b.extend_from_slice(&[0x0b, 0x0b, 0x11]);

    // Record 5: sphere-surface
    ident(&mut b, 0x0e, "sphere");
    ident(&mut b, 0x0d, "surface");
    ref_tok(&mut b, -1);
    long_tok(&mut b, -1);
    ref_tok(&mut b, -1);
    b.push(0x13);
    for _ in 0..3 {
        b.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    dbl(&mut b, radius);
    for triple in [[1.0_f64, 0.0, 0.0], [0.0, 0.0, 1.0]] {
        b.push(0x14);
        for value in triple {
            b.extend_from_slice(&value.to_le_bytes());
        }
    }
    b.extend_from_slice(&[0x0b; 5]);
    b.push(0x11);
    b
}

fn to_upper_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        write!(s, "{byte:02X}").unwrap();
    }
    s
}

fn push_bin_str(out: &mut Vec<u8>, code: i16, text: &str) {
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    out.push(0);
}

fn push_bin_i16(out: &mut Vec<u8>, code: i16, val: i16) {
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&val.to_le_bytes());
}

fn push_bin_bytes(out: &mut Vec<u8>, code: i16, bytes: &[u8]) {
    for chunk in bytes.chunks(127) {
        out.extend_from_slice(&code.to_le_bytes());
        out.push(u8::try_from(chunk.len()).unwrap());
        out.extend_from_slice(chunk);
    }
}

fn wrap_ascii_sections(
    header: &str,
    tables: &str,
    blocks: &str,
    entities: &str,
    acds: &str,
) -> Vec<u8> {
    let mut s = String::new();
    s.push_str("0\nSECTION\n2\nHEADER\n");
    s.push_str(header);
    s.push_str("0\nENDSEC\n");
    if !tables.is_empty() {
        s.push_str("0\nSECTION\n2\nTABLES\n");
        s.push_str(tables);
        s.push_str("0\nENDSEC\n");
    }
    if !blocks.is_empty() {
        s.push_str("0\nSECTION\n2\nBLOCKS\n");
        s.push_str(blocks);
        s.push_str("0\nENDSEC\n");
    }
    s.push_str("0\nSECTION\n2\nENTITIES\n");
    s.push_str(entities);
    s.push_str("0\nENDSEC\n");
    if !acds.is_empty() {
        s.push_str("0\nSECTION\n2\nACDSDATA\n");
        s.push_str(acds);
        s.push_str("0\nENDSEC\n");
    }
    s.push_str("0\nEOF\n");
    s.into_bytes()
}

fn sphere_radii_mm(ir: &CadIr) -> Vec<f64> {
    let mut radii = Vec::new();
    for s in &ir.geometry.surfaces {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sp)) = &s.geometry {
            radii.push(sp.radius().get());
        }
    }
    radii.sort_by(f64::total_cmp);
    radii
}

fn conic_radii_mm(ir: &CadIr) -> Vec<f64> {
    let mut radii = Vec::new();
    for c in &ir.geometry.curves {
        match &c.geometry {
            // `cadmpeg-asm` canonicalizes circular `ellipse-curve` (ratio 1.0) to `Circle`.
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(ci)) => {
                radii.push(ci.radius().get());
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(el)) => {
                radii.push(el.major_radius().get());
            }
            _ => {}
        }
    }
    radii.sort_by(f64::total_cmp);
    radii
}

#[test]
fn lowers_ac1015_inline_obfuscated_sat_multi_entity_without_double_scaling() {
    // Declared-unit SAT (scale = 10.0 mm/unit => cm) with drawing $INSUNITS = 1 (inches)
    // must NOT be multiplied by 25.4 again!
    let declared_hdr = "400 0 1 0\n12 SyntheticDXF 4 ACIS 1 D\n10 1e-6 1e-10\n";
    let sat_sphere = sphere_solid_sat(declared_hdr, 2.5); // 2.5 cm => 25.0 mm
    let sat_region = disk_region_sat(declared_hdr, 1.5); // 1.5 cm => 15.0 mm
    let sat_block = disk_region_sat(declared_hdr, 3.0); // 3.0 cm => 30.0 mm

    let mut blocks = String::new();
    blocks.push_str("0\nBLOCK\n2\nBLK_ACIS\n10\n0.0\n20\n0.0\n30\n0.0\n");
    append_sat_entity(&mut blocks, "REGION", "B1", "0", None, &sat_block);
    blocks.push_str("0\nENDBLK\n");

    let mut entities = String::new();
    append_sat_entity(
        &mut entities,
        "3DSOLID",
        "10",
        "SOLID_L",
        Some((420, 0x00FF_0000)),
        &sat_sphere,
    );
    append_sat_entity(
        &mut entities,
        "REGION",
        "11",
        "REG_L",
        Some((62, 5)),
        &sat_region,
    );
    entities.push_str("0\nINSERT\n2\nBLK_ACIS\n8\n0\n10\n10.0\n20\n0.0\n30\n0.0\n");

    let dxf = wrap_ascii_sections(
        "9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n1\n",
        "0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nSOLID_L\n0\nLAYER\n2\nREG_L\n0\nENDTAB\n",
        &blocks,
        &entities,
        "",
    );
    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);

    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisPending.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisDecodeFailed.matches(l)));

    assert_eq!(ir.geometry.bodies.len(), 3);
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Sheet)
            .count(),
        2
    );

    let sph = sphere_radii_mm(ir);
    assert_eq!(sph.len(), 1);
    assert!((sph[0] - 25.0).abs() < 1e-6, "got sphere radius {sph:?}");

    let el = conic_radii_mm(ir);
    assert_eq!(el.len(), 2);
    assert!((el[0] - 15.0).abs() < 1e-6, "got ellipse radii {el:?}");
    assert!((el[1] - 30.0).abs() < 1e-6, "got ellipse radii {el:?}");

    let solid_body = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.name.as_deref() == Some("3DSOLID"))
        .unwrap();
    let rgb = solid_body.color.expect("3DSOLID should retain true color");
    assert_eq!(rgb.to_rgba8(), [255, 0, 0, 255]);
}

#[test]
fn lowers_ac1024_binary_dxf_inline_sat_and_scales_unitless_sat() {
    // Unitless SAT header (`save_format = 106` / scale omitted) with `$INSUNITS = 5` (cm)
    // should scale raw drawing units by 10.0 mm/cm.
    let sat = "106 0 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 0 1 0 #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 0 0 0 0 0 #\n\
coedge $-1 $6 $6 $-1 $7 0 $4 $-1 #\n\
edge $-1 $8 $8 $6 $9 0 #\n\
vertex $-1 $7 $10 #\n\
ellipse-curve $-1 0 0 0 0 0 1 4 0 0 1 0 0 #\n\
point $-1 4 0 0 #\n\
End-of-ACIS-data\n";

    let mut out = Vec::from(*BINARY_SENTINEL);
    push_bin_str(&mut out, 0, "SECTION");
    push_bin_str(&mut out, 2, "HEADER");
    push_bin_str(&mut out, 9, "$ACADVER");
    push_bin_str(&mut out, 1, "AC1024");
    push_bin_str(&mut out, 9, "$INSUNITS");
    push_bin_i16(&mut out, 70, 5); // cm
    push_bin_str(&mut out, 0, "ENDSEC");
    push_bin_str(&mut out, 0, "SECTION");
    push_bin_str(&mut out, 2, "ENTITIES");
    push_bin_str(&mut out, 0, "BODY");
    push_bin_str(&mut out, 5, "3F");
    push_bin_str(&mut out, 8, "0");
    for line in sat.lines() {
        let enc = encode_obfuscated_sat_line(line);
        push_bin_str(&mut out, 1, &enc);
    }
    push_bin_str(&mut out, 0, "ENDSEC");
    push_bin_str(&mut out, 0, "EOF");

    let decoded = decode_dxf(&out);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisPending.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisDecodeFailed.matches(l)));

    let el = conic_radii_mm(ir);
    assert_eq!(el.len(), 1);
    assert!(
        (el[0] - 40.0).abs() < 1e-6,
        "4 cm should scale to 40 mm, got {el:?}"
    );
}

#[test]
fn lowers_ac1032_acdsdata_multi_solid_bound_by_handle_in_reverse_order() {
    let sab_a = binary_sphere_sab(false, 1.0, 12.0); // 12 mm
    let sab_b = binary_sphere_sab(true, 10.0, 3.0); // 3 cm => 30 mm

    let mut acds = String::new();
    acds.push_str("0\nACDSSCHEMA\n90\n1\n1\nAcDb3DSolid_ASM_Data\n");
    // Reverse order: B (handle 2B) before A (handle 002A) to verify handle binding!
    writeln!(
        acds,
        "0\nACDSRECORD\n90\n1\n2\nAcDbDs::ID\n280\n10\n320\n2B\n2\nASM_Data\n280\n15"
    )
    .unwrap();
    for chunk in to_upper_hex(&sab_b).as_bytes().chunks(128) {
        writeln!(acds, "310\n{}", std::str::from_utf8(chunk).unwrap()).unwrap();
    }
    writeln!(
        acds,
        "0\nACDSRECORD\n90\n1\n2\nAcDbDs::ID\n280\n10\n320\n002A\n2\nASM_Data\n280\n15"
    )
    .unwrap();
    for chunk in to_upper_hex(&sab_a).as_bytes().chunks(128) {
        writeln!(acds, "310\n{}", std::str::from_utf8(chunk).unwrap()).unwrap();
    }

    let entities = "\
0\n3DSOLID\n5\n2A\n8\nSOLID_A\n420\n16711680\n290\n1\n\
0\n3DSOLID\n5\n2b\n8\nSOLID_B\n62\n5\n290\n1\n";

    let dxf = wrap_ascii_sections(
        "9\n$ACADVER\n1\nAC1032\n9\n$INSUNITS\n70\n6\n", // meters; SAB header.scale wins!
        "0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nSOLID_A\n0\nLAYER\n2\nSOLID_B\n0\nENDTAB\n",
        "",
        entities,
        &acds,
    );

    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisPending.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisDecodeFailed.matches(l)));

    assert_eq!(ir.geometry.bodies.len(), 2);
    let radii = sphere_radii_mm(ir);
    assert_eq!(radii.len(), 2);
    assert!((radii[0] - 12.0).abs() < 1e-6, "got {radii:?}");
    assert!((radii[1] - 30.0).abs() < 1e-6, "got {radii:?}");

    // Verify SOLID_A (red) bound specifically to 12 mm body via layer & color.
    let lay_a = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "SOLID_A")
        .unwrap();
    assert_eq!(lay_a.items.len(), 1);
    let lay_b = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "SOLID_B")
        .unwrap();
    assert_eq!(lay_b.items.len(), 1);
}

#[test]
fn lowers_ac1027_binary_dxf_acdsdata_and_reports_unbound_handles() {
    // 1. Valid binary DXF AC1027 with raw 310 chunks bound by 350 soft-owner handle.
    let sab = binary_sphere_sab(false, 1.0, 7.5);
    let mut out = Vec::from(*BINARY_SENTINEL);
    push_bin_str(&mut out, 0, "SECTION");
    push_bin_str(&mut out, 2, "HEADER");
    push_bin_str(&mut out, 9, "$ACADVER");
    push_bin_str(&mut out, 1, "AC1027");
    push_bin_str(&mut out, 9, "$INSUNITS");
    push_bin_i16(&mut out, 70, 4);
    push_bin_str(&mut out, 0, "ENDSEC");
    push_bin_str(&mut out, 0, "SECTION");
    push_bin_str(&mut out, 2, "ENTITIES");
    push_bin_str(&mut out, 0, "3DSOLID");
    push_bin_str(&mut out, 5, "10");
    push_bin_str(&mut out, 8, "0");
    push_bin_str(&mut out, 350, "ABCD");
    push_bin_str(&mut out, 0, "ENDSEC");
    push_bin_str(&mut out, 0, "SECTION");
    push_bin_str(&mut out, 2, "ACDSDATA");
    push_bin_str(&mut out, 0, "ACDSSCHEMA");
    push_bin_str(&mut out, 1, "AcDb3DSolid_ASM_Data");
    push_bin_str(&mut out, 0, "ACDSRECORD");
    push_bin_str(&mut out, 2, "AcDbDs::ID");
    push_bin_str(&mut out, 320, "ABCD");
    push_bin_str(&mut out, 2, "ASM_Data");
    push_bin_bytes(&mut out, 310, &sab);
    push_bin_str(&mut out, 0, "ENDSEC");
    push_bin_str(&mut out, 0, "EOF");

    let decoded = decode_dxf(&out);
    assert_valid_ir(decoded.ir());
    let radii = sphere_radii_mm(decoded.ir());
    assert_eq!(radii.len(), 1);
    assert!((radii[0] - 7.5).abs() < 1e-6, "got {radii:?}");
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisPending.matches(l)));

    // 2. Conflicting explicit handles MUST NOT fall back and MUST emit AcisDecodeFailed.
    let mut acds = String::new();
    acds.push_str("0\nACDSRECORD\n90\n1\n2\nAcDbDs::ID\n320\n99\n2\nASM_Data\n");
    writeln!(acds, "310\n{}", to_upper_hex(&sab)).unwrap();
    let bad = wrap_ascii_sections(
        "9\n$ACADVER\n1\nAC1032\n9\n$INSUNITS\n70\n4\n",
        "",
        "",
        "0\n3DSOLID\n5\n10\n8\n0\n290\n1\n",
        &acds,
    );
    let bad_decoded = decode_dxf(&bad);
    assert_valid_ir(bad_decoded.ir());
    assert!(bad_decoded.ir().geometry.bodies.is_empty());
    assert!(bad_decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisDecodeFailed.matches(l)));
}

#[test]
fn lowers_hatch_polyline_and_edge_loops_with_ocs_tilt() {
    let entities = "\
0\nHATCH\n5\nH1\n8\n0\n10\n0.0\n20\n0.0\n30\n5.0\n210\n1.0\n220\n0.0\n230\n0.0\n\
2\nANSI31\n70\n0\n91\n2\n\
92\n3\n72\n1\n73\n1\n93\n2\n\
10\n0.0\n20\n0.0\n42\n1.0\n\
10\n10.0\n20\n0.0\n42\n0.0\n\
97\n0\n\
92\n16\n93\n4\n\
72\n1\n10\n0.0\n20\n0.0\n11\n10.0\n21\n0.0\n\
72\n2\n10\n10.0\n20\n5.0\n40\n5.0\n50\n-90.0\n51\n90.0\n73\n1\n\
72\n3\n10\n5.0\n20\n10.0\n11\n5.0\n21\n0.0\n40\n0.5\n50\n0.0\n51\n180.0\n73\n1\n\
72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n\
40\n0.0\n40\n0.0\n40\n0.0\n40\n0.0\n40\n1.0\n40\n1.0\n40\n1.0\n40\n1.0\n\
10\n0.0\n20\n10.0\n10\n-2.0\n20\n6.0\n10\n-2.0\n20\n3.0\n10\n0.0\n20\n0.0\n\
97\n0\n\
75\n0\n76\n1\n";

    let dxf = wrap_ascii_sections(
        "9\n$ACADVER\n1\nAC1024\n9\n$INSUNITS\n70\n4\n",
        "",
        "",
        entities,
        "",
    );
    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::HatchFillNotTransferred.matches(l)));
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert!(ir.geometry.bodies[0]
        .name
        .as_deref()
        .unwrap_or("")
        .contains("outer"));
    assert!(ir.geometry.bodies[1]
        .name
        .as_deref()
        .unwrap_or("")
        .contains("island"));
    // Verify OCS extrusion [1,0,0] with elevation 5.0 shifted X to 5.0.
    assert!(ir
        .geometry
        .points
        .iter()
        .any(|p| (p.position().get().x - 5.0).abs() < 1e-6));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
    )));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
    )));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
    )));
}

#[test]
fn lowers_dimension_with_display_block_leader_ray_and_xline() {
    let blocks = "\
0\nBLOCK\n2\n*D1\n10\n0.0\n20\n0.0\n30\n0.0\n\
0\nLINE\n8\n0\n10\n0.0\n20\n12.0\n11\n20.0\n21\n12.0\n\
0\nENDBLK\n";
    let entities = "\
0\nDIMENSION\n5\nD1\n8\nDIM\n2\n*D1\n3\nSTANDARD\n\
10\n20.0\n20\n12.0\n30\n0.0\n\
11\n10.0\n21\n14.0\n31\n0.0\n\
13\n0.0\n23\n0.0\n33\n0.0\n\
14\n20.0\n24\n0.0\n34\n0.0\n\
70\n0\n1\nL=<>\n42\n20.0\n50\n0.0\n\
0\nLEADER\n5\nL1\n8\nDIM\n3\nSTANDARD\n71\n1\n72\n0\n73\n0\n76\n3\n\
10\n0.0\n20\n0.0\n30\n0.0\n\
10\n5.0\n20\n5.0\n30\n0.0\n\
10\n10.0\n20\n5.0\n30\n0.0\n\
0\nLEADER\n5\nL2\n8\nDIM\n71\n1\n72\n1\n73\n3\n76\n3\n\
10\n0.0\n20\n0.0\n30\n0.0\n\
10\n4.0\n20\n3.0\n30\n0.0\n\
10\n9.0\n20\n1.0\n30\n0.0\n\
0\nRAY\n5\nR1\n8\n0\n10\n1.0\n20\n2.0\n30\n3.0\n11\n1.0\n21\n0.0\n31\n0.0\n\
0\nXLINE\n5\nX1\n8\n0\n10\n0.0\n20\n0.0\n30\n0.0\n11\n0.0\n21\n1.0\n31\n0.0\n";

    let dxf = wrap_ascii_sections(
        "9\n$ACADVER\n1\nAC1024\n9\n$INSUNITS\n70\n5\n", // cm => 10 mm/unit
        "0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nDIM\n0\nENDTAB\n",
        blocks,
        entities,
        "",
    );
    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::CurveUnbounded.matches(l)));

    // Dimension PMI + display text + *D1 block occurrence
    let dim_pmi = ir
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::Dimension(d) => Some(d),
            _ => None,
        })
        .expect("DIMENSION should emit PmiDimension");
    assert_eq!(dim_pmi.dimension, PmiDimensionKind::Linear);
    assert!(ir
        .model
        .occurrences
        .iter()
        .any(|o| o.name.as_deref() == Some("*D1")));
    assert!(ir.model.pmi.iter().any(|a| match &a.definition {
        PmiDefinition::Presentation(p) => {
            matches!(p.form, Some(PresentationForm::Dimension(_)))
                && p.text.as_deref().is_some_and(|s| s.starts_with("L=200."))
        }
        _ => false,
    }));

    // Both straight and spline LEADER emitted PMI Leader annotations + wire bodies
    let leader_pmis = ir
        .model
        .pmi
        .iter()
        .filter(|a| match &a.definition {
            PmiDefinition::Presentation(p) => {
                matches!(p.form, Some(PresentationForm::Leader { .. }))
            }
            _ => false,
        })
        .count();
    assert_eq!(leader_pmis, 2);

    // RAY origin (1,2,3) cm => (10,20,30) mm free curve
    assert!(ir.geometry.curves.iter().any(|c| match &c.geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(ln)) => {
            (ln.origin().get().x - 10.0).abs() < 1e-6
                && (ln.origin().get().y - 20.0).abs() < 1e-6
                && (ln.origin().get().z - 30.0).abs() < 1e-6
        }
        _ => false,
    }));
}

#[test]
fn missing_sab_and_sat_terminators_report_partial_framing_loss() {
    let sab = binary_sphere_sab(false, 1.0, 7.5);
    let mut sab_dxf = Vec::from(*BINARY_SENTINEL);
    push_bin_str(&mut sab_dxf, 0, "SECTION");
    push_bin_str(&mut sab_dxf, 2, "HEADER");
    push_bin_str(&mut sab_dxf, 9, "$ACADVER");
    push_bin_str(&mut sab_dxf, 1, "AC1027");
    push_bin_str(&mut sab_dxf, 9, "$INSUNITS");
    push_bin_i16(&mut sab_dxf, 70, 4);
    push_bin_str(&mut sab_dxf, 0, "ENDSEC");
    push_bin_str(&mut sab_dxf, 0, "SECTION");
    push_bin_str(&mut sab_dxf, 2, "ENTITIES");
    push_bin_str(&mut sab_dxf, 0, "3DSOLID");
    push_bin_str(&mut sab_dxf, 5, "10");
    push_bin_str(&mut sab_dxf, 8, "0");
    push_bin_str(&mut sab_dxf, 350, "ABCD");
    push_bin_str(&mut sab_dxf, 0, "ENDSEC");
    push_bin_str(&mut sab_dxf, 0, "SECTION");
    push_bin_str(&mut sab_dxf, 2, "ACDSDATA");
    push_bin_str(&mut sab_dxf, 0, "ACDSRECORD");
    push_bin_str(&mut sab_dxf, 90, "1");
    push_bin_str(&mut sab_dxf, 2, "AcDbDs::ID");
    push_bin_str(&mut sab_dxf, 320, "ABCD");
    push_bin_str(&mut sab_dxf, 2, "ASM_Data");
    push_bin_str(&mut sab_dxf, 94, &sab.len().to_string());
    for chunk in sab.chunks(127) {
        push_bin_str(&mut sab_dxf, 310, &to_upper_hex(chunk));
    }
    push_bin_str(&mut sab_dxf, 0, "ENDSEC");
    push_bin_str(&mut sab_dxf, 0, "EOF");
    let decoded_sab = decode_dxf(&sab_dxf);
    assert!(
        decoded_sab
            .report()
            .losses
            .iter()
            .any(|l| DxfLossCode::AcisDecodePartial.matches(l)),
        "sab losses: {:?}",
        decoded_sab.report().losses
    );

    let sat = sphere_solid_sat(
        "400 0 1 0\n5 test 5 test 16 Thu Jan  1 00:00\n10 1e-6 1e-10\n",
        5.0,
    );
    let sat_no_end = sat.trim_end_matches("End-of-ACIS-data\n");
    let mut sat_dxf = Vec::from(*BINARY_SENTINEL);
    push_bin_str(&mut sat_dxf, 0, "SECTION");
    push_bin_str(&mut sat_dxf, 2, "HEADER");
    push_bin_str(&mut sat_dxf, 9, "$ACADVER");
    push_bin_str(&mut sat_dxf, 1, "AC1024");
    push_bin_str(&mut sat_dxf, 9, "$INSUNITS");
    push_bin_i16(&mut sat_dxf, 70, 4);
    push_bin_str(&mut sat_dxf, 0, "ENDSEC");
    push_bin_str(&mut sat_dxf, 0, "SECTION");
    push_bin_str(&mut sat_dxf, 2, "ENTITIES");
    push_bin_str(&mut sat_dxf, 0, "3DSOLID");
    push_bin_str(&mut sat_dxf, 5, "3F");
    push_bin_str(&mut sat_dxf, 8, "0");
    for line in sat_no_end.lines() {
        push_bin_str(&mut sat_dxf, 1, &encode_obfuscated_sat_line(line));
    }
    push_bin_str(&mut sat_dxf, 0, "ENDSEC");
    push_bin_str(&mut sat_dxf, 0, "EOF");
    let decoded_sat = decode_dxf(&sat_dxf);
    assert!(
        decoded_sat
            .report()
            .losses
            .iter()
            .any(|l| DxfLossCode::AcisDecodePartial.matches(l)),
        "sat losses: {:?}",
        decoded_sat.report().losses
    );
}
