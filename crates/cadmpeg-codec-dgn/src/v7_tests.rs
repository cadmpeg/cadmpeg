// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Bentley `MicroStation` DGN V7 (ISFF) element lowering.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::topology::BodyKind;

use crate::loss::DgnLossCode;
use crate::test_support::{build_v7_tcb, f64_to_vax_d_float, write_me_u32};
use crate::v7_elements::decode_rad50_name;
use crate::DgnCodec;

fn write_me_i32(buf: &mut [u8], off: usize, value: i32) {
    write_me_u32(buf, off, value.cast_unsigned());
}

fn round_to_i32(value: f64) -> i32 {
    value
        .round()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX))
        .to_string()
        .parse::<i32>()
        .expect("finite rounded i32")
}

fn round_to_u32(value: f64) -> u32 {
    value
        .round()
        .clamp(0.0, f64::from(u32::MAX))
        .to_string()
        .parse::<u32>()
        .expect("finite rounded u32")
}

fn finish_element(etype: u8, level: u8, complex: bool, color: u8, payload: &[u8]) -> Vec<u8> {
    let mut body_len = 36 + payload.len();
    if !body_len.is_multiple_of(2) {
        body_len += 1;
    }
    let wtf = u16::try_from((body_len / 2) - 2).unwrap();
    let mut w0: u16 = (u16::from(etype & 0x7F) << 8) | u16::from(level & 0x3F);
    if complex {
        w0 |= 0x0080;
    }
    let mut out = vec![0_u8; body_len];
    out[0..2].copy_from_slice(&w0.to_le_bytes());
    out[2..4].copy_from_slice(&wtf.to_le_bytes());
    let sym: u16 = (u16::from(color) << 8) | (2 << 3) | 1;
    out[34..36].copy_from_slice(&sym.to_le_bytes());
    out[36..36 + payload.len()].copy_from_slice(payload);
    out
}

fn encode_rad50_word(chars: [char; 3]) -> u16 {
    const TABLE: &[u8; 40] = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ$.?0123456789";
    let idx = |c: char| -> u16 {
        let b = u8::try_from(c.to_ascii_uppercase()).unwrap_or(b' ');
        TABLE
            .iter()
            .position(|&t| t == b)
            .map_or(0, |p| u16::try_from(p).unwrap())
    };
    idx(chars[0]) * 1600 + idx(chars[1]) * 40 + idx(chars[2])
}

fn build_color_table(bg: [u8; 3], overrides: &[(u8, [u8; 3])]) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + 3 + 256 * 3];
    payload[0..2].copy_from_slice(&0_u16.to_le_bytes());
    payload[2..5].copy_from_slice(&bg);
    for &(idx, rgb) in overrides {
        let base = 5 + usize::from(idx) * 3;
        payload[base..base + 3].copy_from_slice(&rgb);
    }
    finish_element(5, 1, false, 0, &payload)
}

fn build_color_table_standard_806(bg: [u8; 3], overrides: &[(u8, [u8; 3])]) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + 3 + 255 * 3];
    payload[0..2].copy_from_slice(&0_u16.to_le_bytes());
    payload[2..5].copy_from_slice(&bg);
    for &(idx, rgb) in overrides {
        if idx < 255 {
            let base = 5 + usize::from(idx) * 3;
            payload[base..base + 3].copy_from_slice(&rgb);
        }
    }
    finish_element(5, 1, false, 0, &payload)
}

fn build_line_2d(level: u8, complex: bool, color: u8, p0: [i32; 2], p1: [i32; 2]) -> Vec<u8> {
    let mut payload = vec![0_u8; 16];
    write_me_i32(&mut payload, 0, p0[0]);
    write_me_i32(&mut payload, 4, p0[1]);
    write_me_i32(&mut payload, 8, p1[0]);
    write_me_i32(&mut payload, 12, p1[1]);
    finish_element(3, level, complex, color, &payload)
}

fn build_line_3d(level: u8, complex: bool, color: u8, p0: [i32; 3], p1: [i32; 3]) -> Vec<u8> {
    let mut payload = vec![0_u8; 24];
    write_me_i32(&mut payload, 0, p0[0]);
    write_me_i32(&mut payload, 4, p0[1]);
    write_me_i32(&mut payload, 8, p0[2]);
    write_me_i32(&mut payload, 12, p1[0]);
    write_me_i32(&mut payload, 16, p1[1]);
    write_me_i32(&mut payload, 20, p1[2]);
    finish_element(3, level, complex, color, &payload)
}

