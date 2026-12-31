// SPDX-License-Identifier: Apache-2.0
//! Synthetic stream unit tests for drawing sheet, view, curve, text, layer,
//! clip, template, and bitmap decoding.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    CurveSource, CurveVisibility, DrawingCurveGeometry, DrawingDefinition, ScaleFrom,
    ViewDerivation,
};
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiDefinition, PresentationForm, VerticalAnchor,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::SourceMeta;

use super::super::emit;
use super::super::structure::Structure;
use super::super::tree::SegmentTree;
use crate::dialect::Grammar;
use crate::loss::EdrawingsLossCode;

fn push_pstr(buf: &mut Vec<u8>, s: &str) {
    buf.push(u8::try_from(s.len()).expect("short string"));
    buf.extend_from_slice(s.as_bytes());
}

fn push_open(buf: &mut Vec<u8>, name: &str) {
    buf.push(b'(');
    push_pstr(buf, name);
}

fn push_close(buf: &mut Vec<u8>) {
    buf.push(b')');
}

fn push_user_option(buf: &mut Vec<u8>, text: &str) {
    buf.push(b'U');
    buf.extend_from_slice(
        &u16::try_from(text.len())
            .expect("short option")
            .to_le_bytes(),
    );
    buf.extend_from_slice(text.as_bytes());
}

fn push_pt(buf: &mut Vec<u8>, x: f32, y: f32, z: f32) {
    buf.extend_from_slice(&x.to_le_bytes());
    buf.extend_from_slice(&y.to_le_bytes());
    buf.extend_from_slice(&z.to_le_bytes());
}

fn push_matrix(buf: &mut Vec<u8>, m: [f32; 12]) {
    buf.push(b'%');
    for v in m {
        buf.extend_from_slice(&v.to_le_bytes());
    }
}

fn push_colour(buf: &mut Vec<u8>, mask: u8, rgb: [u8; 3]) {
    buf.push(b'~');
    buf.push(mask);
    buf.extend_from_slice(&rgb);
}

fn push_line_weight(buf: &mut Vec<u8>, w: f32) {
    buf.push(b'=');
    buf.extend_from_slice(&w.to_le_bytes());
}

fn push_line_pattern_name(buf: &mut Vec<u8>, name: &str) {
    buf.push(b'-');
    buf.push(0xff);
    push_pstr(buf, name);
}

fn push_font(buf: &mut Vec<u8>, family: &str, size_m: f32) {
    buf.push(b'F');
    buf.push(0x03); // mask: names + size
    buf.push(0x03);
    push_pstr(buf, family);
    buf.extend_from_slice(&size_m.to_le_bytes());
    buf.push(6);
}

fn push_text(buf: &mut Vec<u8>, encoding: u8, anchor: [f32; 3], bytes: &[u8]) {
    buf.push(b'x');
    push_pt(buf, anchor[0], anchor[1], anchor[2]);
    buf.push(encoding);
    buf.push(u8::try_from(bytes.len()).expect("short text"));
    buf.extend_from_slice(bytes);
    buf.push(0);
}

fn push_text_with_region(
    buf: &mut Vec<u8>,
    encoding: u8,
    anchor: [f32; 3],
    bytes: &[u8],
    p1: [f32; 3],
) {
    buf.push(b'x');
    push_pt(buf, anchor[0], anchor[1], anchor[2]);
    buf.push(encoding);
    buf.push(u8::try_from(bytes.len()).expect("short text"));
    buf.extend_from_slice(bytes);
    buf.push(1);
    buf.push(0);
    buf.push(2);
    push_pt(buf, anchor[0], anchor[1], anchor[2]);
    push_pt(buf, p1[0], p1[1], p1[2]);
}

fn push_clip_rect(buf: &mut Vec<u8>, x0: f32, y0: f32, x1: f32, y1: f32) {
    buf.push(b'O');
    buf.push(0x05);
    buf.extend_from_slice(&5_u32.to_le_bytes());
    push_pt(buf, x0, y0, 0.0);
    push_pt(buf, x1, y0, 0.0);
    push_pt(buf, x1, y1, 0.0);
    push_pt(buf, x0, y1, 0.0);
    push_pt(buf, x0, y0, 0.0);
}

fn push_reopen(buf: &mut Vec<u8>, id: u32) {
    buf.push(b's');
    buf.extend_from_slice(&id.to_le_bytes());
}

fn decode_synthetic(bytes: &[u8]) -> (CadIr, Vec<LossNote>, bool) {
    let grammar = Grammar::new(19, 10);
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
        .expect("decode context");
    let tree = SegmentTree::collect(&ctx, view, grammar).unwrap();
    assert!(tree.stop.is_none(), "valid synthetic HSF: {:?}", tree.stop);
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let classification = crate::dialect::classify(None);
    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(classification.matched),
        BTreeMap::new(),
    ));
    let mut claimed = super::super::tree::ClaimedSide::default();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let transferred = emit::emit(
        &ctx,
        &emit::EmitInputs {
            tree: &tree,
            structure: &structure,
            materials_xml: None,
        },
        &mut ir,
        &mut claimed,
        &mut losses,
        &mut given_up,
    )
    .expect("emit succeeds");
    ir.finalize();
    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("validate succeeds");
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.severity != cadmpeg_ir::report::Severity::Error),
        "validation errors: {:?}",
        report.findings
    );
    (ir, losses, transferred)
}

