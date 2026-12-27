// SPDX-License-Identifier: Apache-2.0
//! Synthetic `.CATDrawing` classification, inspection, and structure tests.

use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::drawings::{DrawingDefinition, ProjectionAngle};
use cadmpeg_ir::report::Severity;

use crate::loss::CatiaLossCode;
use crate::test_support::test_container::{framed_container_declaration, outer_package_catpart};
use crate::test_support::test_feature_tree::{stream_with_catalog_values, ValuedEntity};
use crate::variant::Variant;
use crate::{classify_v5_document, CatiaCodec, V5DocumentKind};

const CATALOG: [&str; 36] = [
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "DrwDrawing",
    "DrwStandard",
    "DrwFormat",
    "Sheet",
    "View",
    "ViewMakeUp",
    "ViewName",
    "LENGTH",
    "Real",
    "ANGLE",
    "String",
    "DrwText",
    "SheetList",
    "FormatSheet",
    "FormatWidth",
    "FormatHeight",
    "FormatName",
    "StandardName",
    "Scale",
    "ProjectionMethod",
    "ViewList",
    "ViewMU",
    "X",
    "Y",
    "Angle",
    "Type",
    "Lock",
    "HiddenLinesMode",
    "Prefix",
    "PrefixRef",
    "A0 ISO",
    "Front view",
];

fn framed_declaration_payload(entries: &[(&str, &str, [u32; 4])]) -> Vec<u8> {
    let mut data = Vec::new();
    for (ordinal, (class_name, base_class, uuid)) in entries.iter().enumerate() {
        data.extend(framed_container_declaration(
            [0x01, 0x00, 0x03, 0x00],
            u32::try_from(ordinal + 1).expect("ordinal"),
            class_name,
            base_class,
            *uuid,
        ));
    }
    data
}

fn synthetic_outer_v5(streams: &[(&str, &[u8])]) -> Vec<u8> {
    outer_package_catpart(streams)
}

fn tag(name: &str) -> u8 {
    let ordinal = CATALOG
        .iter()
        .position(|entry| *entry == name)
        .expect("drawing test catalog entry");
    0x34 + u8::try_from(ordinal).expect("drawing catalog ordinal")
}

fn entity_tok(id: u32) -> u8 {
    0x81 + u8::try_from(id).expect("drawing entity id")
}

fn prefix(class: &str) -> Vec<u8> {
    vec![0x00, 0x00, tag(class), tag("")]
}

fn prop_header(name: &str, kind: u8) -> Vec<u8> {
    vec![tag(name), 0x82, 0xe8, 0x00, kind, tag("")]
}

fn prop_int(name: &str, value: u32) -> Vec<u8> {
    let mut bytes = prop_header(name, 0x1c);
    bytes.push(0x81 + u8::try_from(value).expect("small int"));
    bytes.push(0xfe);
    bytes
}

fn prop_real(name: &str, value: f64) -> Vec<u8> {
    let mut bytes = prop_header(name, 0x07);
    bytes.push(0xe6);
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes.push(0xfe);
    bytes
}

fn prop_text(name: &str, entry: &str) -> Vec<u8> {
    let mut bytes = prop_header(name, 0x12);
    bytes.push(tag(entry));
    bytes.push(0xfe);
    bytes
}

fn value_real(value: f64, kind: u8, class: &str) -> Vec<u8> {
    let mut bytes = vec![0x84, 0x81 + kind, 0x81, tag(class), 0xe6];
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes.extend([0x81, 0x49]);
    bytes
}

fn entity_list(field: &str, members: &[u32]) -> Vec<u8> {
    let total = u32::try_from(members.len() + 1).expect("len");
    let mut bytes = vec![tag(field), entity_tok(total), 0x81];
    for &id in members {
        bytes.extend([entity_tok(id), 0x81]);
    }
    bytes.extend([entity_tok(0), 0x81]);
    bytes
}

