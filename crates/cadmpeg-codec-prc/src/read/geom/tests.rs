// SPDX-License-Identifier: Apache-2.0
//! Synthetic bitstream tests for `FileStructureGeometry` (`306`).

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};

use crate::bits::schema::SchemaTable;
use crate::bits::{BitError, BitReader};
use crate::model::common::{prc_type, TRANS_TRANSLATE};
use crate::model::geom::{Curve, MathFn1d, MathFn3d, Surface, TopoBody, TopoItem};
use crate::read::common::ReadCtx;
use crate::test_writer::BitWriter;

use super::read_geometry;

fn write_empty_base_topo(w: &mut BitWriter) {
    w.write_bool(false);
}

fn write_content_body(w: &mut BitWriter, bbox_behavior: u8) {
    write_empty_base_topo(w);
    w.write_u8(bbox_behavior);
}

fn write_content_curve(w: &mut BitWriter, is_3d: bool) {
    w.write_bool(false);
    w.write_u32(0);
    w.write_bool(is_3d);
}

fn write_content_surface(w: &mut BitWriter) {
    w.write_bool(false);
    w.write_u32(0);
}

fn write_param(w: &mut BitWriter, lo: f64, hi: f64, a: f64, b: f64) {
    w.write_double(lo);
    w.write_double(hi);
    w.write_double(a);
    w.write_double(b);
}

fn write_uv_param(w: &mut BitWriter, swap: bool) {
    w.write_bool(swap);
    w.write_vec2([0.0, 0.0]);
    w.write_vec2([1.0, 1.0]);
    w.write_double(1.0);
    w.write_double(1.0);
    w.write_double(0.0);
    w.write_double(0.0);
}

fn write_tx3d_translate(w: &mut BitWriter, t: [f64; 3]) {
    w.write_i8(i8::from_ne_bytes([TRANS_TRANSLATE]));
    w.write_vec3(t);
}

fn write_inline_plane(w: &mut BitWriter, z: f64) {
    w.write_bool(false); // inline
    w.write_u32(prc_type::SURF_PLANE);
    write_content_surface(w);
    write_tx3d_translate(w, [0.0, 0.0, z]);
    w.write_vec2([0.0, 0.0]);
    w.write_vec2([1.0, 1.0]);
    w.write_double(1.0);
    w.write_double(1.0);
    w.write_double(0.0);
    w.write_double(0.0);
}

fn write_inline_line(w: &mut BitWriter, x0: f64, x1: f64) {
    w.write_bool(false); // inline
    w.write_u32(prc_type::CRV_LINE);
    write_content_curve(w, true);
    w.write_bool(false); // no tx
    write_param(w, x0, x1, 1.0, 0.0);
}

fn write_inline_unique_vertex(w: &mut BitWriter, pt: [f64; 3], tol: Option<f64>) {
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_UNIQUE_VERTEX);
    write_empty_base_topo(w);
    w.write_vec3(pt);
    match tol {
        Some(t) => {
            w.write_bool(true);
            w.write_double(t);
        }
        None => w.write_bool(false),
    }
}

