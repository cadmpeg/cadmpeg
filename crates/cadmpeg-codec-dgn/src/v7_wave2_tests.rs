// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 2 V7 ISFF elements:
//! Type 11 (parametric curve), Type 22 (point string), Type 23 (truncated cone),
//! Type 24 (B-spline surface + 21/26/28/25), Type 18/19 (3D surfaces & solids),
//! and Cell (Type 2) nesting.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::BodyKind;

use crate::loss::DgnLossCode;
use crate::test_support::{build_v7_tcb, f64_to_vax_d_float, write_me_u32};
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

fn build_color_table(overrides: &[(u8, [u8; 3])]) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + 3 + 256 * 3];
    for &(idx, rgb) in overrides {
        let base = 5 + usize::from(idx) * 3;
        payload[base..base + 3].copy_from_slice(&rgb);
    }
    finish_element(5, 1, false, 0, &payload)
}

fn build_parametric_curve_3d(level: u8, complex: bool, color: u8, verts: &[[i32; 3]]) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + verts.len() * 12];
    payload[0..2].copy_from_slice(&u16::try_from(verts.len()).unwrap().to_le_bytes());
    for (i, v) in verts.iter().enumerate() {
        let base = 2 + i * 12;
        write_me_i32(&mut payload, base, v[0]);
        write_me_i32(&mut payload, base + 4, v[1]);
        write_me_i32(&mut payload, base + 8, v[2]);
    }
    finish_element(11, level, complex, color, &payload)
}

fn build_parametric_curve_2d(level: u8, color: u8, verts: &[[i32; 2]]) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + verts.len() * 8];
    payload[0..2].copy_from_slice(&u16::try_from(verts.len()).unwrap().to_le_bytes());
    for (i, v) in verts.iter().enumerate() {
        let base = 2 + i * 8;
        write_me_i32(&mut payload, base, v[0]);
        write_me_i32(&mut payload, base + 4, v[1]);
    }
    finish_element(11, level, false, color, &payload)
}

fn build_point_string_3d(
    level: u8,
    complex: bool,
    color: u8,
    pts: &[[i32; 3]],
    with_quats: bool,
) -> Vec<u8> {
    let rot_bytes = if with_quats { pts.len() * 16 } else { 0 };
    let mut payload = vec![0_u8; 2 + pts.len() * 12 + rot_bytes];
    payload[0..2].copy_from_slice(&u16::try_from(pts.len()).unwrap().to_le_bytes());
    for (i, p) in pts.iter().enumerate() {
        let base = 2 + i * 12;
        write_me_i32(&mut payload, base, p[0]);
        write_me_i32(&mut payload, base + 4, p[1]);
        write_me_i32(&mut payload, base + 8, p[2]);
    }
    if with_quats {
        let q_start = 2 + pts.len() * 12;
        for i in 0..pts.len() {
            write_me_i32(&mut payload, q_start + i * 16, i32::MAX);
        }
    }
    finish_element(22, level, complex, color, &payload)
}

fn build_point_string_2d(level: u8, color: u8, pts: &[[i32; 2]]) -> Vec<u8> {
    let mut payload = vec![0_u8; 2 + pts.len() * 8 + pts.len() * 4];
    payload[0..2].copy_from_slice(&u16::try_from(pts.len()).unwrap().to_le_bytes());
    for (i, p) in pts.iter().enumerate() {
        let base = 2 + i * 8;
        write_me_i32(&mut payload, base, p[0]);
        write_me_i32(&mut payload, base + 4, p[1]);
    }
    finish_element(22, level, false, color, &payload)
}

struct ConeElemSpec {
    level: u8,
    complex: bool,
    color: u8,
    cone_type: u16,
    quat: [i32; 4],
    r1: f64,
    r2: f64,
    c1: [f64; 3],
    c2: [f64; 3],
}

