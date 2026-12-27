// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::drawings::DrawingDefinition;

use crate::container::scan_bytes_ok;
use crate::drawing::{declares_drawing, scan, SheetRecord};
use crate::loss::CreoLossCode;
use crate::CreoCodec;

fn build_drw(version_line: &str, sections: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(version_line.as_bytes());
    out.extend_from_slice(b"\n#-END_OF_UGC_HEADER\n");
    for (name, payload) in sections {
        out.extend_from_slice(b"#\n#");
        out.extend_from_slice(name.as_bytes());
        out.push(b'\n');
        out.extend_from_slice(payload);
        out.push(b'\n');
    }
    out.extend_from_slice(b"#END_OF_UGC\n");
    out
}

fn format_info_payload(
    size_flag: u8,
    x_size: f64,
    y_size: f64,
    saved_unit: u8,
    format_name: &str,
    page_number: u8,
    sheet_name: Option<&str>,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\xe0\x00format_info\0\xe3\xe0\x01size_flag\0");
    out.push(size_flag);
    out.extend_from_slice(b"\xe0\x02x_size\0\xed");
    out.extend_from_slice(&x_size.to_be_bytes());
    out.extend_from_slice(b"\xe0\x02y_size\0\xed");
    out.extend_from_slice(&y_size.to_be_bytes());
    out.extend_from_slice(b"\xe0\x02saved_grid_step\0\x0f");
    out.extend_from_slice(b"\xe0\x01saved_unit\0");
    out.push(saved_unit);
    out.extend_from_slice(b"\xe0\x00p_dwg_fmt_grid\0\xe1");
    out.extend_from_slice(b"\xe0\nname\0\xf2");
    out.extend_from_slice(format_name.as_bytes());
    out.push(0);
    out.extend_from_slice(b"\xe0\x01page_number\0");
    out.push(page_number);
    out.extend_from_slice(b"\xe0\x02height\0\xed");
    out.extend_from_slice(&707.142_857_142_857_1_f64.to_be_bytes());
    out.extend_from_slice(b"\xe0\x02width\0\xed");
    out.extend_from_slice(&1000.0_f64.to_be_bytes());
    out.extend_from_slice(b"\xe0\x02draw_scale\0\xed");
    out.extend_from_slice(&(1000.0_f64 / 420.0_f64).to_be_bytes());
    out.extend_from_slice(b"\xe0\x01attributes\0\xf1\x00");
    if let Some(sheet_name) = sheet_name {
        out.extend_from_slice(b"\xe0\nsheet_name\0");
        out.extend_from_slice(sheet_name.as_bytes());
        out.push(0);
    }
    out
}

#[test]
fn declares_drawing_matches_only_drawing_header_token() {
    assert!(declares_drawing("#UGC:2 DRAWING 2033 1760"));
    assert!(declares_drawing("#UGC:1 DRAWING 1"));
    assert!(!declares_drawing("#UGC:2 ASSEMBLY 2033 1760"));
    assert!(!declares_drawing("#UGC:2 PART 2033 1760"));
    assert!(!declares_drawing("#UGC:2 PART/SHEETMETAL 2033 1760"));
    assert!(!declares_drawing(""));
}

#[test]
fn sheet_size_mm_converts_units_and_falls_back_to_screen_scale() {
    let mm = SheetRecord {
        offset: 0,
        format_name: None,
        page_number: Some(1),
        sheet_name: None,
        size_flag: 6,
        x_size: 420.0,
        y_size: 297.0,
        saved_unit: Some(0x0b),
        screen_width: None,
        screen_height: None,
        draw_scale: None,
    };
    assert_eq!(mm.size_mm(), Some((420.0, 297.0)));

    let inch = SheetRecord {
        x_size: 36.0,
        y_size: 22.5,
        saved_unit: Some(0x01),
        ..mm.clone()
    };
    assert_eq!(inch.size_mm(), Some((914.4, 571.5)));

    let screen = SheetRecord {
        saved_unit: Some(0x7f),
        screen_width: Some(1000.0),
        screen_height: Some(707.142_857_142_857_1),
        draw_scale: Some(1000.0 / 420.0),
        ..mm.clone()
    };
    let (w, h) = screen.size_mm().expect("screen scale fallback");
    assert!((w - 420.0).abs() < 1e-9);
    assert!((h - 297.0).abs() < 1e-9);

    let invalid = SheetRecord {
        x_size: 0.0,
        saved_unit: Some(0x0b),
        ..mm
    };
    assert_eq!(invalid.size_mm(), None);
}