fn build_linestring_or_shape_2d(
    etype: u8,
    level: u8,
    complex: bool,
    color: u8,
    verts: &[[i32; 2]],
) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + verts.len() * 8];
    payload[0..2].copy_from_slice(&u16::try_from(verts.len()).unwrap().to_le_bytes());
    for (i, v) in verts.iter().enumerate() {
        let base = 2 + i * 8;
        write_me_i32(&mut payload, base, v[0]);
        write_me_i32(&mut payload, base + 4, v[1]);
    }
    finish_element(etype, level, complex, color, &payload)
}

fn build_linestring_or_shape_3d(
    etype: u8,
    level: u8,
    complex: bool,
    color: u8,
    verts: &[[i32; 3]],
) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + verts.len() * 12];
    payload[0..2].copy_from_slice(&u16::try_from(verts.len()).unwrap().to_le_bytes());
    for (i, v) in verts.iter().enumerate() {
        let base = 2 + i * 12;
        write_me_i32(&mut payload, base, v[0]);
        write_me_i32(&mut payload, base + 4, v[1]);
        write_me_i32(&mut payload, base + 8, v[2]);
    }
    finish_element(etype, level, complex, color, &payload)
}

fn build_ellipse_2d(
    level: u8,
    color: u8,
    primary: f64,
    secondary: f64,
    rot_deg: f64,
    origin: [f64; 2],
) -> Vec<u8> {
    let mut payload = vec![0_u8; 36];
    payload[0..8].copy_from_slice(&f64_to_vax_d_float(primary));
    payload[8..16].copy_from_slice(&f64_to_vax_d_float(secondary));
    write_me_i32(&mut payload, 16, round_to_i32(rot_deg * 360_000.0));
    payload[20..28].copy_from_slice(&f64_to_vax_d_float(origin[0]));
    payload[28..36].copy_from_slice(&f64_to_vax_d_float(origin[1]));
    finish_element(15, level, false, color, &payload)
}

fn build_ellipse_3d(
    level: u8,
    color: u8,
    primary: f64,
    secondary: f64,
    quat: [i32; 4],
    origin: [f64; 3],
) -> Vec<u8> {
    let mut payload = vec![0_u8; 56];
    payload[0..8].copy_from_slice(&f64_to_vax_d_float(primary));
    payload[8..16].copy_from_slice(&f64_to_vax_d_float(secondary));
    for (i, q) in quat.iter().enumerate() {
        write_me_i32(&mut payload, 16 + i * 4, *q);
    }
    payload[32..40].copy_from_slice(&f64_to_vax_d_float(origin[0]));
    payload[40..48].copy_from_slice(&f64_to_vax_d_float(origin[1]));
    payload[48..56].copy_from_slice(&f64_to_vax_d_float(origin[2]));
    finish_element(15, level, false, color, &payload)
}

fn build_arc_2d(
    level: u8,
    complex: bool,
    color: u8,
    angles_deg: [f64; 2],
    axes: [f64; 2],
    rot_deg: f64,
    origin: [f64; 2],
) -> Vec<u8> {
    let [start_deg, sweep_deg] = angles_deg;
    let [primary, secondary] = axes;
    let mut payload = vec![0_u8; 44];
    write_me_i32(&mut payload, 0, round_to_i32(start_deg * 360_000.0));
    write_me_i32(&mut payload, 4, round_to_i32(sweep_deg * 360_000.0));
    payload[8..16].copy_from_slice(&f64_to_vax_d_float(primary));
    payload[16..24].copy_from_slice(&f64_to_vax_d_float(secondary));
    write_me_i32(&mut payload, 24, round_to_i32(rot_deg * 360_000.0));
    payload[28..36].copy_from_slice(&f64_to_vax_d_float(origin[0]));
    payload[36..44].copy_from_slice(&f64_to_vax_d_float(origin[1]));
    finish_element(16, level, complex, color, &payload)
}

