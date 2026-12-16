// SPDX-License-Identifier: Apache-2.0
//! End-to-end F3D tests for cacheless procedural `intcurve` recovery and
//! unrecovered edge reporting.

use std::io::Cursor;

use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::smbh_curves_fixture::synthetic_geometry_with_procedural_curve_smbh;
use crate::test_support::smbh_header_fixture::smbh_header_prefix;
use crate::test_support::tokens_fixture::{
    push_native_enum, push_u8_string, t_dbl, t_end, t_ident, t_long, t_pos, t_ref, t_subident,
    t_vec,
};
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::F3dCodec;

fn synthetic_closed_d_cylinder_with_cacheless_intcurve_smbh() -> Vec<u8> {
    let mut r = Vec::new();

    // 0: asmheader
    t_ident(&mut r, "asmheader");
    push_u8_string(&mut r, "231.6.3.65535");
    t_end(&mut r);
    // 1: body
    t_ident(&mut r, "body");
    t_ref(&mut r, -1);
    t_long(&mut r, 42);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_end(&mut r);
    // 2: region
    t_ident(&mut r, "region");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 3);
    t_ref(&mut r, 1);
    t_end(&mut r);
    // 3: shell
    t_ident(&mut r, "shell");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 4);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_end(&mut r);

    // 4..=7: faces (bottom, top, flat, cyl)
    for (lp_idx, surf_idx, next_face) in [(8, 12, 5), (9, 13, 6), (10, 14, 7), (11, 15, -1)] {
        t_ident(&mut r, "face");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, next_face);
        t_ref(&mut r, lp_idx);
        t_ref(&mut r, 3);
        t_ref(&mut r, -1);
        t_ref(&mut r, surf_idx);
        r.push(0x0b);
        r.push(0x0b);
        t_end(&mut r);
    }

    // 8..=11: loops
    for (first_ce, face_idx) in [(36, 4), (38, 5), (40, 6), (44, 7)] {
        t_ident(&mut r, "loop");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, first_ce);
        t_ref(&mut r, face_idx);
        t_end(&mut r);
    }

    // 12..=14: planes, 15: cone-cylinder
    for (pos, norm, u_dir) in [
        ([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
    ] {
        t_subident(&mut r, "plane");
        t_ident(&mut r, "surface");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_pos(&mut r, pos);
        t_vec(&mut r, norm);
        t_vec(&mut r, u_dir);
        r.push(0x0b);
        t_end(&mut r);
    }
    t_subident(&mut r, "cone");
    t_ident(&mut r, "surface");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_pos(&mut r, [0.0, 0.0, 0.0]);
    t_vec(&mut r, [0.0, 0.0, 1.0]);
    t_vec(&mut r, [1.0, 0.0, 0.0]);
    t_dbl(&mut r, 1.0);
    r.extend_from_slice(&[0x0b, 0x0b]);
    t_dbl(&mut r, 0.0);
    t_dbl(&mut r, 1.0);
    t_dbl(&mut r, 1.0);
    r.extend_from_slice(&[0x0b; 5]);
    t_end(&mut r);

    // 16..=21: edges (vertices 22..=25, curves 30..=35)
    let edges = [
        (22i64, 0.0, 23i64, std::f64::consts::PI, 30i64),
        (23, 0.0, 22, 2.0, 31),
        (25, 0.0, 24, std::f64::consts::PI, 32),
        (24, 0.0, 25, 2.0, 33),
        (23, 0.0, 24, 2.0, 34),
        (25, 0.0, 22, 2.0, 35),
    ];
    for (v0, t0, v1, t1, curve) in edges {
        t_ident(&mut r, "edge");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, v0);
        t_dbl(&mut r, t0);
        t_ref(&mut r, v1);
        t_dbl(&mut r, t1);
        t_ref(&mut r, -1);
        t_ref(&mut r, curve);
        r.push(0x0b);
        push_u8_string(&mut r, "unknown");
        t_end(&mut r);
    }

    // 22..=25: vertices -> points 26..=29
    for (owning_edge, pt) in [(16, 26), (17, 27), (19, 28), (18, 29)] {
        t_ident(&mut r, "vertex");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, owning_edge);
        t_long(&mut r, 0);
        t_ref(&mut r, pt);
        t_end(&mut r);
    }

    // 26..=29: points
    for pos in [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [-1.0, 0.0, 2.0],
        [1.0, 0.0, 2.0],
    ] {
        t_ident(&mut r, "point");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_pos(&mut r, pos);
        t_end(&mut r);
    }

    // 30..=35: curves
    let push_cacheless_intcurve = |buf: &mut Vec<u8>, t1: f64| {
        t_subident(buf, "intcurve");
        t_ident(buf, "curve");
        t_ref(buf, -1);
        t_long(buf, -1);
        t_ref(buf, -1);
        buf.push(0x0b);
        buf.push(0x0f);
        t_ident(buf, "int_int_cur");
        t_long(buf, 22_800);
        push_native_enum(buf, 2);
        buf.push(0x0a);
        t_dbl(buf, 0.0);
        buf.push(0x0a);
        t_dbl(buf, t1);
        push_native_enum(buf, 1);
        t_ident(buf, "null_surface");
        t_ident(buf, "null_surface");
        t_ident(buf, "nullbs");
        t_ident(buf, "nullbs");
        buf.push(0x0b);
        buf.push(0x0b);
        t_long(buf, 0);
        t_long(buf, 0);
        t_long(buf, 0);
        t_long(buf, 0);
        buf.push(0x10);
        t_end(buf);
    };
    let push_straight = |buf: &mut Vec<u8>, origin: [f64; 3], dir: [f64; 3]| {
        t_subident(buf, "straight");
        t_ident(buf, "curve");
        t_ref(buf, -1);
        t_long(buf, -1);
        t_ref(buf, -1);
        t_pos(buf, origin);
        t_vec(buf, dir);
        buf.push(0x0b);
        t_end(buf);
    };
    push_cacheless_intcurve(&mut r, std::f64::consts::PI);
    push_straight(&mut r, [-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    push_cacheless_intcurve(&mut r, std::f64::consts::PI);
    push_straight(&mut r, [-1.0, 0.0, 2.0], [1.0, 0.0, 0.0]);
    push_straight(&mut r, [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    push_straight(&mut r, [1.0, 0.0, 2.0], [0.0, 0.0, -1.0]);

    // 36..=47: coedges
    let coedges = [
        (37i64, 37, 40, 17, true, 8),
        (36, 36, 44, 16, true, 8),
        (39, 39, 46, 18, false, 9),
        (38, 38, 42, 19, false, 9),
        (41, 43, 36, 17, false, 10),
        (42, 40, 47, 21, true, 10),
        (43, 41, 39, 19, true, 10),
        (40, 42, 45, 20, true, 10),
        (45, 47, 37, 16, false, 11),
        (46, 44, 43, 20, false, 11),
        (47, 45, 38, 18, true, 11),
        (44, 46, 41, 21, false, 11),
    ];
    for (next, prev, partner, edge, reversed, owner_loop) in coedges {
        t_ident(&mut r, "coedge");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, next);
        t_ref(&mut r, prev);
        t_ref(&mut r, partner);
        t_ref(&mut r, edge);
        r.push(if reversed { 0x0a } else { 0x0b });
        t_ref(&mut r, owner_loop);
        t_long(&mut r, 0);
        t_ref(&mut r, -1);
        t_end(&mut r);
    }

    t_ident(&mut r, "delta_state");
    let mut out = smbh_header_prefix();
    out.extend_from_slice(&r);
    out
}

#[test]
fn cacheless_cylinder_plane_intcurve_closed_solid_passes_step_and_check() {
    let f3d = f3d_with_smbh(&synthetic_closed_d_cylinder_with_cacheless_intcurve_smbh());
    let conv = crate::test_support::step_conversion::convert_to_step(&f3d);
    assert!(!conv
        .decode
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::ProceduralCurveUndecoded.kind()));
    assert!(conv
        .ir
        .geometry
        .edges
        .iter()
        .all(|edge| edge.curve().is_some()));
    let step_text = String::from_utf8_lossy(&conv.step);
    assert!(step_text.contains("MANIFOLD_SOLID_BREP"));
    assert!(!step_text.contains("SHELL_BASED_SURFACE_MODEL"));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, u64_from_index(f3d.len())).unwrap();
    let findings =
        cadmpeg_measure::check_findings(&ctx, &conv.ir, cadmpeg_measure::MeasureOptions::default())
            .unwrap();
    assert!(
        findings.iter().all(|finding| !matches!(
            finding.severity,
            cadmpeg_ir::report::Severity::Error | cadmpeg_ir::report::Severity::Blocking
        )),
        "unexpected check error findings: {findings:?}"
    );
}

