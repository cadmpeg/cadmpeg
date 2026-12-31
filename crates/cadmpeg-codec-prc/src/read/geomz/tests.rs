// SPDX-License-Identifier: Apache-2.0
//! Unit tests for ISO 14739-1 compressed B-rep (`156`) and single-wire (`155`)
//! decoding and lowering through `crate::bodies`.

#![allow(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_arguments,
    clippy::needless_range_loop,
    reason = "The bit writer of the fixtures packs small constants."
)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::{BodyKind, LoopBoundary};

use crate::bits::{BitError, BitReader};
use crate::bodies::{lower_context_body, BodySlot};
use crate::model::common::prc_type;
use crate::model::geom::{BaseTopology, CompressedBrepBody, Surface, TopoBody, TopoContext};
use crate::test_writer::BitWriter;

use super::brep::{read_brep_data_compress, read_single_wire_body_compress, GeomzHost};
use super::curves::{
    read_compressed_point, read_curve_body, read_inline_curve, CompressedRefState, HCG_CIRCLE,
    HCG_COMPOSITE, HCG_ELLIPSE, HCG_HERMITE, HCG_LINE,
};
use super::nurbs::{eval_iso_corner, eval_surface, read_compressed_nurbs};
use crate::model::geomz::{
    CompressedCircle, CompressedCurveEnds, CompressedCurveKind, CompressedNurbsSurface,
    CompressedReadWarning, KnotForm,
};

struct StubHost;

impl GeomzHost for StubHost {
    fn read_content_body(
        &mut self,
        reader: &mut BitReader<'_>,
    ) -> Result<(BaseTopology, u8), BitError> {
        let base = self.read_base_topo(reader)?;
        let bbox_behavior = reader.read_u8()?;
        Ok((base, bbox_behavior))
    }

    fn read_surface(&mut self, reader: &mut BitReader<'_>) -> Result<Surface, BitError> {
        let tag = reader.read_u32()?;
        Err(BitError::unsupported(
            reader.bit_pos(),
            format!("stub host cannot decode surface {tag}"),
        ))
    }

    fn read_base_topo(&mut self, reader: &mut BitReader<'_>) -> Result<BaseTopology, BitError> {
        if reader.read_bool()? {
            let _ = reader.read_u32()?;
            let _ = reader.read_bool()?;
            let _ = reader.read_u32()?;
        }
        Ok(BaseTopology::default())
    }
}

fn write_nbits_then_u32(w: &mut BitWriter, value: u32) {
    let width = if value == 0 {
        0
    } else {
        u32::BITS - value.leading_zeros()
    };
    w.write_bits(width, 5);
    if width > 0 {
        w.write_bits(value, width);
    }
}

fn write_i32_varbits(w: &mut BitWriter, value: i32, width: u32) {
    if width == 0 {
        return;
    }
    w.write_bool(value < 0);
    if width > 1 {
        let mag = value.unsigned_abs();
        w.write_bits(mag, width - 1);
    }
}

fn write_dvar(w: &mut BitWriter, value: f64, width: u32, tol: f64) {
    w.write_bool(value.is_sign_negative());
    if width > 1 {
        let mag = (value.abs() / tol).round() as u32;
        w.write_bits(mag, width - 1);
    }
}

fn write_point_quant(w: &mut BitWriter, p: [f64; 3], bits: u32, tol: f64) {
    w.write_bits(bits, 6);
    for c in p {
        write_dvar(w, c, bits, tol);
    }
}

fn write_point_doubles(w: &mut BitWriter, p: [f64; 3], bits: u32) {
    w.write_bits(bits, 6);
    w.write_vec3(p);
}

fn write_entity_face(w: &mut BitWriter, code: u8) {
    w.write_bool(false);
    w.write_bits(u32::from(code), 4);
}

fn write_entity_curve(w: &mut BitWriter, code: u8) {
    w.write_bool(true);
    if code < 3 {
        w.write_bits(u32::from(code), 2);
    } else {
        w.write_bits(3, 2);
        let rare = match code {
            12 => 0,
            13 => 1,
            _ => panic!("unsupported curve code {code}"),
        };
        w.write_bits(rare, 2);
    }
}