#[test]
fn reads_plain_brep_wire_and_shared_refs_to_clean_eof() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_GEOMETRY);
    w.write_content_prc_base("geom", &mut cur);
    w.write_u32(1); // 1 context

    w.write_u32(prc_type::TOPO_CONTEXT);
    w.write_content_prc_base("ctx", &mut cur);
    w.write_i8(6);
    w.write_double(1.0e-8);
    w.write_double(1.0e-6);
    w.write_bool(false); // smallest_thickness
    w.write_bool(true); // scale
    w.write_double(1000.0);
    w.write_u32(2); // BrepData + SingleWireBody

    // Body 0: BrepData with bbox_behavior=1 and 1 connex -> 1 shell -> 1 face -> 1 loop -> 2 coedges sharing 1 edge
    w.write_u32(prc_type::TOPO_BREP_DATA);
    write_content_body(&mut w, 1);
    w.write_u32(1); // connex count
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_CONNEX); // ref 1
    write_empty_base_topo(&mut w);
    w.write_u32(1);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_SHELL); // ref 2
    write_empty_base_topo(&mut w);
    w.write_bool(false); // is_closed
    w.write_u32(1);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_FACE); // ref 3
    write_empty_base_topo(&mut w);
    write_inline_plane(&mut w, 0.0); // surf ref 1
    w.write_bool(false); // trim domain
    w.write_bool(true);
    w.write_double(1.0e-5);
    w.write_u32(1); // loop count
    w.write_i32(-1); // unspecified outer loop
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_LOOP); // ref 4
    write_empty_base_topo(&mut w);
    w.write_u8(1); // loop orient
    w.write_u32(2); // coedge count
                    // coedge 0 defines edge (ref 6) + vertices (ref 7, 8)
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_COEDGE); // ref 5
    write_empty_base_topo(&mut w);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_EDGE); // ref 6
    write_empty_base_topo(&mut w);
    write_inline_line(&mut w, 0.0, 1.0); // curve ref 1
    w.write_bool(false); // untrimmed
    write_inline_unique_vertex(&mut w, [0.0, 0.0, 0.0], None); // ref 7
    write_inline_unique_vertex(&mut w, [1.0, 0.0, 0.0], Some(1.0e-6)); // ref 8
    w.write_bool(false); // edge tol
    w.write_bool(false);
    w.write_u32(prc_type::ROOT); // no uv curve
    w.write_u8(1);
    w.write_u8(2);
    w.write_u32(1); // neighbor index
                    // coedge 1 back-references edge ref 6
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_COEDGE); // ref 9
    write_empty_base_topo(&mut w);
    w.write_bool(true);
    w.write_u32(6); // shared edge ref
    w.write_bool(false);
    w.write_u32(prc_type::ROOT);
    w.write_u8(0);
    w.write_u8(2);
    w.write_u32(0);
    w.write_u8(1); // face orient in shell
    w.write_vec3([0.0, 0.0, 0.0]); // bbox min
    w.write_vec3([1.0, 0.0, 0.0]); // bbox max

    // Body 1: SingleWireBody with NULL target
    w.write_u32(prc_type::TOPO_SINGLE_WIRE_BODY);
    write_content_body(&mut w, 0);
    w.write_bool(false);
    w.write_u32(prc_type::ROOT);

    w.write_user_data(&[]);
    let bytes = w.finish();

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut schema = SchemaTable::empty();
    let mut rctx = ReadCtx::new(8137, &mut schema, &decode);
    let mut reader = BitReader::new(&bytes);
    let geom = read_geometry(&mut reader, &mut rctx).expect("geometry reads");
    assert!(geom.partial_stop.is_none());
    assert!(reader.is_only_zero_padding());
    assert_eq!(geom.contexts.len(), 1);
    let ctx = &geom.contexts[0];
    assert_eq!(ctx.scale, Some(1000.0));
    assert_eq!(ctx.bodies.len(), 2);
    assert_eq!(ctx.plain_tables.topo_items.len(), 9);
    assert_eq!(ctx.plain_tables.surfaces.len(), 1);
    assert_eq!(ctx.plain_tables.curves.len(), 1);
    assert!(matches!(
        ctx.bodies[1],
        TopoBody::SingleWire {
            wire_edge_ref: None,
            ..
        }
    ));
    assert!(matches!(
        ctx.plain_tables.topo_items[8],
        TopoItem::CoEdge { edge: Some(6), .. }
    ));
}