fn build_truncated_cone(spec: &ConeElemSpec) -> Vec<u8> {
    let mut payload = vec![0_u8; 82]; // 36 + 82 = 118 bytes (0x76)
    payload[0..2].copy_from_slice(&spec.cone_type.to_le_bytes());
    for (i, q) in spec.quat.iter().enumerate() {
        write_me_i32(&mut payload, 2 + i * 4, *q);
    }
    payload[18..26].copy_from_slice(&f64_to_vax_d_float(spec.r1));
    payload[26..34].copy_from_slice(&f64_to_vax_d_float(spec.r2));
    for (i, &c) in spec.c1.iter().enumerate() {
        payload[34 + i * 8..42 + i * 8].copy_from_slice(&f64_to_vax_d_float(c));
    }
    for (i, &c) in spec.c2.iter().enumerate() {
        payload[58 + i * 8..66 + i * 8].copy_from_slice(&f64_to_vax_d_float(c));
    }
    finish_element(23, spec.level, spec.complex, spec.color, &payload)
}

struct BSplineSurfSpec<'a> {
    level: u8,
    complex: bool,
    color: u8,
    u_order: u8,
    v_order: u8,
    nu: usize,
    nv: usize,
    /// Poles in `rows[u][v]` order; serialized in ISFF `u`-fastest order.
    poles: &'a [Vec<[i32; 3]>],
    u_knots: Option<&'a [f64]>,
    v_knots: Option<&'a [f64]>,
    combine_knots: bool,
    weights: Option<&'a [Vec<f64>]>,
    with_trim_bound: bool,
}

