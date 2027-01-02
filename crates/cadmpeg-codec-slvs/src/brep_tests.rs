// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for cached rational Bézier `Surface`, `Curve`,
//! and `TrimBy` B-rep lowering.

use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::{BodyKind, FaceLoops};

use crate::loss::SlvsLossCode;
use crate::SlvsCodec;

fn decode_slvs(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let codec = SlvsCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    codec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode slvs")
}

fn push_line_curve(out: &mut String, handle: u32, p0: [f64; 3], p1: [f64; 3], sa: u32, sb: u32) {
    writeln!(out, "Curve {handle:08x} 1 1 {sa:08x} {sb:08x}").expect("write");
    writeln!(out, "CCtrl 0 {} {} {} Weight 1.0", p0[0], p0[1], p0[2]).expect("write");
    writeln!(out, "CCtrl 1 {} {} {} Weight 1.0", p1[0], p1[1], p1[2]).expect("write");
    out.push_str("AddCurve\n\n");
}

fn push_quad_surface(
    out: &mut String,
    handle: u32,
    color: u32,
    face_id: u32,
    corners: [[f64; 3]; 4],
    trims: &[(u32, bool, [f64; 3], [f64; 3])],
) {
    writeln!(out, "Surface {handle:08x} {color:08x} {face_id:08x} 1 1").expect("write");
    writeln!(
        out,
        "SCtrl 0 0 {} {} {} Weight 1.0",
        corners[0][0], corners[0][1], corners[0][2]
    )
    .expect("write");
    writeln!(
        out,
        "SCtrl 0 1 {} {} {} Weight 1.0",
        corners[1][0], corners[1][1], corners[1][2]
    )
    .expect("write");
    writeln!(
        out,
        "SCtrl 1 0 {} {} {} Weight 1.0",
        corners[2][0], corners[2][1], corners[2][2]
    )
    .expect("write");
    writeln!(
        out,
        "SCtrl 1 1 {} {} {} Weight 1.0",
        corners[3][0], corners[3][1], corners[3][2]
    )
    .expect("write");
    for (ch, back, s, f) in trims {
        let b = u8::from(*back);
        writeln!(
            out,
            "TrimBy {ch:08x} {b} {} {} {} {} {} {}",
            s[0], s[1], s[2], f[0], f[1], f[2]
        )
        .expect("write");
    }
    out.push_str("AddSurface\n\n");
}

