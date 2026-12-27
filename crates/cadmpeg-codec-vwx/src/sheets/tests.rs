// SPDX-License-Identifier: Apache-2.0
//! End-to-end synthetic tests for document preview, sheet layers, viewports,
//! text, dimensions, callouts, saved views, styles, worksheets, and bitmaps.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::drawings::{DrawingDefinition, ViewDerivation};
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiDefinition, PmiDimensionKind, PmiQuantity, PresentationForm,
    VerticalAnchor,
};

use crate::loss::VwxLossCode;
use crate::records::{kind, RecordHeaderLayout};
use crate::test_support::{
    build_doc_header, build_name_list_v200, build_record, build_vwx, VwxFixtureSpec,
};
use crate::VwxCodec;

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

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    VwxCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("synthetic vwx document decodes")
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn push_end(out: &mut Vec<u8>, layout: RecordHeaderLayout, parent: u64) {
    out.extend_from_slice(&build_record(
        layout,
        kind::END,
        0,
        0,
        parent,
        [0; 16],
        &[0; 8],
    ));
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
    let mut payload = Vec::new();
    payload.extend_from_slice(b"TDMD");
    payload.extend_from_slice(&5_u16.to_le_bytes());
    payload.extend_from_slice(b"vrpd");
    payload.extend_from_slice(&1_u16.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&body);
    payload.extend_from_slice(&[0_u8; 6]);
    payload
}

fn build_font_table(entries: &[(u16, &str)]) -> Vec<u8> {
    let mut pl = Vec::new();
    pl.extend_from_slice(&u16::try_from(entries.len()).unwrap().to_le_bytes());
    for &(code, name) in entries {
        let mut e = vec![0_u8; 518];
        e[2..4].copy_from_slice(&code.to_le_bytes());
        let name_bytes = utf16le(name);
        e[4..4 + name_bytes.len()].copy_from_slice(&name_bytes);
        e[516..518].copy_from_slice(&[1, 0]);
        pl.extend_from_slice(&e);
    }
    pl
}

