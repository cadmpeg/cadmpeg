// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit and integration tests for `IronCAD` 2D drawings (`.icd`).

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_container::property_set::{
    DOCUMENT_SUMMARY_INFORMATION as DOCUMENT_SUMMARY_FMTID, PID_CODE_PAGE, PID_DICTIONARY,
    PID_LOCALE, SUMMARY_INFORMATION as SUMMARY_FMTID,
    USER_DEFINED_PROPERTIES as USER_DEFINED_FMTID,
};
use cadmpeg_core::decode::{DecodeDepth, InspectOptions};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;

use crate::container::{
    CONTENTS, DOCUMENT_DATA, DRAWING_DATA, DRAWING_DOCUMENT, IC_DRAWING, SHEETS, VIEWS,
};
use crate::document_properties::{DOCUMENT_SUMMARY_INFORMATION, SUMMARY_INFORMATION};
use crate::loss::IronCadLossCode;
use crate::preview::PREVIEW;
use crate::test_support::{cfb_with_class, corpus, drawing_cfb, framed, name, scene_cfb};
use crate::IronCadCodec;

enum PropVal<'a> {
    I2(i16),
    I4(i32),
    Ui4(u32),
    Wstr(&'a str),
    Ansi(&'a str),
    FileTime(u64),
    DictUtf16(Vec<(u32, &'a str)>),
    DictAnsi(Vec<(u32, &'a str)>),
}

fn encode_utf16_counted(text: &str) -> Vec<u8> {
    let mut out = u32::try_from(text.encode_utf16().count() + 1)
        .unwrap()
        .to_le_bytes()
        .to_vec();
    out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    out
}

fn encode_ansi_counted(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = u32::try_from(bytes.len() + 1)
        .unwrap()
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(bytes);
    out.push(0);
    out
}

fn encode_prop(val: &PropVal<'_>) -> Vec<u8> {
    let typed = |kind: u16, data: &[u8]| {
        let mut out = kind.to_le_bytes().to_vec();
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        out
    };
    match val {
        PropVal::I2(v) => typed(0x0002, &v.to_le_bytes()),
        PropVal::I4(v) => typed(0x0003, &v.to_le_bytes()),
        PropVal::Ui4(v) => typed(0x0013, &v.to_le_bytes()),
        PropVal::Ansi(text) => typed(0x001e, &encode_ansi_counted(text)),
        PropVal::Wstr(text) => typed(0x001f, &encode_utf16_counted(text)),
        PropVal::FileTime(ticks) => typed(0x0040, &ticks.to_le_bytes()),
        PropVal::DictUtf16(entries) => {
            let mut out = u32::try_from(entries.len()).unwrap().to_le_bytes().to_vec();
            for (id, label) in entries {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&encode_utf16_counted(label));
                while !out.len().is_multiple_of(4) {
                    out.push(0);
                }
            }
            out
        }
        PropVal::DictAnsi(entries) => {
            let mut out = u32::try_from(entries.len()).unwrap().to_le_bytes().to_vec();
            for (id, label) in entries {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&encode_ansi_counted(label));
            }
            out
        }
    }
}

fn prop_section(props: &[(u32, PropVal<'_>)]) -> Vec<u8> {
    let table = 8 + 8 * props.len();
    let mut values = Vec::new();
    let mut entries = Vec::new();
    for (id, val) in props {
        entries.extend_from_slice(&id.to_le_bytes());
        entries.extend_from_slice(&u32::try_from(table + values.len()).unwrap().to_le_bytes());
        values.extend_from_slice(&encode_prop(val));
    }
    let mut out = u32::try_from(table + values.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(&u32::try_from(props.len()).unwrap().to_le_bytes());
    out.append(&mut entries);
    out.append(&mut values);
    out
}

fn prop_stream(sections: &[([u8; 16], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0xfe, 0xff, 0, 0, 0x0a, 0, 2, 0];
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&u32::try_from(sections.len()).unwrap().to_le_bytes());
    let mut offset = 28 + 20 * sections.len();
    for (fmtid, body) in sections {
        out.extend_from_slice(fmtid);
        out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        offset += body.len();
    }
    for (_, body) in sections {
        out.extend_from_slice(body);
    }
    out
}

fn bmp_24_1x1() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(58);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&58_u32.to_le_bytes()); // file_size
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    bytes.extend_from_slice(&54_u32.to_le_bytes()); // pixel_offset
    bytes.extend_from_slice(&40_u32.to_le_bytes()); // header_size
    bytes.extend_from_slice(&1_i32.to_le_bytes()); // width
    bytes.extend_from_slice(&1_i32.to_le_bytes()); // height
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // planes
    bytes.extend_from_slice(&24_u16.to_le_bytes()); // bit_count
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // compression
    bytes.extend_from_slice(&4_u32.to_le_bytes()); // image_size
    bytes.extend_from_slice(&2835_i32.to_le_bytes()); // x ppm
    bytes.extend_from_slice(&2835_i32.to_le_bytes()); // y ppm
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // colours_used
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // colours_important
    bytes.extend_from_slice(&[0x10, 0x20, 0x30, 0x00]); // 1 BGR pixel + pad
    bytes
}

fn unit_entry(scale: f64, label: &str, abbrev: &str, prec: &str) -> Vec<u8> {
    let mut out = scale.to_le_bytes().to_vec();
    out.extend_from_slice(&name(label));
    out.extend_from_slice(&name(abbrev));
    out.extend_from_slice(&name(prec));
    out
}

fn modern_mm_document_data() -> Vec<u8> {
    let mut out = vec![0_u8; 16];
    out.extend_from_slice(&unit_entry(0.001, "Millimeters", "mm", "0.00"));
    out.extend_from_slice(&unit_entry(
        std::f64::consts::PI / 180.0,
        "Degrees",
        "deg",
        "0.0",
    ));
    out.extend_from_slice(&unit_entry(1.0, "Centimeters", "cm", "0.00"));
    out.extend_from_slice(&unit_entry(1.0, "Kilograms", "kg", "0.00"));
    out
}

fn utf16le_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn synthetic_rich_icd() -> Vec<u8> {
    let summary = prop_stream(&[(
        SUMMARY_FMTID,
        prop_section(&[
            (PID_CODE_PAGE, PropVal::I2(1200)),
            (PID_LOCALE, PropVal::Ui4(1033)),
            (2, PropVal::Wstr("Bracket Assembly Drawing")),
            (3, PropVal::Wstr("Production Release")),
            (4, PropVal::Wstr("Alice Engineer")),
            (5, PropVal::Wstr("bracket, assembly")),
            (6, PropVal::Wstr("Rev B dimensions checked")),
            (7, PropVal::Wstr("ISO_A3.icd")),
            (8, PropVal::Wstr("Bob Reviewer")),
            (9, PropVal::Wstr("B")),
            (12, PropVal::FileTime(133_500_000_000_000_000)),
            (13, PropVal::FileTime(133_510_000_000_000_000)),
            (18, PropVal::Wstr("IRONCAD 2025")),
        ]),
    )]);
    let doc_summary = prop_stream(&[
        (
            DOCUMENT_SUMMARY_FMTID,
            prop_section(&[
                (PID_CODE_PAGE, PropVal::I2(1200)),
                (2, PropVal::Wstr("Manufacturing")),
                (14, PropVal::Wstr("Carol Lead")),
                (15, PropVal::Wstr("Acme Mechanical")),
            ]),
        ),
        (
            USER_DEFINED_FMTID,
            prop_section(&[
                (
                    PID_DICTIONARY,
                    PropVal::DictUtf16(vec![
                        (2, "Last Saved In"),
                        (3, "DocumentVersion"),
                        (4, "DrawingVersion"),
                        (5, "AppVersion"),
                        (6, "File Name"),
                        (7, "File Name With Full Path"),
                        (8, "ReferencedScene"),
                    ]),
                ),
                (PID_CODE_PAGE, PropVal::I2(1200)),
                (2, PropVal::Wstr("IRONCAD 27.0 (Build 19811)")),
                (3, PropVal::Wstr("2700")),
                (4, PropVal::Wstr("14")),
                (5, PropVal::Wstr("27.0.19811")),
                (6, PropVal::Wstr("Bracket_Assembly.icd")),
                (7, PropVal::Wstr(r"C:\CAD\Bracket_Assembly.icd")),
                (8, PropVal::Wstr(r"C:\CAD\Bracket_Assembly.ics")),
            ]),
        ),
    ]);

    let mut contents_raw = Vec::new();
    contents_raw.extend_from_slice(&[0x01, 0x00, 0x00, 0x00]);
    contents_raw.extend_from_slice(&utf16le_bytes("Sheet1"));
    contents_raw.extend_from_slice(&[0, 0, 0, 0]);
    contents_raw.extend_from_slice(&utf16le_bytes("Front View"));
    contents_raw.extend_from_slice(&[0, 0, 0, 0]);
    contents_raw.extend_from_slice(&utf16le_bytes("Isometric View"));
    contents_raw.extend_from_slice(&[0, 0, 0, 0]);
    contents_raw.extend_from_slice(&utf16le_bytes(r"C:\CAD\SubPart_Pin.ics"));
    contents_raw.extend_from_slice(&[0, 0]);
    let contents_framed = framed(&contents_raw);

    let doc_data = modern_mm_document_data();
    let preview = bmp_24_1x1();

    drawing_cfb(&[
        ("ICDrawing/Header", b"ICD-2D-HEADER"),
        ("ICDrawing/Sheets/Sheet1", b"\x01\x00"),
        ("ICDrawing/Sheets/Sheet2", b"\x02\x00"),
        ("ICDrawing/Views/Top View", b"\x03\x00"),
        (CONTENTS, &contents_framed),
        (DOCUMENT_DATA, &doc_data),
        (PREVIEW, &preview),
        (SUMMARY_INFORMATION, &summary),
        (DOCUMENT_SUMMARY_INFORMATION, &doc_summary),
    ])
}

#[test]
fn detects_icd_variants_and_classifies_dialect() {
    let with_drawing_clsid = drawing_cfb(&[(CONTENTS, b"data"), (DOCUMENT_DATA, b"doc")]);
    let with_icdrawing_storage = cfb_with_class([0; 16], &[("ICDrawing/Data", b"payload")]);
    let with_drawing_document =
        cfb_with_class([0; 16], &[(DRAWING_DOCUMENT, b"doc"), (CONTENTS, b"body")]);
    let with_scene_clsid_drawing_data =
        scene_cfb(&[(DRAWING_DATA, b"2d"), (DOCUMENT_DATA, b"doc")]);

    for (label, bytes) in [
        ("drawing_clsid", with_drawing_clsid),
        ("icdrawing_storage", with_icdrawing_storage),
        ("drawing_document", with_drawing_document),
        ("scene_clsid_drawing_data", with_scene_clsid_drawing_data),
    ] {
        assert_eq!(
            confidence(&IronCadCodec, &bytes),
            Confidence::High,
            "{label}"
        );
        let summary = IronCadCodec
            .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
            .unwrap_or_else(|err| panic!("{label}: inspect failed: {err}"));
        assert_eq!(summary.container_kind, ContainerKind::Cfb, "{label}");
        assert_eq!(
            summary
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            "ironcad:icd",
            "{label}"
        );
    }
}

#[test]
fn does_not_collide_with_other_ole2_cad_or_office_containers() {
    let zero = [0_u8; 16];
    let sw_part = cfb_with_class(
        zero,
        &[
            ("ISolidWorksInformation", b"sw"),
            ("Header2", b"h2"),
            ("Contents/Definition", b"def"),
        ],
    );
    let sw_drw = cfb_with_class(
        zero,
        &[
            ("Dwg/Dwg_Header", b"dwg"),
            ("SheetPreviews/SheetNames", b"Sheet1"),
            ("Contents/Definition", b"def"),
        ],
    );
    let inventor_idw = cfb_with_class(
        zero,
        &[
            ("RSeStorage/RSeSegInfo", b"inv"),
            ("RSeStorage/RSeDb", b"db"),
        ],
    );
    let alibre_part = cfb_with_class(zero, &[("Step", b"ISO-10303-21;"), ("SAB", b"acis")]);
    let solidedge_dft = cfb_with_class(
        zero,
        &[
            ("JSitesList", b"se"),
            ("PSMroots", b"roots"),
            ("JDraftViewerInfo/JDraftDocumentInfo", b"dft"),
        ],
    );
    let generic_office = cfb_with_class(
        zero,
        &[
            ("WordDocument", b"doc"),
            (CONTENTS, b"generic"),
            (SUMMARY_INFORMATION, b"sum"),
        ],
    );
    let bare_drawing_doc = cfb_with_class(zero, &[(DRAWING_DOCUMENT, b"alone")]);

    for (label, bytes) in [
        ("solidworks_part", sw_part),
        ("solidworks_drawing", sw_drw),
        ("inventor_idw", inventor_idw),
        ("alibre_part", alibre_part),
        ("solidedge_dft", solidedge_dft),
        ("generic_office", generic_office),
        ("bare_drawing_doc", bare_drawing_doc),
    ] {
        assert_eq!(
            confidence(&IronCadCodec, &bytes),
            Confidence::No,
            "{label} must not match IronCAD"
        );
        assert!(
            IronCadCodec
                .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
                .is_err(),
            "{label} inspect must refuse"
        );
        assert!(
            IronCadCodec
                .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
                .is_err(),
            "{label} decode must refuse"
        );
    }
}

#[test]
fn ics_scenes_remain_ironcad_cfb() {
    let bytes = corpus("Box_50x40x25.ics");
    assert_eq!(confidence(&IronCadCodec, &bytes), Confidence::High);
    let summary = IronCadCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect .ics");
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "ironcad:cfb"
    );
    assert!(summary.notes.is_empty());
}

#[test]
fn rich_icd_inspect_and_decode_emit_structured_metadata_and_typed_losses() {
    let bytes = synthetic_rich_icd();
    assert_eq!(confidence(&IronCadCodec, &bytes), Confidence::High);

    let summary = IronCadCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect rich .icd");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "ironcad:icd"
    );
    assert!(summary
        .notes
        .iter()
        .any(|note| note.contains("IronCAD 2D drawing container (.icd)")));
    assert!(summary
        .notes
        .iter()
        .any(|note| note.contains("2 sheet(s), 1 view(s)")));

    let decoded = IronCadCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode rich .icd");

    let validation = validate_neutral(decoded.ir()).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "decoded .icd IR must pass neutral validation: {:?}",
        validation.findings
    );

    let report = decoded.report();
    assert_eq!(
        report
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "ironcad:icd"
    );

    let attrs = &decoded
        .ir()
        .source
        .as_ref()
        .expect("source meta")
        .attributes;
    let attr = |key: &str| {
        attrs
            .get(&NonBlankString::new(key).unwrap())
            .map(String::as_str)
    };
    assert_eq!(attr("document_kind"), Some("drawing"));
    assert_eq!(attr("title"), Some("Bracket Assembly Drawing"));
    assert_eq!(attr("subject"), Some("Production Release"));
    assert_eq!(attr("author"), Some("Alice Engineer"));
    assert_eq!(attr("last_author"), Some("Bob Reviewer"));
    assert_eq!(attr("application"), Some("IRONCAD 2025"));
    assert_eq!(attr("app_version"), Some("27.0.19811"));
    assert_eq!(attr("last_saved_in"), Some("IRONCAD 27.0 (Build 19811)"));
    assert_eq!(attr("drawing_version"), Some("14"));
    assert_eq!(attr("company"), Some("Acme Mechanical"));
    assert_eq!(attr("category"), Some("Manufacturing"));
    assert_eq!(attr("drawing_sheet_count"), Some("2"));
    assert_eq!(attr("drawing_view_count"), Some("3"));
    assert_eq!(attr("drawing_referenced_scene_count"), Some("2"));

    // Preview bitmap asset extracted.
    assert_eq!(decoded.ir().model.assets.len(), 1);
    assert_eq!(
        decoded.ir().model.assets[0]
            .media_type
            .as_ref()
            .map(NonBlankString::as_str),
        Some("image/bmp")
    );

    // Sheets + Set emitted as structured CADIR drawings.
    let sheets: Vec<_> = decoded
        .ir()
        .model
        .drawings
        .iter()
        .filter(|d| matches!(d.definition, DrawingDefinition::Sheet(_)))
        .collect();
    let sets: Vec<_> = decoded
        .ir()
        .model
        .drawings
        .iter()
        .filter(|d| matches!(d.definition, DrawingDefinition::Set(_)))
        .collect();
    assert_eq!(sheets.len(), 2);
    assert_eq!(sets.len(), 1);

    // Root product definition carries units & title; external product definitions carry .ics refs.
    let root = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("root product definition");
    assert_eq!(root.units.as_ref().map(|u| u.length), Some(UnitSymbol::Mm));
    assert_eq!(root.title.as_deref(), Some("Bracket Assembly Drawing"));
    assert_eq!(root.source_name.as_deref(), Some("Bracket_Assembly.icd"));

    let external_paths: Vec<_> = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter_map(|def| match &def.storage {
            Storage::External(doc) => doc.path.as_ref().map(NonBlankString::as_str),
            Storage::Embedded | Storage::File { .. } => None,
        })
        .collect();
    assert_eq!(
        external_paths,
        vec![r"C:\CAD\SubPart_Pin.ics", r"C:\CAD\Bracket_Assembly.ics"]
    );

    // Explicit typed losses for sheets, views, dimensions, annotations, external scenes, and streams.
    let codes: Vec<_> = report.losses.iter().map(|loss| loss.code.clone()).collect();
    for expected in [
        IronCadLossCode::DrawingSheetsNotTransferred,
        IronCadLossCode::DrawingViewsNotTransferred,
        IronCadLossCode::DrawingDimensionsNotTransferred,
        IronCadLossCode::DrawingAnnotationsNotTransferred,
        IronCadLossCode::DrawingReferencedScenesExternal,
        IronCadLossCode::DrawingStreamsPending,
    ] {
        assert!(
            codes.contains(&expected.note("").code),
            "missing expected loss {expected:?} in {codes:?}"
        );
    }
    assert!(
        !codes.contains(&IronCadLossCode::SceneStreamsPending.note("").code),
        "drawing decode must not charge scene.decode-pending: {codes:?}"
    );
}

#[test]
fn ansi_ole2_properties_and_sheet_count_fallback_decode_cleanly() {
    let summary = prop_stream(&[(
        SUMMARY_FMTID,
        prop_section(&[
            (PID_CODE_PAGE, PropVal::I2(1252)),
            (2, PropVal::Ansi("Flange Detail")),
            (4, PropVal::Ansi("Dana Draftsperson")),
            (18, PropVal::Ansi("IronCAD Draft 2024")),
        ]),
    )]);
    let doc_summary = prop_stream(&[(
        USER_DEFINED_FMTID,
        prop_section(&[
            (
                PID_DICTIONARY,
                PropVal::DictAnsi(vec![(2, "SheetCount"), (3, "SceneFile")]),
            ),
            (PID_CODE_PAGE, PropVal::I2(1252)),
            (2, PropVal::I4(3)),
            (3, PropVal::Ansi("flange_model.ics")),
        ]),
    )]);
    let bytes = drawing_cfb(&[
        (CONTENTS, b"View1 Section View"),
        (SUMMARY_INFORMATION, &summary),
        (DOCUMENT_SUMMARY_INFORMATION, &doc_summary),
    ]);

    let decoded = IronCadCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode ANSI .icd");
    let validation = validate_neutral(decoded.ir()).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "ANSI .icd validation findings: {:?}",
        validation.findings
    );

    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    let attr = |key: &str| {
        attrs
            .get(&NonBlankString::new(key).unwrap())
            .map(String::as_str)
    };
    assert_eq!(attr("title"), Some("Flange Detail"));
    assert_eq!(attr("author"), Some("Dana Draftsperson"));
    assert_eq!(attr("application"), Some("IronCAD Draft 2024"));
    assert_eq!(attr("drawing_sheet_count"), Some("3"));
    assert_eq!(attr("drawing_sheet_names"), Some("Sheet1, Sheet2, Sheet3"));
    assert_eq!(attr("drawing_view_count"), Some("2"));
    assert_eq!(attr("drawing_referenced_scenes"), Some("flange_model.ics"));
}