fn synthetic_drawing_payload(include_missing_view: bool, include_text: bool) -> Vec<u8> {
    let mut view_list = vec![6];
    if include_missing_view {
        view_list.push(19);
    }
    let mut drawing_payload = entity_list("SheetList", &[5]);
    drawing_payload.push(0xfe);

    let mut sheet_payload = vec![tag("FormatSheet"), entity_tok(2)];
    sheet_payload.extend(entity_list("ViewList", &view_list));
    sheet_payload.extend(entity_list("ViewMU", &[7]));
    sheet_payload.push(0xfe);

    let mut sheet_value = prop_real("Scale", 0.5);
    sheet_value.extend(prop_int("ProjectionMethod", 0));

    let mut view_value = prop_int("Type", 1);
    view_value.extend(prop_int("Lock", 0));
    view_value.extend(prop_int("HiddenLinesMode", 1));

    let mut records = vec![
        ValuedEntity {
            entity_id: 1,
            prefix: prefix("DrwDrawing"),
            payload: drawing_payload,
            value: Vec::new(),
            suffix: Vec::new(),
        },
        ValuedEntity {
            entity_id: 2,
            prefix: prefix("DrwFormat"),
            payload: vec![
                tag("FormatWidth"),
                entity_tok(3),
                tag("FormatHeight"),
                entity_tok(4),
                0xfe,
            ],
            value: prop_text("FormatName", "A0 ISO"),
            suffix: Vec::new(),
        },
        ValuedEntity {
            entity_id: 3,
            prefix: prefix("LENGTH"),
            payload: vec![0xfe],
            value: vec![0xfe],
            suffix: value_real(1_189_000.0, 0x15, "LENGTH"),
        },
        ValuedEntity {
            entity_id: 4,
            prefix: prefix("LENGTH"),
            payload: vec![0xfe],
            value: vec![0xfe],
            suffix: value_real(841_000.0, 0x15, "LENGTH"),
        },
        ValuedEntity {
            entity_id: 5,
            prefix: prefix("Sheet"),
            payload: sheet_payload,
            value: sheet_value,
            suffix: Vec::new(),
        },
        ValuedEntity {
            entity_id: 6,
            prefix: prefix("View"),
            payload: vec![tag("ViewName"), entity_tok(12), 0xfe],
            value: view_value,
            suffix: Vec::new(),
        },
        ValuedEntity {
            entity_id: 7,
            prefix: prefix("ViewMakeUp"),
            payload: vec![
                tag("X"),
                entity_tok(8),
                tag("Y"),
                entity_tok(9),
                tag("View"),
                entity_tok(6),
                tag("Scale"),
                entity_tok(10),
                tag("Angle"),
                entity_tok(11),
                0xfe,
            ],
            value: Vec::new(),
            suffix: Vec::new(),
        },
        ValuedEntity {
            entity_id: 8,
            prefix: prefix("Real"),
            payload: vec![0xfe],
            value: vec![0xfe],
            suffix: value_real(150.5, 0x07, "Real"),
        },
        ValuedEntity {
            entity_id: 9,
            prefix: prefix("Real"),
            payload: vec![0xfe],
            value: vec![0xfe],
            suffix: value_real(220.25, 0x07, "Real"),
        },
        ValuedEntity {
            entity_id: 10,
            prefix: prefix("Real"),
            payload: vec![0xfe],
            value: vec![0xfe],
            suffix: value_real(2.0, 0x07, "Real"),
        },
        ValuedEntity {
            entity_id: 11,
            prefix: prefix("ANGLE"),
            payload: vec![0xfe],
            value: vec![0xfe],
            suffix: value_real(0.5, 0x15, "ANGLE"),
        },
        ValuedEntity {
            entity_id: 12,
            prefix: prefix("ViewName"),
            payload: vec![0xfe],
            value: prop_text("PrefixRef", "Front view"),
            suffix: Vec::new(),
        },
    ];
    if include_text {
        records.push(ValuedEntity {
            entity_id: 13,
            prefix: prefix("DrwText"),
            payload: vec![0xfe],
            value: Vec::new(),
            suffix: Vec::new(),
        });
    }
    let mut data = framed_declaration_payload(&[
        ("CATDrwCont", "CATFeatCont", [9, 0, 0, 1]),
        ("CGMGeom", "CATContainer", [9, 0, 0, 2]),
    ]);
    data.extend(stream_with_catalog_values(&records, &CATALOG));
    synthetic_outer_v5(&[("Data", &data)])
}