fn has_loss(losses: &[LossNote], code: EdrawingsLossCode) -> bool {
    losses.iter().any(|l| l.code == code.kind())
}

#[test]
fn decodes_all_curve_kinds_preserving_exact_geometry() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_user_option(&mut s, "fit width=0.210,fit height=0.297,name=`Sheet A`");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_matrix(
        &mut s,
        [2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.1, 0.05, 0.0],
    );
    push_open(&mut s, "layer-1");
    push_open(&mut s, "sub0");
    push_line_weight(&mut s, 2.0);
    push_colour(&mut s, 0x02, [255, 0, 0]);
    push_line_pattern_name(&mut s, "edw-dashed");
    push_close(&mut s);
    s.push(b'q');
    push_close(&mut s);
    push_open(&mut s, "hole markers");
    push_open(&mut s, "axis0");
    push_close(&mut s);
    s.push(b'q');
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);

    push_reopen(&mut s, 0);
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.01, 0.0, 0.0);
    s.push(b'L');
    s.extend_from_slice(&3_u32.to_le_bytes());
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.01, 0.01, 0.0);
    push_pt(&mut s, 0.02, 0.0, 0.0);
    s.push(b'G');
    s.extend_from_slice(&3_u32.to_le_bytes());
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.02, 0.0, 0.0);
    push_pt(&mut s, 0.01, 0.02, 0.0);
    s.push(b'C');
    push_pt(&mut s, 0.01, 0.0, 0.0);
    push_pt(&mut s, 0.0, 0.01, 0.0);
    push_pt(&mut s, -0.01, 0.0, 0.0);
    s.push(0);
    s.push(b'c');
    push_pt(&mut s, 0.01, 0.0, 0.0);
    push_pt(&mut s, 0.0, 0.01, 0.0);
    push_pt(&mut s, -0.01, 0.0, 0.0);
    s.push(0);
    s.push(b'E');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.02, 0.0, 0.0);
    push_pt(&mut s, 0.0, 0.01, 0.0);
    s.push(b'e');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.02, 0.0, 0.0);
    push_pt(&mut s, 0.0, 0.01, 0.0);
    s.extend_from_slice(&0.0_f32.to_le_bytes());
    s.extend_from_slice(&0.25_f32.to_le_bytes());
    s.push(b'N');
    s.push(0x02);
    s.push(2);
    s.extend_from_slice(&3_u32.to_le_bytes());
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.01, 0.02, 0.0);
    push_pt(&mut s, 0.02, 0.0, 0.0);
    for k in [0.0_f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        s.extend_from_slice(&k.to_le_bytes());
    }
    s.push(0x10);
    s.extend_from_slice(&0x1000_u16.to_le_bytes());
    s.extend_from_slice(&5_u32.to_le_bytes());
    s.extend_from_slice(&2_u32.to_le_bytes());
    s.extend_from_slice(&3_u32.to_le_bytes());
    for v in [0.0_f32, 0.0, 0.01, 0.0, 0.0, 0.01, 0.01, 0.02, 0.02, 0.01] {
        s.extend_from_slice(&v.to_le_bytes());
    }
    s.push(0x10);
    s.extend_from_slice(&0x1001_u16.to_le_bytes());
    s.extend_from_slice(&2_u32.to_le_bytes());
    s.extend_from_slice(&2_u32.to_le_bytes());
    s.push(1);
    for b in [0.0_f32, 0.0, 0.05, 0.05] {
        s.extend_from_slice(&b.to_le_bytes());
    }
    s.extend_from_slice(&8_u32.to_le_bytes());
    s.extend_from_slice(&4_u32.to_le_bytes());
    s.extend_from_slice(&0x0000_ffff_u32.to_le_bytes());
    s.push(b'X');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_close(&mut s);

    push_reopen(&mut s, 1);
    s.push(b'l');
    push_pt(&mut s, 0.0, -0.01, 0.0);
    push_pt(&mut s, 0.0, 0.01, 0.0);
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, transferred) = decode_synthetic(&s);
    assert!(transferred);
    assert!(!has_loss(&losses, EdrawingsLossCode::ModelNoGeometry));
    assert!(has_loss(
        &losses,
        EdrawingsLossCode::DrawingsSheetSizeAssumed
    ));
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsStyleDropped));
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped));

    let sheet = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Sheet(s) => Some(s),
            _ => None,
        })
        .expect("sheet emitted");
    let size = sheet.size.expect("sheet size");
    assert!((size.width.get() - 297.0).abs() < 1e-6);
    assert!((size.height.get() - 210.0).abs() < 1e-6);

    let view = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::View(v) => Some(v.as_ref()),
            _ => None,
        })
        .expect("view emitted");
    assert_eq!(
        view.scale.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(2.0)
    );
    assert_eq!(view.scale_from, Some(ScaleFrom::Own));
    assert_eq!(view.curves.len(), 12);
    assert!(matches!(
        view.curves[0].geometry,
        DrawingCurveGeometry::Line { .. }
    ));
    assert_eq!(view.curves[0].visibility, Some(CurveVisibility::Hidden));
    assert!(matches!(
        view.curves[1].geometry,
        DrawingCurveGeometry::Polyline { .. }
    ));
    assert!(matches!(
        view.curves[2].geometry,
        DrawingCurveGeometry::Polyline { .. }
    ));
    assert!(
        matches!(view.curves[3].geometry, DrawingCurveGeometry::Circle { radius, .. } if (radius.get() - 10.0).abs() < 1e-4)
    );
    assert!(matches!(
        view.curves[4].geometry,
        DrawingCurveGeometry::Arc { .. }
    ));
    assert!(matches!(
        view.curves[5].geometry,
        DrawingCurveGeometry::Ellipse { range: None, .. }
    ));
    assert!(matches!(
        view.curves[6].geometry,
        DrawingCurveGeometry::Ellipse { range: Some(_), .. }
    ));
    assert!(matches!(
        view.curves[7].geometry,
        DrawingCurveGeometry::Nurbs { .. }
    ));
    assert!(matches!(
        view.curves[8].geometry,
        DrawingCurveGeometry::Line { .. }
    ));
    assert!(matches!(
        view.curves[9].geometry,
        DrawingCurveGeometry::Polyline { .. }
    ));
    assert!(
        matches!(view.curves[10].geometry, DrawingCurveGeometry::Line { end, .. } if (end.as_raw()[0] - 50.0).abs() < 0.01)
    );
    assert_eq!(view.curves[11].source, Some(CurveSource::CenterLine));

    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "edrawings.curve_style"
            && a.values.get(1) == Some(&Some(AttributeValue::String("#ff0000".to_owned())))
    }));
}