fn write_new_vertex(w: &mut BitWriter, p: [f64; 3], bits: u32, tol: f64) {
    w.write_bool(true);
    write_point_quant(w, p, bits, tol);
}

fn write_ref_vertex(w: &mut BitWriter, id: u32, ref_bits: u32) {
    w.write_bool(false);
    w.write_bits(id, ref_bits);
}

fn write_simple_nurbs(
    w: &mut BitWriter,
    deg_u: u32,
    deg_v: u32,
    mult_u: &[u32],
    mult_v: &[u32],
    pts: &[[f64; 3]],
    body_tol: f64,
    weights: Option<(u32, f64, &[f64])>,
    knot_mode_u: u8,
) {
    w.write_bits(deg_u, 5);
    w.write_bits(deg_v, 5);
    let mb = |d: u32| {
        if d == 0 {
            2
        } else {
            u32::BITS - (d + 1).leading_zeros()
        }
    };
    w.write_bits(u32::try_from(mult_u.len()).unwrap(), 16);
    for (i, &m) in mult_u.iter().enumerate() {
        if i == 0 && m == 1 {
            w.write_bool(true);
        } else {
            w.write_bool(false);
            w.write_bits(m, mb(deg_u));
        }
    }
    w.write_bits(u32::try_from(mult_v.len()).unwrap(), 16);
    for &m in mult_v {
        w.write_bool(false);
        w.write_bits(m, mb(deg_v));
    }
    w.write_bool(false); // closed_u
    w.write_bool(false); // closed_v
    let bits_iso = 16u32;
    let bits_rest = 16u32;
    w.write_bits(bits_iso, 20);
    w.write_bits(bits_rest, 20);

    let nu: usize = mult_u.iter().sum::<u32>() as usize - deg_u as usize - 1;
    let nv: usize = mult_v.iter().sum::<u32>() as usize - deg_v as usize - 1;
    let nurbs_tol = body_tol / 5.0;
    w.write_vec3(pts[0]);
    for j in 1..nv {
        for c in 0..3 {
            let d = ((pts[j][c] - pts[j - 1][c]) / nurbs_tol).round() as i32;
            write_i32_varbits(w, d, bits_iso + 1);
        }
    }
    for i in 1..nu {
        for c in 0..3 {
            let d = ((pts[i * nv][c] - pts[(i - 1) * nv][c]) / nurbs_tol).round() as i32;
            write_i32_varbits(w, d, bits_iso + 1);
        }
    }
    for i in 1..nu {
        for j in 1..nv {
            let o = pts[(i - 1) * nv + (j - 1)];
            let pu = pts[i * nv + (j - 1)];
            let pv = pts[(i - 1) * nv + j];
            let pred = [
                o[0] + (pu[0] - o[0]) + (pv[0] - o[0]),
                o[1] + (pu[1] - o[1]) + (pv[1] - o[1]),
                o[2] + (pu[2] - o[2]) + (pv[2] - o[2]),
            ];
            let cur = pts[i * nv + j];
            let diff = [cur[0] - pred[0], cur[1] - pred[1], cur[2] - pred[2]];
            if diff[0].abs() + diff[1].abs() + diff[2].abs() < 1e-12 {
                w.write_bits(0, 2);
            } else {
                w.write_bits(3, 2);
                for c in 0..3 {
                    let d = (diff[c] / nurbs_tol).round() as i32;
                    write_i32_varbits(w, d, bits_rest + 1);
                }
            }
        }
    }
    // Knots u
    match knot_mode_u {
        0 => w.write_bool(true), // uniform
        1 => {
            // delta non-uniform (3 distinct -> 1 interior step 0.25)
            w.write_bool(false);
            w.write_bool(true); // unknown_form
            let nb = 10u32;
            w.write_bits(nb, 6);
            let tol = 2.0_f64.powi(1 - nb as i32);
            write_dvar(w, 0.25, nb + 1, tol);
        }
        _ => {
            // pseudo-uniform (stored: [-0.25, 0.5] -> r0=0.75, r1=0.5)
            w.write_bool(false);
            w.write_bool(false); // unknown_form
            w.write_bool(true); // is_pseudo_uniform
            let nb = 10u32;
            w.write_bits(nb, 6);
            let tol = 2.0_f64.powi(1 - nb as i32);
            write_dvar(w, -0.25, nb + 1, tol);
            write_dvar(w, 0.5, nb + 1, tol);
        }
    }
    w.write_bool(true); // knots_v uniform
    match weights {
        None => w.write_bool(false),
        Some((0, _, _)) => {
            w.write_bool(true);
            w.write_bits(0, 6);
        }
        Some((nb, wtol, ws)) => {
            w.write_bool(true);
            w.write_bits(nb, 6);
            if nb > 30 {
                for &wt in ws {
                    w.write_double(wt);
                }
            } else {
                w.write_double(wtol);
                for &wt in ws {
                    write_dvar(w, wt, nb + 1, wtol);
                }
            }
        }
    }
}

