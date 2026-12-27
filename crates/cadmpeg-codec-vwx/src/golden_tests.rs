// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over synthetic `.vwx` inputs built in code.

use cadmpeg_parasolid::test_support::mesh::profile as xt_profile;
use cadmpeg_parasolid::xt::encode::write_transmit_stream;
use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::records::{kind, RecordHeaderLayout};
use crate::test_support::{
    build_class_record, build_class_record_for_version, build_dcdn_palette, build_doc_header,
    build_layer_record, build_legacy_doc_header, build_name_list_legacy, build_name_list_v200,
    build_record, build_ref_table, build_vwx, frame_snappy_blocks, snappy_block_from_literal,
    VwxFixtureSpec,
};
use crate::VwxCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-vwx golden";
const FORMAT_V232: u32 = 232;
const FORMAT_V146: u32 = 146;
const ROOT_ADDR: u64 = 0x1000;
const LAYER_ADDR: u64 = 0x2000;
const AB_REL_V232: usize = 0x3c;
const AB_SOLID_REL_V232: usize = 0x8c - 0x50;
const TBL_114_V232: usize = 0x60;
const PIO86_MAT_REL_V232: usize = 0xf0 - 0x50;
const SYM15_DEF_REL_V232: usize = 0x8e - 0x50;
const SYM15_MAT_REL_V232: usize = 0x96 - 0x50;
const SYM15_SCALE_REL_V232: usize = 0x100 - 0x50;

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N',
    b'D', 0xae, 0x42, 0x60, 0x82,
];

const TINY_JPEG: &[u8] = &[
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0xff, 0xd9,
];

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "vwx", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&VwxCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&VwxCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        ("layers_and_classes".to_owned(), layers_and_classes()),
        (
            "symbols_steps_and_instances".to_owned(),
            symbols_steps_and_instances(),
        ),
        ("stored_body".to_owned(), stored_body()),
        ("profile_built_body".to_owned(), profile_built_body()),
        ("shapes_2d".to_owned(), shapes_2d()),
        ("plug_in_object".to_owned(), plug_in_object()),
        (
            "sheet_viewport_text_dimensions".to_owned(),
            sheet_viewport_text_dimensions(),
        ),
        ("worksheet".to_owned(), worksheet()),
        ("legacy_refusal".to_owned(), legacy_refusal()),
        (
            "unknown_format_version".to_owned(),
            unknown_format_version(),
        ),
        ("damaged_record_chain".to_owned(), damaged_record_chain()),
    ]
}

#[test]
fn golden_snapshots_hold() {
    let fixtures = inputs();
    assert_eq!(fixtures.len(), 11);
    harness().check_inputs(&fixtures, &branches());
}

#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism_inputs(&inputs(), &branches());
}

fn uuid(tag: u8) -> [u8; 16] {
    [
        0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0x00,
        tag,
    ]
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn bom_utf16_lp(text: &str) -> Vec<u8> {
    let mut body = vec![0xff, 0xfe];
    body.extend_from_slice(&utf16le(text));
    body.extend_from_slice(&[0, 0]);
    let mut out = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

fn push_yx(out: &mut Vec<u8>, x: f64, y: f64) {
    out.extend_from_slice(&y.to_le_bytes());
    out.extend_from_slice(&x.to_le_bytes());
}

fn push_pt(out: &mut Vec<u8>, p: [f64; 3]) {
    for v in p {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn end_rec(layout: RecordHeaderLayout, parent: u64) -> Vec<u8> {
    build_record(layout, kind::END, 0, 0, parent, [0; 16], &[0; 8])
}

fn build_v232_doc(body: &[u8], compressed: bool) -> Vec<u8> {
    let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [10.0, -20.0]);
    let body_bytes = if compressed {
        let mid = body.len() / 2;
        frame_snappy_blocks(&[
            snappy_block_from_literal(&body[..mid]),
            snappy_block_from_literal(&body[mid..]),
        ])
    } else {
        body.to_vec()
    };
    build_vwx(&VwxFixtureSpec {
        version_banner: "VectorWorks 232",
        format_version: FORMAT_V232,
        build: Some("BUILD: 100001"),
        compression: u16::from(compressed),
        doc_header_override: Some(&doc),
        serial_bytes: b"SYNTH-SERIAL-0",
        body_bytes: &body_bytes,
        ..VwxFixtureSpec::default()
    })
}

fn build_tdmd_preview(fmt_rev: [u8; 4], img: &[u8]) -> Vec<u8> {
    let fc = u32::try_from(img.len() + 8).unwrap();
    let mut body = Vec::new();
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&12_u32.to_le_bytes());
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&1_u16.to_le_bytes());
    body.extend_from_slice(&fc.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&fmt_rev);
    body.extend_from_slice(img);
    let mut payload = b"TDMD".to_vec();
    payload.extend_from_slice(&5_u16.to_le_bytes());
    payload.extend_from_slice(b"vrpd");
    payload.extend_from_slice(&1_u16.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&body);
    payload.extend_from_slice(&[0_u8; 6]);
    payload
}

fn build_csed(layout: RecordHeaderLayout, parent: u64, text: &str) -> Vec<u8> {
    let mut payload = b"CSED".to_vec();
    payload.resize(0x14, 0);
    payload.extend_from_slice(&bom_utf16_lp(text));
    build_record(layout, kind::USER_DATA, 0, 0, parent, [0; 16], &payload)
}

fn build_format_47(
    layout: RecordHeaderLayout,
    ref_num: u32,
    parent: u64,
    fields: &[(u16, u16, &str)],
) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&u16::try_from(fields.len()).unwrap().to_le_bytes());
    p.extend_from_slice(&0_u16.to_le_bytes());
    p.resize(0x10, 0);
    for &(fkind, foff, name) in fields {
        let mut entry = [0_u8; 136];
        entry[0..2].copy_from_slice(&fkind.to_le_bytes());
        entry[2..4].copy_from_slice(&foff.to_le_bytes());
        let name_bytes = utf16le(name);
        entry[8..8 + name_bytes.len()].copy_from_slice(&name_bytes);
        p.extend_from_slice(&entry);
    }
    build_record(
        layout,
        kind::RECORD_FORMAT,
        ref_num,
        0,
        parent,
        uuid(u8::try_from(ref_num & 0xff).unwrap()),
        &p,
    )
}