fn build_arc_3d(
    level: u8,
    color: u8,
    start_deg: f64,
    sweep_raw: i32,
    axes: [f64; 2],
    quat: [i32; 4],
    origin: [f64; 3],
) -> Vec<u8> {
    let [primary, secondary] = axes;
    let mut payload = vec![0_u8; 64];
    write_me_i32(&mut payload, 0, round_to_i32(start_deg * 360_000.0));
    write_me_i32(&mut payload, 4, sweep_raw);
    payload[8..16].copy_from_slice(&f64_to_vax_d_float(primary));
    payload[16..24].copy_from_slice(&f64_to_vax_d_float(secondary));
    for (i, q) in quat.iter().enumerate() {
        write_me_i32(&mut payload, 24 + i * 4, *q);
    }
    payload[40..48].copy_from_slice(&f64_to_vax_d_float(origin[0]));
    payload[48..56].copy_from_slice(&f64_to_vax_d_float(origin[1]));
    payload[56..64].copy_from_slice(&f64_to_vax_d_float(origin[2]));
    finish_element(16, level, false, color, &payload)
}

fn build_text_2d(level: u8, complex: bool, color: u8, origin: [i32; 2], text: &str) -> Vec<u8> {
    let mut payload = vec![0_u8; 24 + text.len()];
    payload[0] = 1;
    payload[1] = 0;
    write_me_i32(&mut payload, 2, 1_000);
    write_me_i32(&mut payload, 6, 1_000);
    write_me_i32(&mut payload, 10, 0);
    write_me_i32(&mut payload, 14, origin[0]);
    write_me_i32(&mut payload, 18, origin[1]);
    payload[22] = u8::try_from(text.len()).unwrap();
    payload[23] = 0;
    payload[24..24 + text.len()].copy_from_slice(text.as_bytes());
    finish_element(17, level, complex, color, &payload)
}

fn build_text_3d(level: u8, color: u8, origin: [i32; 3], text: &str) -> Vec<u8> {
    let mut payload = vec![0_u8; 40 + text.len()];
    payload[0] = 1;
    payload[1] = 0;
    write_me_i32(&mut payload, 2, 1_000);
    write_me_i32(&mut payload, 6, 1_000);
    write_me_i32(&mut payload, 10, i32::MAX);
    write_me_i32(&mut payload, 26, origin[0]);
    write_me_i32(&mut payload, 30, origin[1]);
    write_me_i32(&mut payload, 34, origin[2]);
    payload[38] = u8::try_from(text.len()).unwrap();
    payload[39] = 0;
    payload[40..40 + text.len()].copy_from_slice(text.as_bytes());
    finish_element(17, level, false, color, &payload)
}

fn build_text_node_2d(
    level: u8,
    color: u8,
    node_number: u16,
    origin: [i32; 2],
    children: &[Vec<u8>],
) -> Vec<u8> {
    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let header_tail_bytes = 32; // bytes 38..70
    let totlength = u16::try_from(usize::midpoint(header_tail_bytes, children_bytes)).unwrap();
    let numelems = u16::try_from(children.len()).unwrap();
    let mut payload = vec![0_u8; 34];
    payload[0..2].copy_from_slice(&totlength.to_le_bytes());
    payload[2..4].copy_from_slice(&numelems.to_le_bytes());
    payload[4..6].copy_from_slice(&node_number.to_le_bytes());
    write_me_i32(&mut payload, 26, origin[0]);
    write_me_i32(&mut payload, 30, origin[1]);
    let mut out = finish_element(7, level, false, color, &payload);
    for child in children {
        out.extend_from_slice(child);
    }
    out
}

fn build_complex_group(etype: u8, level: u8, color: u8, children: &[Vec<u8>]) -> Vec<u8> {
    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let totlength = u16::try_from(usize::midpoint(2, children_bytes)).unwrap();
    let numelems = u16::try_from(children.len()).unwrap();
    let mut payload = vec![0_u8; 4];
    payload[0..2].copy_from_slice(&totlength.to_le_bytes());
    payload[2..4].copy_from_slice(&numelems.to_le_bytes());
    let mut out = finish_element(etype, level, false, color, &payload);
    for child in children {
        out.extend_from_slice(child);
    }
    out
}