fn with_ctx<R>(f: impl FnOnce(&DecodeContext<'_>) -> R) -> R {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    f(&ctx)
}

#[test]
fn decodes_compressed_point_variants() {
    let mut w = BitWriter::new();
    let tol = 0.01;
    write_point_quant(&mut w, [1.25, -2.5, 0.75], 10, tol);
    write_point_doubles(&mut w, [10.5, -20.25, 30.125], 31);
    write_point_doubles(&mut w, [-1.0, 2.0, -3.0], 32);
    // width == 0 encodes tagged UniqueVertex (144)
    w.write_bits(0, 6);
    w.write_u32(prc_type::TOPO_UNIQUE_VERTEX);
    w.write_bool(false); // has_base = false
    w.write_vec3([4.0, 5.0, 6.0]);
    w.write_bool(true); // has_tolerance
    w.write_double(0.002);

    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    let mut rb = |rd: &mut BitReader<'_>| StubHost.read_base_topo(rd);
    let (p0, t0) = read_compressed_point(&mut r, tol, &mut rb).unwrap();
    assert!(
        (p0[0] - 1.25).abs() < 1e-12 && (p0[1] + 2.5).abs() < 1e-12 && (p0[2] - 0.75).abs() < 1e-12
    );
    assert_eq!(t0, None);
    assert_eq!(
        read_compressed_point(&mut r, tol, &mut rb).unwrap(),
        ([10.5, -20.25, 30.125], None)
    );
    assert_eq!(
        read_compressed_point(&mut r, tol, &mut rb).unwrap(),
        ([-1.0, 2.0, -3.0], None)
    );
    assert_eq!(
        read_compressed_point(&mut r, tol, &mut rb).unwrap(),
        ([4.0, 5.0, 6.0], Some(0.002))
    );
    assert!(r.is_only_zero_padding());
}

#[test]
fn enforces_dual_iso_ana_ref_numbering_and_zero_merge() {
    let mut st = CompressedRefState::new(1.0, 4, 2, 2, false).unwrap();
    st.iso.face = true;
    let v0 = st.push_vertex(0, [0.0, 0.0, 0.0], None).unwrap();
    let v1 = st.push_vertex(0, [1.0, 0.0, 0.0], None).unwrap();
    assert!(matches!(
        st.push_vertex(0, [2.0, 0.0, 0.0], None),
        Err(BitError::Invalid { .. })
    ));
    st.iso.face = false;
    let v2 = st.push_vertex(0, [3.0, 0.0, 0.0], None).unwrap();
    assert_eq!(st.resolve_vertex(0, 0).unwrap(), v0);
    assert_eq!(st.resolve_vertex(0, 1).unwrap(), v1);
    assert_eq!(st.resolve_vertex(0, 2).unwrap(), v2);
    assert!(matches!(
        st.resolve_vertex(0, 3),
        Err(BitError::Invalid { .. })
    ));

    // Zero iso refs merges iso and ana entries into one contiguous sequence.
    let mut merged = CompressedRefState::new(1.0, 4, 0, 0, false).unwrap();
    merged.iso.face = true;
    let m0 = merged.push_vertex(0, [0.0, 0.0, 0.0], None).unwrap();
    merged.iso.face = false;
    let m1 = merged.push_vertex(0, [1.0, 0.0, 0.0], None).unwrap();
    assert_eq!(merged.resolve_vertex(0, 0).unwrap(), m0);
    assert_eq!(merged.resolve_vertex(0, 1).unwrap(), m1);
}

#[test]
fn decodes_curves_composite_and_rejects_ellipse() {
    let mut w = BitWriter::new();
    let pt_tol = 0.01;
    // Composite curve with 2 members (line + half-circle) using point ends inside B-rep.
    write_entity_curve(&mut w, HCG_COMPOSITE);
    write_new_vertex(&mut w, [0.0, 0.0, 0.0], 10, pt_tol);
    write_new_vertex(&mut w, [2.0, 0.0, 0.0], 10, pt_tol);
    w.write_u32(3); // dimension
    w.write_bool(false); // is_closed
    w.write_u32(2); // count
                    // Member 0: Line with inline point endpoints
    w.write_bool(true);
    write_entity_curve(&mut w, HCG_LINE);
    write_point_quant(&mut w, [0.0, 0.0, 0.0], 10, pt_tol);
    write_point_quant(&mut w, [1.0, 0.0, 0.0], 10, pt_tol);
    // Member 1: ParticularHalf Circle with inline point endpoints
    w.write_bool(true);
    write_entity_curve(&mut w, HCG_CIRCLE);
    w.write_bool(true); // particular
    w.write_bool(false); // half
    write_point_quant(&mut w, [1.0, 0.0, 0.0], 10, pt_tol);
    write_point_quant(&mut w, [2.0, 0.0, 0.0], 10, pt_tol);
    write_point_quant(&mut w, [1.5, 0.5, 0.0], 10, pt_tol);
    // Hermite curve (3 points, delta inner + tangents scaled by body_tol/2 = 0.5)
    write_entity_curve(&mut w, HCG_HERMITE);
    write_ref_vertex(&mut w, 0, 4);
    write_ref_vertex(&mut w, 1, 4);
    w.write_bits(4, 4); // count_width
    w.write_bits(3, 4); // npts = 3
    w.write_bits(8, 6); // point_bits
    write_dvar(&mut w, 1.0, 8, 0.5);
    write_dvar(&mut w, 0.5, 8, 0.5);
    write_dvar(&mut w, 0.0, 8, 0.5);
    w.write_bits(8, 6); // tangent_bits
    for tv in [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, -0.5, 0.0]] {
        for c in tv {
            write_dvar(&mut w, c, 8, 0.5);
        }
    }
    // Ellipse code 12 is unsupported.
    let bytes = w.finish();
    with_ctx(|ctx| {
        let mut r = BitReader::new(&bytes);
        let mut state = CompressedRefState::new(1.0, 4, 0, 0, false).unwrap();
        let mut rb = |rd: &mut BitReader<'_>| StubHost.read_base_topo(rd);
        let comp_id = read_inline_curve(&mut r, ctx, &mut state, &mut rb).unwrap();
        match &state.curves[comp_id].kind {
            CompressedCurveKind::Composite(c) => {
                assert_eq!(c.members.len(), 2);
                assert!(matches!(
                    state.curves[c.members[0]].ends,
                    CompressedCurveEnds::Points { .. }
                ));
                assert!(matches!(
                    state.curves[c.members[1]].kind,
                    CompressedCurveKind::Circle(CompressedCircle::ParticularHalf { .. })
                ));
            }
            other => panic!("expected composite, got {other:?}"),
        }
        let h_id = read_inline_curve(&mut r, ctx, &mut state, &mut rb).unwrap();
        match &state.curves[h_id].kind {
            CompressedCurveKind::Hermite(h) => {
                assert_eq!(h.inner_deltas.len(), 1);
                assert_eq!(h.tangents.len(), 3);
            }
            other => panic!("expected hermite, got {other:?}"),
        }
        assert!(matches!(
            read_curve_body(&mut r, ctx, &mut state, HCG_ELLIPSE, &mut rb),
            Err(BitError::Unsupported { .. })
        ));
    });
}