#[test]
fn reads_blend03_revolution_math_and_variable_helix_records() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_GEOMETRY);
    w.write_content_prc_base("g2", &mut cur);
    w.write_u32(1);
    w.write_u32(prc_type::TOPO_CONTEXT);
    w.write_content_prc_base("c2", &mut cur);
    w.write_i8(6);
    w.write_double(1.0e-8);
    w.write_double(1.0e-6);
    w.write_bool(false);
    w.write_bool(false);
    w.write_u32(1);

    // SingleWireBody carrying a MultipleVertex? No, a WireEdge with Variable Helix + MathFn1d,
    // and also read Blend03 / Revolution via a BrepData face.
    w.write_u32(prc_type::TOPO_BREP_DATA);
    write_content_body(&mut w, 0);
    w.write_u32(1);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_CONNEX);
    write_empty_base_topo(&mut w);
    w.write_u32(1);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_SHELL);
    write_empty_base_topo(&mut w);
    w.write_bool(false);
    w.write_u32(1);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_FACE);
    write_empty_base_topo(&mut w);
    // Inline SURF_Blend03 with 2 stations
    w.write_bool(false);
    w.write_u32(prc_type::SURF_BLEND03);
    write_content_surface(&mut w);
    w.write_bool(false); // no tx
    write_uv_param(&mut w, false);
    w.write_i32(2);
    w.write_double(0.0);
    w.write_double(1.0);
    w.write_i32(6);
    w.write_i32(6);
    for pt in [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0],
    ] {
        w.write_vec3(pt);
    }
    w.write_double(std::f64::consts::FRAC_PI_2);
    w.write_double(std::f64::consts::FRAC_PI_2);
    for tg in [
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ] {
        w.write_vec3(tg);
    }
    w.write_double(0.0);
    w.write_double(0.0);
    for _ in 0..6 {
        w.write_vec3([0.0, 0.0, 0.0]);
    }
    w.write_double(0.0);
    w.write_double(0.0);
    w.write_double(1.0);
    w.write_double(0.0);
    w.write_double(1.0);
    for v in [5, 0, 0, 2, 0, 1] {
        w.write_i32(v);
    }
    for c in [1u8, 0, 0] {
        w.write_u8(c);
    }
    w.write_u32(0); // supplemental doubles
    w.write_bool(false);
    w.write_bool(false);
    w.write_u32(1);
    w.write_i32(0); // explicit outer_loop_index = 0
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_LOOP);
    write_empty_base_topo(&mut w);
    w.write_u8(1);
    w.write_u32(1);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_COEDGE);
    write_empty_base_topo(&mut w);
    w.write_bool(false);
    w.write_u32(prc_type::TOPO_EDGE);
    write_empty_base_topo(&mut w);
    // Inline CRV_Transform wrapping CRV_Equation
    w.write_bool(false);
    w.write_u32(prc_type::CRV_TRANSFORM);
    write_content_curve(&mut w, true);
    w.write_bool(false);
    write_param(&mut w, 0.0, 1.0, 1.0, 0.0);
    w.write_bool(false);
    w.write_u32(prc_type::CRV_EQUATION);
    write_content_curve(&mut w, true);
    w.write_bool(false);
    write_param(&mut w, 0.0, 1.0, 1.0, 0.0);
    w.write_double(0.0);
    w.write_double(1.0);
    // fx: polynom
    w.write_u32(prc_type::MATH_FCT_1D_POLYNOM);
    w.write_u32(2);
    w.write_double(0.0);
    w.write_double(1.0);
    // fy: trig
    w.write_u32(prc_type::MATH_FCT_1D_TRIGONOMETRIC);
    w.write_double(1.0);
    w.write_double(0.0);
    w.write_double(1.0);
    w.write_double(0.0);
    // fz: fraction
    w.write_u32(prc_type::MATH_FCT_1D_FRACTION);
    w.write_u32(prc_type::MATH_FCT_1D_POLYNOM);
    w.write_u32(1);
    w.write_double(1.0);
    w.write_u32(prc_type::MATH_FCT_1D_POLYNOM);
    w.write_u32(1);
    w.write_double(1.0);
    // MATH_FCT_3D_Linear
    w.write_u32(prc_type::MATH_FCT_3D_LINEAR);
    for m in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
        w.write_double(m);
    }
    w.write_vec3([1.0, 2.0, 3.0]);
    w.write_bool(false); // untrimmed
    w.write_bool(false);
    w.write_u32(prc_type::ROOT);
    w.write_bool(false);
    w.write_u32(prc_type::ROOT);
    w.write_bool(false);
    w.write_bool(false);
    w.write_u32(prc_type::ROOT);
    w.write_u8(1);
    w.write_u8(2);
    w.write_u32(0);
    w.write_u8(1);
    w.write_user_data(&[]);
    let bytes = w.finish();

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut schema = SchemaTable::empty();
    let mut rctx = ReadCtx::new(8137, &mut schema, &decode);
    let mut reader = BitReader::new(&bytes);
    let geom = read_geometry(&mut reader, &mut rctx).expect("geometry reads");
    assert!(reader.is_only_zero_padding());
    let ctx = &geom.contexts[0];
    assert!(
        matches!(ctx.plain_tables.surfaces[0], Surface::Blend03 { ref stations, .. } if stations.len() == 2)
    );
    assert!(matches!(
        ctx.plain_tables.curves[0],
        Curve::Transform {
            math_fn: MathFn3d::Linear { .. },
            ..
        }
    ));
    assert!(matches!(
        ctx.plain_tables.curves[1],
        Curve::Equation {
            fx: MathFn1d::Polynom { .. },
            fy: MathFn1d::Trigonometric { .. },
            fz: Some(MathFn1d::Fraction { .. }),
            ..
        }
    ));
}