fn build_cell_2d(
    level: u8,
    color: u8,
    name: [char; 6],
    matrix_2x2: [[f64; 2]; 2],
    origin: [i32; 2],
    children: &[Vec<u8>],
) -> Vec<u8> {
    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let header_tail_bytes = 92 - 38;
    let totlength = u16::try_from(usize::midpoint(header_tail_bytes, children_bytes)).unwrap();
    let mut payload = vec![0_u8; 56];
    payload[0..2].copy_from_slice(&totlength.to_le_bytes());
    let w0 = encode_rad50_word([name[0], name[1], name[2]]);
    let w1 = encode_rad50_word([name[3], name[4], name[5]]);
    payload[2..4].copy_from_slice(&w0.to_le_bytes());
    payload[4..6].copy_from_slice(&w1.to_le_bytes());
    let scale = 2_147_483_648.0_f64;
    write_me_i32(&mut payload, 32, round_to_i32(matrix_2x2[0][0] * scale));
    write_me_i32(&mut payload, 36, round_to_i32(matrix_2x2[0][1] * scale));
    write_me_i32(&mut payload, 40, round_to_i32(matrix_2x2[1][0] * scale));
    write_me_i32(&mut payload, 44, round_to_i32(matrix_2x2[1][1] * scale));
    write_me_i32(&mut payload, 48, origin[0]);
    write_me_i32(&mut payload, 52, origin[1]);
    let mut out = finish_element(2, level, false, color, &payload);
    for child in children {
        out.extend_from_slice(child);
    }
    out
}

fn build_cell_3d(
    level: u8,
    color: u8,
    name: [char; 6],
    matrix_3x3: [[f64; 3]; 3],
    origin: [i32; 3],
    children: &[Vec<u8>],
) -> Vec<u8> {
    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let header_tail_bytes = 124 - 38;
    let totlength = u16::try_from(usize::midpoint(header_tail_bytes, children_bytes)).unwrap();
    let mut payload = vec![0_u8; 88];
    payload[0..2].copy_from_slice(&totlength.to_le_bytes());
    let w0 = encode_rad50_word([name[0], name[1], name[2]]);
    let w1 = encode_rad50_word([name[3], name[4], name[5]]);
    payload[2..4].copy_from_slice(&w0.to_le_bytes());
    payload[4..6].copy_from_slice(&w1.to_le_bytes());
    let scale = 2_147_483_648.0_f64;
    for (r, row) in matrix_3x3.iter().enumerate() {
        for (c, &val) in row.iter().enumerate() {
            let off = 40 + (r * 3 + c) * 4;
            write_me_i32(&mut payload, off, round_to_i32(val * scale));
        }
    }
    write_me_i32(&mut payload, 76, origin[0]);
    write_me_i32(&mut payload, 80, origin[1]);
    write_me_i32(&mut payload, 84, origin[2]);
    let mut out = finish_element(2, level, false, color, &payload);
    for child in children {
        out.extend_from_slice(child);
    }
    out
}

fn build_bspline_2d(
    level: u8,
    color: u8,
    order: u8,
    closed: bool,
    poles: &[[i32; 2]],
    knots: Option<&[f64]>,
    weights: Option<&[f64]>,
) -> Vec<u8> {
    let mut children = Vec::new();
    let mut pole_payload = vec![0_u8; 2 + poles.len() * 8];
    pole_payload[0..2].copy_from_slice(&u16::try_from(poles.len()).unwrap().to_le_bytes());
    for (i, p) in poles.iter().enumerate() {
        write_me_i32(&mut pole_payload, 2 + i * 8, p[0]);
        write_me_i32(&mut pole_payload, 2 + i * 8 + 4, p[1]);
    }
    children.push(finish_element(21, level, true, color, &pole_payload));

    let num_knots = knots.map_or(0, <[f64]>::len);
    if let Some(ks) = knots {
        let mut knot_payload = vec![0_u8; ks.len() * 4];
        for (i, &k) in ks.iter().enumerate() {
            write_me_i32(&mut knot_payload, i * 4, round_to_i32(k * 2_147_483_647.0));
        }
        children.push(finish_element(26, level, true, color, &knot_payload));
    }
    if let Some(ws) = weights {
        let mut weight_payload = vec![0_u8; ws.len() * 4];
        for (i, &w) in ws.iter().enumerate() {
            write_me_u32(
                &mut weight_payload,
                i * 4,
                round_to_u32(w * 2_147_483_647.0),
            );
        }
        children.push(finish_element(28, level, true, color, &weight_payload));
    }

    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let desc_words = u32::try_from(usize::midpoint(6, children_bytes)).unwrap();
    let mut flags = (order - 2) & 0x0F;
    if closed {
        flags |= 0x80;
    }
    if weights.is_some() {
        flags |= 0x40;
    }
    let mut hdr_payload = vec![0_u8; 10];
    write_me_u32(&mut hdr_payload, 0, desc_words);
    hdr_payload[4] = flags;
    hdr_payload[5] = 0;
    hdr_payload[6..8].copy_from_slice(&u16::try_from(poles.len()).unwrap().to_le_bytes());
    hdr_payload[8..10].copy_from_slice(&u16::try_from(num_knots).unwrap().to_le_bytes());

    let mut out = finish_element(27, level, false, color, &hdr_payload);
    for child in children {
        out.extend_from_slice(&child);
    }
    out
}