#[test]
fn decodes_compressed_nurbs_knots_and_weights() {
    let pts = [
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.5, 0.0, 0.2],
        [0.5, 1.0, 0.5],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
    ];
    let ws = [1.0, 1.0, 2.0, 2.0, 1.0, 1.0];
    let mut w = BitWriter::new();
    // Delta knots + rational weights multiplied by weight_tolerance
    write_simple_nurbs(
        &mut w,
        1,
        1,
        &[2, 1, 2],
        &[2, 2],
        &pts,
        0.5,
        Some((12, 0.01, &ws)),
        1,
    );
    // Pseudo-uniform knots + nb == 0 rational warning
    write_simple_nurbs(
        &mut w,
        1,
        1,
        &[2, 1, 1, 2],
        &[2, 2],
        &[
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.3, 0.0, 0.0],
            [0.3, 1.0, 0.0],
            [0.7, 0.0, 0.0],
            [0.7, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        0.5,
        Some((0, 0.0, &[])),
        2,
    );
    let bytes = w.finish();
    with_ctx(|ctx| {
        let mut r = BitReader::new(&bytes);
        let mut warns = Vec::new();
        let n1 = read_compressed_nurbs(&mut r, ctx, 0.5, 0, &mut warns).unwrap();
        assert_eq!(n1.knots_u, vec![0.0, 0.0, 0.25, 1.0, 1.0]);
        assert!(matches!(
            n1.knot_form_u,
            KnotForm::Delta {
                unknown_form: true,
                ..
            }
        ));
        let got_w = n1.weights.as_ref().unwrap();
        for (a, b) in got_w.iter().zip(ws.iter()) {
            assert!((a - b).abs() < 1e-9);
        }
        let (mid, _, _) = eval_surface(&n1, 0.25, 0.5).unwrap();
        assert!((mid[2] - 0.35).abs() < 1e-6);
        // Both knot vectors are clamped, so a patch corner is a control point.
        let far = *n1.control_points.last().unwrap();
        for (got, want) in eval_iso_corner(&n1, 2, 3).unwrap().iter().zip(far) {
            assert!((got - want).abs() < 1e-9);
        }
        assert_eq!(eval_iso_corner(&n1, 0, 2), None);

        let n2 = read_compressed_nurbs(&mut r, ctx, 0.5, 1, &mut warns).unwrap();
        assert!(n2.zero_weight_bits);
        assert!(n2.weights.is_none());
        assert!(matches!(n2.knot_form_u, KnotForm::PseudoUniform { .. }));
        assert!(warns.iter().any(|w| matches!(
            w,
            CompressedReadWarning::PseudoUniformKnots {
                face_index: 1,
                axis: 'u',
                ..
            }
        )));
        assert!(warns
            .iter()
            .any(|w| matches!(w, CompressedReadWarning::ZeroWeightBits { face_index: 1 })));
        // Knots must be non-decreasing across [0.0, 1.0].
        assert!(n2.knots_u.windows(2).all(|p| p[0] <= p[1]));
    });
}