#[test]
fn container_only_depth_and_corrupt_preview_behave_cleanly() {
    let bytes = drawing_cfb(&[
        (IC_DRAWING, b"payload"),
        (PREVIEW, b"NOT_A_BMP"),
        (SHEETS, b"Sheet1"),
        (VIEWS, b"Front View"),
    ]);

    let container_options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let container_only = IronCadCodec
        .decode(&mut Cursor::new(&bytes), &container_options)
        .expect("container-only .icd");
    assert_eq!(
        container_only
            .report()
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "ironcad:icd"
    );
    assert!(container_only.ir().model.drawings.is_empty());
    assert!(container_only.ir().model.product_definitions.is_empty());
    assert!(container_only.report().losses.is_empty());

    let full = IronCadCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("full .icd with bad preview");
    let validation = validate_neutral(full.ir()).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "corrupt preview .icd validation findings: {:?}",
        validation.findings
    );
    assert!(full.ir().model.assets.is_empty());
    assert!(full.report().losses.iter().any(|loss| {
        loss.code == IronCadLossCode::DrawingStreamsPending.note("").code
            && loss.message.contains("`Preview`")
    }));
}

#[test]
fn a_drawing_without_unit_entries_states_no_units_and_no_loss() {
    let mut losses = Vec::new();
    assert_eq!(super::drawing_units(&name("scene.ics"), &mut losses), None);
    assert!(losses.is_empty());
}

#[test]
fn the_name_of_a_drawing_unit_does_not_hide_its_loss() {
    let entry = [
        vec![0, 0],
        0.1_f64.to_le_bytes().to_vec(),
        name("holds no unit entry"),
        name("dm"),
        name("2,5"),
    ]
    .concat();
    let mut losses = Vec::new();
    assert_eq!(super::drawing_units(&entry, &mut losses), None);
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&IronCadLossCode::UnitsUnrecognized.note("").code]
    );
}