fn build_r48_v232(
    layout: RecordHeaderLayout,
    parent: u64,
    fmt_ref: u32,
    fixed_bytes: &[u8],
    tail_bytes: &[u8],
    rec_uuid: [u8; 16],
) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&fmt_ref.to_le_bytes());
    p.extend_from_slice(&0_u16.to_le_bytes());
    p.extend_from_slice(fixed_bytes);
    p.extend_from_slice(tail_bytes);
    build_record(layout, kind::RECORD, 0, 0, parent, rec_uuid, &p)
}

fn build_line_payload(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<u8> {
    let mut p = vec![0_u8; 0x18];
    push_yx(&mut p, x0, y0);
    push_yx(&mut p, x1, y1);
    p.extend_from_slice(&0_u32.to_le_bytes());
    p
}

fn build_rect_payload(ox: f64, oy: f64, w: f64, h: f64) -> Vec<u8> {
    let mut p = vec![0_u8; AB_REL_V232];
    push_yx(&mut p, ox, oy);
    push_yx(&mut p, 1.0, 0.0);
    p.extend_from_slice(&w.to_le_bytes());
    p.extend_from_slice(&h.to_le_bytes());
    p
}

fn build_closed_poly5(pts: &[[f64; 2]]) -> Vec<u8> {
    let mut p = vec![0_u8; AB_REL_V232];
    p.extend_from_slice(&[0, 1]);
    p.extend_from_slice(&u16::try_from(pts.len()).unwrap().to_le_bytes());
    for pt in pts {
        push_yx(&mut p, pt[0], pt[1]);
    }
    p
}

fn build_extrude_payload(bot: f64, top: f64) -> Vec<u8> {
    let mut ext = vec![0_u8; AB_REL_V232 + 0xb8];
    let frame = [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ];
    for (i, val) in frame.into_iter().enumerate() {
        let off = AB_REL_V232 + 0x40 + i * 8;
        ext[off..off + 8].copy_from_slice(&val.to_le_bytes());
    }
    ext[AB_REL_V232 + 0xa4..AB_REL_V232 + 0xac].copy_from_slice(&bot.to_le_bytes());
    ext[AB_REL_V232 + 0xac..AB_REL_V232 + 0xb4].copy_from_slice(&top.to_le_bytes());
    ext
}

fn build_sym15_payload(def_ref: u32, matrix: [f64; 12], scale: [f64; 3]) -> Vec<u8> {
    let mut p = vec![0_u8; SYM15_SCALE_REL_V232 + 24];
    p[0x0e] = 100;
    p[0x0f] = 100;
    p[0x08..0x0a].copy_from_slice(&2_u16.to_le_bytes());
    p[0x14..0x18].copy_from_slice(&1_i32.to_le_bytes());
    p[SYM15_DEF_REL_V232..SYM15_DEF_REL_V232 + 4].copy_from_slice(&def_ref.to_le_bytes());
    for (i, v) in matrix.into_iter().enumerate() {
        p[SYM15_MAT_REL_V232 + i * 8..SYM15_MAT_REL_V232 + (i + 1) * 8]
            .copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in scale.into_iter().enumerate() {
        p[SYM15_SCALE_REL_V232 + i * 8..SYM15_SCALE_REL_V232 + (i + 1) * 8]
            .copy_from_slice(&v.to_le_bytes());
    }
    p
}

fn build_body_114(layout: RecordHeaderLayout, parent: u64, ps_bytes: &[u8]) -> Vec<u8> {
    let tbl_rel = TBL_114_V232 - layout.header_len();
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

fn cube_stream() -> Vec<u8> {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    write_transmit_stream(&ir, &xt_profile()).unwrap()
}

/// Snappy-framed version 232 document covering preview, `DCDN` palette,
/// named colour texture, design layer, classes, and a group.
fn layers_and_classes() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        ROOT_ADDR,
        [0; 16],
        &build_tdmd_preview(*b"gepj", TINY_JPEG),
    ));
    body.extend_from_slice(&build_ref_table(layout, FORMAT_V232, &[(0, 0); 32]));
    body.extend_from_slice(&build_name_list_v200(&[
        (2, "None"),
        (3, "Accent"),
        (20, "NNAMaxon Plain Color"),
        (21, "SignalRed"),
        (30, "GroupA"),
    ]));
    body.extend_from_slice(&build_dcdn_palette(layout, ROOT_ADDR));

    body.extend_from_slice(&build_class_record(layout, 2, ROOT_ADDR, 0x80, 0));
    let mut cls3 = build_class_record(layout, 3, ROOT_ADDR, 0x80, 0);
    let cls3_p = layout.header_len();
    cls3[cls3_p + 0x04..cls3_p + 0x06].copy_from_slice(&2_u16.to_le_bytes());
    cls3[cls3_p + 0x06..cls3_p + 0x08].copy_from_slice(&1_u16.to_le_bytes());
    cls3[cls3_p + 0x4e..cls3_p + 0x52].copy_from_slice(&21_u32.to_le_bytes());
    body.extend_from_slice(&cls3);

    body.extend_from_slice(&build_format_47(
        layout,
        20,
        ROOT_ADDR,
        &[
            (1, 0, "Color"),
            (1, 4, "Color G"),
            (1, 8, "Color B"),
            (3, 12, "Brightness (%)"),
        ],
    ));

    let tex_addr = 0x3000_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXTURE,
        21,
        0,
        ROOT_ADDR,
        uuid(21),
        &[],
    ));
    let mut plain_rgb = Vec::new();
    plain_rgb.extend_from_slice(&220_i32.to_le_bytes());
    plain_rgb.extend_from_slice(&40_i32.to_le_bytes());
    plain_rgb.extend_from_slice(&40_i32.to_le_bytes());
    plain_rgb.extend_from_slice(&1.0_f64.to_le_bytes());
    plain_rgb.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&build_r48_v232(
        layout,
        tex_addr,
        20,
        &plain_rgb,
        &[],
        uuid(22),
    ));
    body.extend_from_slice(&end_rec(layout, tex_addr));

    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V232,
        1,
        ROOT_ADDR,
        1,
        0,
        250.0,
        1.0,
        "Design-1",
        "",
        "Level 1",
    ));
    body.extend_from_slice(&build_csed(layout, LAYER_ADDR, "Main layer"));
    let grp_addr = 0x4000_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        30,
        3,
        LAYER_ADDR,
        uuid(30),
        &[],
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        0,
        3,
        grp_addr,
        uuid(31),
        &build_line_payload(0.0, 0.0, 20.0, 0.0),
    ));
    body.extend_from_slice(&end_rec(layout, grp_addr));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));

    build_v232_doc(&body, true)
}