fn build_sheet_layer_payload_v232(name: &str, title: &str, level: &str, bbox: [f64; 4]) -> Vec<u8> {
    let mut pl = vec![0_u8; 0x252];
    for (i, v) in bbox.into_iter().enumerate() {
        pl[0x18 + i * 8..0x18 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    pl[0x88..0x8a].copy_from_slice(&0_i16.to_le_bytes());
    pl[0xa8..0xb0].copy_from_slice(&1.0_f64.to_le_bytes());
    pl[0x1fc] = 2; // Sheet layer
    for text in [name, title, level] {
        let bytes = utf16le(text);
        pl.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
        pl.extend_from_slice(&bytes);
    }
    pl
}

fn build_viewport_payload_v232(
    caption: &str,
    scale_denom: f64,
    vm: [f64; 9],
    vis_layers: &[(u32, i16)],
    vis_classes: &[(u32, i16)],
) -> Vec<u8> {
    let mut pl = vec![0_u8; 0x30a];
    // BBox (top, left, bottom, right)
    for (i, v) in [40.0_f64, 0.0, 0.0, 60.0].into_iter().enumerate() {
        pl[0x18 + i * 8..0x18 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    // Identity sheet placement matrix m9 at +0x3c
    let id = [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    for (i, v) in id.into_iter().enumerate() {
        pl[0x3c + i * 8..0x3c + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    let cap = utf16le(caption);
    pl[0xe0..0xe0 + cap.len()].copy_from_slice(&cap);
    for (i, v) in vm.into_iter().enumerate() {
        pl[0x1ee + i * 8..0x1ee + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    pl[0x24e] = 0; // bg render
    pl[0x250] = 5; // fg render
    pl[0x294..0x29c].copy_from_slice(&scale_denom.to_le_bytes());
    pl[0x306..0x308].copy_from_slice(&u16::try_from(vis_layers.len()).unwrap().to_le_bytes());
    pl[0x308..0x30a].copy_from_slice(&u16::try_from(vis_classes.len()).unwrap().to_le_bytes());
    for &(r, vis) in vis_layers.iter().chain(vis_classes.iter()) {
        pl.extend_from_slice(&r.to_le_bytes());
        pl.extend_from_slice(&vis.to_le_bytes());
        pl.extend_from_slice(&[1, 0]);
    }
    pl
}

struct TextFixture<'a> {
    text: &'a str,
    x: f64,
    y: f64,
    angle_deg: f64,
    v_align: u8,
    h_align: u8,
    font_idx: u16,
    size_pt: f64,
    run_count: u16,
    include_chars: bool,
}

fn build_text_payload_v232(spec: &TextFixture<'_>) -> Vec<u8> {
    let chars_u16 = utf16le(spec.text);
    let cc = u16::try_from(chars_u16.len() / 2).unwrap();
    let mut pl = vec![0_u8; 0xb6];
    pl[0x56..0x58].copy_from_slice(&cc.to_le_bytes());
    let rad = spec.angle_deg.to_radians();
    for (i, v) in [spec.y, spec.x, rad.sin(), rad.cos(), 0.0, 0.0]
        .into_iter()
        .enumerate()
    {
        pl[0x58 + i * 8..0x58 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    pl[0x98] = spec.v_align;
    pl[0x99] = spec.h_align;
    pl[0xb0..0xb2].copy_from_slice(&1_u16.to_le_bytes()); // lc
    pl[0xb2..0xb4].copy_from_slice(&spec.run_count.to_le_bytes()); // rc
    pl[0xb4..0xb6].copy_from_slice(&spec.run_count.to_le_bytes()); // sc
    pl.extend_from_slice(&cc.to_le_bytes()); // 1 line length
    for _ in 0..spec.run_count {
        let mut run = vec![0_u8; 38];
        run[0..8].copy_from_slice(&spec.size_pt.to_le_bytes());
        run[8..16].copy_from_slice(&spec.size_pt.to_le_bytes());
        run[16..18].copy_from_slice(&spec.font_idx.to_le_bytes());
        pl.extend_from_slice(&run);
    }
    pl.extend_from_slice(&0_u32.to_le_bytes());
    for i in 1..spec.run_count {
        pl.extend_from_slice(&i.to_le_bytes());
        pl.extend_from_slice(&i.to_le_bytes());
    }
    for _ in 0..cc {
        pl.extend_from_slice(&1.0_f64.to_le_bytes());
    }
    if spec.include_chars {
        pl.extend_from_slice(&chars_u16);
    }
    pl
}

fn build_dim_payload_v232(
    kind_code: u16,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    dir: [f64; 2],
) -> Vec<u8> {
    let mut pl = vec![0_u8; 0x90];
    pl[0x4c..0x4e].copy_from_slice(&kind_code.to_le_bytes());
    for (i, v) in [y1, x1, y2, x2, 5.0, dir[1], dir[0]]
        .into_iter()
        .enumerate()
    {
        pl[0x4e + i * 8..0x4e + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    pl
}

fn build_callout_format_and_instance(
    fmt_ref: u32,
    text: &str,
    lead: [f64; 2],
    flags_hi: u16,
    skip_pad: u16,
) -> (Vec<u8>, Vec<u8>) {
    let fields = [
        ("Text", 4_u16, 0_u16),
        ("__LeadingLeaderPointX", 3_u16, 8_u16),
        ("__LeadingLeaderPointY", 3_u16, 18_u16),
    ];
    let fc = fields.len();
    let mut p47 = Vec::new();
    p47.extend_from_slice(&u16::try_from(fc).unwrap().to_le_bytes());
    p47.extend_from_slice(&flags_hi.to_le_bytes());
    p47.extend_from_slice(&[0_u8; 12]);
    for (name, kind_code, fo) in fields {
        let mut entry = vec![0_u8; 136];
        entry[0..2].copy_from_slice(&kind_code.to_le_bytes());
        entry[2..4].copy_from_slice(&fo.to_le_bytes());
        let nb = utf16le(name);
        entry[8..8 + nb.len()].copy_from_slice(&nb);
        p47.extend_from_slice(&entry);
    }
    let text_bytes = utf16le(text);
    let skip = u16::try_from(fc).unwrap() + skip_pad;
    let mut p48 = Vec::new();
    p48.extend_from_slice(&fmt_ref.to_le_bytes());
    p48.extend_from_slice(&skip.to_le_bytes());
    p48.extend_from_slice(&vec![1_u8; usize::from(skip)]);
    // Fixed buffer of 28 bytes: Text(8) + lead_x(10) + lead_y(10)
    p48.extend_from_slice(&u32::try_from(text_bytes.len()).unwrap().to_le_bytes());
    p48.extend_from_slice(&28_u32.to_le_bytes());
    p48.extend_from_slice(&lead[0].to_le_bytes());
    p48.extend_from_slice(&0_u16.to_le_bytes());
    p48.extend_from_slice(&lead[1].to_le_bytes());
    p48.extend_from_slice(&0_u16.to_le_bytes());
    p48.extend_from_slice(&text_bytes);
    (p47, p48)
}

fn build_worksheet_payload_v232() -> Vec<u8> {
    // 2 cols x 2 rows => 3x3 = 9 slots.
    // Slot 4: text "Qty", slot 5: number 17.25, slot 7: formula 51.75, slot 8: DB row header (u16 == 4).
    let cols = 2_u16;
    let rows = 2_u16;
    let slot_table_off = 0x1da_usize;
    let base_off = slot_table_off - 8;
    let slots = 9_usize;
    let table_end = slot_table_off + slots * 8;
    let mut pl = vec![0_u8; table_end];
    pl[0x70..0x72].copy_from_slice(&cols.to_le_bytes());
    pl[0x72..0x74].copy_from_slice(&rows.to_le_bytes());

    let mut cell_text = vec![0_u8; 106 + 6 + 34];
    cell_text[106] = 0; // text
    cell_text[108..112].copy_from_slice(&3_u32.to_le_bytes());
    cell_text.extend_from_slice(&utf16le("Qty"));
    pl.extend_from_slice(&cell_text);
    let end1 = pl.len() - base_off;
    pl[slot_table_off + 4 * 8 + 4..slot_table_off + 4 * 8 + 8]
        .copy_from_slice(&u32::try_from(end1).unwrap().to_le_bytes());

    let mut cell_num = vec![0_u8; 106 + 6 + 34];
    cell_num[106] = 2; // number
    cell_num[108..112].copy_from_slice(&14_u32.to_le_bytes());
    cell_num[112] = 0; // f64 token
    cell_num[114..122].copy_from_slice(&17.25_f64.to_le_bytes());
    cell_num.extend_from_slice(&[0_u8; 12]);
    cell_num.extend_from_slice(&[0x90, 0x06]);
    pl.extend_from_slice(&cell_num);
    let end2 = pl.len() - base_off;
    pl[slot_table_off + 5 * 8 + 4..slot_table_off + 5 * 8 + 8]
        .copy_from_slice(&u32::try_from(end2).unwrap().to_le_bytes());

    let mut cell_formula = vec![0_u8; 106 + 6 + 34];
    cell_formula[106] = 1; // formula
    cell_formula[108..112].copy_from_slice(&16_u32.to_le_bytes());
    cell_formula[112] = 0; // f64 token
    cell_formula[114..122].copy_from_slice(&51.75_f64.to_le_bytes());
    cell_formula.extend_from_slice(&[0_u8; 14]);
    cell_formula.extend_from_slice(&[0x90, 0x06]);
    pl.extend_from_slice(&cell_formula);
    let end3 = pl.len() - base_off;
    pl[slot_table_off + 7 * 8 + 4..slot_table_off + 7 * 8 + 8]
        .copy_from_slice(&u32::try_from(end3).unwrap().to_le_bytes());

    let mut db_row = vec![0_u8; 34];
    db_row[0..2].copy_from_slice(&4_u16.to_le_bytes());
    pl.extend_from_slice(&db_row);
    let end4 = pl.len() - base_off;
    pl[slot_table_off + 8 * 8 + 4..slot_table_off + 8 * 8 + 8]
        .copy_from_slice(&u32::try_from(end4).unwrap().to_le_bytes());
    pl
}

fn build_pio86_payload_v232(t: [f64; 3]) -> Vec<u8> {
    let mut pl = vec![0_u8; 0xf0 - 0x50 + 12 * 8];
    let axes = [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let m_off = 0xf0 - 0x50;
    let o_off = 0x138 - 0x50;
    for (i, v) in axes.into_iter().enumerate() {
        pl[m_off + i * 8..m_off + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in t.into_iter().enumerate() {
        pl[o_off + i * 8..o_off + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    pl
}

#[test]
fn decodes_sheets_viewports_annotations_resources_and_loss_codes() {
    let layout = RecordHeaderLayout::V200;
    let root_addr = 0x1000_u64;
    let mut body = Vec::new();

    // Preview user-data record (TDMD:dprv JPEG).
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        root_addr,
        [0; 16],
        &build_tdmd_preview(*b"gepj", TINY_JPEG),
    ));
    // Name list (shared with layer, viewport, worksheet, saved view, hatch).
    body.extend_from_slice(&build_name_list_v200(&[
        (10, "Sheet A"),
        (11, "Front View"),
        (12, "Saved Isometric"),
        (13, "Steel Hatch"),
        (14, "Schedule"),
        (40, "Callout"),
    ]));
    // Font table with repeating font code (32) to verify 0-based index lookup.
    body.extend_from_slice(&build_record(
        layout,
        74,
        0,
        0,
        root_addr,
        [0; 16],
        &build_font_table(&[(32, "First Font"), (32, "Second Font")]),
    ));
    // Callout record format (type 47) with nonzero flags_hi=3 and byte skip != field count.
    let (p47, p48) = build_callout_format_and_instance(40, "Callout note", [12.5, 7.25], 3, 2);
    body.extend_from_slice(&build_record(
        layout,
        kind::RECORD_FORMAT,
        40,
        0,
        root_addr,
        [0; 16],
        &p47,
    ));
    // Styles: hatch (66), dashed line type (96), gradient (120), tile (108), text style (109).
    let mut hatch_pl = vec![0_u8; 8 + 60];
    hatch_pl[6..8].copy_from_slice(&1_u16.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout,
        kind::HATCH,
        13,
        0,
        root_addr,
        [0; 16],
        &hatch_pl,
    ));
    // Anonymous thumbnail (type 119 under hatch with ref_num=0) -> ThumbnailsSkipped.
    let mut thumb_pl = vec![0_u8; 160];
    thumb_pl[0x48..0x4c].copy_from_slice(b" gnp");
    thumb_pl.extend_from_slice(TINY_PNG);
    body.extend_from_slice(&build_record(
        layout,
        kind::BITMAP_FILL,
        0,
        0,
        0x2000,
        [0; 16],
        &thumb_pl,
    ));
    push_end(&mut body, layout, 0x2000);

    let mut lt_pl = vec![0_u8; 274];
    lt_pl[7] = 3;
    lt_pl[16] = 1;
    lt_pl[17] = 2;
    lt_pl[18..26].copy_from_slice(&10.0_f64.to_le_bytes());
    lt_pl[26..34].copy_from_slice(&5.0_f64.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE_TYPE,
        0,
        0,
        root_addr,
        [0; 16],
        &lt_pl,
    ));
    let mut grad_pl = vec![0_u8; 4 + 24 * 2];
    grad_pl[2..4].copy_from_slice(&2_u16.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout,
        kind::GRADIENT,
        0,
        0,
        root_addr,
        [0; 16],
        &grad_pl,
    ));
    body.extend_from_slice(&build_record(
        layout,
        108,
        0,
        0,
        root_addr,
        [0; 16],
        &[0_u8; 42],
    ));
    let mut ts_pl = vec![0_u8; 24];
    ts_pl[8..16].copy_from_slice(&(12.0_f64 / 72.0).to_le_bytes());
    body.extend_from_slice(&build_record(layout, 109, 0, 0, root_addr, [0; 16], &ts_pl));

    // Shader bitmap container (type 93) with embedded type 119 PNG.
    body.extend_from_slice(&build_record(layout, 93, 0, 0, root_addr, [0; 16], &[]));
    let mut shader_img = vec![0_u8; 0x9a];
    shader_img[0x48..0x4c].copy_from_slice(b" gnp");
    shader_img.extend_from_slice(TINY_PNG);
    body.extend_from_slice(&build_record(
        layout,
        kind::BITMAP_FILL,
        0,
        0,
        0x3000,
        [0; 16],
        &shader_img,
    ));
    push_end(&mut body, layout, 0x3000);

    // Saved view (49) wrapping view (43).
    body.extend_from_slice(&build_record(
        layout,
        kind::SAVED_VIEW,
        12,
        0,
        root_addr,
        [0; 16],
        &[0_u8; 4],
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::VIEW,
        0,
        0,
        0x4000,
        [0; 16],
        &[0_u8; 8],
    ));
    push_end(&mut body, layout, 0x4000);

    // Worksheet (18) + placement (56) + subrow (60).
    body.extend_from_slice(&build_record(
        layout,
        kind::WORKSHEET,
        14,
        0,
        root_addr,
        [0; 16],
        &build_worksheet_payload_v232(),
    ));
    let mut ws_place = vec![0_u8; 0x40];
    ws_place[0x3c..0x40].copy_from_slice(&14_u32.to_le_bytes());
    body.extend_from_slice(&build_record(
        layout, 56, 0, 0, root_addr, [0; 16], &ws_place,
    ));
    let mut ws_sub = vec![0_u8; 0x40];
    ws_sub[0x3c..0x3e].copy_from_slice(&3_u16.to_le_bytes());
    ws_sub[0x3e..0x40].copy_from_slice(&2_u16.to_le_bytes());
    body.extend_from_slice(&build_record(layout, 60, 0, 0, root_addr, [0; 16], &ws_sub));

    // Sheet layer (31) owning viewport (122), anno text (10), crop/section groups, dims (63), callout (86), bitmap (14).
    body.extend_from_slice(&build_record(
        layout,
        kind::LAYER,
        10,
        0,
        root_addr,
        [0; 16],
        &build_sheet_layer_payload_v232("Sheet A", "Floor Plan", "L1", [100.0, 0.0, 0.0, 200.0]),
    ));
    let sheet_addr = 0x5000_u64;
    let front_vm = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0];
    body.extend_from_slice(&build_record(
        layout,
        kind::VIEWPORT,
        11,
        0,
        sheet_addr,
        [0; 16],
        &build_viewport_payload_v232("Front Caption", 50.0, front_vm, &[(10, 0)], &[(2, -1)]),
    ));
    let vp_addr = 0x5100_u64;
    // Annotation group tagged by grandchild type 76 raw "onna".
    body.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        0,
        0,
        vp_addr,
        [0; 16],
        &[2, 0, 0, 0],
    ));
    let anno_addr = 0x5110_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        anno_addr,
        [0; 16],
        b"onna",
    ));
    // Multi-run rotated Unicode text pointing at font index 1 ("Second Font"), v_align=4 (approx baseline).
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        anno_addr,
        [0; 16],
        &build_text_payload_v232(&TextFixture {
            text: "A\rB",
            x: 17.25,
            y: 41.5,
            angle_deg: 12.5,
            v_align: 4,
            h_align: 3,
            font_idx: 1,
            size_pt: 12.0,
            run_count: 2,
            include_chars: true,
        }),
    ));
    push_end(&mut body, layout, anno_addr);
    // Crop group with geometry child -> ViewportCurvesPending.
    body.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        0,
        0,
        vp_addr,
        [0; 16],
        &[2, 0, 0, 0],
    ));
    let crop_addr = 0x5120_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        crop_addr,
        [0; 16],
        b"porc",
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        0,
        0,
        crop_addr,
        [0; 16],
        &[0; 16],
    ));
    push_end(&mut body, layout, crop_addr);
    // Section cut group -> ViewDerivation::Section with one exact 2D line curve.
    body.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        0,
        0,
        vp_addr,
        [0; 16],
        &[2, 0, 0, 0],
    ));
    let sect_addr = 0x5130_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        sect_addr,
        [0; 16],
        b"hcsc",
    ));
    let mut sect_line = [0_u8; 0x3c];
    sect_line[0x18..0x20].copy_from_slice(&10.0_f64.to_le_bytes()); // y1
    sect_line[0x20..0x28].copy_from_slice(&20.0_f64.to_le_bytes()); // x1
    sect_line[0x28..0x30].copy_from_slice(&10.0_f64.to_le_bytes()); // y2
    sect_line[0x30..0x38].copy_from_slice(&60.0_f64.to_le_bytes()); // x2
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        0,
        0,
        sect_addr,
        [0; 16],
        &sect_line,
    ));
    push_end(&mut body, layout, sect_addr);
    push_end(&mut body, layout, vp_addr);

    // Missing-character text record -> TextUnavailable.
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        sheet_addr,
        [0; 16],
        &build_text_payload_v232(&TextFixture {
            text: "Ghost",
            x: 0.0,
            y: 0.0,
            angle_deg: 0.0,
            v_align: 1,
            h_align: 1,
            font_idx: 0,
            size_pt: 12.0,
            run_count: 1,
            include_chars: false,
        }),
    ));
    // Constrained horizontal linear dimension with differing X and Y -> projects onto X axis (41.5, not hypot).
    body.extend_from_slice(&build_record(
        layout,
        kind::DIMENSION,
        0,
        0,
        sheet_addr,
        [0; 16],
        &build_dim_payload_v232(0, 5.5, 3.25, 47.0, 11.75, [1.0, 0.0]),
    ));
    let dim_addr = 0x5200_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        dim_addr,
        [0; 16],
        &build_text_payload_v232(&TextFixture {
            text: "41,5",
            x: 25.0,
            y: 5.0,
            angle_deg: 0.0,
            v_align: 1,
            h_align: 2,
            font_idx: 0,
            size_pt: 10.0,
            run_count: 1,
            include_chars: true,
        }),
    ));
    push_end(&mut body, layout, dim_addr);
    // Angular dimension (no negated / line_directions) + child text.
    body.extend_from_slice(&build_record(
        layout,
        kind::DIMENSION,
        0,
        0,
        sheet_addr,
        [0; 16],
        &build_dim_payload_v232(5, 40.0, 0.0, 0.0, 40.0, [0.0, 1.0]),
    ));
    let ang_addr = 0x5210_u64;
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        ang_addr,
        [0; 16],
        &build_text_payload_v232(&TextFixture {
            text: "90°",
            x: 10.0,
            y: 10.0,
            angle_deg: 0.0,
            v_align: 1,
            h_align: 1,
            font_idx: 0,
            size_pt: 10.0,
            run_count: 1,
            include_chars: true,
        }),
    ));
    push_end(&mut body, layout, ang_addr);
    // Unsupported dimension kind=99 -> LayoutUnsupported, sibling records remain intact.
    body.extend_from_slice(&build_record(
        layout,
        kind::DIMENSION,
        0,
        0,
        sheet_addr,
        [0; 16],
        &build_dim_payload_v232(99, 0.0, 0.0, 1.0, 1.0, [1.0, 0.0]),
    ));
    // Callout PIO (86) with real placement transform + child instance (48).
    body.extend_from_slice(&build_record(
        layout,
        kind::PLUG_IN_OBJECT,
        0,
        0,
        sheet_addr,
        [0; 16],
        &build_pio86_payload_v232([20.0, 10.0, 0.0]),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECORD,
        0,
        0,
        0x5300,
        [0; 16],
        &p48,
    ));
    push_end(&mut body, layout, 0x5300);
    // Placed bitmap (14) with 16-byte dexa chunk before PNG signature.
    let mut bmp_pl = vec![0_u8; 320];
    for (i, v) in [20.0_f64, 0.0, 0.0, 30.0].into_iter().enumerate() {
        bmp_pl[0x18 + i * 8..0x18 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    let id_m = [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    for (i, v) in id_m.into_iter().enumerate() {
        bmp_pl[0x3c + i * 8..0x3c + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    bmp_pl.extend_from_slice(b"\x00\x00\x00\x0cdexa\x00\x00\x00\x18\x00\x00\x00\x00");
    bmp_pl.extend_from_slice(TINY_PNG);
    body.extend_from_slice(&build_record(
        layout, 14, 0, 0, sheet_addr, [0; 16], &bmp_pl,
    ));
    push_end(&mut body, layout, sheet_addr);
    push_end(&mut body, layout, root_addr);

    let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let file = build_vwx(&VwxFixtureSpec {
        version_banner: "VW24.0.0 VW32.1.0",
        format_version: 232,
        doc_header_override: Some(&doc_hdr),
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    let decoded = decode_bytes(&file);
    let ir = decoded.ir();

    // Preview + shader bitmap + placed bitmap = 3 assets (anonymous thumbnail skipped).
    assert_eq!(ir.model.assets.len(), 3);
    assert!(ir
        .model
        .assets
        .iter()
        .any(|a| a.id.as_str() == "vwx:document:asset#preview"));

    // Sheet and viewport drawings.
    assert_eq!(ir.model.drawings.len(), 2);
    let sheet = ir
        .model
        .drawings
        .iter()
        .find(|d| matches!(d.definition, DrawingDefinition::Sheet(_)))
        .expect("sheet emitted");
    assert_eq!(sheet.name.as_deref(), Some("Sheet A"));
    if let DrawingDefinition::Sheet(s) = &sheet.definition {
        assert!(s.size.is_none());
        assert_eq!(s.items.len(), 1);
    }
    let vp = ir
        .model
        .drawings
        .iter()
        .find(|d| matches!(d.definition, DrawingDefinition::View(_)))
        .expect("viewport emitted");
    if let DrawingDefinition::View(v) = &vp.definition {
        assert_eq!(
            v.caption
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("Front Caption")
        );
        assert!((v.scale.unwrap().get() - 0.02).abs() < 1e-9);
        assert!(matches!(v.derivation, Some(ViewDerivation::Section { .. })));
        let dir = *v.direction.unwrap().as_raw();
        let xdir = *v.x_direction.unwrap().as_raw();
        assert!((dir[1] + 1.0).abs() < 1e-9);
        assert!((xdir[0] - 1.0).abs() < 1e-9);
    }

    // Text placed on viewport via anno group, normalized LF, font index 1, right/baseline anchor.
    let text_ann = ir
        .model
        .pmi
        .iter()
        .find(|p| match &p.definition {
            PmiDefinition::Presentation(pr) => {
                matches!(pr.form, Some(PresentationForm::Note))
                    && pr.text.as_deref() == Some("A\nB")
            }
            _ => false,
        })
        .expect("viewport text emitted");
    if let PmiDefinition::Presentation(pr) = &text_ann.definition {
        assert!(matches!(pr.placement, Some(Placement::Drawing { .. })));
        let anchor = pr.anchor.unwrap();
        assert_eq!(anchor.horizontal, HorizontalAnchor::Right);
        assert_eq!(anchor.vertical, VerticalAnchor::Baseline);
        assert_eq!(
            pr.text_style
                .as_ref()
                .and_then(|s| s.font_family.as_deref()),
            Some("Second Font")
        );
    }

    // Constrained linear dimension projects onto horizontal axis (41.5, not diagonal 42.3615).
    assert!(ir.model.pmi.iter().any(|p| match &p.definition {
        PmiDefinition::Dimension(d) => {
            d.dimension == PmiDimensionKind::Linear
                && d.literal_nominal().is_some_and(|v| {
                    v.quantity == PmiQuantity::Length && (v.value.get() - 41.5).abs() < 1e-6
                })
        }
        _ => false,
    }));
    assert!(ir.model.pmi.iter().any(|p| match &p.definition {
        PmiDefinition::Dimension(d) => {
            d.dimension == PmiDimensionKind::Angular
                && d.literal_nominal().is_some_and(|v| {
                    v.quantity == PmiQuantity::Angle
                        && (v.value.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-6
                })
        }
        _ => false,
    }));

    // Callout leader with type 86 placement transform applied.
    assert!(ir.model.pmi.iter().any(|p| match &p.definition {
        PmiDefinition::Presentation(pr) => {
            matches!(&pr.form, Some(PresentationForm::Leader { path }) if path.len() == 1)
                && matches!(
                    &pr.placement,
                    Some(Placement::Drawing { at: Some(at), .. })
                        if (at.get()[0] - 20.0).abs() < 1e-6 && (at.get()[1] - 10.0).abs() < 1e-6
                )
                && pr.text.as_deref() == Some("Callout note")
        }
        _ => false,
    }));

    // Native arenas for saved views, styles, and worksheets.
    let ns = ir
        .native
        .namespace_any("vwx")
        .expect("vwx native namespace");
    assert!(ns.arenas().contains_key("saved_views"));
    assert!(ns.arenas().contains_key("styles"));
    let ws_arena = ns.arenas().get("worksheets").expect("worksheets arena");
    let ws_rec = ws_arena
        .iter()
        .find(|r| {
            r.fields().ok().is_some_and(|f| {
                f.get("kind").and_then(serde_json::Value::as_str) == Some("worksheet")
            })
        })
        .expect("worksheet summary");
    let ws_fields = ws_rec.fields().expect("worksheet fields");
    assert_eq!(
        ws_fields
            .get("text_cells")
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    assert_eq!(
        ws_fields
            .get("number_cells")
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    assert_eq!(
        ws_fields
            .get("formula_cells")
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    assert_eq!(
        ws_fields
            .get("db_row_cells")
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );

    // Every sheets loss code emitted and validated cleanly.
    let losses = &decoded.report().losses;
    for code in [
        VwxLossCode::ViewportCurvesPending,
        VwxLossCode::TextUnavailable,
        VwxLossCode::TextStylePartial,
        VwxLossCode::DimensionPartial,
        VwxLossCode::CalloutPartial,
        VwxLossCode::SavedViewsNative,
        VwxLossCode::StylesNative,
        VwxLossCode::WorksheetsNative,
        VwxLossCode::ThumbnailsSkipped,
        VwxLossCode::LayoutUnsupported,
    ] {
        assert!(
            losses.iter().any(|l| code.matches(l)),
            "expected loss code {code:?} in {losses:?}"
        );
    }

    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validation runs");
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.severity != cadmpeg_ir::report::Severity::Error),
        "IR validation failed: {:?}",
        report.findings
    );
}

#[test]
fn emits_preview_unavailable_when_document_lacks_preview() {
    let layout = RecordHeaderLayout::V200;
    let mut body = Vec::new();
    push_end(&mut body, layout, 0x1000);
    let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let file = build_vwx(&VwxFixtureSpec {
        version_banner: "VW24.0.0 VW32.1.0",
        format_version: 232,
        doc_header_override: Some(&doc_hdr),
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    let decoded = decode_bytes(&file);
    assert!(decoded.ir().model.assets.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| VwxLossCode::PreviewUnavailable.matches(l)));
}

#[test]
fn rejects_corrupt_dashed_linetype_degenerate_dim_axis_and_zero_origin_callout() {
    let layout = RecordHeaderLayout::V200;
    let root_addr = 0x1000_u64;
    let mut body = Vec::new();
    body.extend_from_slice(&build_name_list_v200(&[(10, "Sheet"), (40, "Callout")]));
    // Truncated dashed line type (len=34 != 274) -> RecordDamaged.
    let mut bad_lt = vec![0_u8; 34];
    bad_lt[7] = 3;
    bad_lt[17] = 2;
    body.extend_from_slice(&build_record(
        layout,
        kind::LINE_TYPE,
        0,
        0,
        root_addr,
        [0; 16],
        &bad_lt,
    ));
    // Corrupt font table -> RecordDamaged.
    body.extend_from_slice(&build_record(
        layout,
        74,
        0,
        0,
        root_addr,
        [0; 16],
        &[1, 0, 0, 0],
    ));
    // Callout format and instance with (0,0) leader placeholder.
    let (p47, p48) = build_callout_format_and_instance(40, "Zero leader", [0.0, 0.0], 0, 0);
    body.extend_from_slice(&build_record(
        layout,
        kind::RECORD_FORMAT,
        40,
        0,
        root_addr,
        [0; 16],
        &p47,
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::LAYER,
        10,
        0,
        root_addr,
        [0; 16],
        &build_sheet_layer_payload_v232("Sheet", "", "", [100.0, 0.0, 0.0, 200.0]),
    ));
    let sheet_addr = 0x2000_u64;
    // Constrained linear dimension with degenerate (0,0) axis -> nominal omitted.
    body.extend_from_slice(&build_record(
        layout,
        kind::DIMENSION,
        0,
        0,
        sheet_addr,
        [0; 16],
        &build_dim_payload_v232(0, 5.5, 3.25, 47.0, 11.75, [0.0, 0.0]),
    ));
    // Viewport with mismatched visibility tail length -> RecordDamaged (not silent drop).
    let front_vm = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0];
    let mut bad_vp = build_viewport_payload_v232("Bad", 50.0, front_vm, &[(10, 0)], &[]);
    bad_vp.push(0);
    body.extend_from_slice(&build_record(
        layout,
        kind::VIEWPORT,
        0,
        0,
        sheet_addr,
        [0; 16],
        &bad_vp,
    ));
    // Zero-origin callout -> Note form with placement at [20, 10].
    body.extend_from_slice(&build_record(
        layout,
        kind::PLUG_IN_OBJECT,
        0,
        0,
        sheet_addr,
        [0; 16],
        &build_pio86_payload_v232([20.0, 10.0, 0.0]),
    ));
    body.extend_from_slice(&build_record(
        layout,
        kind::RECORD,
        0,
        0,
        0x2100,
        [0; 16],
        &p48,
    ));
    push_end(&mut body, layout, 0x2100);
    push_end(&mut body, layout, sheet_addr);
    push_end(&mut body, layout, root_addr);

    let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let file = build_vwx(&VwxFixtureSpec {
        version_banner: "VW24.0.0 VW32.1.0",
        format_version: 232,
        doc_header_override: Some(&doc_hdr),
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    let decoded = decode_bytes(&file);
    let ir = decoded.ir();
    assert!(ir.model.pmi.iter().any(|p| matches!(
        &p.definition,
        PmiDefinition::Dimension(d) if d.literal_nominal().is_none()
    )));
    assert!(ir.model.pmi.iter().any(|p| matches!(
        &p.definition,
        PmiDefinition::Presentation(pr)
            if matches!(pr.form, Some(PresentationForm::Note))
                && pr.text.as_deref() == Some("Zero leader")
                && matches!(
                    &pr.placement,
                    Some(Placement::Drawing { at: Some(at), .. })
                        if (at.get()[0] - 20.0).abs() < 1e-6 && (at.get()[1] - 10.0).abs() < 1e-6
                )
    )));
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| VwxLossCode::RecordDamaged.matches(l) && l.message.contains("font table")));
    assert!(losses
        .iter()
        .any(|l| VwxLossCode::RecordDamaged.matches(l) && l.message.contains("viewport")));
    assert!(losses
        .iter()
        .any(|l| VwxLossCode::RecordDamaged.matches(l) && l.message.contains("style, worksheet")));
}

#[test]
fn text_style_109_validates_exact_30_byte_length() {
    let layout = RecordHeaderLayout::V200;
    let root_addr = 0x1000_u64;
    let mut body = Vec::new();
    let mut valid_109 = vec![0_u8; 30];
    valid_109[8..16].copy_from_slice(&0.5_f64.to_le_bytes());
    let short_109 = vec![0_u8; 29];
    let long_109 = vec![0_u8; 31];
    body.extend_from_slice(&build_record(
        layout, 109, 1, 0, root_addr, [0; 16], &valid_109,
    ));
    body.extend_from_slice(&build_record(
        layout, 109, 2, 0, root_addr, [0; 16], &short_109,
    ));
    body.extend_from_slice(&build_record(
        layout, 109, 3, 0, root_addr, [0; 16], &long_109,
    ));
    push_end(&mut body, layout, root_addr);
    let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let file = build_vwx(&VwxFixtureSpec {
        version_banner: "VW24.0.0 VW32.1.0",
        format_version: 232,
        doc_header_override: Some(&doc_hdr),
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    let decoded = decode_bytes(&file);
    let ir = decoded.ir();
    let ns = ir
        .native
        .namespace_any("vwx")
        .expect("vwx native namespace");
    let styles_arena = ns.arenas().get("styles").expect("styles arena");
    let styles: Vec<_> = styles_arena
        .iter()
        .filter(|r| {
            r.fields().ok().is_some_and(|f| {
                f.get("kind").and_then(serde_json::Value::as_str) == Some("text_style")
            })
        })
        .collect();
    assert_eq!(styles.len(), 1);
    let fields = styles[0].fields().expect("text style fields");
    assert_eq!(
        fields.get("size_pt").and_then(serde_json::Value::as_f64),
        Some(36.0)
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| VwxLossCode::RecordDamaged.matches(l) && l.message.contains("style, worksheet")));
}

#[test]
fn nested_dimensions_collect_texts_linearly_and_charge_work_budget() {
    let layout = RecordHeaderLayout::V200;
    let chain = 2_000_usize;
    let mut body = Vec::new();
    for i in 0..chain {
        let parent = 0x1000_u64 + u64::try_from(i).unwrap();
        body.extend_from_slice(&build_record(
            layout,
            kind::DIMENSION,
            0,
            0,
            parent,
            [0; 16],
            &build_dim_payload_v232(0, 0.0, 0.0, 10.0, 0.0, [0.0, 1.0]),
        ));
    }
    let last_parent = 0x1000_u64 + u64::try_from(chain).unwrap();
    let text_pl = vec![0_u8; 0x100];
    body.extend_from_slice(&build_record(
        layout,
        kind::TEXT,
        0,
        0,
        last_parent,
        [0; 16],
        &text_pl,
    ));
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &body,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let tree = crate::records::RecordTree::parse(
        &ctx,
        view,
        layout,
        &cadmpeg_core::decode::WorkBudget::new(100_000),
    )
    .unwrap();
    let dim_indices: Vec<u32> = tree
        .iter()
        .filter(|r| r.rec_type() == kind::DIMENSION)
        .map(crate::records::Record::index)
        .collect();
    assert_eq!(dim_indices.len(), chain);
    let found = super::annotations::collect_dimension_texts(
        &tree,
        &dim_indices,
        &cadmpeg_core::decode::WorkBudget::new(20_000),
    );
    assert!(!found.capped);
    assert_eq!(found.consumed.len(), 1);
    let text_idx = u32::try_from(chain).unwrap();
    assert!(found.consumed.contains(&text_idx));
    assert_eq!(found.by_dim.get(&0).copied(), Some((Some(text_idx), 1)));
    // Tight budget stops cleanly.
    let found2 = super::annotations::collect_dimension_texts(
        &tree,
        &dim_indices,
        &cadmpeg_core::decode::WorkBudget::new(10),
    );
    assert!(found2.capped);
    ctx.finish_session().unwrap();
}