#[test]
fn preserves_unicode_texts_orders_sheets_clips_and_rejects_bad_utf8() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet1");
    push_open(&mut s, "borderview0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer10");
    s.push(0x0c);
    s.push(0);
    s.extend_from_slice(&1_u32.to_le_bytes());
    s.extend_from_slice(&[255, 255, 255]);
    push_open(&mut s, "text0");
    s.push(0x08);
    s.push(0x02);
    s.push(0);
    push_font(&mut s, "sans-test", 0.003);
    s.push(b'*');
    s.push(0xa5);
    push_close(&mut s);
    s.push(b'q');
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "view0");
    push_open(&mut s, "3dmodel");
    push_clip_rect(&mut s, 0.01, 0.02, 0.11, 0.07);
    push_close(&mut s);
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer10");
    s.push(b'l');
    push_pt(&mut s, 0.02, 0.03, 0.0);
    push_pt(&mut s, 0.08, 0.03, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);

    push_open(&mut s, "sheet0");
    push_user_option(&mut s, "fit width=0.200,fit height=0.300");
    push_open(&mut s, "textures");
    push_open(&mut s, "perview");
    push_open(&mut s, "view0");
    s.push(b't');
    push_pstr(&mut s, "tn0");
    push_pstr(&mut s, "vt0");
    s.extend_from_slice(&0_u16.to_le_bytes());
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer-1");
    push_open(&mut s, "hyperlink0");
    push_user_option(&mut s, "viewlink=sheet0/view1,geometrylink=2dmodel");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "view1");
    push_open(&mut s, "3dmodel");
    s.push(b'O');
    s.push(0x05);
    s.extend_from_slice(&4_u32.to_le_bytes());
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.04, 0.0, 0.0);
    push_pt(&mut s, 0.02, 0.03, 0.0);
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_close(&mut s);
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer-1");
    push_open(&mut s, "hyperlink2");
    push_user_option(&mut s, "viewlink=sheet0/view0,geometrylink=2dmodel");
    push_open(&mut s, "text2");
    push_font(&mut s, "sans-test", 0.005);
    push_close(&mut s);
    s.push(b'q'); // slot 2 -> "C" (unlabeled, must not shadow hyperlink1)
    push_close(&mut s);
    push_open(&mut s, "hyperlink1");
    push_user_option(&mut s, "viewlink=sheet0/view0,geometrylink=2dmodel");
    push_open(&mut s, "text1");
    push_font(&mut s, "sans-test", 0.005);
    push_close(&mut s);
    s.push(b'q');
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);

    push_reopen(&mut s, 0);
    push_text_with_region(
        &mut s,
        10,
        [0.01, 0.02, 0.0],
        "設計 42 mm".as_bytes(),
        [0.01, 0.05, 0.0],
    );
    let utf16_bytes: Vec<u8> = "45°".encode_utf16().flat_map(u16::to_le_bytes).collect();
    push_text(&mut s, 5, [0.02, 0.02, 0.0], &utf16_bytes);
    push_text(&mut s, 10, [0.03, 0.02, 0.0], &[0xff, 0xfe]);
    push_close(&mut s);

    push_reopen(&mut s, 1);
    push_text(&mut s, 10, [0.0, 0.0, 0.0], b"DETAIL A");
    push_close(&mut s);
    push_reopen(&mut s, 2);
    push_text(&mut s, 10, [0.0, 0.0, 0.0], b"C");
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, _) = decode_synthetic(&s);
    let set = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Set(set) => Some(set),
            _ => None,
        })
        .expect("set emitted");
    assert_eq!(set.sheets.len(), 2);
    let first_sheet = ir
        .model
        .drawings
        .iter()
        .find(|d| d.id == set.sheets[0].sheet)
        .expect("first sheet");
    assert!(matches!(&first_sheet.definition, DrawingDefinition::Sheet(sh) if sh.size.is_some()));
    assert!(set.sheets[0].number.is_none());

    let texts: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter_map(|p| match &p.definition {
            PmiDefinition::Presentation(pr) => Some(pr),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 4);
    let cjk = texts
        .iter()
        .find(|p| p.text.as_deref() == Some("設計 42 mm"))
        .expect("CJK text kept");
    assert_eq!(cjk.form, Some(PresentationForm::Note));
    assert_eq!(
        cjk.anchor.map(|a| (a.horizontal, a.vertical)),
        Some((HorizontalAnchor::Left, VerticalAnchor::Baseline))
    );
    let Some(Placement::Drawing {
        rotation: Some(rot),
        ..
    }) = cjk.placement
    else {
        panic!("expected rotated placement");
    };
    assert!((rot.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
    assert!(texts.iter().any(|p| p.text.as_deref() == Some("45°")));

    assert!(ir.model.drawings.iter().any(|d| matches!(
        &d.definition,
        DrawingDefinition::View(v) if matches!(v.derivation, Some(ViewDerivation::Detail { .. }))
    )));
    assert!(has_loss(
        &losses,
        EdrawingsLossCode::DrawingsDerivationAssumed
    ));

    assert!(has_loss(
        &losses,
        EdrawingsLossCode::DrawingsClipApproximated
    ));
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsBitmapMissing));
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped));
    assert!(ir
        .model
        .presentation_layers
        .iter()
        .any(|l| l.name == "layer10"));
}