fn build_bspline_3d(
    level: u8,
    color: u8,
    order: u8,
    poles: &[[i32; 3]],
    knots: &[f64],
    weights: &[f64],
) -> Vec<u8> {
    let mut children = Vec::new();
    let mut pole_payload = vec![0_u8; 2 + poles.len() * 12];
    pole_payload[0..2].copy_from_slice(&u16::try_from(poles.len()).unwrap().to_le_bytes());
    for (i, p) in poles.iter().enumerate() {
        write_me_i32(&mut pole_payload, 2 + i * 12, p[0]);
        write_me_i32(&mut pole_payload, 2 + i * 12 + 4, p[1]);
        write_me_i32(&mut pole_payload, 2 + i * 12 + 8, p[2]);
    }
    children.push(finish_element(21, level, true, color, &pole_payload));

    let mut knot_payload = vec![0_u8; knots.len() * 4];
    for (i, &k) in knots.iter().enumerate() {
        write_me_i32(&mut knot_payload, i * 4, round_to_i32(k * 2_147_483_647.0));
    }
    children.push(finish_element(26, level, true, color, &knot_payload));

    let mut weight_payload = vec![0_u8; weights.len() * 4];
    for (i, &w) in weights.iter().enumerate() {
        write_me_u32(
            &mut weight_payload,
            i * 4,
            round_to_u32(w * 2_147_483_647.0),
        );
    }
    children.push(finish_element(28, level, true, color, &weight_payload));

    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let desc_words = u32::try_from(usize::midpoint(6, children_bytes)).unwrap();
    let flags = ((order - 2) & 0x0F) | 0x40;
    let mut hdr_payload = vec![0_u8; 10];
    write_me_u32(&mut hdr_payload, 0, desc_words);
    hdr_payload[4] = flags;
    hdr_payload[5] = 0;
    hdr_payload[6..8].copy_from_slice(&u16::try_from(poles.len()).unwrap().to_le_bytes());
    hdr_payload[8..10].copy_from_slice(&u16::try_from(knots.len()).unwrap().to_le_bytes());

    let mut out = finish_element(27, level, false, color, &hdr_payload);
    for child in children {
        out.extend_from_slice(&child);
    }
    out
}