fn synthetic_brep_box(lx: f64, ly: f64, lz: f64) -> Vec<u8> {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    let mut text = String::new();
    let v = [
        [0.0, 0.0, 0.0], // 0
        [lx, 0.0, 0.0],  // 1
        [lx, ly, 0.0],   // 2
        [0.0, ly, 0.0],  // 3
        [0.0, 0.0, lz],  // 4
        [lx, 0.0, lz],   // 5
        [lx, ly, lz],    // 6
        [0.0, ly, lz],   // 7
    ];
    // 12 edges with distinct handles 1..=12
    let edges: [(u32, usize, usize, u32, u32); 12] = [
        (1, 0, 1, 1, 3),
        (2, 1, 2, 1, 4),
        (3, 2, 3, 1, 5),
        (4, 3, 0, 1, 6),
        (5, 4, 5, 2, 3),
        (6, 5, 6, 2, 4),
        (7, 6, 7, 2, 5),
        (8, 7, 4, 2, 6),
        (9, 0, 4, 3, 6),
        (10, 1, 5, 3, 4),
        (11, 2, 6, 4, 5),
        (12, 3, 7, 5, 6),
    ];
    for &(h, a, b, sa, sb) in &edges {
        push_line_curve(&mut text, h, v[a], v[b], sa, sb);
    }

    // 6 faces sharing curves 1..=12
    push_quad_surface(
        &mut text,
        1,
        0x00cc_8844,
        0x8003_0001,
        [v[0], v[1], v[3], v[2]],
        &[
            (1, true, v[0], v[1]),
            (4, true, v[3], v[0]),
            (3, true, v[2], v[3]),
            (2, true, v[1], v[2]),
        ],
    );
    push_quad_surface(
        &mut text,
        2,
        0x00cc_8844,
        0x8003_0002,
        [v[4], v[5], v[7], v[6]],
        &[
            (5, false, v[4], v[5]),
            (6, false, v[5], v[6]),
            (7, false, v[6], v[7]),
            (8, false, v[7], v[4]),
        ],
    );
    push_quad_surface(
        &mut text,
        3,
        0x0044_88cc,
        0x8003_0003,
        [v[0], v[1], v[4], v[5]],
        &[
            (1, false, v[0], v[1]),
            (10, false, v[1], v[5]),
            (5, true, v[4], v[5]),
            (9, true, v[0], v[4]),
        ],
    );
    push_quad_surface(
        &mut text,
        4,
        0x0044_88cc,
        0x8003_0004,
        [v[1], v[2], v[5], v[6]],
        &[
            (2, false, v[1], v[2]),
            (11, false, v[2], v[6]),
            (6, true, v[5], v[6]),
            (10, true, v[1], v[5]),
        ],
    );
    push_quad_surface(
        &mut text,
        5,
        0x0044_88cc,
        0x8003_0005,
        [v[2], v[3], v[6], v[7]],
        &[
            (3, false, v[2], v[3]),
            (12, false, v[3], v[7]),
            (7, true, v[6], v[7]),
            (11, true, v[2], v[6]),
        ],
    );
    push_quad_surface(
        &mut text,
        6,
        0x0044_88cc,
        0x8003_0006,
        [v[3], v[0], v[7], v[4]],
        &[
            (4, false, v[3], v[0]),
            (9, false, v[0], v[4]),
            (8, true, v[7], v[4]),
            (12, true, v[3], v[7]),
        ],
    );
    out.extend_from_slice(text.as_bytes());
    out
}

#[test]
fn lowers_closed_six_face_brep_box_to_valid_solid() {
    let data = synthetic_brep_box(10.0, 20.0, 30.0);
    let report = decode_slvs(&data);
    let ir = report.ir();

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.shells.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert_eq!(ir.geometry.coedges.len(), 24);
    assert_eq!(ir.geometry.curves.len(), 12);
    assert_eq!(ir.geometry.surfaces.len(), 6);

    // Every edge must be shared by exactly 2 oppositely-oriented radial twins.
    for edge in &ir.geometry.edges {
        let uses: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .filter(|c| c.edge == edge.id)
            .collect();
        assert_eq!(uses.len(), 2);
        assert_ne!(uses[0].sense, uses[1].sense);
        assert_eq!(uses[0].radial_next, uses[1].id);
        assert_eq!(uses[1].radial_next, uses[0].id);
    }

    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::SurfacePending.matches(l)));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::CurvePending.matches(l)));

    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "unexpected findings: {:?}",
        validation.findings
    );
}

