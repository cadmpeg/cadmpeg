// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for DIN 66301-2 (`VDA-FS 2.0`) trimmed `FACE`
//! loop reconstruction (`VDA-01`) and `TOP` face-adjacency stitching (`VDA-02`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::eval::decode::{nurbs_curve_point_at, nurbs_surface_point, pcurve_uv};
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::shell_volume::ShellVolume;
use cadmpeg_ir::topology::{BodyKind, FaceLoops};

use crate::loss::VdaLossCode;
use crate::VdaCodec;

fn decode(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    VdaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode succeeds")
}

fn assert_clean_neutral(ir: &cadmpeg_ir::CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate_neutral");
    assert!(
        report.is_ok(),
        "CADIR validation errors: {:#?}",
        report.findings
    );
    assert!(
        report.findings.is_empty(),
        "expected 0 errors and 0 warnings, got: {:#?}",
        report.findings
    );
}

fn vda_wrap(body: &str) -> Vec<u8> {
    format!("H1 = HEADER / 2\nFORMAT = VDA-FS 2.0\nUNIT = MM\n{body}END\n").into_bytes()
}

fn planar_surf_stmt(name: &str, o: [f64; 3], du: [f64; 3], dv: [f64; 3]) -> String {
    format!(
        "{name} = SURF / 1, 1, 0.0, 1.0, 0.0, 1.0, 2, 2, \
{:.6}, {:.6}, {:.6}, 0.0, \
{:.6}, {:.6}, {:.6}, 0.0, \
{:.6}, {:.6}, {:.6}, 0.0\n",
        o[0], du[0], dv[0], o[1], du[1], dv[1], o[2], du[2], dv[2]
    )
}

fn linear_cons_stmt(name: &str, surf: &str, a: [f64; 2], b: [f64; 2]) -> String {
    format!(
        "{name} = CONS / {surf}, 1, 0.0, 1.0, 2, {:.6}, {:.6}, {:.6}, {:.6}\n",
        a[0],
        b[0] - a[0],
        a[1],
        b[1] - a[1]
    )
}

fn quad_face_vda(
    face_name: &str,
    surf_name: &str,
    prefix: &str,
    o: [f64; 3],
    du: [f64; 3],
    dv: [f64; 3],
) -> String {
    let c0 = format!("{prefix}C0");
    let c1 = format!("{prefix}C1");
    let c2 = format!("{prefix}C2");
    let c3 = format!("{prefix}C3");
    let mut s = String::new();
    s.push_str(&planar_surf_stmt(surf_name, o, du, dv));
    s.push_str(&linear_cons_stmt(&c0, surf_name, [0.0, 0.0], [1.0, 0.0]));
    s.push_str(&linear_cons_stmt(&c1, surf_name, [1.0, 0.0], [1.0, 1.0]));
    s.push_str(&linear_cons_stmt(&c2, surf_name, [1.0, 1.0], [0.0, 1.0]));
    s.push_str(&linear_cons_stmt(&c3, surf_name, [0.0, 1.0], [0.0, 0.0]));
    writeln!(
        s,
        "{face_name} = FACE / {surf_name}, 1, 4, {c0}, 0.0, 1.0, {c1}, 0.0, 1.0, {c2}, 0.0, 1.0, {c3}, 0.0, 1.0"
    )
    .expect("write face");
    s
}