/// Symbol definition holding a 2D line and a modelling step (profile extrude),
/// placed twice on a design layer with one mirrored instance.
fn symbols_steps_and_instances() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_ref_table(layout, FORMAT_V232, &[(0, 0); 16]));
    body.extend_from_slice(&build_name_list_v200(&[(2, "None"), (10, "BlockSym")]));
    body.extend_from_slice(&build_dcdn_palette(layout, ROOT_ADDR));
    body.extend_from_slice(&build_class_record(layout, 2, ROOT_ADDR, 0x80, 0));

    let sym_addr = 0x3000_u64;
    let ext_addr = 0x3100_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::SYMBOL_DEFINITION,
        10,
        0,
        ROOT_ADDR,
        uuid(10),
        &[],
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        0,
        2,
        sym_addr,
        uuid(11),
        &build_line_payload(0.0, 0.0, 10.0, 0.0),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::EXTRUDE,
        0,
        2,
        sym_addr,
        uuid(12),
        &build_extrude_payload(0.0, 6.0),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECTANGLE,
        0,
        2,
        ext_addr,
        uuid(13),
        &build_rect_payload(0.0, 0.0, 4.0, 3.0),
    ));
    body.extend_from_slice(&end_rec(layout, ext_addr));
    body.extend_from_slice(&end_rec(layout, sym_addr));

    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V232,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "Assembly",
        "",
        "",
    ));
    let inst_a = build_sym15_payload(
        10,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 30.0, 10.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    body.extend_from_slice(&build_record(
        layout,
        kind::SYMBOL,
        0,
        2,
        LAYER_ADDR,
        uuid(40),
        &inst_a,
    ));
    let inst_mirrored = build_sym15_payload(
        10,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 60.0, 10.0, 0.0],
        [-1.0, 1.0, 1.0],
    );
    body.extend_from_slice(&build_record(
        layout,
        kind::SYMBOL,
        0,
        2,
        LAYER_ADDR,
        uuid(41),
        &inst_mirrored,
    ));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));
    build_v232_doc(&body, false)
}