fn build_bspline_surface_3d(spec: &BSplineSurfSpec<'_>) -> Vec<u8> {
    let mut children = Vec::new();
    let total = spec.nu * spec.nv;
    let mut pole_payload = vec![0_u8; 2 + total * 12];
    pole_payload[0..2].copy_from_slice(&u16::try_from(total).unwrap().to_le_bytes());
    let mut idx = 0usize;
    for v in 0..spec.nv {
        for u in 0..spec.nu {
            let p = spec.poles[u][v];
            let base = 2 + idx * 12;
            write_me_i32(&mut pole_payload, base, p[0]);
            write_me_i32(&mut pole_payload, base + 4, p[1]);
            write_me_i32(&mut pole_payload, base + 8, p[2]);
            idx += 1;
        }
    }
    children.push(finish_element(
        21,
        spec.level,
        true,
        spec.color,
        &pole_payload,
    ));

    let nk_u = spec.u_knots.map_or(0, <[f64]>::len);
    let nk_v = spec.v_knots.map_or(0, <[f64]>::len);
    if spec.combine_knots {
        if let (Some(uk), Some(vk)) = (spec.u_knots, spec.v_knots) {
            let mut kp = vec![0_u8; (uk.len() + vk.len()) * 4];
            for (i, &k) in uk.iter().chain(vk.iter()).enumerate() {
                write_me_i32(&mut kp, i * 4, round_to_i32(k * 2_147_483_647.0));
            }
            children.push(finish_element(26, spec.level, true, spec.color, &kp));
        }
    } else {
        for ks in [spec.u_knots, spec.v_knots].into_iter().flatten() {
            let mut kp = vec![0_u8; ks.len() * 4];
            for (i, &k) in ks.iter().enumerate() {
                write_me_i32(&mut kp, i * 4, round_to_i32(k * 2_147_483_647.0));
            }
            children.push(finish_element(26, spec.level, true, spec.color, &kp));
        }
    }

    if let Some(ws) = spec.weights {
        let mut wp = vec![0_u8; total * 4];
        let mut wi = 0usize;
        for v in 0..spec.nv {
            for row in ws.iter().take(spec.nu) {
                write_me_u32(&mut wp, wi * 4, round_to_u32(row[v] * 2_147_483_647.0));
                wi += 1;
            }
        }
        children.push(finish_element(28, spec.level, true, spec.color, &wp));
    }

    let num_bounds: u16 = if spec.with_trim_bound {
        children.push(finish_element(25, spec.level, true, spec.color, &[0_u8; 8]));
        1
    } else {
        0
    };

    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let desc_words = u32::try_from(usize::midpoint(12, children_bytes)).unwrap();
    let mut flags_u = (spec.u_order - 2) & 0x0F;
    if spec.weights.is_some() {
        flags_u |= 0x40;
    }
    let flags_v = (spec.v_order - 2) & 0x0F;
    let mut hdr_payload = vec![0_u8; 16]; // 36 + 16 = 52 bytes
    write_me_u32(&mut hdr_payload, 0, desc_words);
    hdr_payload[4] = flags_u;
    hdr_payload[5] = flags_v;
    hdr_payload[6..8].copy_from_slice(&u16::try_from(spec.nu).unwrap().to_le_bytes());
    hdr_payload[8..10].copy_from_slice(&u16::try_from(spec.nv).unwrap().to_le_bytes());
    hdr_payload[10..12].copy_from_slice(&u16::try_from(nk_u).unwrap().to_le_bytes());
    hdr_payload[12..14].copy_from_slice(&u16::try_from(nk_v).unwrap().to_le_bytes());
    hdr_payload[14..16].copy_from_slice(&num_bounds.to_le_bytes());

    let mut out = finish_element(24, spec.level, spec.complex, spec.color, &hdr_payload);
    for child in children {
        out.extend_from_slice(&child);
    }
    out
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

fn build_shape_or_ls_3d(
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

fn build_ellipse_3d(level: u8, complex: bool, color: u8, radius: f64, origin: [f64; 3]) -> Vec<u8> {
    let mut payload = vec![0_u8; 56];
    payload[0..8].copy_from_slice(&f64_to_vax_d_float(radius));
    payload[8..16].copy_from_slice(&f64_to_vax_d_float(radius));
    write_me_i32(&mut payload, 16, i32::MAX);
    payload[32..40].copy_from_slice(&f64_to_vax_d_float(origin[0]));
    payload[40..48].copy_from_slice(&f64_to_vax_d_float(origin[1]));
    payload[48..56].copy_from_slice(&f64_to_vax_d_float(origin[2]));
    finish_element(15, level, complex, color, &payload)
}

fn build_surface_or_solid(
    is_solid: bool,
    level: u8,
    complex: bool,
    color: u8,
    subtype: u8,
    sweep_deg: Option<f64>,
    children: &[Vec<u8>],
) -> Vec<u8> {
    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let header_tail = if sweep_deg.is_some() { 8 } else { 4 };
    let totlength = u16::try_from(usize::midpoint(header_tail, children_bytes)).unwrap();
    let numelems = u16::try_from(children.len()).unwrap();
    let mut payload = vec![0_u8; if sweep_deg.is_some() { 10 } else { 6 }];
    payload[0..2].copy_from_slice(&totlength.to_le_bytes());
    payload[2..4].copy_from_slice(&numelems.to_le_bytes());
    payload[4] = subtype;
    payload[5] = u8::try_from(children.len()).unwrap_or(0);
    if let Some(deg) = sweep_deg {
        write_me_i32(&mut payload, 6, round_to_i32(deg * 360_000.0));
    }
    let etype = if is_solid { 19 } else { 18 };
    let mut out = finish_element(etype, level, complex, color, &payload);
    for child in children {
        out.extend_from_slice(child);
    }
    out
}

fn build_cell_3d(
    level: u8,
    color: u8,
    name: [char; 6],
    origin: [i32; 3],
    children: &[Vec<u8>],
) -> Vec<u8> {
    let children_bytes: usize = children.iter().map(Vec::len).sum();
    let header_tail_bytes = 124 - 38;
    let totlength = u16::try_from(usize::midpoint(header_tail_bytes, children_bytes)).unwrap();
    let mut payload = vec![0_u8; 88];
    payload[0..2].copy_from_slice(&totlength.to_le_bytes());
    payload[2..4].copy_from_slice(&encode_rad50_word([name[0], name[1], name[2]]).to_le_bytes());
    payload[4..6].copy_from_slice(&encode_rad50_word([name[3], name[4], name[5]]).to_le_bytes());
    let scale = 2_147_483_648.0_f64;
    for d in 0..3 {
        let off = 40 + (d * 3 + d) * 4;
        write_me_i32(&mut payload, off, round_to_i32(scale));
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
fn lowers_type_11_parametric_curve_as_exact_cubic_nurbs_chain() {
    let mut doc = build_v7_tcb(true, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_color_table(&[(1, [255, 40, 0])]));
    // 6 vertices -> 3 cubic spans interpolating P[1]..=P[4].
    doc.extend_from_slice(&build_parametric_curve_3d(
        2,
        false,
        1,
        &[
            [-10_000, 0, 0],
            [0, 0, 0],
            [10_000, 10_000, 2_000],
            [20_000, 0, 4_000],
            [30_000, 10_000, 0],
            [40_000, 0, 0],
        ],
    ));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.is_empty(),
        "{:?}",
        decoded.report().losses
    );
    assert_clean_validation(ir);

    let nurbs_curves: Vec<_> = ir
        .geometry
        .curves
        .iter()
        .filter_map(|c| match &c.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(n)) => Some(n),
            _ => None,
        })
        .collect();
    assert_eq!(nurbs_curves.len(), 3);
    assert_eq!(nurbs_curves[0].degree(), 3);
    // Span 0 starts at P[1] = (0, 0, 0) and ends at P[2] = (10, 10, 2) mm.
    let cps = nurbs_curves[0].control_points();
    let p_start = cps[0].get();
    let p_end = cps[3].get();
    assert!((p_start.x - 0.0).abs() < 1e-6 && (p_start.y - 0.0).abs() < 1e-6);
    assert!(
        (p_end.x - 10.0).abs() < 1e-6
            && (p_end.y - 10.0).abs() < 1e-6
            && (p_end.z - 2.0).abs() < 1e-6
    );
    assert_eq!(ir.model.appearances.len(), 1);
    assert!(!ir.model.presentation_layers.is_empty());
}

#[test]
fn lowers_type_11_and_22_in_2d_with_zero_losses() {
    let mut doc = build_v7_tcb(false, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_color_table(&[(2, [0, 180, 90])]));
    doc.extend_from_slice(&build_parametric_curve_2d(
        1,
        2,
        &[[0, 0], [5_000, 5_000], [10_000, 0], [15_000, 5_000]],
    ));
    doc.extend_from_slice(&build_point_string_2d(
        3,
        2,
        &[[1_000, 2_000], [3_000, 4_000], [5_000, 6_000]],
    ));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.is_empty(),
        "{:?}",
        decoded.report().losses
    );
    assert_clean_validation(ir);
    assert_eq!(ir.model.point_clouds.len(), 1);
    assert_eq!(ir.model.point_clouds[0].positions.len(), 3);
    assert_eq!(
        ir.model.point_clouds[0].color.unwrap().to_rgba8(),
        [0, 180, 90, 255]
    );
    assert!(ir.model.appearance_bindings.len() >= 2);
}