/// A box of six faces and twelve `TOP` records, whose top face stands `lift`
/// above the upper ends of the side faces.
fn unit_box_vda(size: f64, flip_one_normal: bool, lift: f64) -> Vec<u8> {
    let s = size;
    let mut body = String::new();
    // Bottom (z=0, normal -z): o=(0,0,0), du=(0,s,0), dv=(s,0,0) -> du x dv = -z
    body.push_str(&quad_face_vda(
        "FBOT",
        "SBOT",
        "B",
        [0.0, 0.0, 0.0],
        [0.0, s, 0.0],
        [s, 0.0, 0.0],
    ));
    // Top (z=s, normal +z): o=(0,0,s), du=(s,0,0), dv=(0,s,0) -> du x dv = +z
    // When flip_one_normal is true, swap du/dv so normal points inward and BFS must flip it.
    if flip_one_normal {
        body.push_str(&quad_face_vda(
            "FTOP",
            "STOP",
            "T",
            [0.0, 0.0, s + lift],
            [0.0, s, 0.0],
            [s, 0.0, 0.0],
        ));
    } else {
        body.push_str(&quad_face_vda(
            "FTOP",
            "STOP",
            "T",
            [0.0, 0.0, s + lift],
            [s, 0.0, 0.0],
            [0.0, s, 0.0],
        ));
    }
    // Front (y=0, normal -y): o=(0,0,0), du=(s,0,0), dv=(0,0,s) -> du x dv = -y
    body.push_str(&quad_face_vda(
        "FFRNT",
        "SFRNT",
        "F",
        [0.0, 0.0, 0.0],
        [s, 0.0, 0.0],
        [0.0, 0.0, s],
    ));
    // Back (y=s, normal +y): o=(0,s,0), du=(0,0,s), dv=(s,0,0) -> du x dv = +y
    body.push_str(&quad_face_vda(
        "FBACK",
        "SBACK",
        "K",
        [0.0, s, 0.0],
        [0.0, 0.0, s],
        [s, 0.0, 0.0],
    ));
    // Left (x=0, normal -x): o=(0,0,0), du=(0,0,s), dv=(0,s,0) -> du x dv = -x
    body.push_str(&quad_face_vda(
        "FLEFT",
        "SLEFT",
        "L",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, s],
        [0.0, s, 0.0],
    ));
    // Right (x=s, normal +x): o=(s,0,0), du=(0,s,0), dv=(0,0,s) -> du x dv = +x
    body.push_str(&quad_face_vda(
        "FRGHT",
        "SRGHT",
        "R",
        [s, 0.0, 0.0],
        [0.0, s, 0.0],
        [0.0, 0.0, s],
    ));

    // 12 TOP records pairing every shared edge of the box.
    // Bottom edges:
    //   BC0: (0,0,0)->(0,s,0)  = LC3
    //   BC1: (0,s,0)->(s,s,0)  = KC3
    //   BC2: (s,s,0)->(s,0,0)  = RC0
    //   BC3: (s,0,0)->(0,0,0)  = FC0
    body.push_str("TP01 = TOP / FBOT, BC0, 0.0, 1.0, FLEFT, LC3, 0.0, 1.0\n");
    body.push_str("TP02 = TOP / FBOT, BC1, 0.0, 1.0, FBACK, KC3, 0.0, 1.0\n");
    body.push_str("TP03 = TOP / FBOT, BC2, 0.0, 1.0, FRGHT, RC0, 0.0, 1.0\n");
    body.push_str("TP04 = TOP / FBOT, BC3, 0.0, 1.0, FFRNT, FC0, 0.0, 1.0\n");
    // Top edges (outward parameterization):
    //   TC0: (0,0,s)->(s,0,s)  = FC2
    //   TC1: (s,0,s)->(s,s,s)  = RC2
    //   TC2: (s,s,s)->(0,s,s)  = KC1
    //   TC3: (0,s,s)->(0,0,s)  = LC1
    // When flip_one_normal is true, du/dv are swapped so TC0<->TC3 and TC1<->TC2 swap roles.
    if flip_one_normal {
        body.push_str("TP05 = TOP / FTOP, TC3, 0.0, 1.0, FFRNT, FC2, 0.0, 1.0\n");
        body.push_str("TP06 = TOP / FTOP, TC2, 0.0, 1.0, FRGHT, RC2, 0.0, 1.0\n");
        body.push_str("TP07 = TOP / FTOP, TC1, 0.0, 1.0, FBACK, KC1, 0.0, 1.0\n");
        body.push_str("TP08 = TOP / FTOP, TC0, 0.0, 1.0, FLEFT, LC1, 0.0, 1.0\n");
    } else {
        body.push_str("TP05 = TOP / FTOP, TC0, 0.0, 1.0, FFRNT, FC2, 0.0, 1.0\n");
        body.push_str("TP06 = TOP / FTOP, TC1, 0.0, 1.0, FRGHT, RC2, 0.0, 1.0\n");
        body.push_str("TP07 = TOP / FTOP, TC2, 0.0, 1.0, FBACK, KC1, 0.0, 1.0\n");
        body.push_str("TP08 = TOP / FTOP, TC3, 0.0, 1.0, FLEFT, LC1, 0.0, 1.0\n");
    }
    // 4 vertical edges:
    //   (0,0,0)->(0,0,s): FC3 <-> LC0
    //   (s,0,0)->(s,0,s): FC1 <-> RC3
    //   (s,s,0)->(s,s,s): RC1 <-> KC2
    //   (0,s,0)->(0,s,s): KC0 <-> LC2
    body.push_str("TP09 = TOP / FFRNT, FC3, 0.0, 1.0, FLEFT, LC0, 0.0, 1.0\n");
    body.push_str("TP10 = TOP / FFRNT, FC1, 0.0, 1.0, FRGHT, RC3, 0.0, 1.0\n");
    body.push_str("TP11 = TOP / FRGHT, RC1, 0.0, 1.0, FBACK, KC2, 0.0, 1.0\n");
    body.push_str("TP12 = TOP / FBACK, KC0, 0.0, 1.0, FLEFT, LC2, 0.0, 1.0\n");
    vda_wrap(&body)
}