fn decode_design(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    DgnCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn assert_clean_validation(ir: &cadmpeg_ir::CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
}

#[test]
fn rad50_name_decodes_cleanly() {
    let w0 = encode_rad50_word(['B', 'O', 'L']);
    let w1 = encode_rad50_word(['T', '0', '1']);
    assert_eq!(decode_rad50_name(w0, w1), "BOLT01");
    assert_eq!(decode_rad50_name(0, 0), "CELL");
}

#[test]
fn lowers_full_2d_v7_graphic_suite_with_zero_losses_and_zero_findings() {
    // 10 sub/master * 100 uor/sub = 1000 UOR per MM; global origin at (1000, -2000, 0) UORs.
    let mut doc = build_v7_tcb(false, 10, 100, *b"MM", *b"UM", [1_000.0, -2_000.0, 0.0]);
    doc.extend_from_slice(&build_color_table(
        [10, 10, 10],
        &[(1, [255, 0, 0]), (2, [0, 200, 50]), (3, [0, 120, 255])],
    ));
    // Type 3 Line: (1000,-2000) -> (11000,-2000) UOR = (0,0) -> (10,0) mm
    doc.extend_from_slice(&build_line_2d(
        1,
        false,
        1,
        [1_000, -2_000],
        [11_000, -2_000],
    ));
    // Type 4 LineString
    doc.extend_from_slice(&build_linestring_or_shape_2d(
        4,
        2,
        false,
        2,
        &[[1_000, -2_000], [6_000, 3_000], [11_000, -2_000]],
    ));
    // Type 6 Shape (planar rectangle -> BodyKind::Sheet)
    doc.extend_from_slice(&build_linestring_or_shape_2d(
        6,
        3,
        false,
        3,
        &[
            [21_000, -2_000],
            [31_000, -2_000],
            [31_000, 8_000],
            [21_000, 8_000],
            [21_000, -2_000],
        ],
    ));
    // Type 15 Circle and Ellipse
    doc.extend_from_slice(&build_ellipse_2d(
        4,
        1,
        5_000.0,
        5_000.0,
        0.0,
        [1_000.0, -2_000.0],
    ));
    doc.extend_from_slice(&build_ellipse_2d(
        4,
        2,
        8_000.0,
        4_000.0,
        30.0,
        [11_000.0, 8_000.0],
    ));
    // Type 16 Arc (positive sweep circular + negative sweep elliptical)
    doc.extend_from_slice(&build_arc_2d(
        5,
        false,
        1,
        [0.0, 90.0],
        [5_000.0, 5_000.0],
        0.0,
        [1_000.0, -2_000.0],
    ));
    doc.extend_from_slice(&build_arc_2d(
        5,
        false,
        3,
        [45.0, -120.0],
        [3_000.0, 7_000.0],
        15.0,
        [1_000.0, -2_000.0],
    ));
    // Type 17 Text + Type 7 Text Node
    doc.extend_from_slice(&build_text_2d(6, false, 1, [1_000, -2_000], "NOTE ONE"));
    doc.extend_from_slice(&build_text_node_2d(
        6,
        2,
        42,
        [1_000, 8_000],
        &[
            build_text_2d(6, true, 2, [1_000, 8_000], "LINE A"),
            build_text_2d(6, true, 2, [1_000, 6_000], "LINE B"),
        ],
    ));
    // Type 12 Complex Chain & Type 14 Complex Shape
    doc.extend_from_slice(&build_complex_group(
        12,
        7,
        2,
        &[
            build_line_2d(7, true, 2, [1_000, -2_000], [5_000, -2_000]),
            build_arc_2d(
                7,
                true,
                2,
                [0.0, 90.0],
                [4_000.0, 4_000.0],
                0.0,
                [5_000.0, 2_000.0],
            ),
        ],
    ));
    doc.extend_from_slice(&build_complex_group(
        14,
        8,
        3,
        &[
            build_line_2d(8, true, 3, [1_000, -2_000], [6_000, -2_000]),
            build_line_2d(8, true, 3, [6_000, -2_000], [6_000, 3_000]),
            build_line_2d(8, true, 3, [6_000, 3_000], [1_000, -2_000]),
        ],
    ));
    // Type 2 Cell Header (identity matrix, translated origin)
    doc.extend_from_slice(&build_cell_2d(
        9,
        1,
        ['W', 'I', 'D', 'G', 'E', 'T'],
        [[0.5, 0.0], [0.0, 0.5]],
        [51_000, 48_000],
        &[build_line_2d(
            9,
            true,
            1,
            [51_000, 48_000],
            [61_000, 48_000],
        )],
    ));
    // Type 27 + 21 Polynomial B-spline (uniform clamped default)
    doc.extend_from_slice(&build_bspline_2d(
        10,
        2,
        4,
        false,
        &[
            [1_000, -2_000],
            [6_000, 8_000],
            [11_000, 8_000],
            [16_000, -2_000],
        ],
        None,
        None,
    ));
    // Type 27 + 21 + 26 + 28 Rational B-spline with explicit full knot vector & weights
    doc.extend_from_slice(&build_bspline_2d(
        10,
        3,
        3,
        false,
        &[[1_000, -2_000], [6_000, 6_000], [11_000, -2_000]],
        Some(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        Some(&[1.0, 0.75, 1.0]),
    ));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.is_empty(),
        "expected zero losses, got {:?}",
        decoded.report().losses
    );
    assert_clean_validation(ir);

    // Check levels mapped to presentation layers.
    assert!(ir.model.presentation_layers.len() >= 10);
    // Check color appearances deduplicated (3 distinct colors used).
    assert_eq!(ir.model.appearances.len(), 3);
    assert!(!ir.model.appearance_bindings.is_empty());

    // Check Shape lowered to BodyKind::Sheet.
    assert!(ir
        .geometry
        .bodies
        .iter()
        .any(|b| b.kind == BodyKind::Sheet && b.name.as_deref() == Some("SHAPE")));

    // Check exact curve kinds exist.
    let has_line = ir.geometry.curves.iter().any(|c| {
        matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        )
    });
    let has_poly = ir.geometry.curves.iter().any(|c| {
        matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_))
        )
    });
    let has_circle = ir.geometry.curves.iter().any(|c| {
        matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        )
    });
    let has_ellipse = ir.geometry.curves.iter().any(|c| {
        matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
        )
    });
    let has_nurbs = ir.geometry.curves.iter().any(|c| {
        matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        )
    });
    assert!(has_line && has_poly && has_circle && has_ellipse && has_nurbs);

    // Check Text & TextNode notes.
    let notes: Vec<&str> = ir
        .model
        .pmi
        .iter()
        .filter_map(|ann| match &ann.definition {
            PmiDefinition::Note { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(notes.contains(&"NOTE ONE"));
    assert!(notes.contains(&"LINE A\nLINE B"));

    // Check Cell produced named ProductDefinition + Occurrence.
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|d| d.source_name.as_deref() == Some("WIDGET")));
    assert_eq!(ir.model.occurrences.len(), 1);
    let occ = &ir.model.occurrences[0];
    assert_eq!(occ.name.as_deref(), Some("WIDGET"));
    let xf = occ.transform.expect("cell occurrence transform");
    assert!((xf.rows()[0][3] - 50.0).abs() < 1e-6);
    assert!((xf.rows()[1][3] - 50.0).abs() < 1e-6);

    // Verify the top-level LINE body starts at (0, 0, 0) mm and runs +X for 10 mm.
    let root_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root definition");
    let line_body = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.name.as_deref() == Some("LINE") && root_def.bodies.contains(&b.id))
        .expect("top-level line body");
    let line_region = ir
        .geometry
        .regions
        .iter()
        .find(|r| r.body == line_body.id)
        .expect("line region");
    let line_shell = ir
        .geometry
        .shells
        .iter()
        .find(|s| s.region == line_region.id)
        .expect("line shell");
    let cadmpeg_ir::topology::ShellMember::WireEdge { id: line_edge_id } = &line_shell.members[0]
    else {
        panic!("expected wire edge on LINE body");
    };
    let line_edge = ir
        .geometry
        .edges
        .iter()
        .find(|e| &e.id == line_edge_id)
        .expect("line edge");
    let line_curve_id = line_edge.curve().expect("line curve id");
    let line_curve = ir
        .geometry
        .curves
        .iter()
        .find_map(|c| {
            if &c.id == line_curve_id {
                match &c.geometry {
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(l)) => Some(l),
                    _ => None,
                }
            } else {
                None
            }
        })
        .expect("line curve");
    assert!((line_curve.origin().get().x - 0.0).abs() < 1e-6);
    assert!((line_curve.origin().get().y - 0.0).abs() < 1e-6);
    assert!((line_curve.direction().as_raw().x - 1.0).abs() < 1e-6);
    let range = line_edge.param_range().expect("line param range").get();
    assert!((range[1] - range[0] - 10.0).abs() < 1e-6);
}