/// Stored section-19 Parasolid cube body inside an extrude plus a quad mesh.
fn stored_body() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V232,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "Stored",
        "",
        "",
    ));

    let ext_addr = 0x3000_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::EXTRUDE,
        2,
        0,
        LAYER_ADDR,
        uuid(50),
        &build_extrude_payload(0.0, 10.0),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECTANGLE,
        3,
        0,
        ext_addr,
        uuid(51),
        &build_rect_payload(0.0, 0.0, 10.0, 10.0),
    ));
    body.extend_from_slice(&build_body_114(layout, ext_addr, &cube_stream()));
    body.extend_from_slice(&end_rec(layout, ext_addr));

    let mesh_addr = 0x4000_u64;
    let pts = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];
    let mut mesh = vec![0_u8; AB_SOLID_REL_V232 + 0x48];
    mesh[AB_SOLID_REL_V232 + 0x44..AB_SOLID_REL_V232 + 0x48]
        .copy_from_slice(&u32::try_from(pts.len()).unwrap().to_le_bytes());
    for p in pts {
        push_pt(&mut mesh, p);
        mesh.extend_from_slice(&[0_u8; 4]);
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::MESH,
        4,
        0,
        LAYER_ADDR,
        uuid(52),
        &mesh,
    ));
    let mut face = vec![0_u8; AB_SOLID_REL_V232 + 0x42];
    face[AB_SOLID_REL_V232 + 0x40..AB_SOLID_REL_V232 + 0x42].copy_from_slice(&4_u16.to_le_bytes());
    for idx in [1_u32, 2, 3, 4] {
        face.extend_from_slice(&idx.to_le_bytes());
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::MESH_FACE,
        0,
        0,
        mesh_addr,
        [0; 16],
        &face,
    ));
    body.extend_from_slice(&end_rec(layout, mesh_addr));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));
    build_v232_doc(&body, false)
}

/// Exact solid B-reps built from 2D profiles without section-19 caches:
/// one closed-polygon extrude and one zero-pitch full-turn sweep.
fn profile_built_body() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V232,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "Profiles",
        "",
        "",
    ));

    let ext_addr = 0x3000_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::EXTRUDE,
        0,
        0,
        LAYER_ADDR,
        uuid(55),
        &build_extrude_payload(0.0, 10.0),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::POLYGON,
        0,
        0,
        ext_addr,
        uuid(56),
        &build_closed_poly5(&[[0.0, 0.0], [5.0, 0.0], [5.0, 4.0], [0.0, 4.0]]),
    ));
    body.extend_from_slice(&end_rec(layout, ext_addr));

    let swp_addr = 0x3100_u64;
    let mut swp = vec![0_u8; AB_REL_V232 + 0xd8];
    let frame = [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ];
    for (i, v) in frame.into_iter().enumerate() {
        let off = AB_REL_V232 + 0x40 + i * 8;
        swp[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    swp[AB_REL_V232 + 0xa4..AB_REL_V232 + 0xac].copy_from_slice(&0.0_f64.to_le_bytes());
    swp[AB_REL_V232 + 0xb4..AB_REL_V232 + 0xbc].copy_from_slice(&0.0_f64.to_le_bytes());
    swp[AB_REL_V232 + 0xc4..AB_REL_V232 + 0xcc].copy_from_slice(&0.0_f64.to_le_bytes());
    swp[AB_REL_V232 + 0xcc..AB_REL_V232 + 0xd4].copy_from_slice(&360.0_f64.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout,
        kind::SWEEP,
        0,
        0,
        LAYER_ADDR,
        uuid(57),
        &swp,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::POLYGON,
        0,
        0,
        swp_addr,
        uuid(58),
        &build_closed_poly5(&[[2.0, 0.0], [5.0, 0.0], [5.0, 4.0], [2.0, 4.0]]),
    ));
    body.extend_from_slice(&end_rec(layout, swp_addr));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));
    build_v232_doc(&body, false)
}