const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4];

fn push_png(s: &mut Vec<u8>) {
    s.push(b'i');
    push_pt(s, 0.0, 0.0, 0.0);
    s.extend_from_slice(&0x82_u32.to_le_bytes());
    push_pstr(s, "logo");
    s.extend_from_slice(&1_u32.to_le_bytes());
    s.extend_from_slice(&1_u32.to_le_bytes());
    s.push(2);
    s.extend_from_slice(&u32::try_from(PNG.len()).unwrap().to_le_bytes());
    s.extend_from_slice(&PNG);
}

#[test]
fn embeds_png_image_asset_and_ignores_non_drawing_sheet() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "3dmodel");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);

    push_open(&mut s, "sheet1");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_png(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, _, transferred) = decode_synthetic(&s);
    assert!(transferred);
    assert_eq!(ir.model.assets.len(), 1);
    assert!(matches!(
        &ir.model.assets[0].content,
        AssetContent::Embedded { data } if data.as_bytes() == PNG
    ));
    let set = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Set(set) => Some(set),
            _ => None,
        })
        .expect("one drawing set");
    assert_eq!(set.sheets.len(), 1);
}

#[test]
fn combines_multiple_borderviews_into_one_template() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "borderview0");
    push_open(&mut s, "2dmodel");
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.1, 0.0, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "borderview1");
    push_open(&mut s, "2dmodel");
    s.push(b'l');
    push_pt(&mut s, 0.1, 0.0, 0.0);
    push_pt(&mut s, 0.1, 0.1, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, _, transferred) = decode_synthetic(&s);
    assert!(transferred);
    let template = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Template(t) => Some(t),
            _ => None,
        })
        .expect("combined template");
    assert_eq!(template.geometry.as_ref().unwrap().curves.len(), 2);
}

#[test]
fn rejects_leading_zero_sheet_names_and_leaves_set_sheet_number_empty() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_user_option(&mut s, "name=`FIRST`");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "sheet00");
    push_user_option(&mut s, "name=`SECOND`");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "sheet1");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "hyperlink0");
    push_user_option(&mut s, "viewlink=sheet0/view0");
    push_open(&mut s, "text0");
    push_close(&mut s);
    s.push(b'q');
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_reopen(&mut s, 0);
    push_text(&mut s, 10, [0.0, 0.0, 0.0], b"DETAIL");
    push_close(&mut s);
    s.push(b'z');

    let (ir, _, _) = decode_synthetic(&s);
    let set = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Set(set) => Some(set),
            _ => None,
        })
        .expect("set");
    assert_eq!(set.sheets.len(), 2);
    assert!(set.sheets.iter().all(|sh| sh.number.is_none()));
    let first_view_id = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Sheet(sh) if d.name.as_deref() == Some("FIRST") => {
                Some(sh.items[0].drawing.clone())
            }
            _ => None,
        })
        .expect("first view");
    let derived_of = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::View(v) => match &v.derivation {
                Some(ViewDerivation::Detail { of, .. }) => of.clone(),
                _ => None,
            },
            _ => None,
        })
        .expect("detail derivation");
    assert_eq!(derived_of, first_view_id);
}

#[test]
fn captures_hyperlink_label_only_from_hyperlink_segments() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "view1");
    push_open(&mut s, "2dmodel");
    push_user_option(&mut s, "viewlink=sheet0/view0");
    push_text(&mut s, 10, [0.0, 0.0, 0.0], b"DETAIL NOTE");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, _, _) = decode_synthetic(&s);
    assert!(ir.model.drawings.iter().all(|d| !matches!(
        &d.definition,
        DrawingDefinition::View(v) if v.derivation.is_some()
    )));
}

#[test]
fn bakes_mirrored_non_uniform_view_matrix_and_reports_loss() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_matrix(
        &mut s,
        [-1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.1, 0.05, 0.0],
    );
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 1.0, 0.0, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, _) = decode_synthetic(&s);
    let view = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::View(v) => Some(v.as_ref()),
            _ => None,
        })
        .expect("view");
    assert!(view.scale.is_none());
    assert!(matches!(
        view.curves.first().map(|c| &c.geometry),
        Some(DrawingCurveGeometry::Line { end, .. }) if (end.as_raw()[0] + 1000.0).abs() < 1e-6
    ));
    assert!(has_loss(
        &losses,
        EdrawingsLossCode::DrawingsViewTransformBaked
    ));
}