#[test]
fn lowers_full_3d_v7_ft_units_with_zero_losses_and_zero_findings() {
    // 12 sub/master * 100 uor/sub = 1200 UOR per FT (304.8 mm / FT).
    let mut doc = build_v7_tcb(true, 12, 100, *b"FT", *b"IN", [1_200.0, 0.0, 2_400.0]);
    doc.extend_from_slice(&build_color_table_standard_806(
        [0, 0, 0],
        &[(2, [20, 180, 220]), (4, [240, 200, 30])],
    ));
    // 3D Line: (1200, 0, 2400) -> (2400, 0, 2400) = (0,0,0) -> (304.8, 0, 0) mm
    doc.extend_from_slice(&build_line_3d(
        1,
        false,
        2,
        [1_200, 0, 2_400],
        [2_400, 0, 2_400],
    ));
    // 3D LineString
    doc.extend_from_slice(&build_linestring_or_shape_3d(
        4,
        1,
        false,
        4,
        &[[1_200, 0, 2_400], [2_400, 1_200, 3_600], [3_600, 0, 2_400]],
    ));
    // 3D tilted planar Shape
    doc.extend_from_slice(&build_linestring_or_shape_3d(
        6,
        2,
        false,
        2,
        &[
            [1_200, 0, 2_400],
            [2_400, 0, 2_400],
            [2_400, 1_200, 3_600],
            [1_200, 1_200, 3_600],
        ],
    ));
    // 3D Ellipse with identity quaternion + 3D Arc with sign-magnitude negative sweep
    let id_q = [i32::MAX, 0, 0, 0];
    doc.extend_from_slice(&build_ellipse_3d(
        3,
        4,
        1_200.0,
        600.0,
        id_q,
        [1_200.0, 0.0, 2_400.0],
    ));
    let neg_90_sign_mag = i32::from_le_bytes((0x8000_0000_u32 | (90_u32 * 360_000)).to_le_bytes());
    doc.extend_from_slice(&build_arc_3d(
        3,
        2,
        0.0,
        neg_90_sign_mag,
        [1_200.0, 1_200.0],
        id_q,
        [1_200.0, 0.0, 2_400.0],
    ));
    // 3D Text
    doc.extend_from_slice(&build_text_3d(4, 2, [1_200, 0, 2_400], "3D LABEL"));
    // 3D Cell
    doc.extend_from_slice(&build_cell_3d(
        5,
        4,
        ['C', 'U', 'B', 'E', '3', 'D'],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [2_400, 1_200, 2_400],
        &[build_line_3d(
            5,
            true,
            4,
            [2_400, 1_200, 2_400],
            [3_600, 1_200, 3_600],
        )],
    ));
    // 3D rational B-Spline Curve
    doc.extend_from_slice(&build_bspline_3d(
        6,
        2,
        3,
        &[[1_200, 0, 2_400], [1_800, 1_200, 3_000], [2_400, 0, 2_400]],
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[1.0, 0.5, 1.0],
    ));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.is_empty(),
        "expected zero losses, got {:?}",
        decoded.report().losses
    );
    assert_clean_validation(ir);

    // Check FT scaling on the 3D circle arc radius (1200 UOR = 1 FT = 304.8 mm).
    let arc_curve = ir
        .geometry
        .curves
        .iter()
        .find_map(|c| match &c.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => Some(circle),
            _ => None,
        })
        .expect("3D circle arc");
    assert!((arc_curve.radius().get() - 304.8).abs() < 1e-6);
}