#[test]
fn lowers_rational_degree_2_1_cylindrical_patch_with_trims() {
    let r = 10.0_f64;
    let h = 25.0_f64;
    let w = std::f64::consts::FRAC_1_SQRT_2;

    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    let text = format!(
        "Curve 00000001 1 2 00000001 00000000\n\
CCtrl 0 {r} 0.0 0.0 Weight 1.0\n\
CCtrl 1 {r} {r} 0.0 Weight {w}\n\
CCtrl 2 0.0 {r} 0.0 Weight 1.0\n\
AddCurve\n\n\
Curve 00000002 1 1 00000001 00000000\n\
CCtrl 0 0.0 {r} 0.0 Weight 1.0\n\
CCtrl 1 0.0 {r} {h} Weight 1.0\n\
AddCurve\n\n\
Curve 00000003 1 2 00000001 00000000\n\
CCtrl 0 {r} 0.0 {h} Weight 1.0\n\
CCtrl 1 {r} {r} {h} Weight {w}\n\
CCtrl 2 0.0 {r} {h} Weight 1.0\n\
AddCurve\n\n\
Curve 00000004 1 1 00000001 00000000\n\
CCtrl 0 {r} 0.0 0.0 Weight 1.0\n\
CCtrl 1 {r} 0.0 {h} Weight 1.0\n\
AddCurve\n\n\
Surface 00000001 0055aa55 80030010 2 1\n\
SCtrl 0 0 {r} 0.0 0.0 Weight 1.0\n\
SCtrl 0 1 {r} 0.0 {h} Weight 1.0\n\
SCtrl 1 0 {r} {r} 0.0 Weight {w}\n\
SCtrl 1 1 {r} {r} {h} Weight {w}\n\
SCtrl 2 0 0.0 {r} 0.0 Weight 1.0\n\
SCtrl 2 1 0.0 {r} {h} Weight 1.0\n\
TrimBy 00000001 0 {r} 0.0 0.0 0.0 {r} 0.0\n\
TrimBy 00000002 0 0.0 {r} 0.0 0.0 {r} {h}\n\
TrimBy 00000003 1 {r} 0.0 {h} 0.0 {r} {h}\n\
TrimBy 00000004 1 {r} 0.0 0.0 {r} 0.0 {h}\n\
AddSurface\n"
    );
    out.extend_from_slice(text.as_bytes());

    let report = decode_slvs(&out);
    let ir = report.ir();

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.coedges.len(), 4);
    assert_eq!(ir.geometry.surfaces.len(), 1);

    match &ir.geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            assert_eq!(nurbs.u_degree(), 2);
            assert_eq!(nurbs.v_degree(), 1);
            assert!(nurbs.weights().is_some());
        }
        other => panic!("expected rational NURBS surface, got {other:?}"),
    }

    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::SurfacePending.matches(l)));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::CurvePending.matches(l)));

    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "unexpected findings: {:?}",
        validation.findings
    );
}

#[test]
fn lowers_planar_face_with_hole_loop_and_polyline_edge() {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    let mut text = String::new();
    // Outer square [0..20] x [0..20]
    push_line_curve(&mut text, 1, [0.0, 0.0, 0.0], [20.0, 0.0, 0.0], 1, 0);
    push_line_curve(&mut text, 2, [20.0, 0.0, 0.0], [20.0, 20.0, 0.0], 1, 0);
    push_line_curve(&mut text, 3, [20.0, 20.0, 0.0], [0.0, 20.0, 0.0], 1, 0);
    push_line_curve(&mut text, 4, [0.0, 20.0, 0.0], [0.0, 0.0, 0.0], 1, 0);
    // Inner hole [6..14] x [6..14], with one edge as a CurvePt polyline (is_exact=0).
    push_line_curve(&mut text, 5, [6.0, 6.0, 0.0], [14.0, 6.0, 0.0], 1, 0);
    push_line_curve(&mut text, 6, [14.0, 6.0, 0.0], [14.0, 14.0, 0.0], 1, 0);
    push_line_curve(&mut text, 7, [14.0, 14.0, 0.0], [6.0, 14.0, 0.0], 1, 0);
    text.push_str(
        "Curve 00000008 0 1 00000001 00000000\n\
CurvePt 1 6.0 14.0 0.0\n\
CurvePt 1 6.0 10.0 0.0\n\
CurvePt 1 6.0 6.0 0.0\n\
AddCurve\n\n",
    );

    push_quad_surface(
        &mut text,
        1,
        0x0080_8080,
        0x8003_0020,
        [
            [0.0, 0.0, 0.0],
            [0.0, 20.0, 0.0],
            [20.0, 0.0, 0.0],
            [20.0, 20.0, 0.0],
        ],
        &[
            (1, false, [0.0, 0.0, 0.0], [20.0, 0.0, 0.0]),
            (2, false, [20.0, 0.0, 0.0], [20.0, 20.0, 0.0]),
            (3, false, [20.0, 20.0, 0.0], [0.0, 20.0, 0.0]),
            (4, false, [0.0, 20.0, 0.0], [0.0, 0.0, 0.0]),
            // Supply hole in CCW order; decoder must classify and flip it CW.
            (5, false, [6.0, 6.0, 0.0], [14.0, 6.0, 0.0]),
            (6, false, [14.0, 6.0, 0.0], [14.0, 14.0, 0.0]),
            (7, false, [14.0, 14.0, 0.0], [6.0, 14.0, 0.0]),
            (8, false, [6.0, 14.0, 0.0], [6.0, 6.0, 0.0]),
        ],
    );
    out.extend_from_slice(text.as_bytes());

    let report = decode_slvs(&out);
    let ir = report.ir();

    assert_eq!(ir.geometry.faces.len(), 1);
    match &ir.geometry.faces[0].loops {
        FaceLoops::Classified { inner, .. } => assert_eq!(inner.len(), 1),
        other => panic!("expected classified loops with 1 inner hole, got {other:?}"),
    }
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_))
    )));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::SurfacePending.matches(l)));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::CurvePending.matches(l)));

    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "unexpected findings: {:?}",
        validation.findings
    );
}