/// Standalone 2D design-layer shapes: line, rectangle, oval, arc, rounded
/// rectangle, 2D locus, polygon, and closed polyline with fillet arc and hole.
fn shapes_2d() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V232,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "Shapes",
        "",
        "",
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        0,
        0,
        LAYER_ADDR,
        uuid(90),
        &build_line_payload(0.0, 0.0, 12.0, 0.0),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECTANGLE,
        0,
        0,
        LAYER_ADDR,
        uuid(91),
        &build_rect_payload(0.0, 5.0, 10.0, 4.0),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::OVAL,
        0,
        0,
        LAYER_ADDR,
        uuid(92),
        &build_rect_payload(15.0, 0.0, 8.0, 4.0),
    ));
    let mut rrect = build_rect_payload(0.0, 12.0, 12.0, 8.0);
    rrect.extend_from_slice(&2.0_f64.to_le_bytes()); // corner height
    rrect.extend_from_slice(&2.0_f64.to_le_bytes()); // corner width
    body.extend_from_slice(&build_record(
        layout,
        kind::ROUNDED_RECTANGLE,
        0,
        0,
        LAYER_ADDR,
        uuid(93),
        &rrect,
    ));
    let mut locus = vec![0_u8; 0x18];
    push_yx(&mut locus, -3.0, 7.0);
    body.extend_from_slice(&build_record(
        layout,
        kind::LOCUS,
        0,
        0,
        LAYER_ADDR,
        uuid(94),
        &locus,
    ));
    let mut arc = vec![0_u8; AB_REL_V232 + 4];
    push_yx(&mut arc, 10.0, 0.0); // start
    push_yx(&mut arc, 0.0, 10.0); // end
    push_yx(&mut arc, 0.0, 0.0); // center
    arc.extend_from_slice(&0.0_f64.to_le_bytes()); // angle_deg
    arc.extend_from_slice(&90.0_f64.to_le_bytes()); // sweep_deg
    arc.extend_from_slice(&[0, 0]);
    body.extend_from_slice(&build_record(
        layout,
        kind::ARC,
        0,
        0,
        LAYER_ADDR,
        uuid(95),
        &arc,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::POLYGON,
        0,
        0,
        LAYER_ADDR,
        uuid(96),
        &build_closed_poly5(&[[0.0, 25.0], [6.0, 25.0], [3.0, 30.0]]),
    ));

    let make_poly = |verts: &[(f64, f64, u8, f64)]| {
        let mut p = vec![0_u8; AB_REL_V232];
        p.extend_from_slice(&[0, 1]);
        p.extend_from_slice(&u16::try_from(verts.len()).unwrap().to_le_bytes());
        for &(x, y, vkind, rad) in verts {
            push_yx(&mut p, x, y);
            let flags: u32 = 0x80 | (u32::from(vkind) << 8);
            p.extend_from_slice(&flags.to_le_bytes());
            p.extend_from_slice(&rad.to_le_bytes());
            p.extend_from_slice(&0.0_f64.to_le_bytes());
        }
        p
    };
    let poly_addr = 0x3000_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::POLYLINE,
        0,
        0,
        LAYER_ADDR,
        uuid(97),
        &make_poly(&[
            (30.0, 0.0, 0, 0.0),
            (50.0, 0.0, 3, 2.0),
            (50.0, 20.0, 0, 0.0),
            (30.0, 20.0, 0, 0.0),
        ]),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::POLYLINE,
        0,
        0,
        poly_addr,
        uuid(98),
        &make_poly(&[
            (36.0, 6.0, 0, 0.0),
            (44.0, 6.0, 0, 0.0),
            (44.0, 14.0, 0, 0.0),
            (36.0, 14.0, 0, 0.0),
        ]),
    ));
    body.extend_from_slice(&end_rec(layout, poly_addr));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));
    build_v232_doc(&body, false)
}