#[test]
fn lowers_type_22_point_string_3d_with_quaternions() {
    let mut doc = build_v7_tcb(true, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_color_table(&[(3, [20, 80, 255])]));
    doc.extend_from_slice(&build_point_string_3d(
        4,
        false,
        3,
        &[[0, 0, 0], [1_000, 2_000, 3_000], [4_000, 5_000, 6_000]],
        true,
    ));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.is_empty(),
        "{:?}",
        decoded.report().losses
    );
    assert_clean_validation(ir);
    assert_eq!(ir.model.point_clouds.len(), 1);
    let p2 = ir.model.point_clouds[0].positions[2].get();
    assert!((p2.x - 4.0).abs() < 1e-6 && (p2.y - 5.0).abs() < 1e-6 && (p2.z - 6.0).abs() < 1e-6);
}

#[test]
fn lowers_type_23_cylinder_frustum_pointed_and_open_cones_with_zero_findings() {
    let mut doc = build_v7_tcb(true, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_color_table(&[
        (1, [200, 100, 50]),
        (2, [50, 150, 200]),
    ]));
    let id_q = [i32::MAX, 0, 0, 0];
    // Solid cylinder (r1 == r2)
    doc.extend_from_slice(&build_truncated_cone(&ConeElemSpec {
        level: 1,
        complex: false,
        color: 1,
        cone_type: 2,
        quat: id_q,
        r1: 5_000.0,
        r2: 5_000.0,
        c1: [0.0, 0.0, 0.0],
        c2: [0.0, 0.0, 20_000.0],
    }));
    // Open surface cylinder (bit 0x8000)
    doc.extend_from_slice(&build_truncated_cone(&ConeElemSpec {
        level: 2,
        complex: false,
        color: 2,
        cone_type: 0x8002,
        quat: id_q,
        r1: 4_000.0,
        r2: 4_000.0,
        c1: [20_000.0, 0.0, 0.0],
        c2: [20_000.0, 0.0, 15_000.0],
    }));
    // Solid frustum (r1 > r2, tests axis swap)
    doc.extend_from_slice(&build_truncated_cone(&ConeElemSpec {
        level: 3,
        complex: false,
        color: 1,
        cone_type: 3,
        quat: id_q,
        r1: 8_000.0,
        r2: 3_000.0,
        c1: [40_000.0, 0.0, 0.0],
        c2: [40_000.0, 0.0, 18_000.0],
    }));
    // Pointed solid cone (r2 == 0)
    doc.extend_from_slice(&build_truncated_cone(&ConeElemSpec {
        level: 4,
        complex: false,
        color: 2,
        cone_type: 5,
        quat: id_q,
        r1: 6_000.0,
        r2: 0.0,
        c1: [60_000.0, 0.0, 0.0],
        c2: [60_000.0, 0.0, 12_000.0],
    }));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.is_empty(),
        "{:?}",
        decoded.report().losses
    );
    assert_clean_validation(ir);

    assert_eq!(ir.geometry.bodies.len(), 4);
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Solid)
            .count(),
        3
    );
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Sheet)
            .count(),
        1
    );
    let has_cyl = ir.geometry.surfaces.iter().any(|s| {
        matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
        )
    });
    let has_cone = ir.geometry.surfaces.iter().any(|s| {
        matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
        )
    });
    assert!(has_cyl && has_cone);
}