#[test]
fn catdrwcont_outranks_cgmgeom_while_catprtcont_remains_part() {
    let drawing = synthetic_drawing_payload(false, false);
    assert_eq!(classify_v5_document(&drawing), V5DocumentKind::CatDrawing);
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&CatiaCodec, &drawing),
        Confidence::High
    );

    let part_data = framed_declaration_payload(&[
        ("CATPrtCont", "CATFeatCont", [9, 0, 1, 1]),
        ("CATDrwCont", "CATFeatCont", [9, 0, 1, 2]),
        ("CGMGeom", "CATContainer", [9, 0, 1, 3]),
    ]);
    let part = synthetic_outer_v5(&[("Data", &part_data)]);
    assert_eq!(classify_v5_document(&part), V5DocumentKind::CatPart);
}

#[test]
fn synthetic_drawing_transfers_set_sheet_and_view_without_blocking_losses() {
    let bytes = synthetic_drawing_payload(false, true);
    let scan = crate::test_support::scan_service(bytes.clone());
    assert_eq!(scan.document_kind, V5DocumentKind::CatDrawing);
    assert_eq!(scan.variant, Variant::NoGeometryStore);

    let summary = CatiaCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect drawing");
    assert!(summary
        .losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::DrawingContentNotTransferred.kind()));
    assert!(summary
        .losses
        .iter()
        .all(|loss| loss.code != CatiaLossCode::SourceNonPartDocumentKind.kind()));

    let decoded = CatiaCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode drawing");
    crate::test_support::assert_neutral_valid(decoded.ir());
    let losses = &decoded.report().losses;
    assert!(
        losses
            .iter()
            .filter(|loss| loss.severity == Severity::Blocking)
            .count()
            == 0,
        "unexpected blocking losses: {losses:?}"
    );
    assert!(losses
        .iter()
        .all(|loss| loss.code != CatiaLossCode::SourceDialectUnverified.kind()));
    assert!(losses
        .iter()
        .all(|loss| loss.code != CatiaLossCode::SourceNonPartDocumentKind.kind()));
    assert!(losses
        .iter()
        .all(|loss| loss.code != CatiaLossCode::HistoryModelingScopeUnresolved.kind()));
    assert!(losses
        .iter()
        .all(|loss| loss.code != CatiaLossCode::GeometryBrepAbsent.kind()));
    assert!(losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::DrawingContentNotTransferred.kind()));

    let drawings = &decoded.ir().model.drawings;
    assert_eq!(drawings.len(), 3);
    let set = drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Set(set) => Some(set),
            _ => None,
        })
        .expect("drawing set");
    assert_eq!(set.sheets.len(), 1);
    let sheet = drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Sheet(sheet) => Some(sheet),
            _ => None,
        })
        .expect("drawing sheet");
    let size = sheet.size.expect("sheet size");
    assert!((size.width.get() - 1189.0).abs() < 1e-6);
    assert!((size.height.get() - 841.0).abs() < 1e-6);
    assert_eq!(
        sheet.scale.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(0.5)
    );
    assert_eq!(sheet.projection, Some(ProjectionAngle::First));
    assert_eq!(sheet.items.len(), 1);
    let placed = &sheet.items[0];
    let pos = placed.position.expect("view position");
    assert!((pos.get()[0] - 150.5).abs() < 1e-6);
    assert!((pos.get()[1] - 220.25).abs() < 1e-6);
    assert_eq!(
        placed.rotation.map(cadmpeg_ir::scalar::Angle::get),
        Some(0.5)
    );

    let view_record = drawings
        .iter()
        .find(|d| d.id == placed.drawing)
        .expect("view drawing");
    assert_eq!(view_record.name.as_deref(), Some("Front view"));
    let DrawingDefinition::View(view) = &view_record.definition else {
        panic!("expected View definition");
    };
    assert_eq!(
        view.scale.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(2.0)
    );
}

#[test]
fn unresolved_view_charges_drawing_records_unread() {
    let bytes = synthetic_drawing_payload(true, false);
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode drawing with missing view");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::DrawingRecordsUnread.kind()));
}

#[test]
fn drawing_container_without_drawing_graph_charges_non_part_document_kind() {
    let data = framed_declaration_payload(&[("CATDrwCont", "CATFeatCont", [9, 0, 2, 1])]);
    let bytes = synthetic_outer_v5(&[("Data", &data)]);
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode empty drawing container");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::SourceNonPartDocumentKind.kind()));
}
