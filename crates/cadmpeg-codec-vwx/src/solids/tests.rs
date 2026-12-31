// SPDX-License-Identifier: Apache-2.0
//! Public-decode integration tests for `Vectorworks` 3D solids, meshes, NURBS,
//! polygons, loci, placement rules, helper skipping, and loss reporting.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::topology::{BodyKind, FaceLoops};
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::test_support::transmit::{
    circle_wire_stream, finish_transmit_stream, WireCircle,
};

use crate::loss::VwxLossCode;
use crate::records::{kind, RecordHeaderLayout};
use crate::test_support::{
    build_doc_header, build_layer_record, build_record, build_vwx, VwxFixtureSpec,
};
use crate::VwxCodec;

const FORMAT_V210: u32 = 210;
const FORMAT_V195: u32 = 195;
const ROOT_ADDR: u64 = 0x1000;
const LAYER_ADDR: u64 = 0x2000;

fn uuid(byte: u8) -> [u8; 16] {
    [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x00,
        byte,
    ]
}

fn identity_mat() -> [f64; 12] {
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
}

fn translate_mat(tx: f64, ty: f64, tz: f64) -> [f64; 12] {
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, tx, ty, tz]
}

fn push_pt(buf: &mut Vec<u8>, p: [f64; 3]) {
    for v in p {
        buf.extend_from_slice(&v.to_le_bytes());
    }
}

fn push_hpt(buf: &mut Vec<u8>, p: [f64; 3], w: f64) {
    buf.extend_from_slice(&(p[0] * w).to_le_bytes());
    buf.extend_from_slice(&(p[1] * w).to_le_bytes());
    buf.extend_from_slice(&(p[2] * w).to_le_bytes());
    buf.extend_from_slice(&w.to_le_bytes());
}

fn end_rec(layout: RecordHeaderLayout, parent: u64) -> Vec<u8> {
    build_record(layout, kind::END, 0, 0, parent, [0; 16], &[0; 8])
}

/// Builds a type-114 solid cache record containing section 19 with `ps_bytes`.
fn build_body_114(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    ps_bytes: &[u8],
) -> Vec<u8> {
    let tbl_abs = match format_version {
        195 | 199 => 0x4e,
        203 => 0x56,
        _ => 0x60,
    };
    let header_len = layout.header_len();
    let tbl_rel = tbl_abs - header_len;
    let table_bytes = 14 * 6;
    let total_size = table_bytes + ps_bytes.len();
    let mut payload = vec![0_u8; tbl_rel + total_size + 6];
    payload[tbl_rel - 6..tbl_rel - 4].copy_from_slice(&14_u16.to_le_bytes());
    payload[tbl_rel - 4..tbl_rel]
        .copy_from_slice(&u32::try_from(total_size).unwrap().to_le_bytes());
    for slot in 0..14 {
        let off = tbl_rel + slot * 6;
        if slot == 0 {
            payload[off..off + 2].copy_from_slice(&19_u16.to_le_bytes());
            payload[off + 2..off + 6]
                .copy_from_slice(&u32::try_from(table_bytes).unwrap().to_le_bytes());
        } else {
            payload[off..off + 2].copy_from_slice(&0xffff_u16.to_le_bytes());
        }
    }
    let ps_start = tbl_rel + table_bytes;
    payload[ps_start..ps_start + ps_bytes.len()].copy_from_slice(ps_bytes);
    build_record(layout, kind::BODY, 0, 0, parent, [0; 16], &payload)
}

fn ab_rel(layout: RecordHeaderLayout, format_version: u32) -> usize {
    let ab = match format_version {
        195 | 199 => 0x80,
        203 => 0x88,
        _ => 0x8c,
    };
    ab - layout.header_len()
}