#[test]
fn lowers_type_24_bspline_surfaces_and_reports_unapplied_type_25_trim() {
    let mut doc = build_v7_tcb(true, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_color_table(&[(1, [120, 220, 80])]));

    // 3x3 biquadratic surface grid
    let poles = vec![
        vec![[0, 0, 0], [0, 5_000, 1_000], [0, 10_000, 0]],
        vec![
            [5_000, 0, 2_000],
            [5_000, 5_000, 4_000],
            [5_000, 10_000, 2_000],
        ],
        vec![[10_000, 0, 0], [10_000, 5_000, 1_000], [10_000, 10_000, 0]],
    ];
    let weights = vec![
        vec![1.0, 0.9, 1.0],
        vec![0.9, 0.8, 0.9],
        vec![1.0, 0.9, 1.0],
    ];
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

    // 1. Polynomial surface with omitted knots (uniform clamped default)
    doc.extend_from_slice(&build_bspline_surface_3d(&BSplineSurfSpec {
        level: 1,
        complex: false,
        color: 1,
        u_order: 3,
        v_order: 3,
        nu: 3,
        nv: 3,
        poles: &poles,
        u_knots: None,
        v_knots: None,
        combine_knots: false,
        weights: None,
        with_trim_bound: false,
    }));
    // 2. Rational surface with split U/V knots and weights
    doc.extend_from_slice(&build_bspline_surface_3d(&BSplineSurfSpec {
        level: 2,
        complex: false,
        color: 1,
        u_order: 3,
        v_order: 3,
        nu: 3,
        nv: 3,
        poles: &poles,
        u_knots: Some(&knots),
        v_knots: Some(&knots),
        combine_knots: false,
        weights: Some(&weights),
        with_trim_bound: false,
    }));
    // 3. Combined knot record + Type 25 trim boundary (must emit honest ElementsPending loss)
    doc.extend_from_slice(&build_bspline_surface_3d(&BSplineSurfSpec {
        level: 3,
        complex: false,
        color: 1,
        u_order: 3,
        v_order: 3,
        nu: 3,
        nv: 3,
        poles: &poles,
        u_knots: Some(&knots),
        v_knots: Some(&knots),
        combine_knots: true,
        weights: None,
        with_trim_bound: true,
    }));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert_clean_validation(ir);

    let nurbs_surfs = ir
        .geometry
        .surfaces
        .iter()
        .filter(|s| {
            matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            )
        })
        .count();
    assert_eq!(nurbs_surfs, 3);
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|l| DgnLossCode::ElementsPending.matches(l))
            .count(),
        1
    );
}