/// Plug-in object (type 86) with attached format (type 47) and property record (type 48).
fn plug_in_object() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_ref_table(layout, FORMAT_V232, &[(0, 0); 32]));
    body.extend_from_slice(&build_name_list_v200(&[(2, "None"), (30, "Widget")]));
    body.extend_from_slice(&build_dcdn_palette(layout, ROOT_ADDR));
    body.extend_from_slice(&build_class_record(layout, 2, ROOT_ADDR, 0x80, 0));
    body.extend_from_slice(&build_format_47(
        layout,
        30,
        ROOT_ADDR,
        &[(4, 0, "Label"), (3, 8, "Width"), (1, 18, "Count")],
    ));
    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V232,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "Objects",
        "",
        "",
    ));

    let pio_addr = 0x3000_u64;
    let mut pio = vec![0_u8; PIO86_MAT_REL_V232 + 96 + 16];
    let mat = [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 15.0, 25.0, 0.0,
    ];
    for (i, v) in mat.into_iter().enumerate() {
        pio[PIO86_MAT_REL_V232 + i * 8..PIO86_MAT_REL_V232 + (i + 1) * 8]
            .copy_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::PLUG_IN_OBJECT,
        0,
        2,
        LAYER_ADDR,
        uuid(60),
        &pio,
    ));

    let label = utf16le("Panel-A");
    let mut fixed = Vec::new();
    fixed.extend_from_slice(&u32::try_from(label.len()).unwrap().to_le_bytes());
    fixed.extend_from_slice(&22_u32.to_le_bytes());
    fixed.extend_from_slice(&120.5_f64.to_le_bytes());
    fixed.extend_from_slice(&0_u16.to_le_bytes());
    fixed.extend_from_slice(&3_i32.to_le_bytes());
    body.extend_from_slice(&build_r48_v232(
        layout,
        pio_addr,
        30,
        &fixed,
        &label,
        uuid(61),
    ));
    body.extend_from_slice(&end_rec(layout, pio_addr));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));
    build_v232_doc(&body, false)
}

/// Sheet layer (type 31, kind 2) with viewport (type 122), section line curve,
/// annotation text (type 10), linear and angular dimensions (type 63), and PNG preview.
fn sheet_viewport_text_dimensions() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        ROOT_ADDR,
        [0; 16],
        &build_tdmd_preview(*b" gnp", TINY_PNG),
    ));
    body.extend_from_slice(&build_name_list_v200(&[(10, "Sheet-1"), (11, "Front VP")]));

    let mut fonts = 1_u16.to_le_bytes().to_vec();
    let mut entry = vec![0_u8; 518];
    entry[2..4].copy_from_slice(&1_u16.to_le_bytes());
    let font_name = utf16le("Sans");
    entry[4..4 + font_name.len()].copy_from_slice(&font_name);
    fonts.extend_from_slice(&entry);
    body.extend_from_slice(&build_record(layout, 74, 0, 0, ROOT_ADDR, [0; 16], &fonts));

    let mut sheet = vec![0_u8; 0x252];
    for (i, v) in [100.0_f64, 0.0, 0.0, 200.0].into_iter().enumerate() {
        sheet[0x18 + i * 8..0x18 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    sheet[0xa8..0xb0].copy_from_slice(&1.0_f64.to_le_bytes());
    sheet[0x1fc] = 2;
    for text in ["Sheet-1", "Plan", "L1"] {
        let bytes = utf16le(text);
        sheet.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
        sheet.extend_from_slice(&bytes);
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::LAYER,
        10,
        0,
        ROOT_ADDR,
        uuid(70),
        &sheet,
    ));

    let vp_addr = 0x3000_u64;
    let mut vp = vec![0_u8; 0x30a];
    for (i, v) in [40.0_f64, 0.0, 0.0, 60.0].into_iter().enumerate() {
        vp[0x18 + i * 8..0x18 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
        .into_iter()
        .enumerate()
    {
        vp[0x3c + i * 8..0x3c + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    let cap = utf16le("Front");
    vp[0xe0..0xe0 + cap.len()].copy_from_slice(&cap);
    for (i, v) in [1.0_f64, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0]
        .into_iter()
        .enumerate()
    {
        vp[0x1ee + i * 8..0x1ee + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    vp[0x250] = 5;
    vp[0x294..0x29c].copy_from_slice(&50.0_f64.to_le_bytes());
    vp[0x306..0x308].copy_from_slice(&1_u16.to_le_bytes());
    vp.extend_from_slice(&10_u32.to_le_bytes());
    vp.extend_from_slice(&0_i16.to_le_bytes());
    vp.extend_from_slice(&[1, 0]);
    body.extend_from_slice(&build_record(
        layout,
        kind::VIEWPORT,
        11,
        0,
        LAYER_ADDR,
        uuid(71),
        &vp,
    ));

    let anno_addr = 0x3100_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        0,
        0,
        vp_addr,
        [0; 16],
        &[2, 0, 0, 0],
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        anno_addr,
        [0; 16],
        b"onna",
    ));
    let build_text = |text: &str, x: f64, y: f64| {
        let chars = utf16le(text);
        let cc = u16::try_from(chars.len() / 2).unwrap();
        let mut p = vec![0_u8; 0xb6];
        p[0x56..0x58].copy_from_slice(&cc.to_le_bytes());
        for (i, v) in [y, x, 0.0, 1.0, 0.0, 0.0].into_iter().enumerate() {
            p[0x58 + i * 8..0x58 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
        }
        p[0x98] = 1;
        p[0x99] = 1;
        p[0xb0..0xb2].copy_from_slice(&1_u16.to_le_bytes());
        p[0xb2..0xb4].copy_from_slice(&1_u16.to_le_bytes());
        p[0xb4..0xb6].copy_from_slice(&1_u16.to_le_bytes());
        p.extend_from_slice(&cc.to_le_bytes());
        let mut run = vec![0_u8; 38];
        run[0..8].copy_from_slice(&12.0_f64.to_le_bytes());
        run[8..16].copy_from_slice(&12.0_f64.to_le_bytes());
        p.extend_from_slice(&run);
        p.extend_from_slice(&0_u32.to_le_bytes());
        for _ in 0..cc {
            p.extend_from_slice(&1.0_f64.to_le_bytes());
        }
        p.extend_from_slice(&chars);
        p
    };
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        anno_addr,
        uuid(72),
        &build_text("Note", 10.0, 20.0),
    ));
    body.extend_from_slice(&end_rec(layout, anno_addr));

    let sect_addr = 0x3200_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        0,
        0,
        vp_addr,
        [0; 16],
        &[2, 0, 0, 0],
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        sect_addr,
        [0; 16],
        b"hcsc",
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        0,
        0,
        sect_addr,
        uuid(73),
        &build_line_payload(0.0, 5.0, 40.0, 5.0),
    ));
    body.extend_from_slice(&end_rec(layout, sect_addr));
    body.extend_from_slice(&end_rec(layout, vp_addr));

    // Linear dimension (kind 0) projecting along +X.
    let dim_addr = 0x4000_u64;
    let mut dim = vec![0_u8; 0x86];
    dim[0x4c..0x4e].copy_from_slice(&0_u16.to_le_bytes());
    for (i, v) in [0.0_f64, 0.0, 0.0, 40.0, 5.0, 0.0, 1.0]
        .into_iter()
        .enumerate()
    {
        dim[0x4e + i * 8..0x4e + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::DIMENSION,
        0,
        0,
        LAYER_ADDR,
        uuid(74),
        &dim,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        dim_addr,
        uuid(75),
        &build_text("40", 20.0, 5.0),
    ));
    body.extend_from_slice(&end_rec(layout, dim_addr));

    // Angular dimension (kind 5).
    let ang_addr = 0x4100_u64;
    let mut ang = vec![0_u8; 0x80];
    ang[0x4c..0x4e].copy_from_slice(&5_u16.to_le_bytes());
    for (i, v) in [0.0_f64, 40.0, 40.0, 0.0, 5.0, 0.0].into_iter().enumerate() {
        ang[0x4e + i * 8..0x4e + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&build_record(
        layout,
        kind::DIMENSION,
        0,
        0,
        LAYER_ADDR,
        uuid(76),
        &ang,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        ang_addr,
        uuid(77),
        &build_text("90°", 10.0, 10.0),
    ));
    body.extend_from_slice(&end_rec(layout, ang_addr));

    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));
    build_v232_doc(&body, false)
}