#[test]
fn decodes_single_wire_body_and_lowers_one_edge() {
    let mut w = BitWriter::new();
    w.write_bool(false); // ContentBody base = false
    w.write_u8(0); // bbox_behavior
    w.write_double(1.0); // tolerance
    w.write_bool(true); // curve is not already stored
    write_entity_curve(&mut w, HCG_LINE);
    write_point_quant(&mut w, [0.0, 0.0, 0.0], 10, 0.01);
    write_point_quant(&mut w, [5.0, 0.0, 0.0], 10, 0.01);
    let bytes = w.finish();
    with_ctx(|ctx| {
        let mut host = StubHost;
        let mut r = BitReader::new(&bytes);
        let wire = read_single_wire_body_compress(&mut r, ctx, &mut host).unwrap();
        assert!(r.is_only_zero_padding());

        // Lower wire body into CADIR.
        let tctx = TopoContext {
            tolerance: 1.0,
            bodies: vec![TopoBody::SingleWireCompressed(CompressedBrepBody {
                tolerance: 1.0,
                raw_bit_end: Some(r.bit_pos()),
                wire: Some(Box::new(wire)),
                ..CompressedBrepBody::default()
            })],
            ..TopoContext::default()
        };
        let mut topo = Topology::default();
        let slot = BodySlot {
            stream: 0,
            file_structure: 0,
            context: 0,
            body: 0,
        };
        let bid = lower_context_body(ctx, slot, 1.0, &tctx, &mut topo, &mut Vec::new())
            .unwrap()
            .0
            .unwrap();
        let body = topo.bodies.iter().find(|b| b.id == bid).unwrap();
        assert_eq!(body.kind, BodyKind::Wire);
        assert_eq!(topo.edges.len(), 1);
    });
}