#[test]
fn reports_grid_in_reopened_drawing_segment() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "sub0");
    push_close(&mut s);
    s.push(b'q');
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_reopen(&mut s, 0);
    s.push(b'M');
    s.push(0);
    s.extend_from_slice(&2_u32.to_le_bytes());
    s.extend_from_slice(&2_u32.to_le_bytes());
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 1.0, 0.0, 0.0);
    push_pt(&mut s, 0.0, 1.0, 0.0);
    push_pt(&mut s, 1.0, 1.0, 0.0);
    push_close(&mut s);
    s.push(b'z');

    let (_, losses, _) = decode_synthetic(&s);
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsBitmapMissing));
}

#[test]
fn caps_zero_axis_poly_polyline_batch_via_decode_context() {
    let mut lengths = Vec::new();
    lengths.extend_from_slice(&16_000_000_u32.to_le_bytes());
    let batch = crate::hsf::walk::PolyPolyline {
        flags: 0x1502,
        point_count: 16_000_000,
        primitive_count: 1,
        dimensions: 0,
        lengths: &lengths,
        points: &[],
        leftovers: &[],
        point_quantization: None,
        leftover_quantization: None,
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let err = super::geometry::decode_poly_polyline_batch(
        &ctx,
        &batch,
        super::geometry::Affine2D::identity(),
    )
    .expect_err("zero-axis batch must hit ResourceLimit");
    assert!(
        matches!(err, cadmpeg_core::CodecError::ResourceLimit(_)),
        "expected ResourceLimit, got {err:?}"
    );

    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    s.push(0x10);
    s.extend_from_slice(&0x1001_u16.to_le_bytes());
    let total_points = 1_000_000_u32;
    let prim_count = total_points / 2;
    s.extend_from_slice(&total_points.to_le_bytes());
    for _ in 0..prim_count {
        s.extend_from_slice(&2_u32.to_le_bytes());
    }
    s.push(1);
    for b in [0.0_f32, 0.0, 1.0, 1.0] {
        s.extend_from_slice(&b.to_le_bytes());
    }
    s.extend_from_slice(&2_u32.to_le_bytes());
    let packed_len = 500_000_usize; // (1_000_000 * 2 * 2) / 8
    s.extend_from_slice(&u32::try_from(packed_len).unwrap().to_le_bytes());
    s.resize(s.len() + packed_len, 0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 16 * 1024 * 1024;
    let grammar = Grammar::new(19, 10);
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(&s, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, grammar).unwrap();
    assert!(tree.stop.is_none(), "valid synthetic HSF: {:?}", tree.stop);
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let classification = crate::dialect::classify(None);
    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(classification.matched),
        BTreeMap::new(),
    ));
    let mut claimed = super::super::tree::ClaimedSide::default();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let err = emit::emit(
        &ctx,
        &emit::EmitInputs {
            tree: &tree,
            structure: &structure,
            materials_xml: None,
        },
        &mut ir,
        &mut claimed,
        &mut losses,
        &mut given_up,
    )
    .expect_err("quantized batch must hit ResourceLimit");
    assert!(
        matches!(err, cadmpeg_core::CodecError::ResourceLimit(_)),
        "expected ResourceLimit, got {err:?}"
    );
}

#[test]
fn reports_layer_conflict_extra_view_matrix_and_unclassified_viewlink() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_matrix(
        &mut s,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.1, 0.0, 0.0],
    );
    push_matrix(
        &mut s,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.2, 0.0, 0.0],
    );
    push_open(&mut s, "layer10");
    push_user_option(&mut s, "curstate=on");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "sheet1");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer10");
    push_user_option(&mut s, "curstate=off");
    push_close(&mut s);
    push_open(&mut s, "hyperlink0");
    push_user_option(&mut s, "viewlink=sheet0/view0");
    push_open(&mut s, "text0");
    push_close(&mut s);
    s.push(b'q');
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_reopen(&mut s, 0);
    push_text(&mut s, 10, [0.0, 0.0, 0.0], b"VIEW X");
    push_close(&mut s);
    s.push(b'z');

    let (_, losses, _) = decode_synthetic(&s);
    assert!(has_loss(
        &losses,
        EdrawingsLossCode::StructurePlacementIgnored
    ));
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped));
    assert!(losses
        .iter()
        .any(|l| l.message.contains("layer") && l.message.contains("visibility")));
}