/// Worksheet (type 18) with text and numeric cells plus placement (56) and subrow (60).
fn worksheet() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_name_list_v200(&[(14, "Schedule")]));

    let cols = 2_u16;
    let rows = 2_u16;
    let slot_table_off = 0x1da_usize;
    let base_off = slot_table_off - 8;
    let table_end = slot_table_off + 9 * 8;
    let mut ws = vec![0_u8; table_end];
    ws[0x70..0x72].copy_from_slice(&cols.to_le_bytes());
    ws[0x72..0x74].copy_from_slice(&rows.to_le_bytes());

    let mut cell_text = vec![0_u8; 106 + 6 + 34];
    cell_text[106] = 0;
    cell_text[108..112].copy_from_slice(&3_u32.to_le_bytes());
    cell_text.extend_from_slice(&utf16le("Qty"));
    ws.extend_from_slice(&cell_text);
    let end1 = ws.len() - base_off;
    ws[slot_table_off + 4 * 8 + 4..slot_table_off + 4 * 8 + 8]
        .copy_from_slice(&u32::try_from(end1).unwrap().to_le_bytes());

    let mut cell_num = vec![0_u8; 106 + 6 + 34];
    cell_num[106] = 2;
    cell_num[112] = 0;
    cell_num[114..122].copy_from_slice(&42.0_f64.to_le_bytes());
    ws.extend_from_slice(&cell_num);
    let end2 = ws.len() - base_off;
    ws[slot_table_off + 5 * 8 + 4..slot_table_off + 5 * 8 + 8]
        .copy_from_slice(&u32::try_from(end2).unwrap().to_le_bytes());

    body.extend_from_slice(&build_record(
        layout,
        kind::WORKSHEET,
        14,
        0,
        ROOT_ADDR,
        uuid(85),
        &ws,
    ));
    let mut ws_place = vec![0_u8; 0x40];
    ws_place[0x3c..0x40].copy_from_slice(&14_u32.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout, 56, 0, 0, ROOT_ADDR, [0; 16], &ws_place,
    ));
    let mut ws_sub = vec![0_u8; 0x40];
    ws_sub[0x3c..0x3e].copy_from_slice(&3_u16.to_le_bytes());
    ws_sub[0x3e..0x40].copy_from_slice(&2_u16.to_le_bytes());
    body.extend_from_slice(&build_record(layout, 60, 0, 0, ROOT_ADDR, [0; 16], &ws_sub));
    body.extend_from_slice(&end_rec(layout, ROOT_ADDR));
    build_v232_doc(&body, false)
}