#[test]
fn reports_elements_pending_honestly_for_unsupported_and_malformed_v7_elements() {
    let mut doc = build_v7_tcb(true, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    // Unsupported Type 18 (3D Surface) and Type 19 (3D Solid)
    doc.extend_from_slice(&finish_element(18, 1, false, 1, &[0_u8; 8]));
    doc.extend_from_slice(&finish_element(19, 1, false, 1, &[0_u8; 8]));
    // Malformed Type 3 Line (too short) and Type 6 Shape (only 2 vertices)
    doc.extend_from_slice(&finish_element(3, 1, false, 1, &[0_u8; 4]));
    doc.extend_from_slice(&build_linestring_or_shape_3d(
        6,
        1,
        false,
        1,
        &[[0, 0, 0], [100, 0, 0]],
    ));
    // Valid line alongside unsupported/malformed records should still lower cleanly.
    doc.extend_from_slice(&build_line_3d(1, false, 1, [0, 0, 0], [10_000, 0, 0]));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let losses = &decoded.report().losses;
    assert!(
        losses
            .iter()
            .filter(|loss| DgnLossCode::ElementsPending.matches(loss))
            .count()
            >= 2
    );
    assert_clean_validation(decoded.ir());
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
}

#[test]
fn uses_default_palette_when_no_color_table_and_warns_on_unrecognized_units() {
    // Unknown label "XX" and zero uor_per_sub -> fallback diagnostics without failing decode.
    let mut doc = build_v7_tcb(false, 10, 0, *b"XX", *b"YY", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_line_2d(1, false, 3, [0, 0], [50, 0]));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let losses = &decoded.report().losses;
    assert_eq!(
        losses
            .iter()
            .filter(|loss| DgnLossCode::MetadataUnreadable.matches(loss))
            .count(),
        2
    );
    assert_eq!(decoded.ir().model.appearances.len(), 1);
    assert_clean_validation(decoded.ir());
}

#[test]
fn self_intersecting_shape_falls_back_to_closed_wire_and_singular_cell_uses_identity() {
    let mut doc = build_v7_tcb(false, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    // Bowtie self-intersecting shape -> falls back to closed wire body.
    doc.extend_from_slice(&build_linestring_or_shape_2d(
        6,
        1,
        false,
        1,
        &[[0, 0], [10_000, 10_000], [10_000, 0], [0, 10_000]],
    ));
    // Cell with singular 2x2 matrix -> identity Occurrence transform.
    doc.extend_from_slice(&build_cell_2d(
        2,
        2,
        ['S', 'I', 'N', 'G', 'U', 'L'],
        [[0.0, 0.0], [0.0, 0.0]],
        [5_000, 5_000],
        &[build_line_2d(2, true, 2, [5_000, 5_000], [15_000, 5_000])],
    ));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|b| b.kind == BodyKind::Wire && b.name.as_deref() == Some("SHAPE")));
    assert_clean_validation(decoded.ir());
}