#[test]
fn keeps_a_hole_inside_a_hole_and_reports_it() {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    let mut text = String::new();
    let mut trims = Vec::new();
    let mut handle = 1;
    for (low, high) in [(0.0, 20.0), (2.0, 18.0), (6.0, 14.0)] {
        let corners = [
            [low, low, 0.0],
            [high, low, 0.0],
            [high, high, 0.0],
            [low, high, 0.0],
        ];
        for (&from, &to) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            push_line_curve(&mut text, handle, from, to, 1, 0);
            trims.push((handle, false, from, to));
            handle += 1;
        }
    }
    push_quad_surface(
        &mut text,
        1,
        0x0080_8080,
        0x8003_0020,
        [
            [0.0, 0.0, 0.0],
            [0.0, 20.0, 0.0],
            [20.0, 0.0, 0.0],
            [20.0, 20.0, 0.0],
        ],
        &trims,
    );
    out.extend_from_slice(text.as_bytes());

    let report = decode_slvs(&out);
    assert_eq!(report.ir().geometry.faces.len(), 1);
    match &report.ir().geometry.faces[0].loops {
        FaceLoops::Classified { inner, .. } => assert_eq!(inner.len(), 2),
        other => panic!("expected classified loops with 2 inner holes, got {other:?}"),
    }
    assert!(report
        .report()
        .losses
        .iter()
        .any(|loss| SlvsLossCode::HoleInsideHole.matches(loss)));
}

#[test]
fn refuses_a_trim_loop_that_crosses_itself() {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    let mut text = String::new();
    let corners = [
        [0.0, 0.0, 0.0],
        [20.0, 20.0, 0.0],
        [20.0, 0.0, 0.0],
        [0.0, 14.0, 0.0],
    ];
    let mut trims = Vec::new();
    for (handle, (&from, &to)) in (1..).zip(corners.iter().zip(corners.iter().cycle().skip(1))) {
        push_line_curve(&mut text, handle, from, to, 1, 0);
        trims.push((handle, false, from, to));
    }
    push_quad_surface(
        &mut text,
        1,
        0x0080_8080,
        0x8003_0020,
        [
            [0.0, 0.0, 0.0],
            [0.0, 20.0, 0.0],
            [20.0, 0.0, 0.0],
            [20.0, 20.0, 0.0],
        ],
        &trims,
    );
    out.extend_from_slice(text.as_bytes());

    let report = decode_slvs(&out);
    assert!(report.ir().geometry.faces.is_empty());
    assert!(report
        .report()
        .losses
        .iter()
        .any(|loss| SlvsLossCode::SurfacePending.matches(loss)));
}

#[test]
fn reports_pending_losses_for_unsupported_surface_and_curve_records() {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    out.extend_from_slice(
        br"Curve 00000001 1 3 00000001 00000000
CCtrl 0 0.0 0.0 0.0 Weight 1.0
CCtrl 1 1.0 0.0 0.0 Weight 1.0
CCtrl 2 2.0 0.0 0.0 Weight 1.0
CCtrl 3 3.0 0.0 0.0 Weight 1.0
AddCurve

Surface 00000001 00646464 80030001 3 1
SCtrl 0 0 0.0 0.0 0.0 Weight 1.0
AddSurface
",
    );

    let report = decode_slvs(&out);
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::SurfacePending.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::CurvePending.matches(l)));
}