/// Legacy uncompressed format version 146 with 40-byte `u32`-framed records,
/// Pascal document header, 4-byte reference table, Str63 names, 68-byte class,
/// and explicit refusals for unverified legacy geometry and structure layouts.
fn legacy_refusal() -> Vec<u8> {
    let layout = RecordHeaderLayout::V146;
    let doc = build_legacy_doc_header(0x858, 0xf2, 0x624, 25.4, "Millimeters", 0);
    let mut records = Vec::new();
    records.extend_from_slice(&build_ref_table(
        layout,
        FORMAT_V146,
        &[(0, 0), (LAYER_ADDR, 0)],
    ));
    records.extend_from_slice(&build_name_list_legacy(
        layout,
        FORMAT_V146,
        &[(0, ""), (2, "None"), (9, "OldGroup")],
    ));
    records.extend_from_slice(&build_class_record_for_version(
        layout,
        FORMAT_V146,
        2,
        ROOT_ADDR,
        0x80,
        0,
    ));
    records.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V146,
        1,
        ROOT_ADDR,
        1,
        0,
        100.0,
        50.0,
        "OldLayer",
        "",
        "",
    ));
    records.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        9,
        2,
        LAYER_ADDR,
        [0; 16],
        b"grp",
    ));
    records.extend_from_slice(&build_record(
        layout,
        kind::END,
        0,
        0,
        LAYER_ADDR,
        [0; 16],
        &[],
    ));
    records.extend_from_slice(&build_record(
        layout,
        kind::END,
        0,
        0,
        ROOT_ADDR,
        [0; 16],
        &[],
    ));

    build_vwx(&VwxFixtureSpec {
        version_banner: "VectorWorks 146",
        format_version: FORMAT_V146,
        build: None,
        compression: 0,
        doc_header_override: Some(&doc),
        serial_bytes: b"SYNTH-SERIAL-1",
        body_bytes: &records,
        ..VwxFixtureSpec::default()
    })
}

/// Valid outer header declaring an unknown format version (299).
fn unknown_format_version() -> Vec<u8> {
    let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    build_vwx(&VwxFixtureSpec {
        version_banner: "VectorWorks 299",
        format_version: 299,
        build: Some("BUILD: 100002"),
        doc_header_override: Some(&doc),
        serial_bytes: b"SYNTH-SERIAL-2",
        body_bytes: b"opaque",
        ..VwxFixtureSpec::default()
    })
}

/// Record chain containing a valid prefix, a reopened closed container address,
/// and a truncated trailing record.
fn damaged_record_chain() -> Vec<u8> {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    body.extend_from_slice(&build_layer_record(
        layout,
        FORMAT_V232,
        1,
        ROOT_ADDR,
        1,
        0,
        0.0,
        1.0,
        "Damaged",
        "",
        "",
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        2,
        0,
        LAYER_ADDR,
        uuid(80),
        &build_line_payload(0.0, 0.0, 10.0, 0.0),
    ));
    body.extend_from_slice(&end_rec(layout, LAYER_ADDR));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        3,
        0,
        ROOT_ADDR,
        uuid(81),
        &build_line_payload(0.0, 5.0, 10.0, 5.0),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        4,
        0,
        LAYER_ADDR,
        uuid(82),
        &build_line_payload(0.0, 10.0, 10.0, 10.0),
    ));
    let mut truncated = build_record(
        layout,
        kind::LINE,
        5,
        0,
        ROOT_ADDR,
        uuid(83),
        &build_line_payload(0.0, 15.0, 10.0, 15.0),
    );
    truncated.truncate(truncated.len() - 7);
    body.extend_from_slice(&truncated);
    build_v232_doc(&body, false)
}