#[test]
fn lowers_type_18_19_projection_revolution_loft_and_pending_subtype() {
    let mut doc = build_v7_tcb(true, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_color_table(&[
        (1, [230, 180, 40]),
        (2, [90, 120, 240]),
    ]));

    // Type 19 Projection Solid from two planar Shape squares -> exact PlaneSurface prism
    let bot_sq = [
        [0, 0, 0],
        [10_000, 0, 0],
        [10_000, 10_000, 0],
        [0, 10_000, 0],
    ];
    let top_sq = [
        [0, 0, 5_000],
        [10_000, 0, 5_000],
        [10_000, 10_000, 5_000],
        [0, 10_000, 5_000],
    ];
    doc.extend_from_slice(&build_surface_or_solid(
        true,
        1,
        false,
        1,
        0,
        None,
        &[
            build_shape_or_ls_3d(6, 1, true, 1, &bot_sq),
            build_shape_or_ls_3d(6, 1, true, 1, &top_sq),
        ],
    ));

    // Type 19 Projection Solid from two circular Ellipses -> exact CylinderSurface
    doc.extend_from_slice(&build_surface_or_solid(
        true,
        2,
        false,
        2,
        0,
        None,
        &[
            build_ellipse_3d(2, true, 2, 4_000.0, [25_000.0, 0.0, 0.0]),
            build_ellipse_3d(2, true, 2, 4_000.0, [25_000.0, 0.0, 10_000.0]),
        ],
    ));

    // Type 18 Projection Surface (open sheet) from two LineStrings -> Tessellation
    doc.extend_from_slice(&build_surface_or_solid(
        false,
        3,
        false,
        1,
        0,
        None,
        &[
            build_shape_or_ls_3d(
                4,
                3,
                true,
                1,
                &[[0, 20_000, 0], [5_000, 25_000, 0], [10_000, 20_000, 0]],
            ),
            build_shape_or_ls_3d(
                4,
                3,
                true,
                1,
                &[
                    [0, 20_000, 8_000],
                    [5_000, 25_000, 8_000],
                    [10_000, 20_000, 8_000],
                ],
            ),
        ],
    ));

    // Type 19 Revolution Solid (full 360) with profile line + axis line -> Tessellation
    doc.extend_from_slice(&build_surface_or_solid(
        true,
        4,
        false,
        2,
        8,
        Some(360.0),
        &[
            build_line_3d(4, true, 2, [0, 0, 0], [0, 0, 10_000]),
            build_shape_or_ls_3d(
                4,
                4,
                true,
                2,
                &[[3_000, 0, 0], [5_000, 0, 5_000], [3_000, 0, 10_000]],
            ),
        ],
    ));

    // Type 18 Ruled Loft Surface (subtype 2) between two shapes -> Tessellation
    let r1 = [
        [40_000, 0, 0],
        [50_000, 0, 0],
        [50_000, 10_000, 0],
        [40_000, 10_000, 0],
    ];
    let r2 = [
        [42_000, 2_000, 10_000],
        [48_000, 2_000, 10_000],
        [48_000, 8_000, 10_000],
        [42_000, 8_000, 10_000],
    ];
    doc.extend_from_slice(&build_surface_or_solid(
        false,
        5,
        false,
        1,
        2,
        None,
        &[
            build_shape_or_ls_3d(6, 5, true, 1, &r1),
            build_shape_or_ls_3d(6, 5, true, 1, &r2),
        ],
    ));

    // Verify all supported elements above produce zero losses and clean validation first.
    let mut clean_doc = doc.clone();
    clean_doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    let clean_decoded = decode_design(&clean_doc);
    assert!(
        clean_decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        clean_decoded.report().losses
    );
    assert_clean_validation(clean_decoded.ir());
    assert_eq!(clean_decoded.ir().geometry.bodies.len(), 2);
    assert_eq!(clean_decoded.ir().model.tessellations.len(), 3);

    // Unsupported subtype 99 must emit ElementsPending honestly.
    doc.extend_from_slice(&build_surface_or_solid(false, 6, false, 1, 99, None, &[]));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    let pending_decoded = decode_design(&doc);
    assert_clean_validation(pending_decoded.ir());
    assert!(pending_decoded
        .report()
        .losses
        .iter()
        .any(|l| DgnLossCode::ElementsPending.matches(l)));
}