#[test]
fn keeps_curves_and_text_direction_in_mirrored_view() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_matrix(
        &mut s,
        [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0, 0.1, 0.05, 0.0],
    );
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.01, 0.0);
    push_pt(&mut s, 0.02, 0.01, 0.0);
    s.push(b'C');
    push_pt(&mut s, 0.01, 0.02, 0.0);
    push_pt(&mut s, 0.0, 0.03, 0.0);
    push_pt(&mut s, -0.01, 0.02, 0.0);
    s.push(0);
    s.push(b'c');
    push_pt(&mut s, 0.01, 0.0, 0.0);
    push_pt(&mut s, 0.0, 0.01, 0.0);
    push_pt(&mut s, -0.01, 0.0, 0.0);
    s.push(0);
    s.push(b'e');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.02, 0.0, 0.0);
    push_pt(&mut s, 0.0, 0.01, 0.0);
    s.extend_from_slice(&0.0_f32.to_le_bytes());
    s.extend_from_slice(&0.25_f32.to_le_bytes());
    push_text_with_region(&mut s, 10, [0.02, 0.03, 0.0], b"REG", [0.02, 0.05, 0.0]);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_open(&mut s, "sheet1");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_matrix(
        &mut s,
        [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.2, 0.04, 0.0],
    );
    push_text(&mut s, 10, [0.01, 0.02, 0.0], b"PLAIN");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, _) = decode_synthetic(&s);
    assert!(has_loss(
        &losses,
        EdrawingsLossCode::DrawingsViewTransformBaked
    ));
    assert!(!has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped));
    let view = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::View(v) if !v.curves.is_empty() => Some(v.as_ref()),
            _ => None,
        })
        .expect("mirrored view");
    assert_eq!(view.curves.len(), 4);
    assert!(matches!(
        view.curves[0].geometry,
        DrawingCurveGeometry::Line { start, end }
            if (start.as_raw()[1] + 10.0).abs() < 1e-4 && (end.as_raw()[1] + 10.0).abs() < 1e-4
    ));
    assert!(matches!(
        view.curves[1].geometry,
        DrawingCurveGeometry::Circle { center, radius }
            if (center.as_raw()[1] + 20.0).abs() < 1e-4 && (radius.get() - 10.0).abs() < 1e-4
    ));
    assert!(matches!(
        view.curves[2].geometry,
        DrawingCurveGeometry::Arc { start, middle, end, .. }
            if (start.as_raw()[0] - 10.0).abs() < 1e-4
                && (middle.as_raw()[1] + 10.0).abs() < 1e-4
                && (end.as_raw()[0] + 10.0).abs() < 1e-4
    ));
    assert!(matches!(
        view.curves[3].geometry,
        DrawingCurveGeometry::Ellipse {
            major,
            range: Some([r0, r1]),
            ..
        } if (major.get()[0] - 1.0).abs() < 1e-6
            && r0.get().abs() < 1e-6
            && (r1.get() + std::f64::consts::FRAC_PI_2).abs() < 1e-6
    ));
    let reg = ir
        .model
        .pmi
        .iter()
        .find_map(|p| match &p.definition {
            PmiDefinition::Presentation(pr) if pr.text.as_deref() == Some("REG") => Some(pr),
            _ => None,
        })
        .expect("REG text");
    let Some(Placement::Drawing {
        at: Some(reg_at),
        rotation: Some(reg_rot),
        ..
    }) = reg.placement
    else {
        panic!("expected positioned rotated REG text: {:?}", reg.placement);
    };
    assert!((reg_at.as_raw()[0] - 20.0).abs() < 1e-4);
    assert!((reg_at.as_raw()[1] + 30.0).abs() < 1e-4);
    assert!((reg_rot.get() + std::f64::consts::FRAC_PI_2).abs() < 1e-6);

    let plain = ir
        .model
        .pmi
        .iter()
        .find_map(|p| match &p.definition {
            PmiDefinition::Presentation(pr) if pr.text.as_deref() == Some("PLAIN") => Some(pr),
            _ => None,
        })
        .expect("PLAIN text");
    let Some(Placement::Drawing {
        at: Some(plain_at),
        rotation: Some(plain_rot),
        ..
    }) = plain.placement
    else {
        panic!(
            "expected positioned rotated PLAIN text: {:?}",
            plain.placement
        );
    };
    assert!((plain_at.as_raw()[0] + 10.0).abs() < 1e-4);
    assert!((plain_at.as_raw()[1] - 20.0).abs() < 1e-4);
    assert!((plain_rot.get().abs() - std::f64::consts::PI).abs() < 1e-6);
}

#[test]
fn charges_drawing_entities_once_across_emit() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    for i in 0_u16..20 {
        let label = format!("T{i}");
        push_text(
            &mut s,
            10,
            [0.0, 0.01 * f32::from(i), 0.0],
            label.as_bytes(),
        );
    }
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 48;
    let grammar = Grammar::new(19, 10);
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(&s, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, grammar).unwrap();
    assert!(tree.stop.is_none());
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let classification = crate::dialect::classify(None);
    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(classification.matched),
        BTreeMap::new(),
    ));
    let mut claimed = super::super::tree::ClaimedSide::default();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let transferred = emit::emit(
        &ctx,
        &emit::EmitInputs {
            tree: &tree,
            structure: &structure,
            materials_xml: None,
        },
        &mut ir,
        &mut claimed,
        &mut losses,
        &mut given_up,
    )
    .expect("drawing should fit once within max_entities = 48");
    assert!(transferred);
    assert_eq!(ir.entity_count(), 24);
}

#[test]
fn counts_assumed_encoding_once_for_used_sheet_name_only() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    let opt = b"fit width=0.210,fit height=0.297,name=Caf\xe9";
    s.push(b'U');
    s.extend_from_slice(&u16::try_from(opt.len()).unwrap().to_le_bytes());
    s.extend_from_slice(opt);
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer1");
    let layer_opt = b"tag=\xe9,curstate=on";
    s.push(b'U');
    s.extend_from_slice(&u16::try_from(layer_opt.len()).unwrap().to_le_bytes());
    s.extend_from_slice(layer_opt);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (_, losses, transferred) = decode_synthetic(&s);
    assert!(transferred);
    let enc_loss = losses
        .iter()
        .find(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind())
        .expect("expected one encoding-assumed loss for sheet name");
    assert!(
        enc_loss.message.starts_with("1 "),
        "expected count 1, got: {}",
        enc_loss.message
    );
}