#[test]
fn decodes_and_lowers_closed_compressed_box_with_shared_edges() {
    // 8 vertices of a unit cube [0, 1]^3 with tolerance 0.1 -> point_tol = 0.001.
    let tol = 0.1;
    let pt_tol = 0.001;
    let verts = [
        [0.0, 0.0, 0.0], // 0
        [1.0, 0.0, 0.0], // 1
        [1.0, 1.0, 0.0], // 2
        [0.0, 1.0, 0.0], // 3
        [0.0, 0.0, 1.0], // 4
        [1.0, 0.0, 1.0], // 5
        [1.0, 1.0, 1.0], // 6
        [0.0, 1.0, 1.0], // 7
    ];
    let mut w = BitWriter::new();
    w.write_bool(false); // base_topo
    w.write_u8(0); // bbox_behavior
    w.write_double(tol);
    write_nbits_then_u32(&mut w, 4); // ref_bits
    w.write_bits(0, 4); // iso_vertex_refs = 0 (merged)
    w.write_bits(0, 4); // iso_edge_refs = 0 (merged)
    w.write_bool(true); // single_connex
    w.write_bool(false); // single_face
    write_nbits_then_u32(&mut w, 6); // 6 faces

    // A reference names a vertex by the order in which the body stored it.
    let mut stored_v = Vec::new();
    let mut emit_v = |w: &mut BitWriter, vi: usize| {
        if let Some(number) = stored_v.iter().position(|&known| known == vi) {
            write_ref_vertex(w, u32::try_from(number).unwrap(), 4);
        } else {
            stored_v.push(vi);
            write_new_vertex(w, verts[vi], 12, pt_tol);
        }
    };
    let mut next_cid: u32 = 0;
    let mut edge_map = std::collections::BTreeMap::<(usize, usize), u32>::new();
    let mut emit_face = |w: &mut BitWriter, n: [f64; 3], loop_vs: [usize; 4]| {
        write_entity_face(w, 8); // AnaPlane
        w.write_double(n[0]);
        w.write_double(n[1]);
        w.write_bool(n[2] >= 0.0);
        w.write_bool(true); // orient_with_shell
        w.write_bool(true); // is_trimmed
        w.write_bool(true); // loop_ori
        for k in 0..4 {
            let a = loop_vs[k];
            let b = loop_vs[(k + 1) % 4];
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(&cid) = edge_map.get(&key) {
                w.write_bool(false);
                w.write_bits(cid, 4);
            } else {
                w.write_bool(true);
                write_entity_curve(w, HCG_LINE);
                emit_v(w, a);
                emit_v(w, b);
                edge_map.insert(key, next_cid);
                next_cid += 1;
            }
        }
        w.write_bool(true); // end loop token
        write_entity_face(w, 1); // HCG_END_LOOP
    };
    emit_face(&mut w, [0.0, 0.0, -1.0], [0, 3, 2, 1]);
    emit_face(&mut w, [0.0, 0.0, 1.0], [4, 5, 6, 7]);
    emit_face(&mut w, [0.0, -1.0, 0.0], [0, 1, 5, 4]);
    emit_face(&mut w, [0.0, 1.0, 0.0], [3, 7, 6, 2]);
    emit_face(&mut w, [-1.0, 0.0, 0.0], [0, 4, 7, 3]);
    emit_face(&mut w, [1.0, 0.0, 0.0], [1, 2, 6, 5]);
    for _ in 0..6 {
        w.write_bool(false); // is_iso_flag
    }
    for _ in 0..6 {
        w.write_bool(false); // face BaseTopology
    }
    let bytes = w.finish();

    with_ctx(|ctx| {
        let mut host = StubHost;
        let mut r = BitReader::new(&bytes);
        let brep = read_brep_data_compress(&mut r, ctx, &mut host).unwrap();
        assert!(r.is_only_zero_padding());
        assert_eq!(brep.faces.len(), 6);
        assert_eq!(brep.curves.len(), 12);
        assert_eq!(brep.vertices.len(), 8);
        assert!(brep.connexes[0].shells[0].shell_order.is_some());

        let tctx = TopoContext {
            tolerance: tol,
            bodies: vec![TopoBody::BrepDataCompressed(CompressedBrepBody {
                tolerance: tol,
                raw_bit_end: Some(r.bit_pos()),
                brep: Some(Box::new(brep)),
                ..CompressedBrepBody::default()
            })],
            ..TopoContext::default()
        };
        let mut topo = Topology::default();
        let slot = BodySlot {
            stream: 0,
            file_structure: 0,
            context: 0,
            body: 0,
        };
        let bid = lower_context_body(ctx, slot, 10.0, &tctx, &mut topo, &mut Vec::new())
            .unwrap()
            .0
            .unwrap();
        let body = topo.bodies.iter().find(|b| b.id == bid).unwrap();
        assert_eq!(body.kind, BodyKind::Solid);
        assert_eq!(topo.faces.len(), 6);
        assert_eq!(topo.edges.len(), 12);
        assert_eq!(topo.vertices.len(), 8);
        assert!(topo.surfaces.iter().all(|s| {
            matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )
        }));
        assert!(topo.curves.iter().all(|c| {
            matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            )
        }));
        assert!(topo
            .loops
            .iter()
            .all(|l| matches!(l.boundary, LoopBoundary::Ring(_))));
    });
}