fn build_drawn_with_mat(
    layout: RecordHeaderLayout,
    format_version: u32,
    rec_type: u8,
    parent: u64,
    rec_uuid: [u8; 16],
    mat: [f64; 12],
) -> Vec<u8> {
    let abr = ab_rel(layout, format_version);
    let mut payload = vec![0_u8; abr + 0x40 + 96 + 16];
    for (i, v) in mat.into_iter().enumerate() {
        payload[abr + 0x40 + i * 8..abr + 0x40 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    build_record(layout, rec_type, 0, 0, parent, rec_uuid, &payload)
}

fn build_pio_86(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    rec_uuid: [u8; 16],
    mat: [f64; 12],
) -> Vec<u8> {
    let mat_abs = match format_version {
        195 | 199 => 0xe4,
        203 => 0xec,
        _ => 0xf0,
    };
    let mat_rel = mat_abs - layout.header_len();
    let mut payload = vec![0_u8; mat_rel + 96 + 16];
    for (i, v) in mat.into_iter().enumerate() {
        payload[mat_rel + i * 8..mat_rel + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    build_record(
        layout,
        kind::PLUG_IN_OBJECT,
        0,
        0,
        parent,
        rec_uuid,
        &payload,
    )
}

fn build_prim_95(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    rec_uuid: [u8; 16],
    prim_kind: u16,
    mat: [f64; 12],
    params: [f64; 5],
) -> Vec<u8> {
    let abr = ab_rel(layout, format_version);
    let mut payload = vec![0_u8; abr + 0x98 + 40 + 4];
    payload[abr + 2..abr + 4].copy_from_slice(&prim_kind.to_le_bytes());
    for (i, v) in mat.into_iter().enumerate() {
        payload[abr + 8 + i * 8..abr + 8 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in params.into_iter().enumerate() {
        payload[abr + 0x98 + i * 8..abr + 0x98 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    build_record(layout, kind::SOLID, 0, 0, parent, rec_uuid, &payload)
}

fn build_mesh_85(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    rec_uuid: [u8; 16],
    pts: &[[f64; 3]],
    faces: &[&[u32]],
) -> Vec<u8> {
    let abr = ab_rel(layout, format_version);
    let mut payload = vec![0_u8; abr];
    let mut corners = Vec::new();
    let mut face_descs = Vec::new();
    for face in faces {
        face_descs.push((
            u32::try_from(face.len()).unwrap(),
            u32::try_from(corners.len()).unwrap(),
        ));
        corners.extend_from_slice(face);
    }
    payload.extend_from_slice(&u32::try_from(pts.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&u32::try_from(corners.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&u32::try_from(face_descs.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&0_u32.to_le_bytes());
    for &p in pts {
        push_pt(&mut payload, p);
    }
    for c in corners {
        payload.extend_from_slice(&c.to_le_bytes());
    }
    for (cnt, first) in face_descs {
        payload.extend_from_slice(&cnt.to_le_bytes());
        payload.extend_from_slice(&first.to_le_bytes());
    }
    build_record(layout, kind::POLY_MESH, 0, 0, parent, rec_uuid, &payload)
}

fn build_mesh_40(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    rec_uuid: [u8; 16],
    pts: &[[f64; 3]],
) -> Vec<u8> {
    let abr = ab_rel(layout, format_version);
    let mut payload = vec![0_u8; abr + 0x48];
    payload[abr + 0x44..abr + 0x48]
        .copy_from_slice(&u32::try_from(pts.len()).unwrap().to_le_bytes());
    for &p in pts {
        push_pt(&mut payload, p);
        payload.extend_from_slice(&[0_u8; 4]);
    }
    build_record(layout, kind::MESH, 0, 0, parent, rec_uuid, &payload)
}

fn build_face_41(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    indices: &[u32],
) -> Vec<u8> {
    let abr = ab_rel(layout, format_version);
    let (cnt_off, idx_off) = if format_version < 203 {
        (abr + 0x02, abr + 0x40)
    } else {
        (abr + 0x40, abr + 0x42)
    };
    let mut payload = vec![0_u8; idx_off];
    payload[cnt_off..cnt_off + 2]
        .copy_from_slice(&u16::try_from(indices.len()).unwrap().to_le_bytes());
    for &idx in indices {
        payload.extend_from_slice(&idx.to_le_bytes());
    }
    build_record(layout, kind::MESH_FACE, 0, 0, parent, [0; 16], &payload)
}

fn build_locus_9(
    layout: RecordHeaderLayout,
    parent: u64,
    rec_uuid: [u8; 16],
    p: [f64; 3],
) -> Vec<u8> {
    let mut payload = vec![0_u8; 0x16];
    push_pt(&mut payload, p);
    build_record(layout, kind::LOCUS_3D, 0, 0, parent, rec_uuid, &payload)
}

fn build_poly3d_25(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    rec_uuid: [u8; 16],
    pts: &[[f64; 3]],
) -> Vec<u8> {
    let abr = ab_rel(layout, format_version);
    let (cnt_off, pts_off) = if format_version < 203 {
        (abr + 0x02, abr + 0x44)
    } else {
        (abr + 0x44, abr + 0x46)
    };
    let mut payload = vec![0_u8; pts_off];
    payload[cnt_off..cnt_off + 2].copy_from_slice(&u16::try_from(pts.len()).unwrap().to_le_bytes());
    for &p in pts {
        push_pt(&mut payload, p);
    }
    build_record(layout, kind::POLYGON_3D, 0, 0, parent, rec_uuid, &payload)
}

#[derive(Clone, Copy)]
struct RecHeader {
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    rec_uuid: [u8; 16],
}

fn build_nurbs_111(
    hdr: RecHeader,
    deg: u32,
    poles: &[([f64; 3], f64)],
    knots: &[f64],
    with_bbox_tail: bool,
) -> Vec<u8> {
    let abr = ab_rel(hdr.layout, hdr.format_version);
    let mut payload = vec![0_u8; abr];
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(poles.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&u32::try_from(knots.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&deg.to_le_bytes());
    payload.extend_from_slice(&0_u32.to_le_bytes());
    for &(p, w) in poles {
        push_hpt(&mut payload, p, w);
    }
    for &k in knots {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    if with_bbox_tail {
        payload.extend_from_slice(&[0_u8; 48]);
    }
    build_record(
        hdr.layout,
        kind::NURBS_CURVE,
        0,
        0,
        hdr.parent,
        hdr.rec_uuid,
        &payload,
    )
}

fn build_nurbs_113(
    hdr: RecHeader,
    dims: [u32; 4],
    u_knots: &[f64],
    v_knots: &[f64],
    poles: &[([f64; 3], f64)],
) -> Vec<u8> {
    let [nu, nv, du, dv] = dims;
    let abr = ab_rel(hdr.layout, hdr.format_version);
    let mut payload = vec![0_u8; abr + 0x0c];
    payload.extend_from_slice(&nu.to_le_bytes());
    payload.extend_from_slice(&nv.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(u_knots.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&u32::try_from(v_knots.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&du.to_le_bytes());
    payload.extend_from_slice(&dv.to_le_bytes());
    for &(p, w) in poles {
        push_hpt(&mut payload, p, w);
    }
    for &k in u_knots {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    for &k in v_knots {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    build_record(
        hdr.layout,
        kind::NURBS_SURFACE,
        0,
        0,
        hdr.parent,
        hdr.rec_uuid,
        &payload,
    )
}

fn decode_fixture(format_version: u32, records: &[Vec<u8>]) -> cadmpeg_ir::codec::DecodeResult {
    let mut body = Vec::new();
    for rec in records {
        body.extend_from_slice(rec);
    }
    let (doc_len, shift) = if format_version < 200 {
        (0x9c0, -12)
    } else if format_version == 203 {
        (0x9dc, -4)
    } else {
        (0x9e0, 0)
    };
    let doc_hdr = build_doc_header(doc_len, shift, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let banner = match format_version {
        195 => "VectorWorks 195",
        _ => "VectorWorks 210",
    };
    let bytes = build_vwx(&VwxFixtureSpec {
        version_banner: banner,
        format_version,
        doc_header_len: u32::try_from(doc_len).unwrap(),
        doc_header_override: Some(&doc_hdr),
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    VwxCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode should succeed")
}

fn assert_valid(ir: &CadIr) {
    let report = validate_neutral(ir).expect("validation should run");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "validation errors: {errors:#?}");
}

#[test]
fn decodes_parasolid_bodies_with_10x_scale_placement_and_damage_isolation() {
    let layout = RecordHeaderLayout::V200;
    let ps_cyl = finish_transmit_stream(circle_wire_stream(WireCircle {
        curve: b'+',
        fin: b'+',
        ring: false,
    }));
    let ps_bad = b"PS\x00\x00CORRUPT-NOT-A-TRANSMIT".to_vec();
    let layer = build_layer_record(
        layout,
        FORMAT_V210,
        1,
        ROOT_ADDR,
        1,
        0,
        1250.5, // must NOT be added to 3D objects
        1.0,
        "Design",
        "",
        "",
    );
    // Extrude 24 with local translation (100, 200, 300) and TWO 114(sec19) children.
    let ext = build_drawn_with_mat(
        layout,
        FORMAT_V210,
        kind::EXTRUDE,
        LAYER_ADDR,
        uuid(1),
        translate_mat(100.0, 200.0, 300.0),
    );
    let ext_b1 = build_body_114(layout, FORMAT_V210, 0x3001, &ps_cyl);
    let ext_b2 = build_body_114(layout, FORMAT_V210, 0x3001, &ps_cyl);
    // CSG 84 with non-identity matrix (must NOT be applied) and an operand child (must be skipped).
    let csg = build_drawn_with_mat(
        layout,
        FORMAT_V210,
        kind::CSG_SOLID,
        LAYER_ADDR,
        uuid(2),
        translate_mat(999.0, 0.0, 0.0),
    );
    let csg_b = build_body_114(layout, FORMAT_V210, 0x3002, &ps_cyl);
    let csg_op = build_drawn_with_mat(
        layout,
        FORMAT_V210,
        kind::EXTRUDE,
        0x3002,
        uuid(3),
        identity_mat(),
    );
    let csg_op_b = build_body_114(layout, FORMAT_V210, 0x3003, &ps_cyl);
    // Damaged 114(sec19) under its own extrude — costs only itself.
    let bad_ext = build_drawn_with_mat(
        layout,
        FORMAT_V210,
        kind::EXTRUDE,
        LAYER_ADDR,
        uuid(4),
        identity_mat(),
    );
    let bad_b = build_body_114(layout, FORMAT_V210, 0x3004, &ps_bad);

    let recs = vec![
        layer,
        ext,
        ext_b1,
        ext_b2,
        end_rec(layout, 0x3001),
        csg,
        csg_b,
        csg_op,
        csg_op_b,
        end_rec(layout, 0x3003),
        end_rec(layout, 0x3002),
        bad_ext,
        bad_b,
        end_rec(layout, 0x3004),
        end_rec(layout, LAYER_ADDR),
        end_rec(layout, ROOT_ADDR),
    ];
    let decoded = decode_fixture(FORMAT_V210, &recs);
    assert!(
        decoded.report().geometry_transferred(),
        "expected transferred geometry; losses={:#?}",
        decoded.report().losses
    );
    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        3,
        "2 extrude bodies + 1 CSG body"
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| VwxLossCode::SolidBodyUnreadable.matches(l)));

    // Verify 10x scale (radius 10.0 mm -> 100.0 mm) and placement (ext translated +100,+200,+300; CSG NOT translated by 999).
    let circle_centers: Vec<[f64; 3]> = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .filter_map(|c| match &c.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                assert!(
                    (circle.radius().get() - 100.0).abs() < 1.0e-6,
                    "expected 10x scaled radius 100.0, got {}",
                    circle.radius().get()
                );
                let p = circle.center().get();
                Some([p.x, p.y, p.z])
            }
            _ => None,
        })
        .collect();
    assert_eq!(circle_centers.len(), 3);
    assert_eq!(circle_centers[0], [100.0, 200.0, 300.0]);
    assert_eq!(circle_centers[1], [100.0, 200.0, 300.0]);
    assert_eq!(circle_centers[2], [0.0, 0.0, 0.0]);

    // A placed circle is computed. The unit change of the other is not.
    let notes = decoded.source_fidelity().annotations.exactness();
    let marks: Vec<_> = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .map(|curve| {
            notes
                .get(curve.id.as_str())
                .map(cadmpeg_ir::annotations::ExactnessNote::entity)
        })
        .collect();
    assert_eq!(
        marks,
        [
            Some(cadmpeg_ir::Exactness::Derived),
            Some(cadmpeg_ir::Exactness::Derived),
            None
        ]
    );
}

#[test]
fn skips_helpers_viewports_and_symbol_instances_and_places_pio_children() {
    let layout = RecordHeaderLayout::V200;
    let layer = build_layer_record(
        layout,
        FORMAT_V210,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "L",
        "",
        "",
    );
    let pio = build_pio_86(
        layout,
        FORMAT_V210,
        LAYER_ADDR,
        uuid(10),
        translate_mat(50.0, -20.0, 10.0),
    );
    let pio_locus = build_locus_9(layout, 0x4001, uuid(11), [1.0, 2.0, 3.0]);
    let cutter = build_record(layout, kind::GROUP, 0, 0, 0x4001, uuid(12), &[]);
    let cutter_tag = build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        0x4002,
        [0; 16],
        b"gchw\x00\x00",
    );
    let cutter_locus = build_locus_9(layout, 0x4002, uuid(13), [99.0, 99.0, 99.0]);
    let cotq = build_record(layout, kind::GROUP, 0, 0, LAYER_ADDR, uuid(14), &[]);
    let cotq_tag = build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        0x4003,
        [0; 16],
        b"cotq\x00\x00",
    );
    let cotq_locus = build_locus_9(layout, 0x4003, uuid(15), [88.0, 88.0, 88.0]);
    let vp = build_record(layout, kind::VIEWPORT, 0, 0, LAYER_ADDR, uuid(16), &[]);
    let vp_locus = build_locus_9(layout, 0x4004, uuid(17), [77.0, 77.0, 77.0]);
    let symdef = build_record(
        layout,
        kind::SYMBOL_DEFINITION,
        10,
        0,
        LAYER_ADDR,
        uuid(18),
        &[],
    );
    let sym_locus = build_locus_9(layout, 0x4005, uuid(19), [4.0, 5.0, 6.0]);
    let sym_inst = build_record(layout, kind::SYMBOL, 0, 0, LAYER_ADDR, uuid(20), &[]);
    let inst_locus = build_locus_9(layout, 0x4006, uuid(21), [66.0, 66.0, 66.0]);

    let recs = vec![
        layer,
        pio,
        pio_locus,
        cutter,
        cutter_tag,
        cutter_locus,
        end_rec(layout, 0x4002),
        end_rec(layout, 0x4001),
        cotq,
        cotq_tag,
        cotq_locus,
        end_rec(layout, 0x4003),
        vp,
        vp_locus,
        end_rec(layout, 0x4004),
        symdef,
        sym_locus,
        end_rec(layout, 0x4005),
        sym_inst,
        inst_locus,
        end_rec(layout, 0x4006),
        end_rec(layout, LAYER_ADDR),
        end_rec(layout, ROOT_ADDR),
    ];
    let decoded = decode_fixture(FORMAT_V210, &recs);
    assert_eq!(
        decoded.ir().geometry.points.len(),
        2,
        "only PIO locus + symdef locus"
    );
    let p0 = decoded.ir().geometry.points[0].position().get();
    let p1 = decoded.ir().geometry.points[1].position().get();
    // PIO geometry stays in PIO-local coordinates; the PIO occurrence carries [50, -20, 10].
    assert_eq!([p0.x, p0.y, p0.z], [1.0, 2.0, 3.0]);
    assert_eq!([p1.x, p1.y, p1.z], [4.0, 5.0, 6.0]);
    let pio_occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.transform.is_some())
        .expect("PIO occurrence carries transform");
    let rows = pio_occ.transform.unwrap().affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [50.0, -20.0, 10.0]);
    let pio_def = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|d| d.id == pio_occ.prototype)
        .expect("PIO definition exists");
    assert_eq!(pio_def.bodies.len(), 1);
    let root_def = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root definition exists");
    assert!(root_def.bodies.is_empty());
}

#[test]
fn decodes_exact_primitives_and_mesh_fallback_and_validates() {
    let layout = RecordHeaderLayout::V200;
    let layer = build_layer_record(
        layout,
        FORMAT_V210,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "L",
        "",
        "",
    );
    let sph = build_prim_95(
        layout,
        FORMAT_V210,
        LAYER_ADDR,
        uuid(30),
        0,
        translate_mat(10.0, 20.0, 30.0),
        [6.25, 6.25, 6.25, 0.0, 0.0],
    );
    let hemi = build_prim_95(
        layout,
        FORMAT_V210,
        LAYER_ADDR,
        uuid(31),
        4,
        translate_mat(0.0, 0.0, 0.0),
        [8.0, 8.0, 8.0, 0.0, 0.0],
    );
    let cone = build_prim_95(
        layout,
        FORMAT_V210,
        LAYER_ADDR,
        uuid(32),
        3,
        translate_mat(5.0, 0.0, 0.0),
        [0.0, 0.0, 20.0, 4.0, 4.0],
    );
    let ellip = build_prim_95(
        layout,
        FORMAT_V210,
        LAYER_ADDR,
        uuid(33),
        0,
        identity_mat(),
        [5.0, 8.0, 5.0, 0.0, 0.0],
    );
    let ellip_mesh = build_mesh_85(
        layout,
        FORMAT_V210,
        0x5004,
        uuid(34),
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        &[&[1, 2, 3], &[1, 2, 4]],
    );
    let recs = vec![
        layer,
        sph,
        hemi,
        cone,
        ellip,
        ellip_mesh,
        end_rec(layout, 0x5004),
        end_rec(layout, LAYER_ADDR),
        end_rec(layout, ROOT_ADDR),
    ];
    let decoded = decode_fixture(FORMAT_V210, &recs);
    assert_eq!(decoded.ir().geometry.bodies.len(), 3);
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|b| b.kind == BodyKind::Solid));
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert_eq!(decoded.ir().model.tessellations[0].triangle_count(), 2);
    let mesh = &decoded.ir().model.tessellations[0];
    let pos: Vec<[f64; 3]> = mesh
        .vertices()
        .into_iter()
        .map(|p| {
            let v = p.get();
            [v.x, v.y, v.z]
        })
        .collect();
    assert_eq!(
        pos,
        vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ]
    );
    let mut found_sphere = false;
    let mut found_hemi_cap = false;
    let mut found_cone = false;
    for surf in &decoded.ir().geometry.surfaces {
        if let cadmpeg_ir::geometry::SurfaceGeometry::Solved(solved) = &surf.geometry {
            match solved {
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(sp)
                    if (sp.radius().get() - 6.25).abs() < 1e-9 =>
                {
                    let c = sp.center().get();
                    assert_eq!([c.x, c.y, c.z], [10.0, 20.0, 30.0]);
                    found_sphere = true;
                }
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(pl) => {
                    let c = pl.origin().get();
                    let n = pl.frame().axis().as_raw();
                    if [c.x, c.y, c.z] == [0.0, 0.0, 0.0] {
                        assert!((n.z - (-1.0)).abs() < 1e-9);
                        found_hemi_cap = true;
                    }
                }
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cone(co) => {
                    let b = co.origin().get();
                    assert_eq!([b.x, b.y, b.z], [5.0, 0.0, 0.0]);
                    assert!((co.radius().get() - 4.0).abs() < 1e-9);
                    let expected_half = -4.0_f64.atan2(20.0);
                    assert!((co.half_angle().get() - expected_half).abs() < 1e-9);
                    found_cone = true;
                }
                _ => {}
            }
        }
    }
    assert!(found_sphere && found_hemi_cap && found_cone);
    assert!(decoded.ir().geometry.points.iter().any(|pt| {
        let p = pt.position().get();
        (p.x - 5.0).abs() < 1e-9 && p.y.abs() < 1e-9 && (p.z - 20.0).abs() < 1e-9
    }));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| VwxLossCode::SolidBodyPartial.matches(l)));
    assert!(decoded
        .ir()
        .geometry
        .faces
        .iter()
        .any(|f| matches!(&f.loops, FaceLoops::Unspecified { loops } if loops.is_empty())));
    assert_valid(decoded.ir());
}

#[test]
fn decodes_meshes_nurbs_poly3d_and_missing_cache_losses_across_versions() {
    for (ver, layout) in [
        (FORMAT_V195, RecordHeaderLayout::V195),
        (FORMAT_V210, RecordHeaderLayout::V200),
    ] {
        let layer = build_layer_record(layout, ver, 1, ROOT_ADDR, 1, 0, 0.0, 1.0, "L", "", "");
        let m40 = build_mesh_40(
            layout,
            ver,
            LAYER_ADDR,
            uuid(40),
            &[
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
            ],
        );
        // Quad with duplicate vertex index collapsed cleanly into 2 triangles.
        let f41 = build_face_41(layout, ver, 0x6001, &[1, 2, 2, 3, 4]);
        let poly = build_poly3d_25(
            layout,
            ver,
            LAYER_ADDR,
            uuid(41),
            &[[0.0, 0.0, 0.0], [5.0, 0.0, 1.0], [5.0, 5.0, 2.0]],
        );
        let nc = build_nurbs_111(
            RecHeader {
                layout,
                format_version: ver,
                parent: LAYER_ADDR,
                rec_uuid: uuid(42),
            },
            1,
            &[([0.0, 0.0, 0.0], 1.0), ([10.0, 0.0, 5.0], 2.0)],
            &[0.0, 0.0, 1.0, 1.0],
            ver == FORMAT_V210,
        );
        let ns = build_nurbs_113(
            RecHeader {
                layout,
                format_version: ver,
                parent: LAYER_ADDR,
                rec_uuid: uuid(43),
            },
            [2, 2, 1, 1],
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
            &[
                ([0.0, 0.0, 0.0], 1.0),
                ([0.0, 10.0, 0.0], 1.0),
                ([10.0, 0.0, 0.0], 1.0),
                ([10.0, 10.0, 2.0], 1.0),
            ],
        );
        let trim = build_nurbs_111(
            RecHeader {
                layout,
                format_version: ver,
                parent: 0x6002,
                rec_uuid: uuid(44),
            },
            1,
            &[([0.0, 0.0, 0.0], 1.0), ([1.0, 0.0, 0.0], 1.0)],
            &[0.0, 0.0, 1.0, 1.0],
            false,
        );
        let ext_missing = build_drawn_with_mat(
            layout,
            ver,
            kind::EXTRUDE,
            LAYER_ADDR,
            uuid(45),
            identity_mat(),
        );
        let swp_missing = build_drawn_with_mat(
            layout,
            ver,
            kind::SWEEP,
            LAYER_ADDR,
            uuid(46),
            identity_mat(),
        );
        let me_missing = build_drawn_with_mat(
            layout,
            ver,
            kind::MULTIPLE_EXTRUDE,
            LAYER_ADDR,
            uuid(47),
            identity_mat(),
        );

        let recs = vec![
            layer,
            m40,
            f41,
            end_rec(layout, 0x6001),
            poly,
            nc,
            ns,
            trim,
            end_rec(layout, 0x6002),
            ext_missing,
            swp_missing,
            me_missing,
            end_rec(layout, LAYER_ADDR),
            end_rec(layout, ROOT_ADDR),
        ];
        let decoded = decode_fixture(ver, &recs);
        assert_eq!(decoded.ir().model.tessellations.len(), 1);
        assert_eq!(decoded.ir().model.tessellations[0].triangle_count(), 2);
        let mpos: Vec<[f64; 3]> = decoded.ir().model.tessellations[0]
            .vertices()
            .into_iter()
            .map(|p| {
                let v = p.get();
                [v.x, v.y, v.z]
            })
            .collect();
        assert_eq!(
            mpos,
            vec![
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
            ]
        );
        assert_eq!(
            decoded.ir().geometry.bodies.len(),
            3,
            "poly3d + nurbs curve + nurbs surface"
        );
        let nurbs_curve = decoded
            .ir()
            .geometry
            .curves
            .iter()
            .find_map(|c| match &c.geometry {
                cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(n)) => {
                    Some(n)
                }
                _ => None,
            })
            .expect("nurbs curve");
        let npts: Vec<[f64; 3]> = nurbs_curve
            .pole_rows()
            .points()
            .into_iter()
            .map(|p| {
                let v = p.get();
                [v.x, v.y, v.z]
            })
            .collect();
        assert_eq!(npts, vec![[0.0, 0.0, 0.0], [10.0, 0.0, 5.0]]);
        let nweights: Option<Vec<f64>> = nurbs_curve.weights().map(|ws| {
            ws.into_iter()
                .map(cadmpeg_ir::scalar::NonZeroReal::get)
                .collect()
        });
        assert_eq!(nweights, Some(vec![1.0, 2.0]));
        assert_eq!(nurbs_curve.knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);
        let poly_curve = decoded
            .ir()
            .geometry
            .curves
            .iter()
            .find_map(|c| match &c.geometry {
                cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Polyline(p)) => {
                    Some(p)
                }
                _ => None,
            })
            .expect("polyline curve");
        assert_eq!(poly_curve.point_count(), 3);
        let nurbs_surf = decoded
            .ir()
            .geometry
            .surfaces
            .iter()
            .find_map(|s| match &s.geometry {
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(n),
                ) => Some(n),
                _ => None,
            })
            .expect("nurbs surface");
        assert_eq!(nurbs_surf.u_knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);
        assert_eq!(nurbs_surf.v_knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);
        assert_eq!(decoded.ir().geometry.pcurves.len(), 1);
        let pcurve_edge = decoded
            .ir()
            .geometry
            .edges
            .iter()
            .find(|e| matches!(e.carrier, cadmpeg_ir::topology::EdgeCarrier::Free))
            .expect("trim edge");
        let ends = pcurve_edge.ends.as_ref().expect("trim edge ends");
        let v_start = decoded
            .ir()
            .geometry
            .vertices
            .iter()
            .find(|v| v.id == ends.start)
            .unwrap();
        let v_end = decoded
            .ir()
            .geometry
            .vertices
            .iter()
            .find(|v| v.id == ends.end)
            .unwrap();
        let p_start = decoded
            .ir()
            .geometry
            .points
            .iter()
            .find(|p| p.id == v_start.point)
            .unwrap()
            .position()
            .get();
        let p_end = decoded
            .ir()
            .geometry
            .points
            .iter()
            .find(|p| p.id == v_end.point)
            .unwrap()
            .position()
            .get();
        assert_eq!([p_start.x, p_start.y, p_start.z], [0.0, 0.0, 0.0]);
        assert_eq!([p_end.x, p_end.y, p_end.z], [10.0, 0.0, 0.0]);
        let missing_count = decoded
            .report()
            .losses
            .iter()
            .filter(|l| VwxLossCode::SolidCacheMissing.matches(l))
            .count();
        assert_eq!(
            missing_count, 3,
            "extrude, sweep, and multiple extrude losses"
        );
        assert_valid(decoded.ir());
    }
}

#[test]
fn scales_polar_nurbs_axial_poles_only() {
    use cadmpeg_ir::geometry::pcurve::{PolarNurbsPole, PolarPcurveNurbs};
    use cadmpeg_ir::math::Point2;

    let polar = PolarPcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            PolarNurbsPole {
                radial: Point2::new(2.0, 0.0),
                axial: 3.0,
            },
            PolarNurbsPole {
                radial: Point2::new(2.0, 2.0),
                axial: 4.0,
            },
            PolarNurbsPole {
                radial: Point2::new(0.0, 2.0),
                axial: 5.0,
            },
        ],
        Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
        false,
    )
    .expect("polar nurbs fixture");
    let mut geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::PolarNurbs {
        nurbs: polar.clone(),
    };
    geometry
        .try_scale_coordinates([1.0, 10.0])
        .expect("axial scaling succeeds");
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::PolarNurbs { nurbs: scaled } = geometry
    else {
        panic!("expected polar nurbs");
    };
    assert_eq!(
        scaled.radial_control_points(),
        polar.radial_control_points()
    );
    let axial: Vec<f64> = scaled
        .axial_control_values()
        .into_iter()
        .map(cadmpeg_ir::scalar::FiniteReal::get)
        .collect();
    assert_eq!(axial, vec![30.0, 40.0, 50.0]);
    assert_eq!(scaled.weights(), polar.weights());
    assert_eq!(scaled.degree(), polar.degree());
    assert_eq!(scaled.knots(), polar.knots());
    assert_eq!(scaled.periodic(), polar.periodic());
}