#[test]
fn a_view_with_parallel_axes_keeps_its_direction() {
    let decode = |matrix| {
        let mut s = Vec::new();
        push_open(&mut s, "sheet0");
        push_open(&mut s, "view0");
        push_open(&mut s, "3dmodel");
        push_matrix(&mut s, matrix);
        push_close(&mut s);
        push_open(&mut s, "2dmodel");
        push_close(&mut s);
        push_close(&mut s);
        push_close(&mut s);
        s.push(b'z');
        let (ir, losses, _) = decode_synthetic(&s);
        let axes = ir
            .model
            .drawings
            .iter()
            .find_map(|drawing| match &drawing.definition {
                DrawingDefinition::View(view) => Some((
                    view.direction.as_ref().map(|v| *v.as_raw()),
                    view.x_direction.as_ref().map(|v| *v.as_raw()),
                )),
                _ => None,
            })
            .expect("one view");
        let charged = has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped);
        (axes, charged)
    };
    let square = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let parallel = [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let direction = Some([0.0, 0.0, 1.0]);
    assert_eq!(decode(square), ((direction, Some([1.0, 0.0, 0.0])), false));
    assert_eq!(decode(parallel), ((direction, None), true));
}

#[test]
fn a_poly_polyline_part_without_a_line_is_charged() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    s.push(0x10);
    s.extend_from_slice(&0x1000_u16.to_le_bytes());
    for count in [4_u32, 2, 2] {
        s.extend_from_slice(&count.to_le_bytes());
    }
    for value in [0.0_f32, 0.0, 0.01, 0.0, 0.02, 0.02, 0.02, 0.02] {
        s.extend_from_slice(&value.to_le_bytes());
    }
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');
    let (ir, losses, _) = decode_synthetic(&s);
    let curves = ir
        .model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::View(view) => Some(view.curves.len()),
            _ => None,
        });
    assert_eq!(curves, Some(1));
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped));
}

#[test]
fn a_3d_view_keeps_its_first_matrix_and_charges_another() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "3dmodel");
    push_matrix(
        &mut s,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
    );
    push_matrix(
        &mut s,
        [0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    );
    push_close(&mut s);
    push_open(&mut s, "2dmodel");
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');
    let (ir, losses, _) = decode_synthetic(&s);
    let direction = ir
        .model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::View(view) => view.direction.as_ref().map(|v| *v.as_raw()),
            _ => None,
        });
    assert_eq!(direction, Some([0.0, 0.0, 1.0]));
    assert!(has_loss(
        &losses,
        EdrawingsLossCode::StructurePlacementIgnored
    ));
}

#[test]
fn sheared_large_scale_nested_transform_rejects_circle_as_non_uniform() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    let scale_1e38 = [
        1.0e38_f32, 0.0, 0.0, 0.0, 1.0e38_f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ];
    let shear_1e3 = [
        1.0e3_f32, 0.0, 0.0, 0.6e3_f32, 0.8e3_f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ];
    for i in 0..4 {
        push_open(&mut s, &format!("s{i}"));
        push_matrix(&mut s, scale_1e38);
    }
    push_open(&mut s, "leaf");
    push_matrix(&mut s, shear_1e3);
    s.push(b'C');
    push_pt(&mut s, 1.0e-35, 0.0, 0.0);
    push_pt(&mut s, 0.0, 1.0e-35, 0.0);
    push_pt(&mut s, -1.0e-35, 0.0, 0.0);
    s.push(0);
    for _ in 0..5 {
        push_close(&mut s);
    }
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, _) = decode_synthetic(&s);
    let view = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::View(v) => Some(v.as_ref()),
            _ => None,
        })
        .expect("view");
    assert!(
        view.curves.is_empty(),
        "sheared large-scale transform must reject circle, got {:?}",
        view.curves
    );
    assert!(has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped));
}

#[test]
fn an_image_below_an_overflowing_2d_matrix_product_is_kept() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    for i in 0..9 {
        push_open(&mut s, &format!("s{i}"));
        push_matrix(
            &mut s,
            [
                1.0e38, 0.0, 0.0, 0.0, 1.0e38, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
            ],
        );
    }
    push_png(&mut s);
    for _ in 0..12 {
        push_close(&mut s);
    }
    s.push(b'z');

    let (ir, losses, _) = decode_synthetic(&s);
    assert_eq!(ir.model.assets.len(), 1);
    assert!(!has_loss(&losses, EdrawingsLossCode::DrawingsItemDropped));
}

#[test]
fn nested_2d_drawing_transforms_preserve_canceling_terms() {
    let big = 32_768.0_f32 * 32_768.0;
    let big_sq = big * big;
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "outer");
    push_matrix(
        &mut s,
        [
            big, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, -big_sq, 0.0, 0.0,
        ],
    );
    push_open(&mut s, "inner");
    push_matrix(
        &mut s,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, big, 1.0, 0.0],
    );
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.0, 1.0, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, _, _) = decode_synthetic(&s);
    let view = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::View(v) => Some(v.as_ref()),
            _ => None,
        })
        .expect("view");
    let Some(DrawingCurveGeometry::Line { start, .. }) = view.curves.first().map(|c| &c.geometry)
    else {
        panic!("expected decoded line");
    };
    assert!(
        (start.as_raw()[0] - 1000.0).abs() < 1.0e-6,
        "expected canceling translation to keep 1000 mm, got {}",
        start.as_raw()[0]
    );
}