fn measure_loop_signed_uv_area(
    ctx: &DecodeContext<'_>,
    ir: &cadmpeg_ir::CadIr,
    loop_id: &cadmpeg_ir::ids::LoopId,
) -> f64 {
    let lp = ir
        .geometry
        .loops
        .iter()
        .find(|l| &l.id == loop_id)
        .expect("loop");
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for cid in lp.coedges() {
        let co = ir
            .geometry
            .coedges
            .iter()
            .find(|c| &c.id == cid)
            .expect("coedge");
        let pcu = &co.pcurves[0];
        let pc = ir
            .geometry
            .pcurves
            .iter()
            .find(|p| p.id == pcu.pcurve)
            .expect("pcurve");
        let [t0, t1] = pcu.parameter_range.expect("range").endpoints();
        for step in 0..16 {
            let frac = f64::from(step) / 16.0;
            let t = t0 + (t1 - t0) * frac;
            let uv = pcurve_uv(ctx, &pc.geometry, t).expect("uv").get();
            pts.push([uv.u, uv.v]);
        }
    }
    let mut area = 0.0_f64;
    for i in 0..pts.len() {
        let next = (i + 1) % pts.len();
        area += pts[i][0] * pts[next][1] - pts[next][0] * pts[i][1];
    }
    0.5 * area
}

fn measure_ir_shell_volume(ir: &cadmpeg_ir::CadIr) -> f64 {
    let mut volume = ShellVolume::default();
    for face in &ir.geometry.faces {
        let mut rings = Vec::new();
        for lp_id in face.loops.stated() {
            let lp = ir
                .geometry
                .loops
                .iter()
                .find(|l| &l.id == lp_id)
                .expect("loop");
            let mut ring = Vec::new();
            for cid in lp.coedges() {
                let co = ir
                    .geometry
                    .coedges
                    .iter()
                    .find(|c| &c.id == cid)
                    .expect("coedge");
                let edge = ir
                    .geometry
                    .edges
                    .iter()
                    .find(|e| e.id == co.edge)
                    .expect("edge");
                let (sv, _) = edge.ends.as_ref().expect("ends").along(co.sense);
                let vtx = ir
                    .geometry
                    .vertices
                    .iter()
                    .find(|v| &v.id == sv)
                    .expect("vertex");
                let pt = ir
                    .geometry
                    .points
                    .iter()
                    .find(|p| p.id == vtx.point)
                    .expect("point");
                ring.push(pt.position().get());
            }
            rings.push(ring);
        }
        volume.add_face(&rings, None).expect("add_face");
    }
    volume.signed().expect("signed volume")
}

fn verify_pcurve_3d_agreement(ctx: &DecodeContext<'_>, ir: &cadmpeg_ir::CadIr, max_tol: f64) {
    for face in &ir.geometry.faces {
        let surf = ir
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id == face.surface)
            .expect("surface");
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ref surf_nurbs)) = surf.geometry
        else {
            panic!("expected NURBS surface");
        };
        for lp_id in face.loops.stated() {
            let lp = ir
                .geometry
                .loops
                .iter()
                .find(|l| &l.id == lp_id)
                .expect("loop");
            for cid in lp.coedges() {
                let co = ir
                    .geometry
                    .coedges
                    .iter()
                    .find(|c| &c.id == cid)
                    .expect("coedge");
                let edge = ir
                    .geometry
                    .edges
                    .iter()
                    .find(|e| e.id == co.edge)
                    .expect("edge");
                let curve = ir
                    .geometry
                    .curves
                    .iter()
                    .find(|c| Some(&c.id) == edge.curve())
                    .expect("curve");
                let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref c_nurbs)) = curve.geometry
                else {
                    panic!("expected NURBS curve");
                };
                let pcu = &co.pcurves[0];
                let pc = ir
                    .geometry
                    .pcurves
                    .iter()
                    .find(|p| p.id == pcu.pcurve)
                    .expect("pcurve");
                let [pt0, pt1] = pcu.parameter_range.expect("pcurve range").endpoints();
                let [ct0, ct1] = edge.param_range().map_or_else(
                    || {
                        nurbs_curve_parameter_domain(c_nurbs)
                            .expect("domain")
                            .endpoints()
                    },
                    cadmpeg_ir::scalar::FiniteVector::get,
                );
                let [cs, ce] = co.sense.along([ct0, ct1]);
                for step in 0..=10 {
                    let frac = f64::from(step) / 10.0;
                    let tp = pt0 + (pt1 - pt0) * frac;
                    let tc = cs + (ce - cs) * frac;
                    let uv = pcurve_uv(ctx, &pc.geometry, tp).expect("uv").get();
                    let p_surf = nurbs_surface_point(ctx, surf_nurbs, uv.u, uv.v)
                        .expect("surf pt")
                        .get();
                    let p_cur = nurbs_curve_point_at(ctx, c_nurbs, tc)
                        .expect("curve pt")
                        .get();
                    let dist = Point3::distance(p_surf, p_cur);
                    assert!(
                        dist <= max_tol,
                        "pcurve/3D deviation {dist} > {max_tol} on coedge {}",
                        co.id.as_str()
                    );
                }
            }
        }
    }
}