#[test]
fn lowers_wave2_elements_nested_inside_type_2_cell() {
    let mut doc = build_v7_tcb(true, 10, 100, *b"MM", *b"UM", [0.0, 0.0, 0.0]);
    doc.extend_from_slice(&build_color_table(&[(1, [10, 200, 150])]));
    let poles = vec![
        vec![[10_000, 0, 0], [10_000, 5_000, 0]],
        vec![[15_000, 0, 0], [15_000, 5_000, 1_000]],
    ];
    let cell = build_cell_3d(
        1,
        1,
        ['W', 'A', 'V', 'E', '0', '2'],
        [10_000, 0, 0],
        &[
            build_parametric_curve_3d(
                1,
                true,
                1,
                &[
                    [10_000, 0, 0],
                    [11_000, 0, 0],
                    [12_000, 1_000, 0],
                    [13_000, 0, 0],
                ],
            ),
            build_point_string_3d(1, true, 1, &[[10_000, 0, 0], [11_000, 2_000, 0]], false),
            build_truncated_cone(&ConeElemSpec {
                level: 1,
                complex: true,
                color: 1,
                cone_type: 2,
                quat: [i32::MAX, 0, 0, 0],
                r1: 2_000.0,
                r2: 2_000.0,
                c1: [10_000.0, 0.0, 0.0],
                c2: [10_000.0, 0.0, 4_000.0],
            }),
            build_bspline_surface_3d(&BSplineSurfSpec {
                level: 1,
                complex: true,
                color: 1,
                u_order: 2,
                v_order: 2,
                nu: 2,
                nv: 2,
                poles: &poles,
                u_knots: None,
                v_knots: None,
                combine_knots: false,
                weights: None,
                with_trim_bound: false,
            }),
        ],
    );
    doc.extend_from_slice(&cell);
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    let decoded = decode_design(&doc);
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.is_empty(),
        "{:?}",
        decoded.report().losses
    );
    assert_clean_validation(ir);
    assert_eq!(ir.model.occurrences.len(), 1);
    assert_eq!(ir.model.occurrences[0].name.as_deref(), Some("WAVE02"));
    assert_eq!(ir.model.point_clouds.len(), 1);
    assert_eq!(ir.geometry.bodies.len(), 3);
}