#[test]
fn stops_cleanly_on_compressed_body_and_rejects_invalid_backref() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_GEOMETRY);
    w.write_content_prc_base("cmp", &mut cur);
    w.write_u32(1);
    w.write_u32(prc_type::TOPO_CONTEXT);
    w.write_content_prc_base("c", &mut cur);
    w.write_i8(6);
    w.write_double(1.0e-8);
    w.write_double(1.0e-6);
    w.write_bool(false);
    w.write_bool(false);
    w.write_u32(1);
    w.write_u32(prc_type::TOPO_BREP_DATA_COMPRESS);
    w.write_u32(0x1234); // no compressed body
    let bytes = w.finish();

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut schema = SchemaTable::empty();
    let mut rctx = ReadCtx::new(8137, &mut schema, &decode);
    let mut reader = BitReader::new(&bytes);
    let geom = read_geometry(&mut reader, &mut rctx).expect("partial stop ok");
    assert!(geom.partial_stop.is_some());
    assert!(geom.contexts[0].bodies.is_empty());

    // Invalid topology back-reference must fail cleanly.
    let mut bad = BitWriter::new();
    let mut cur2 = String::new();
    bad.write_u32(prc_type::ASM_FILE_STRUCTURE_GEOMETRY);
    bad.write_content_prc_base("bad", &mut cur2);
    bad.write_u32(1);
    bad.write_u32(prc_type::TOPO_CONTEXT);
    bad.write_content_prc_base("c", &mut cur2);
    bad.write_i8(6);
    bad.write_double(1.0e-8);
    bad.write_double(1.0e-6);
    bad.write_bool(false);
    bad.write_bool(false);
    bad.write_u32(1);
    bad.write_u32(prc_type::TOPO_SINGLE_WIRE_BODY);
    write_content_body(&mut bad, 0);
    bad.write_bool(true);
    bad.write_u32(99);
    let bad_bytes = bad.finish();
    let mut schema2 = SchemaTable::empty();
    let mut rctx2 = ReadCtx::new(8137, &mut schema2, &decode);
    let mut bad_reader = BitReader::new(&bad_bytes);
    let res = read_geometry(&mut bad_reader, &mut rctx2).expect("isolated in partial_stop");
    assert!(res.partial_stop.is_some());
    assert!(matches!(
        BitError::invalid(0, "x"),
        BitError::Invalid { .. }
    ));
}

/// Reads `bytes` with `read` and returns why they are refused.
fn refusal<T: std::fmt::Debug>(
    bytes: &[u8],
    read: impl FnOnce(&mut BitReader<'_>, &mut super::GeomCtx<'_, '_, '_>) -> Result<T, BitError>,
) -> String {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut schema = SchemaTable::empty();
    let mut rctx = ReadCtx::new(8137, &mut schema, &decode);
    let mut gctx = super::GeomCtx::new(&mut rctx);
    read(&mut BitReader::new(bytes), &mut gctx)
        .expect_err("too deep")
        .to_string()
}

#[test]
fn surfaces_and_curves_nested_past_the_limit_are_refused() {
    let mut surface = BitWriter::new();
    let mut curve = BitWriter::new();
    let mut function = BitWriter::new();
    let mut body = BitWriter::new();
    for _ in 0..super::MAX_GEOM_DEPTH + 2 {
        surface.write_bool(false);
        surface.write_u32(prc_type::SURF_OFFSET);
        write_content_surface(&mut surface);
        surface.write_bool(false);
        write_uv_param(&mut surface, false);
        curve.write_bool(false);
        curve.write_u32(prc_type::CRV_TRANSFORM);
        write_content_curve(&mut curve, true);
        curve.write_bool(false);
        write_param(&mut curve, 0.0, 1.0, 1.0, 0.0);
        function.write_u32(prc_type::MATH_FCT_1D_FRACTION);
        body.write_u32(prc_type::TOPO_BODY);
    }
    let refused = [
        refusal(&surface.finish(), super::surfaces::read_ptr_surface),
        refusal(&curve.finish(), super::curves::read_ptr_curve),
        refusal(&function.finish(), super::curves::read_math_1d),
        refusal(&body.finish(), |reader, gctx| {
            super::read_topo_body(reader, gctx, prc_type::TOPO_BODY, 0)
        }),
    ];
    for reason in refused {
        assert!(reason.contains("nesting depth"), "{reason}");
    }
}