#[test]
fn composite_curves_nested_past_the_limit_are_refused() {
    let mut w = BitWriter::new();
    for level in 0..70 {
        write_entity_curve(&mut w, HCG_COMPOSITE);
        // Only the outer composite ends at vertices; a member ends at points.
        for end in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]] {
            if level == 0 {
                write_new_vertex(&mut w, end, 10, 0.01);
            } else {
                write_point_quant(&mut w, end, 10, 0.01);
            }
        }
        w.write_u32(3);
        w.write_bool(false);
        w.write_u32(1);
        w.write_bool(true);
    }
    let bytes = w.finish();
    with_ctx(|ctx| {
        let mut reader = BitReader::new(&bytes);
        let mut state = CompressedRefState::new(1.0, 4, 0, 0, false).unwrap();
        let mut read_base = |rd: &mut BitReader<'_>| StubHost.read_base_topo(rd);
        let refused =
            read_inline_curve(&mut reader, ctx, &mut state, &mut read_base).expect_err("too deep");
        assert!(refused.to_string().contains("nesting"), "{refused}");
    });
}

#[test]
fn a_surface_point_with_a_canceled_weight_sum_is_refused() {
    let surface = CompressedNurbsSurface {
        degree_u: 1,
        degree_v: 1,
        mult_u: vec![2, 2],
        mult_v: vec![2, 2],
        count_u: 2,
        count_v: 2,
        closed_u: false,
        closed_v: false,
        control_points: vec![
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        knots_u: vec![0.0, 0.0, 1.0, 1.0],
        knots_v: vec![0.0, 0.0, 1.0, 1.0],
        knot_form_u: KnotForm::Uniform,
        knot_form_v: KnotForm::Uniform,
        weights: Some(vec![1.0, 1.0, -1.0, -1.0 - f64::EPSILON]),
        zero_weight_bits: false,
        corners: [[None; 2]; 2],
    };
    assert_eq!(eval_surface(&surface, 0.5, 0.5), None);
}