#[test]
fn reconstructs_planar_trimmed_rectangle_with_compact_cons() {
    let mut body = String::new();
    body.push_str(&planar_surf_stmt(
        "S1",
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    // Sub-rectangle [0.1, 0.6] x [0.2, 0.7] -> 10mm x 5mm = 50 mm^2
    body.push_str(&linear_cons_stmt("C1", "S1", [0.1, 0.2], [0.6, 0.2]));
    body.push_str(&linear_cons_stmt("C2", "S1", [0.6, 0.2], [0.6, 0.7]));
    body.push_str(&linear_cons_stmt("C3", "S1", [0.6, 0.7], [0.1, 0.7]));
    body.push_str(&linear_cons_stmt("C4", "S1", [0.1, 0.7], [0.1, 0.2]));
    body.push_str("F1 = FACE / S1, 1, 4, C1, 0.0, 1.0, C2, 0.0, 1.0, C3, 0.0, 1.0, C4, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.vertices.len(), 4);
    assert_eq!(ir.geometry.edges.len(), 4);
    assert_eq!(ir.geometry.coedges.len(), 4);
    assert_eq!(ir.geometry.pcurves.len(), 4);

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(b"vda", &arena, &DecodePolicy::default()).expect("ctx");
    verify_pcurve_3d_agreement(&ctx, ir, 1.0e-5);

    let FaceLoops::Classified { outer, inner } = &ir.geometry.faces[0].loops else {
        panic!("expected classified face loops");
    };
    assert!(inner.is_empty());
    let uv_area = measure_loop_signed_uv_area(&ctx, ir, outer);
    let world_area = uv_area * 20.0 * 10.0;
    assert!(
        (world_area - 50.0).abs() < 1.0e-9,
        "expected area 50.0, got {world_area}"
    );
}

#[test]
fn reconstructs_curved_surface_with_cw_outer_and_ccw_hole_reoriented() {
    // Curved biquadratic dome: x = 20*u, y = 20*v, z = 4*(u - u^2) + 3*(v - v^2)
    let mut body = String::new();
    body.push_str(
        "S1 = SURF / 1, 1, 0.0, 1.0, 0.0, 1.0, 3, 3, \
0.0, 20.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, \
0.0, 0.0, 0.0, 20.0, 0.0, 0.0, 0.0, 0.0, 0.0, \
0.0, 4.0, -4.0, 3.0, 0.0, 0.0, -3.0, 0.0, 0.0\n",
    );
    // Outer loop given CW (must be flipped to CCW, area > 0).
    body.push_str(&linear_cons_stmt("O1", "S1", [0.1, 0.1], [0.1, 0.9]));
    body.push_str(&linear_cons_stmt("O2", "S1", [0.1, 0.9], [0.9, 0.9]));
    body.push_str(&linear_cons_stmt("O3", "S1", [0.9, 0.9], [0.9, 0.1]));
    body.push_str(&linear_cons_stmt("O4", "S1", [0.9, 0.1], [0.1, 0.1]));
    // Inner hole loop given CCW (must be flipped to CW, area < 0).
    body.push_str(&linear_cons_stmt("H1C", "S1", [0.35, 0.35], [0.65, 0.35]));
    body.push_str(&linear_cons_stmt("H2C", "S1", [0.65, 0.35], [0.65, 0.65]));
    body.push_str(&linear_cons_stmt("H3C", "S1", [0.65, 0.65], [0.35, 0.65]));
    body.push_str(&linear_cons_stmt("H4C", "S1", [0.35, 0.65], [0.35, 0.35]));
    body.push_str(
        "F1 = FACE / S1, 2, \
4, O1, 0.0, 1.0, O2, 0.0, 1.0, O3, 0.0, 1.0, O4, 0.0, 1.0, \
4, H1C, 0.0, 1.0, H2C, 0.0, 1.0, H3C, 0.0, 1.0, H4C, 0.0, 1.0\n",
    );

    let decoded = decode(&vda_wrap(&body));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );

    let FaceLoops::Classified { outer, inner } = &ir.geometry.faces[0].loops else {
        panic!("expected classified loops");
    };
    assert_eq!(inner.len(), 1);

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(b"vda", &arena, &DecodePolicy::default()).expect("ctx");
    verify_pcurve_3d_agreement(&ctx, ir, 1.0e-4);

    let outer_area = measure_loop_signed_uv_area(&ctx, ir, outer);
    let inner_area = measure_loop_signed_uv_area(&ctx, ir, &inner[0]);
    assert!(outer_area > 0.0, "outer loop must be CCW, got {outer_area}");
    assert!(inner_area < 0.0, "inner loop must be CW, got {inner_area}");
    assert!((outer_area - 0.64).abs() < 1.0e-6);
    assert!((inner_area + 0.09).abs() < 1.0e-6);
}

#[test]
fn reconstructs_reversed_cons_and_explicit_partner_curve() {
    let mut body = String::new();
    body.push_str(&planar_surf_stmt(
        "S1",
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    // Partner 3D curve for bottom edge: x = 10*s, y = 0, z = 0 on s in [0, 1].
    body.push_str("CRV1 = CURVE / 1, 0.0, 1.0, 2, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0\n");
    body.push_str("C1 = CONS / S1, CRV1, 0.0, 1.0, 1, 0.0, 1.0, 2, 0.0, 1.0, 0.0, 0.0\n");
    // Right edge defined downwards so FACE references it reversed (1.0 -> 0.0).
    body.push_str(&linear_cons_stmt("C2", "S1", [1.0, 1.0], [1.0, 0.0]));
    // Top edge defined over [0, 1], referenced reversed (1.0 -> 0.0).
    body.push_str(&linear_cons_stmt("C3", "S1", [0.0, 1.0], [1.0, 1.0]));
    body.push_str(&linear_cons_stmt("C4", "S1", [0.0, 1.0], [0.0, 0.0]));
    body.push_str("F1 = FACE / S1, 1, 4, C1, 0.0, 1.0, C2, 1.0, 0.0, C3, 1.0, 0.0, C4, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|l| VdaLossCode::FaceTrimmingNotTransferred.matches(l)),
        "unexpected trimming loss: {:?}",
        decoded.report().losses
    );

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(b"vda", &arena, &DecodePolicy::default()).expect("ctx");
    verify_pcurve_3d_agreement(&ctx, ir, 1.0e-5);
}

#[test]
fn stitches_two_face_open_sheet_shell_with_shared_edge_and_twins() {
    let mut body = String::new();
    body.push_str(&quad_face_vda(
        "F1",
        "S1",
        "A",
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str(&quad_face_vda(
        "F2",
        "S2",
        "B",
        [10.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    // Shared seam at x = 10: F1.AC1 vs F2.BC3.
    body.push_str("TOP1 = TOP / F1, AC1, 0.0, 1.0, F2, BC3, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(ir.geometry.shells.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 2);
    assert_eq!(ir.geometry.edges.len(), 7);
    assert_eq!(ir.geometry.vertices.len(), 6);

    // Exactly one edge must have 2 mutually linked radial coedge twins.
    let mut coedges_per_edge: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for co in &ir.geometry.coedges {
        coedges_per_edge
            .entry(co.edge.as_str())
            .or_default()
            .push(co);
    }
    let shared: Vec<_> = coedges_per_edge
        .values()
        .filter(|list| list.len() == 2)
        .collect();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0][0].radial_next, shared[0][1].id);
    assert_eq!(shared[0][1].radial_next, shared[0][0].id);
    assert_ne!(shared[0][0].sense, shared[0][1].sense);
}

#[test]
fn stitches_six_face_closed_box_into_watertight_solid_with_exact_volume() {
    for flip_one in [false, true] {
        let bytes = unit_box_vda(10.0, flip_one, 0.0);
        let decoded = decode(&bytes);
        let ir = decoded.ir();
        assert_clean_neutral(ir);
        assert!(
            decoded.report().losses.is_empty(),
            "flip_one={flip_one}: unexpected losses: {:?}",
            decoded.report().losses
        );

        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
        assert_eq!(ir.geometry.shells.len(), 1);
        assert_eq!(ir.geometry.faces.len(), 6);
        assert_eq!(ir.geometry.edges.len(), 12);
        assert_eq!(ir.geometry.vertices.len(), 8);
        assert_eq!(ir.geometry.coedges.len(), 24);

        let mut coedges_per_edge: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        for co in &ir.geometry.coedges {
            coedges_per_edge
                .entry(co.edge.as_str())
                .or_default()
                .push(co);
        }
        assert_eq!(coedges_per_edge.len(), 12);
        for pair in coedges_per_edge.values() {
            assert_eq!(pair.len(), 2);
            assert_ne!(pair[0].sense, pair[1].sense);
            assert_eq!(pair[0].radial_next, pair[1].id);
            assert_eq!(pair[1].radial_next, pair[0].id);
        }

        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(b"vda", &arena, &DecodePolicy::default()).expect("ctx");
        verify_pcurve_3d_agreement(&ctx, ir, 1.0e-5);
        let vol = measure_ir_shell_volume(ir);
        assert!(
            (vol - 1000.0).abs() < 1.0e-6,
            "flip_one={flip_one}: expected volume 1000.0, got {vol}"
        );
    }
}

#[test]
fn a_joined_vertex_lies_at_the_mean_of_its_corners_and_states_their_spread() {
    // Two side faces end at z = 10 and the top face at z = 10.006, within the
    // stitch tolerance, at each of the four upper corners.
    let decoded = decode(&unit_box_vda(10.0, false, 0.006));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert_eq!(ir.geometry.vertices.len(), 8);
    let mut upper = 0;
    for vertex in &ir.geometry.vertices {
        let point = ir
            .geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("point")
            .position()
            .get();
        if point.z < 5.0 {
            assert_eq!(vertex.tolerance, None);
            continue;
        }
        upper += 1;
        assert!((point.z - 10.002).abs() <= 1.0e-9, "{point:?}");
        let tolerance = vertex.tolerance.expect("a widened tolerance").get();
        assert!((tolerance - 0.004).abs() <= 1.0e-9, "{tolerance}");
    }
    assert_eq!(upper, 4);
}

#[test]
fn emits_honest_fallback_losses_for_open_loop_missing_cons_and_bad_top() {
    let mut body = String::new();
    // FOPEN: open loop (last edge stops at 0.5 instead of closing to 0.0).
    body.push_str(&planar_surf_stmt(
        "SOPEN",
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str(&linear_cons_stmt("OC1", "SOPEN", [0.0, 0.0], [1.0, 0.0]));
    body.push_str(&linear_cons_stmt("OC2", "SOPEN", [1.0, 0.0], [1.0, 1.0]));
    body.push_str(&linear_cons_stmt("OC3", "SOPEN", [1.0, 1.0], [0.0, 1.0]));
    body.push_str(&linear_cons_stmt("OC4", "SOPEN", [0.0, 1.0], [0.0, 0.5]));
    body.push_str(
        "FOPEN = FACE / SOPEN, 1, 4, OC1, 0.0, 1.0, OC2, 0.0, 1.0, OC3, 0.0, 1.0, OC4, 0.0, 1.0\n",
    );

    // FMISS: references missing CONS.
    body.push_str(&planar_surf_stmt(
        "SMISS",
        [30.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str("FMISS = FACE / SMISS, 1, 1, NO_SUCH_CONS, 0.0, 1.0\n");

    // FOOB: CONS goes out of SURF domain [0, 1].
    body.push_str(&planar_surf_stmt(
        "SOOB",
        [60.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str(&linear_cons_stmt("BC1", "SOOB", [0.0, 0.0], [1.5, 0.0]));
    body.push_str(&linear_cons_stmt("BC2", "SOOB", [1.5, 0.0], [1.5, 1.0]));
    body.push_str(&linear_cons_stmt("BC3", "SOOB", [1.5, 1.0], [0.0, 1.0]));
    body.push_str(&linear_cons_stmt("BC4", "SOOB", [0.0, 1.0], [0.0, 0.0]));
    body.push_str(
        "FOOB = FACE / SOOB, 1, 4, BC1, 0.0, 1.0, BC2, 0.0, 1.0, BC3, 0.0, 1.0, BC4, 0.0, 1.0\n",
    );

    // Two valid faces separated by 5mm -> out-of-tolerance TOP.
    body.push_str(&quad_face_vda(
        "FG1",
        "SG1",
        "G1",
        [0.0, 20.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str(&quad_face_vda(
        "FG2",
        "SG2",
        "G2",
        [15.0, 20.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str("TBAD = TOP / FG1, G1C1, 0.0, 1.0, FG2, G2C3, 0.0, 1.0, 0.1\n");
    body.push_str("TSELF = TOP / FG1, G1C0, 0.0, 1.0, FG1, G1C2, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    assert_clean_neutral(decoded.ir());

    let trim_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|l| VdaLossCode::FaceTrimmingNotTransferred.matches(l))
        .count();
    let top_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|l| VdaLossCode::TopAdjacencyNotTransferred.matches(l))
        .count();
    assert_eq!(trim_losses, 3, "expected 3 trimming fallback losses");
    assert_eq!(top_losses, 2, "expected 2 TOP fallback losses");
}

#[test]
fn keeps_a_hole_inside_a_hole_and_reports_it() {
    let mut body = planar_surf_stmt("S1", [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    let mut face = "F1 = FACE / S1, 3".to_owned();
    for (name, low, high) in [("O", 0.1, 0.9), ("H", 0.2, 0.8), ("I", 0.4, 0.6)] {
        let corners = [[low, low], [high, low], [high, high], [low, high]];
        face.push_str(", 4");
        for (at, (&from, &to)) in (1..).zip(corners.iter().zip(corners.iter().cycle().skip(1))) {
            let side = format!("{name}{at}");
            body.push_str(&linear_cons_stmt(&side, "S1", from, to));
            write!(face, ", {side}, 0.0, 1.0").expect("write face");
        }
    }
    body.push_str(&face);
    body.push('\n');

    let decoded = decode(&vda_wrap(&body));
    assert_clean_neutral(decoded.ir());
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VdaLossCode::HoleInsideHole.matches(loss)));
}

#[test]
fn refuses_a_trimming_loop_that_crosses_itself() {
    let mut body = planar_surf_stmt("S1", [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    body.push_str(&linear_cons_stmt("C1", "S1", [0.1, 0.1], [0.9, 0.9]));
    body.push_str(&linear_cons_stmt("C2", "S1", [0.9, 0.9], [0.9, 0.1]));
    body.push_str(&linear_cons_stmt("C3", "S1", [0.9, 0.1], [0.1, 0.7]));
    body.push_str(&linear_cons_stmt("C4", "S1", [0.1, 0.7], [0.1, 0.1]));
    body.push_str("F1 = FACE / S1, 1, 4, C1, 0.0, 1.0, C2, 0.0, 1.0, C3, 0.0, 1.0, C4, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    assert_clean_neutral(decoded.ir());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VdaLossCode::FaceTrimmingNotTransferred.matches(loss)));
}

/// A cubic `CONS` along the circle of `radius` about (0.5, 0.5), from one angle
/// in degrees to another.
fn arc_cons_stmt(name: &str, radius: f64, [from, to]: [f64; 2]) -> String {
    let (from, to) = (from.to_radians(), to.to_radians());
    let handle = radius * 4.0 / 3.0 * ((to - from) / 4.0).tan();
    let [(s0, c0), (s1, c1)] = [from, to].map(f64::sin_cos);
    let cubic = |poles: [f64; 4]| {
        let [a, b, c, d] = poles;
        [
            a,
            3.0 * (b - a),
            3.0 * (c - 2.0 * b + a),
            d - 3.0 * c + 3.0 * b - a,
        ]
    };
    let u = cubic([
        radius * c0,
        radius * c0 - handle * s0,
        radius * c1 + handle * s1,
        radius * c1,
    ]);
    let v = cubic([
        radius * s0,
        radius * s0 + handle * c0,
        radius * s1 - handle * c1,
        radius * s1,
    ]);
    format!(
        "{name} = CONS / S1, 1, 0.0, 1.0, 4, {:.9}, {:.9}, {:.9}, {:.9}, {:.9}, {:.9}, {:.9}, {:.9}\n",
        u[0] + 0.5,
        u[1],
        u[2],
        u[3],
        v[0] + 0.5,
        v[1],
        v[2],
        v[3]
    )
}

#[test]
fn keeps_the_trimming_of_a_thin_c_shaped_wall() {
    let mut body = planar_surf_stmt("S1", [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    // The outer and inner arcs are cut at different angles, so that chords of
    // the two cross where the arcs do not.
    let (outer, inner) = (0.4, 0.3997);
    let arcs = [
        (outer, [0.0, 90.0]),
        (outer, [90.0, 180.0]),
        (outer, [180.0, 270.0]),
        (inner, [267.1875, 179.0625]),
        (inner, [179.0625, 90.9375]),
        (inner, [90.9375, 2.8125]),
    ];
    let end = |radius: f64, degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [0.5 + radius * cos, 0.5 + radius * sin]
    };
    for (at, (radius, angles)) in (1..).zip(arcs) {
        body.push_str(&arc_cons_stmt(&format!("A{at}"), radius, angles));
    }
    body.push_str(&linear_cons_stmt(
        "L1",
        "S1",
        end(outer, 270.0),
        end(inner, 267.1875),
    ));
    body.push_str(&linear_cons_stmt(
        "L2",
        "S1",
        end(inner, 2.8125),
        end(outer, 0.0),
    ));
    body.push_str("F1 = FACE / S1, 1, 8");
    for name in ["A1", "A2", "A3", "L1", "A4", "A5", "A6", "L2"] {
        write!(body, ", {name}, 0.0, 1.0").expect("write face");
    }
    body.push('\n');

    let decoded = decode(&vda_wrap(&body));
    assert_clean_neutral(decoded.ir());
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| VdaLossCode::FaceTrimmingNotTransferred.matches(loss)));
    assert_eq!(decoded.ir().geometry.loops.len(), 1);
}

#[test]
fn rejects_non_manifold_third_face_top_join_cleanly() {
    let mut body = String::new();
    body.push_str(&quad_face_vda(
        "FA",
        "SA",
        "A",
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str(&quad_face_vda(
        "FB",
        "SB",
        "B",
        [10.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str(&quad_face_vda(
        "FC",
        "SC",
        "C",
        [10.0, 0.0, 0.0],
        [0.0, 0.0, 10.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str("T1 = TOP / FA, AC1, 0.0, 1.0, FB, BC3, 0.0, 1.0\n");
    body.push_str("T2 = TOP / FA, AC1, 0.0, 1.0, FC, CC3, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|l| VdaLossCode::TopAdjacencyNotTransferred.matches(l))
            .count(),
        1
    );
}

#[test]
fn stitches_faces_aligned_by_pre_top_transform() {
    let mut body = String::new();
    body.push_str(&quad_face_vda(
        "F1",
        "S1",
        "A",
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    // F2 starts at origin, shifted +10 along X by TM1 before TOP1 stitches it.
    body.push_str(&quad_face_vda(
        "F2",
        "S2",
        "B",
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
    ));
    body.push_str("TM1 = TMAT / 1.0, 0.0, 0.0, 10.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0\n");
    body.push_str("TR2 = TRANS / F2, TM1\n");
    body.push_str("TOP1 = TOP / F1, AC1, 0.0, 1.0, F2, BC3, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(ir.geometry.edges.len(), 7);
    assert_eq!(ir.geometry.vertices.len(), 6);
}

#[test]
fn flips_all_inward_closed_box_to_positive_volume_solid() {
    let s = 10.0_f64;
    let mut body = String::new();
    // Every face deliberately has du x dv pointing INWARD.
    body.push_str(&quad_face_vda(
        "FBOT",
        "SBOT",
        "B",
        [0.0, 0.0, 0.0],
        [s, 0.0, 0.0],
        [0.0, s, 0.0],
    ));
    body.push_str(&quad_face_vda(
        "FTOP",
        "STOP",
        "T",
        [0.0, 0.0, s],
        [0.0, s, 0.0],
        [s, 0.0, 0.0],
    ));
    body.push_str(&quad_face_vda(
        "FFRNT",
        "SFRNT",
        "F",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, s],
        [s, 0.0, 0.0],
    ));
    body.push_str(&quad_face_vda(
        "FBACK",
        "SBACK",
        "K",
        [0.0, s, 0.0],
        [s, 0.0, 0.0],
        [0.0, 0.0, s],
    ));
    body.push_str(&quad_face_vda(
        "FLEFT",
        "SLEFT",
        "L",
        [0.0, 0.0, 0.0],
        [0.0, s, 0.0],
        [0.0, 0.0, s],
    ));
    body.push_str(&quad_face_vda(
        "FRGHT",
        "SRGHT",
        "R",
        [s, 0.0, 0.0],
        [0.0, 0.0, s],
        [0.0, s, 0.0],
    ));

    // Bottom edges (swapped du/dv):
    //   BC0: (0,0,0)->(s,0,0) = FC3
    //   BC1: (s,0,0)->(s,s,0) = RC3
    //   BC2: (s,s,0)->(0,s,0) = KC0
    //   BC3: (0,s,0)->(0,0,0) = LC0
    body.push_str("TP01 = TOP / FBOT, BC0, 0.0, 1.0, FFRNT, FC3, 0.0, 1.0\n");
    body.push_str("TP02 = TOP / FBOT, BC1, 0.0, 1.0, FRGHT, RC3, 0.0, 1.0\n");
    body.push_str("TP03 = TOP / FBOT, BC2, 0.0, 1.0, FBACK, KC0, 0.0, 1.0\n");
    body.push_str("TP04 = TOP / FBOT, BC3, 0.0, 1.0, FLEFT, LC0, 0.0, 1.0\n");
    // Top edges (swapped du/dv):
    //   TC0: (0,0,s)->(0,s,s) = LC2
    //   TC1: (0,s,s)->(s,s,s) = KC2
    //   TC2: (s,s,s)->(s,0,s) = RC1
    //   TC3: (s,0,s)->(0,0,s) = FC1
    body.push_str("TP05 = TOP / FTOP, TC0, 0.0, 1.0, FLEFT, LC2, 0.0, 1.0\n");
    body.push_str("TP06 = TOP / FTOP, TC1, 0.0, 1.0, FBACK, KC2, 0.0, 1.0\n");
    body.push_str("TP07 = TOP / FTOP, TC2, 0.0, 1.0, FRGHT, RC1, 0.0, 1.0\n");
    body.push_str("TP08 = TOP / FTOP, TC3, 0.0, 1.0, FFRNT, FC1, 0.0, 1.0\n");
    // 4 vertical edges:
    //   (0,0,0)->(0,0,s): FC0 <-> LC3
    //   (s,0,0)->(s,0,s): FC2 <-> RC0
    //   (s,s,0)->(s,s,s): RC2 <-> KC1
    //   (0,s,0)->(0,s,s): KC3 <-> LC1
    body.push_str("TP09 = TOP / FFRNT, FC0, 0.0, 1.0, FLEFT, LC3, 0.0, 1.0\n");
    body.push_str("TP10 = TOP / FFRNT, FC2, 0.0, 1.0, FRGHT, RC0, 0.0, 1.0\n");
    body.push_str("TP11 = TOP / FRGHT, RC2, 0.0, 1.0, FBACK, KC1, 0.0, 1.0\n");
    body.push_str("TP12 = TOP / FBACK, KC3, 0.0, 1.0, FLEFT, LC1, 0.0, 1.0\n");

    let decoded = decode(&vda_wrap(&body));
    let ir = decoded.ir();
    assert_clean_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    let vol = measure_ir_shell_volume(ir);
    assert!(
        (vol - 1000.0).abs() < 1.0e-6,
        "expected positive volume 1000.0 after flipping inward shell, got {vol}"
    );
}