#[test]
fn unrecoverable_cacheless_intcurve_names_affected_edge_in_loss() {
    let mut smbh = synthetic_geometry_with_procedural_curve_smbh();
    let start = cadmpeg_asm::asm_header::record_stream_start(&smbh).unwrap();
    let limit = cadmpeg_asm::asm_header::solved_record_limit(&smbh).unwrap();
    let records = cadmpeg_asm::test_support::sab::frame(
        &smbh,
        start,
        limit,
        cadmpeg_asm::kernel_header::RefWidth::Eight,
    )
    .unwrap();
    let old = &records[19];
    let mut replacement = Vec::new();
    t_subident(&mut replacement, "intcurve");
    t_ident(&mut replacement, "curve");
    t_ref(&mut replacement, -1);
    t_long(&mut replacement, -1);
    t_ref(&mut replacement, -1);
    replacement.push(0x0b);
    replacement.push(0x0f);
    t_ident(&mut replacement, "int_int_cur");
    t_long(&mut replacement, 22_800);
    push_native_enum(&mut replacement, 2);
    replacement.push(0x0a);
    t_dbl(&mut replacement, 0.0);
    replacement.push(0x0a);
    t_dbl(&mut replacement, 1.0);
    push_native_enum(&mut replacement, 1);
    t_ident(&mut replacement, "null_surface");
    t_ident(&mut replacement, "null_surface");
    t_ident(&mut replacement, "nullbs");
    t_ident(&mut replacement, "nullbs");
    replacement.push(0x0b);
    replacement.push(0x0b);
    t_long(&mut replacement, 0);
    t_long(&mut replacement, 0);
    t_long(&mut replacement, 0);
    t_long(&mut replacement, 0);
    replacement.push(0x10);
    t_end(&mut replacement);
    smbh.splice(old.offset..old.offset + old.len, replacement);

    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("unrecoverable cacheless intcurve decodes");
    let edge_id = decoded.ir().geometry.edges[0].id.as_str();
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == crate::loss::F3dLossCode::ProceduralCurveUndecoded.kind())
        .expect("ProceduralCurveUndecoded loss emitted");
    assert!(
        loss.message.contains(edge_id),
        "expected edge id {edge_id} in loss message: {}",
        loss.message
    );
}