#[test]
fn decode_drawing_transfers_sheet_template_and_excludes_internal_parts() {
    let models = b"\xe0\x00Models\0\xe2\xe0\nmodel_names\0\xf8\x01BRACKET.ASM\0";
    let objects = b"\xe0\x00Model_refs\0\xe2\xe0\x00p_objname\0\xe3\xe0\x01object_type\0\x01\xe0\nname\0BRACKET.ASM\0\
                    \xe0\x00p_objname\0\xe3\xe0\x01object_type\0\x02\xe0\nname\0FLANGE.PRT\0";
    let mut dwg = format_info_payload(6, 420.0, 297.0, 0x0b, "FMT_A3", 1, Some("Sheet 1"));
    dwg.extend_from_slice(
        b"\xe0\x00view_ptrs\0\xf8\x03\xf7\x05\xfb\xe3\xe0\x01id\0\x00\
          \xe0\nname\0overlay_view\0\xe0\x01page_id\0\x00\xe0\nmodel_name\0TOP.DRW\0",
    );
    let embedded = format_info_payload(11, 36.0, 22.5, 0x01, "INTERNAL_FRM", 1, Some("Internal"));
    let bytes = build_drw(
        "#UGC:2 DRAWING 2033 1760 805",
        &[
            ("Dwg_Models", models),
            ("Dwg_Objects", objects),
            ("DwgData", &dwg),
            ("DwgDataIntPrt10", &embedded),
        ],
    );

    let decoded = CreoCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("drawing should decode");
    let root = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("root product definition");
    assert_eq!(root.kind, None);

    let drawings = &decoded.ir().model.drawings;
    assert_eq!(drawings.len(), 3);
    let template = drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Template(t) => Some((d, t)),
            _ => None,
        })
        .expect("template record");
    assert_eq!(template.0.name.as_deref(), Some("FMT_A3"));
    let size = template.1.size.expect("template sheet size");
    assert!((size.width.get() - 420.0).abs() < 1e-9);
    assert!((size.height.get() - 297.0).abs() < 1e-9);

    let sheet = drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Sheet(s) => Some((d, s)),
            _ => None,
        })
        .expect("sheet record");
    assert_eq!(sheet.0.name.as_deref(), Some("Sheet 1"));
    assert_eq!(sheet.1.size, None);
    assert_eq!(sheet.1.template.as_ref(), Some(&template.0.id));

    let set = drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Set(s) => Some(s),
            _ => None,
        })
        .expect("drawing set");
    assert_eq!(set.sheets.len(), 1);
    assert_eq!(set.sheets[0].sheet, sheet.0.id);
    assert_eq!(
        set.sheets[0]
            .number
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("1")
    );

    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::DrawingReferencedModelsExternal.kind()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::DrawingViewsNotTransferred.kind()));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::DrawingContentNotTransferred.kind()));

    let scan = scan_bytes_ok(bytes.as_slice());
    let scanned = scan.drawing.as_ref().expect("drawing scan");
    assert_eq!(scanned.sheets.len(), 1);
    assert_eq!(scanned.referenced_models.len(), 2);
    assert_eq!(
        scanned
            .view_arrays
            .iter()
            .map(|array| array.declared)
            .collect::<Vec<_>>(),
        [3]
    );
    assert_eq!(
        scanned.view_arrays[0]
            .first_view
            .as_ref()
            .and_then(|v| v.name.as_deref()),
        Some("overlay_view")
    );
}

#[test]
fn empty_drawing_charges_content_not_transferred() {
    let bytes = build_drw("#UGC:2 DRAWING 2033 1760", &[]);
    let decoded = CreoCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("empty drawing should decode");
    let root = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("root product definition");
    assert_eq!(root.kind, None);
    assert!(decoded.ir().model.drawings.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::DrawingContentNotTransferred.kind()));
}

#[test]
fn scan_reads_model_names_from_dwg_models_payload() {
    let payload = b"\xe0\x00Models\0\xe2\xe0\nmodel_names\0\xf8\x01PART_A.PRT\0";
    let drawing = scan([("Dwg_Models", 100, payload.as_slice())]).expect("drawing scan");
    assert_eq!(drawing.referenced_models.len(), 1);
    assert_eq!(drawing.referenced_models[0].name, "PART_A.PRT");
}