#[test]
fn nested_2d_segment_keeps_first_matrix_and_charges_extra() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "inner");
    push_matrix(
        &mut s,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0],
    );
    push_matrix(
        &mut s,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 0.0, 0.0],
    );
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.0, 1.0, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, _) = decode_synthetic(&s);
    let view = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::View(v) => Some(v.as_ref()),
            _ => None,
        })
        .expect("view");
    let Some(DrawingCurveGeometry::Line { start, .. }) = view.curves.first().map(|c| &c.geometry)
    else {
        panic!("expected decoded line");
    };
    assert!(
        (start.as_raw()[0] - 1000.0).abs() < 1.0e-6,
        "expected first matrix translation 1000 mm, got {}",
        start.as_raw()[0]
    );
    assert!(has_loss(
        &losses,
        EdrawingsLossCode::StructurePlacementIgnored
    ));
}

#[test]
fn resolves_drawing_layer_names_and_skips_empty_placeholders() {
    let push_wide_opt = |out: &mut Vec<u8>, text: &str| {
        let units: Vec<u16> = text.encode_utf16().collect();
        out.push(0x16);
        out.extend_from_slice(&u16::try_from(units.len()).unwrap().to_le_bytes());
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    };
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer-1");
    push_close(&mut s);
    push_open(&mut s, "layer12345");
    push_user_option(&mut s, "openstate=`on`,curstate=`on`");
    push_wide_opt(&mut s, "layername=`DIM_LAYER`");
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.01, 0.0, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);

    push_open(&mut s, "sheet1");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer99999");
    push_user_option(&mut s, "openstate=`on`,curstate=`off`");
    push_wide_opt(&mut s, "layername=`DIM_LAYER`");
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.02, 0.0, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, transferred) = decode_synthetic(&s);
    assert!(transferred);
    assert_eq!(ir.model.presentation_layers.len(), 1);
    let layer = &ir.model.presentation_layers[0];
    assert_eq!(layer.name, "DIM_LAYER");
    assert_eq!(layer.visible, Some(true));
    assert_eq!(layer.items.len(), 2);
    assert!(ir.model.attributes.iter().any(|attr| {
        attr.name == "edrawings.curve_style"
            && attr
                .values
                .get(4)
                .and_then(Option::as_ref)
                .is_some_and(|v| {
                    matches!(v, cadmpeg_ir::attributes::AttributeValue::String(s) if s == "DIM_LAYER")
                })
    }));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::DrawingsStyleDropped.kind()
            && l.message.contains("visibility conflict")));
}

#[test]
fn charges_assumed_encoding_for_narrow_non_ascii_layername() {
    let mut s = Vec::new();
    push_open(&mut s, "sheet0");
    push_open(&mut s, "view0");
    push_open(&mut s, "2dmodel");
    push_open(&mut s, "layer42");
    let layer_opt = b"layername=Caf\xe9,curstate=on";
    s.push(b'U');
    s.extend_from_slice(&u16::try_from(layer_opt.len()).unwrap().to_le_bytes());
    s.extend_from_slice(layer_opt);
    s.push(b'l');
    push_pt(&mut s, 0.0, 0.0, 0.0);
    push_pt(&mut s, 0.01, 0.0, 0.0);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    push_close(&mut s);
    s.push(b'z');

    let (ir, losses, transferred) = decode_synthetic(&s);
    assert!(transferred);
    assert_eq!(ir.model.presentation_layers.len(), 1);
    assert_eq!(ir.model.presentation_layers[0].name, "Caf\u{00e9}");
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind()));
}

#[test]
fn colour_by_index_missing_or_oob_palette_reports_drawings_colour_unresolved() {
    for (with_map, mask, index, expect_loss) in [
        (false, 0x02_u8, 0_u8, true),
        (true, 0x08_u8, 5_u8, true),
        (false, 0x10_u8, 0_u8, false),
    ] {
        let mut s = Vec::new();
        push_open(&mut s, "sheet0");
        push_open(&mut s, "view0");
        push_open(&mut s, "2dmodel");
        if with_map {
            s.extend_from_slice(&[0x0c, 0, 1, 0, 0, 0, 255, 0, 0]);
        }
        s.extend_from_slice(&[8, mask, index]);
        s.push(b'l');
        push_pt(&mut s, 0.0, 0.0, 0.0);
        push_pt(&mut s, 0.01, 0.0, 0.0);
        push_close(&mut s);
        push_close(&mut s);
        push_close(&mut s);
        s.push(b'z');

        let (_, losses, transferred) = decode_synthetic(&s);
        assert!(transferred);
        let has_loss = losses.iter().any(|l| {
            l.code.namespace() == "edrawings" && l.code.local_code() == "drawings.colour-unresolved"
        });
        assert_eq!(
            has_loss, expect_loss,
            "with_map={with_map} mask={mask:#x} index={index}, losses={losses:?}"
        );
    }
}