fn build_closed_poly5(
    layout: RecordHeaderLayout,
    format_version: u32,
    parent: u64,
    pts_xy: &[[f64; 2]],
) -> Vec<u8> {
    let abr = ab_rel(layout, format_version);
    let mut payload = vec![0_u8; abr];
    payload.push(0); // flags
    payload.push(1); // closed
    payload.extend_from_slice(&u16::try_from(pts_xy.len()).unwrap().to_le_bytes());
    for pt in pts_xy {
        payload.extend_from_slice(&pt[1].to_le_bytes()); // y first
        payload.extend_from_slice(&pt[0].to_le_bytes()); // x second
    }
    build_record(layout, kind::POLYGON, 0, 0, parent, [0; 16], &payload)
}

#[test]
fn reconstructs_missing_extrude_sweep_and_suppresses_csg_operand_loss() {
    use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
    use cadmpeg_ir::design::refs::EntityRef;

    let ver = FORMAT_V210;
    let layout = RecordHeaderLayout::V200;
    let abr = ab_rel(layout, ver);
    let layer = build_layer_record(layout, ver, 1, ROOT_ADDR, 1, 0, 0.0, 1.0, "L", "", "");

    // 1. Extrude (type 24) without section 19, with closed polygon child.
    let mut ext_pl = vec![0_u8; abr + 0xb8];
    for (i, v) in identity_mat().into_iter().enumerate() {
        ext_pl[abr + 0x40 + i * 8..abr + 0x40 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    ext_pl[abr + 0xa4..abr + 0xac].copy_from_slice(&0.0_f64.to_le_bytes());
    ext_pl[abr + 0xac..abr + 0xb4].copy_from_slice(&10.0_f64.to_le_bytes());
    let ext = build_record(layout, kind::EXTRUDE, 0, 0, LAYER_ADDR, uuid(80), &ext_pl);
    let ext_poly = build_closed_poly5(
        layout,
        ver,
        0x7001,
        &[[0.0, 0.0], [5.0, 0.0], [5.0, 4.0], [0.0, 4.0]],
    );

    // 2. Zero-pitch sweep (type 34) without section 19, with off-axis closed polygon child.
    let mut swp_pl = vec![0_u8; abr + 0xd8];
    for (i, v) in identity_mat().into_iter().enumerate() {
        swp_pl[abr + 0x40 + i * 8..abr + 0x40 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    swp_pl[abr + 0xa4..abr + 0xac].copy_from_slice(&0.0_f64.to_le_bytes()); // bot
    swp_pl[abr + 0xb4..abr + 0xbc].copy_from_slice(&0.0_f64.to_le_bytes()); // pitch
    swp_pl[abr + 0xc4..abr + 0xcc].copy_from_slice(&0.0_f64.to_le_bytes()); // start_deg
    swp_pl[abr + 0xcc..abr + 0xd4].copy_from_slice(&360.0_f64.to_le_bytes()); // arc_deg
    let swp = build_record(layout, kind::SWEEP, 0, 0, LAYER_ADDR, uuid(81), &swp_pl);
    let swp_poly = build_closed_poly5(
        layout,
        ver,
        0x7002,
        &[[2.0, 0.0], [5.0, 0.0], [5.0, 4.0], [2.0, 4.0]],
    );

    // 3. CSG solid (type 84) with a section-19 cache wrapping a missing-cache operand extrude.
    let ps = finish_transmit_stream(circle_wire_stream(WireCircle {
        curve: b'+',
        fin: b'+',
        ring: false,
    }));
    let csg = build_drawn_with_mat(
        layout,
        ver,
        kind::CSG_SOLID,
        LAYER_ADDR,
        uuid(82),
        identity_mat(),
    );
    let csg_cache = build_body_114(layout, ver, 0x7003, &ps);
    let csg_op = build_record(layout, kind::EXTRUDE, 0, 0, 0x7003, uuid(83), &ext_pl);
    let csg_op_poly = build_closed_poly5(
        layout,
        ver,
        0x7004,
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    );

    // 4. Pitched sweep (type 34) without section 19 keeps SolidCacheMissing.
    let mut pitch_pl = swp_pl.clone();
    pitch_pl[abr + 0xb4..abr + 0xbc].copy_from_slice(&5.0_f64.to_le_bytes());
    let pitched = build_record(layout, kind::SWEEP, 0, 0, LAYER_ADDR, uuid(84), &pitch_pl);
    let pitched_poly = build_closed_poly5(
        layout,
        ver,
        0x7005,
        &[[2.0, 0.0], [4.0, 0.0], [4.0, 3.0], [2.0, 3.0]],
    );

    let recs = vec![
        layer,
        ext,
        ext_poly,
        end_rec(layout, 0x7001),
        swp,
        swp_poly,
        end_rec(layout, 0x7002),
        csg,
        csg_cache,
        csg_op,
        csg_op_poly,
        end_rec(layout, 0x7004),
        end_rec(layout, 0x7003),
        pitched,
        pitched_poly,
        end_rec(layout, 0x7005),
        end_rec(layout, LAYER_ADDR),
        end_rec(layout, ROOT_ADDR),
    ];
    let decoded = decode_fixture(ver, &recs);
    assert_valid(decoded.ir());
    let missing_losses: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|l| VwxLossCode::SolidCacheMissing.matches(l))
        .collect();
    assert_eq!(
        missing_losses.len(),
        1,
        "only the pitched sweep should report solid.cache-missing, got {missing_losses:?}"
    );
    let solid_bodies: Vec<_> = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .filter(|b| b.kind == BodyKind::Solid)
        .collect();
    assert_eq!(solid_bodies.len(), 2, "rebuilt extrude + rebuilt sweep");
    for sb in solid_bodies {
        let entry = decoded
            .ir()
            .design
            .names
            .entries()
            .get(&EntityRef::Body(sb.id.clone()))
            .expect("rebuilt body must be named by its modelling step");
        assert!(matches!(
            &entry.name,
            Some(TopoName::Generated {
                kind: NameKind::Body,
                role: Some(GenerationRole::Body),
                ..
            })
        ));
    }
}

#[test]
fn guards_mesh_triangle_expansion_and_nurbs_piece_prealloc() {
    let layout = RecordHeaderLayout::V200;
    let layer = build_layer_record(
        layout,
        FORMAT_V210,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "L",
        "",
        "",
    );
    // Tiny type-111 claiming 1_000_000 pieces must fail cleanly without large allocation.
    let abr = ab_rel(layout, FORMAT_V210);
    let mut bad111_payload = vec![0_u8; abr];
    bad111_payload.extend_from_slice(&1_000_000_u32.to_le_bytes());
    let bad111 = build_record(
        layout,
        kind::NURBS_CURVE,
        0,
        0,
        LAYER_ADDR,
        uuid(60),
        &bad111_payload,
    );
    let decoded = decode_fixture(
        FORMAT_V210,
        &[
            layer.clone(),
            bad111,
            end_rec(layout, LAYER_ADDR),
            end_rec(layout, ROOT_ADDR),
        ],
    );
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| VwxLossCode::SolidBodyUnreadable.matches(l)));

    // Type-85 with repeated wide faces exceeding a tight WorkBudget stops cleanly.
    let prim = build_prim_95(
        layout,
        FORMAT_V210,
        LAYER_ADDR,
        uuid(61),
        0,
        identity_mat(),
        [1.0, 2.0, 1.0, 0.0, 0.0],
    );
    let wide_face: Vec<u32> = (0..128).map(|i| (i % 3) + 1).collect();
    let faces: Vec<&[u32]> = vec![wide_face.as_slice(); 300];
    let big_mesh = build_mesh_85(
        layout,
        FORMAT_V210,
        0x7001,
        uuid(62),
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        &faces,
    );
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut raw_body = Vec::new();
    raw_body.extend_from_slice(&big_mesh);
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &raw_body,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let tight_work = cadmpeg_core::decode::WorkBudget::new(200);
    let mut tess = Vec::new();
    let res = super::primitives::emit_mesh_85(
        &ctx,
        &tight_work,
        "test",
        view.window(),
        0x8c,
        None,
        &mut tess,
    );
    assert!(matches!(
        res,
        Err(super::primitives::MeshError::BudgetExceeded)
    ));
    assert!(tess.is_empty());
    ctx.finish_session().unwrap();
    let _ = prim;
}

#[test]
fn reverses_winding_and_face_sense_under_mirrored_pio_and_drops_bad_trim_loops() {
    let layout = RecordHeaderLayout::V200;
    let mirror_y = [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let layer = build_layer_record(
        layout,
        FORMAT_V210,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "L",
        "",
        "",
    );
    let pio = build_pio_86(layout, FORMAT_V210, LAYER_ADDR, uuid(70), mirror_y);
    let m40 = build_mesh_40(
        layout,
        FORMAT_V210,
        0x8001,
        uuid(71),
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    let f41 = build_face_41(layout, FORMAT_V210, 0x8002, &[1, 2, 3]);
    let ns = build_nurbs_113(
        RecHeader {
            layout,
            format_version: FORMAT_V210,
            parent: 0x8001,
            rec_uuid: uuid(72),
        },
        [2, 2, 1, 1],
        &[0.0, 0.0, 1.0, 1.0],
        &[0.0, 0.0, 1.0, 1.0],
        &[
            ([0.0, 0.0, 0.0], 1.0),
            ([0.0, 10.0, 0.0], 1.0),
            ([10.0, 0.0, 0.0], 1.0),
            ([10.0, 10.0, 2.0], 1.0),
        ],
    );
    // Two-piece trim where piece 1 has non-zero z -> whole loop dropped, no partial ring.
    let abr = ab_rel(layout, FORMAT_V210);
    let mut bad_trim_pay = vec![0_u8; abr];
    bad_trim_pay.extend_from_slice(&2_u32.to_le_bytes());
    bad_trim_pay.extend_from_slice(&2_u32.to_le_bytes());
    bad_trim_pay.extend_from_slice(&4_u32.to_le_bytes());
    bad_trim_pay.extend_from_slice(&1_u32.to_le_bytes());
    bad_trim_pay.extend_from_slice(&0_u32.to_le_bytes());
    push_hpt(&mut bad_trim_pay, [0.0, 0.0, 0.0], 1.0);
    push_hpt(&mut bad_trim_pay, [1.0, 0.0, 0.0], 1.0);
    for k in [0.0_f64, 0.0, 1.0, 1.0] {
        bad_trim_pay.extend_from_slice(&k.to_le_bytes());
    }
    bad_trim_pay.extend_from_slice(&2_u32.to_le_bytes());
    bad_trim_pay.extend_from_slice(&4_u32.to_le_bytes());
    bad_trim_pay.extend_from_slice(&1_u32.to_le_bytes());
    bad_trim_pay.extend_from_slice(&0_u32.to_le_bytes());
    push_hpt(&mut bad_trim_pay, [1.0, 0.0, 0.0], 1.0);
    push_hpt(&mut bad_trim_pay, [1.0, 1.0, 5.0], 1.0);
    for k in [0.0_f64, 0.0, 1.0, 1.0] {
        bad_trim_pay.extend_from_slice(&k.to_le_bytes());
    }
    let bad_trim = build_record(
        layout,
        kind::NURBS_CURVE,
        0,
        0,
        0x8003,
        uuid(73),
        &bad_trim_pay,
    );
    let recs = vec![
        layer,
        pio,
        m40.clone(),
        f41.clone(),
        end_rec(layout, 0x8002),
        ns,
        bad_trim,
        end_rec(layout, 0x8003),
        end_rec(layout, 0x8001),
        end_rec(layout, LAYER_ADDR),
        end_rec(layout, ROOT_ADDR),
    ];
    let decoded = decode_fixture(FORMAT_V210, &recs);
    let mesh = &decoded.ir().model.tessellations[0];
    // PIO geometry stays in PIO-local coordinates; the PIO occurrence carries mirror_y.
    assert_eq!(mesh.triangles().first().copied(), Some([0, 1, 2]));
    let face = &decoded.ir().geometry.faces[0];
    assert_eq!(face.sense, cadmpeg_ir::topology::Sense::Forward);
    let pio_occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.transform.is_some())
        .expect("mirrored PIO occurrence carries transform");
    let rows = pio_occ.transform.unwrap().affine_rows();
    assert_eq!(rows[1][1], -1.0);
    // Baking a negative-determinant transform directly into mesh/NURBS flips winding and sense.
    let mirror_tx = super::primitives::read_matrix_12(
        &mirror_y
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
        0,
    )
    .expect("mirror transform");
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &m40,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let work = cadmpeg_core::decode::WorkBudget::new(1024);
    let mut mirrored_tess = Vec::new();
    super::primitives::emit_mesh_40_41(
        super::primitives::Mesh40Context {
            ctx: &ctx,
            work: &work,
            ab: layout.header_len() + ab_rel(layout, FORMAT_V210),
            is_v195_or_199: false,
        },
        "mirrored_test",
        view.window(),
        &[f41.as_slice()],
        Some(mirror_tx),
        &mut mirrored_tess,
    )
    .unwrap();
    assert_eq!(
        mirrored_tess[0].triangles().first().copied(),
        Some([0, 2, 1])
    );
    ctx.finish_session().unwrap();
    assert!(decoded.ir().geometry.pcurves.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| VwxLossCode::SolidBodyPartial.matches(l)));
}

#[test]
fn extracts_unsorted_type_114_section_19_slots_within_end_limit() {
    let tbl_off = 0x60_usize;
    let sec19_bytes = b"PS\x00\x00hello";
    let sec0_bytes = [0_u8; 24];
    let slot_table_len = 14 * 6;
    let sec19_rel = slot_table_len;
    let sec0_rel = sec19_rel + sec19_bytes.len();
    let total_size = sec0_rel + sec0_bytes.len();
    let mut raw = vec![0_u8; tbl_off + total_size + 6];
    raw[tbl_off - 4..tbl_off].copy_from_slice(&u32::try_from(total_size).unwrap().to_le_bytes());
    for s in 0..14 {
        let off = tbl_off + s * 6;
        raw[off..off + 2].copy_from_slice(&0xffff_u16.to_le_bytes());
    }
    // Store section 0 BEFORE section 19 in slot order even though section 19 has lower offset.
    raw[tbl_off..tbl_off + 2].copy_from_slice(&0_u16.to_le_bytes());
    raw[tbl_off + 2..tbl_off + 6].copy_from_slice(&u32::try_from(sec0_rel).unwrap().to_le_bytes());
    raw[tbl_off + 6..tbl_off + 8].copy_from_slice(&19_u16.to_le_bytes());
    raw[tbl_off + 8..tbl_off + 12]
        .copy_from_slice(&u32::try_from(sec19_rel).unwrap().to_le_bytes());
    raw[tbl_off + sec19_rel..tbl_off + sec19_rel + sec19_bytes.len()].copy_from_slice(sec19_bytes);
    assert_eq!(
        super::parasolid::extract_section_19(&raw, tbl_off),
        Some(sec19_bytes.as_slice())
    );
}

#[test]
fn min_profile_x_includes_holes() {
    use crate::curves::{Curve2d, Shape2d, ShapeSegment};
    let mut shape = Shape2d {
        segments: vec![ShapeSegment {
            curve: Curve2d::Line {
                start: [5.0, 0.0],
                end: [10.0, 0.0],
            },
            visible: true,
        }],
        holes: vec![Shape2d {
            segments: vec![ShapeSegment {
                curve: Curve2d::Line {
                    start: [-2.0, 1.0],
                    end: [3.0, 1.0],
                },
                visible: true,
            }],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 2,
            unverified_flags: 0,
        }],
        is_closed: true,
        point: None,
        raw_vertex_count: 2,
        unverified_flags: 0,
    };
    assert!((super::min_profile_x(&[shape.clone()]) - (-2.0)).abs() < 1e-12);
    shape.holes.clear();
    assert!((super::min_profile_x(&[shape]) - 5.0).abs() < 1e-12);
}

#[test]
fn has_raw_parasolid_transmit_scans_past_decoy_magic() {
    let mut payload = vec![0_u8; 400];
    payload[0..4].copy_from_slice(b"PS\x00\x00");
    payload[320..324].copy_from_slice(b"PS\x00\x00");
    payload[340..353].copy_from_slice(b"TRANSMIT FILE");
    assert!(super::has_raw_parasolid_transmit(&payload));

    let mut only_decoy = vec![0_u8; 400];
    only_decoy[0..4].copy_from_slice(b"PS\x00\x00");
    only_decoy[320..333].copy_from_slice(b"TRANSMIT FILE");
    assert!(!super::has_raw_parasolid_transmit(&only_decoy));
}

#[test]
fn damaged_profile_and_failed_multiple_extrude_report_precise_losses_without_double_count() {
    let layout = RecordHeaderLayout::V200;
    let ab_rel = 0x3c_usize;
    let mut body = Vec::new();
    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V210,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "Design",
        "",
        "",
    ));

    // Type 24 extrude with one valid rectangle and one truncated rectangle profile.
    let mut ext_pay = vec![0_u8; ab_rel + 0xb8];
    let frame = identity_mat();
    for (i, v) in frame.iter().enumerate() {
        let off = ab_rel + 0x40 + i * 8;
        ext_pay[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    ext_pay[ab_rel + 0xa4..ab_rel + 0xac].copy_from_slice(&0.0_f64.to_le_bytes());
    ext_pay[ab_rel + 0xac..ab_rel + 0xb4].copy_from_slice(&5.0_f64.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout,
        kind::EXTRUDE,
        10,
        0,
        LAYER_ADDR,
        uuid(91),
        &ext_pay,
    ));
    let mut rect_pay = vec![0_u8; ab_rel + 0x30];
    rect_pay[ab_rel + 0x18..ab_rel + 0x20].copy_from_slice(&1.0_f64.to_le_bytes());
    rect_pay[ab_rel + 0x20..ab_rel + 0x28].copy_from_slice(&4.0_f64.to_le_bytes());
    rect_pay[ab_rel + 0x28..ab_rel + 0x30].copy_from_slice(&3.0_f64.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout,
        kind::RECTANGLE,
        11,
        0,
        0x2100,
        uuid(92),
        &rect_pay,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECTANGLE,
        12,
        0,
        0x2100,
        uuid(93),
        &[0_u8; 12],
    ));
    body.extend_from_slice(&end_rec(layout, 0x2100));

    // Type 38 multiple extrude with duplicate base points that causes build_multiple_extrude Err.
    let mut mx_pay = vec![0_u8; ab_rel + 0xb8];
    for (i, v) in frame.iter().enumerate() {
        let off = ab_rel + 0x40 + i * 8;
        mx_pay[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::MULTIPLE_EXTRUDE,
        20,
        0,
        LAYER_ADDR,
        uuid(94),
        &mx_pay,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECTANGLE,
        21,
        0,
        0x2200,
        uuid(95),
        &rect_pay,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECTANGLE,
        22,
        0,
        0x2200,
        uuid(96),
        &rect_pay,
    ));
    // Valid grid42 with coplanar distinct bottom/top, but duplicate apex-like invalid frustum
    // forces Err via degenerate plane normal inside build_frustum (same plane top and bottom).
    let mut grid = vec![0_u8; 0x22 + 8 * 24];
    grid[0x1c..0x1e].copy_from_slice(&4_u16.to_le_bytes());
    grid[0x1e..0x20].copy_from_slice(&2_u16.to_le_bytes());
    let pts: [[f64; 3]; 8] = [
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
        [4.0, 3.0, 0.0],
        [4.0, 3.0, 0.0],
        [0.0, 3.0, 0.0],
        [0.0, 3.0, 0.0],
    ];
    for (i, p) in pts.iter().enumerate() {
        let base = 0x22 + i * 24;
        grid[base..base + 8].copy_from_slice(&p[0].to_le_bytes());
        grid[base + 8..base + 16].copy_from_slice(&p[1].to_le_bytes());
        grid[base + 16..base + 24].copy_from_slice(&p[2].to_le_bytes());
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::PROFILE_GRID,
        23,
        0,
        0x2200,
        uuid(97),
        &grid,
    ));
    body.extend_from_slice(&end_rec(layout, 0x2200));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));

    let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let file = build_vwx(&VwxFixtureSpec {
        version_banner: "VectorWorks 210",
        format_version: FORMAT_V210,
        doc_header_override: Some(&doc_hdr),
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&file), &DecodeOptions::default())
        .unwrap();
    assert!(decoded.ir().geometry.bodies.is_empty());
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| VwxLossCode::RecordDamaged.matches(l) && l.message.contains("record 1")));
    let missing_38 = losses
        .iter()
        .filter(|l| VwxLossCode::SolidCacheMissing.matches(l) && l.message.contains("type 38"))
        .count();
    assert_eq!(missing_38, 1, "losses: {losses:#?}");
}
