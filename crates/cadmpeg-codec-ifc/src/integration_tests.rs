// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `IfcCodec`.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;

use crate::dialect::registry_ids::{
    IFC_IFC2X3, IFC_IFC4, IFC_IFC4X1, IFC_IFC4X2, IFC_IFC4X3, IFC_IFCXML, IFC_UNKNOWN,
};
use crate::loss::IfcLossCode;
use crate::parse::{self};
use crate::test_support::{
    make_zip, rich_ifc, synthetic_ifc, synthetic_ifcxml, synthetic_step_ap242,
};
use crate::IfcCodec;

mod advanced_brep_wave3;
mod csg_pcurves_wave4;
mod geometry_wave2;
mod projection;
mod wave5_tests;

#[test]
fn detects_ifc_and_rejects_step_and_arbitrary_bytes() {
    let codec = IfcCodec;
    for schema in ["IFC2X3", "IFC4", "IFC4X1", "IFC4X2", "IFC4X3_ADD2"] {
        let bytes = synthetic_ifc(schema, "2;1", "");
        assert_eq!(confidence(&codec, &bytes), Confidence::High, "{schema}");
    }
    // Large leading block comment before FILE_SCHEMA must still be detected.
    let comment = "/* ".to_owned() + &"x".repeat(1800) + " */\n";
    let commented = format!(
        "ISO-10303-21;\nHEADER;\n{comment}FILE_DESCRIPTION(('d'),'2;1');\nFILE_NAME('','','','','','','');\nFILE_SCHEMA (('IFC4X3_ADD2'));\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n"
    );
    assert_eq!(confidence(&codec, commented.as_bytes()), Confidence::High);

    assert_eq!(confidence(&codec, &synthetic_step_ap242()), Confidence::No);
    assert_eq!(confidence(&codec, &synthetic_ifcxml()), Confidence::Medium);
    assert_eq!(confidence(&codec, b"not an ifc file"), Confidence::No);

    let missing_schema = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
    assert_eq!(confidence(&codec, missing_schema), Confidence::No);
}

#[test]
fn detects_and_refuses_ifcxml_after_doctype_with_declarations() {
    let codec = IfcCodec;
    let ifcxml_with_doctype = br#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE ifc:ifcXML [
  <!ENTITY m "1">
  <!ENTITY q "] >">
  <!-- ]> -->
  <?pi ]> ?>
]>
<ifc:ifcXML xmlns:ifc="http://www.buildingsmart-tech.org/ifcXML/IFC4/Add2" id="uos_1"/>
"#;
    assert_eq!(confidence(&codec, ifcxml_with_doctype), Confidence::Medium);
    let err = codec
        .inspect(
            &mut Cursor::new(ifcxml_with_doctype.as_slice()),
            &InspectOptions::default(),
        )
        .expect_err("refuse ifcXML with DOCTYPE declarations");
    assert!(matches!(
        err,
        CodecError::UnsupportedDialect { ref dialects, .. }
            if dialects.primary().dialect() == &IFC_IFCXML
    ));

    let uos_with_doctype = br#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE uos [ <!ENTITY m ']>'> ]>
<uos xmlns="http://www.buildingsmart-tech.org/ifcXML/IFC4/Add2"/>
"#;
    assert_eq!(confidence(&codec, uos_with_doctype), Confidence::Medium);
}

#[test]
fn classifies_all_ifc_dialect_rows_and_agrees_with_inspect() {
    let codec = IfcCodec;
    let cases = [
        ("IFC2X3", IFC_IFC2X3),
        ("IFC2X3_TC1", IFC_IFC2X3),
        ("IFC4", IFC_IFC4),
        ("IFC4_ADD2", IFC_IFC4),
        ("IFC4X1", IFC_IFC4X1),
        ("IFC4X2", IFC_IFC4X2),
        ("IFC4X3", IFC_IFC4X3),
        ("IFC4X3_ADD2", IFC_IFC4X3),
        ("IFC2X2_FINAL", IFC_UNKNOWN),
    ];
    for (schema, expected) in cases {
        let bytes = rich_ifc(schema);
        let layers = codec
            .classify_dialects(&mut Cursor::new(&bytes), &InspectOptions::default())
            .expect("classify")
            .expect("layers");
        assert_eq!(layers.primary().dialect(), &expected, "{schema}");
        let summary = codec
            .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
            .expect("inspect");
        assert_eq!(summary.dialects(), Some(&layers), "{schema}");
        assert_eq!(summary.container_kind, ContainerKind::Iso10303ClearText);
    }
}

#[test]
fn decodes_header_escapes_units_spatial_and_inventory_attributes() {
    let codec = IfcCodec;
    let bytes = rich_ifc("IFC4X3_ADD2");
    let decoded = codec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode");
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialects().expect("dialects").primary().dialect(),
        &IFC_IFC4X3
    );
    let attrs = &source.attributes;
    assert_eq!(attrs["container_kind"], "iso-10303-21-clear-text");
    assert_eq!(attrs["ifc.schema_family"], "IFC4X3");
    assert_eq!(attrs["ifc.file_schema"], "IFC4X3_ADD2");
    assert_eq!(attrs["ifc.implementation_level"], "2;1");
    assert_eq!(
        attrs["ifc.file_description"],
        "ViewDefinition [ReferenceView]"
    );
    assert_eq!(attrs["ifc.file_name"], "sample.ifc");
    assert_eq!(attrs["ifc.originating_system"], "OriginSys");
    assert_eq!(attrs["ifc.project.global_id"], "0123456789abcdef012345");
    assert_eq!(attrs["ifc.project.name"], "Sample Project");
    assert_eq!(attrs["ifc.site_count"], "1");
    assert_eq!(attrs["ifc.building_count"], "1");
    assert_eq!(attrs["ifc.storey_count"], "1");
    assert_eq!(attrs["ifc.space_count"], "1");
    assert_eq!(attrs["ifc.product_count"], "1");
    assert_eq!(attrs["ifc.geometry_count"], "3");
    assert_eq!(attrs["ifc.property_count"], "3");
    assert_eq!(attrs["ifc.application.name"], "ExampleApp");
    assert_eq!(attrs["ifc.application.version"], "1.0");
    assert!(attrs["ifc.si_units"].contains("LENGTHUNIT:MILLI_METRE"));
    assert_eq!(attrs["ifc.conversion_units"], "DEGREE");

    // Spatial hierarchy and product definitions are now projected into CADIR.
    let ir = decoded.ir();
    assert!(ir.model.product_definitions.len() >= 6);
    assert!(ir.model.occurrences.len() >= 5);
    assert_eq!(ir.up_axis, Some(cadmpeg_ir::up_axis::UpAxis::Z));
    let losses = &decoded.report().losses;
    // rich_ifc's stubbed IFCEXTRUDEDAREASOLID references omitted #17/#18/#19, reported honestly.
    assert!(losses
        .iter()
        .any(|l| IfcLossCode::GeometryInvalid.matches(l)));

    // Verify Unicode Part 21 escape decoding in FILE_NAME and string escapes in DATA.
    let escaped = "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('View'),'2;1');\n\
         FILE_NAME('\\X2\\00410042\\X0\\','2026-01-01T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('IFC4'));\n\
         ENDSEC;\n\
         DATA;\n\
         #1=IFCPROJECT('gid',$,'10m\\S\\3 ''ok''',$,$,$,$,$,$);\n\
         ENDSEC;\n\
         END-ISO-10303-21;\n";
    let escaped_decoded = codec
        .decode(
            &mut Cursor::new(escaped.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode escaped");
    let eattrs = &escaped_decoded
        .ir()
        .source
        .as_ref()
        .expect("source")
        .attributes;
    assert_eq!(eattrs["ifc.file_name"], "AB");
    assert!(eattrs["ifc.project.name"].contains("'ok'"));
}

#[test]
fn a_repeated_instance_number_names_each_statement_that_is_left_out() {
    let source = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
        #1=IFCPERSON($,'first',$,$,$,$,$,$);\n\
        #1=IFCPERSON($,'second',$,$,$,$,$,$);\n\
        ENDSEC;\nEND-ISO-10303-21;\n";
    let decoded = IfcCodec
        .decode(
            &mut Cursor::new(source.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode");
    let start = source.rfind("#1=").expect("second statement");
    let end = source
        .rfind("ENDSEC")
        .map_or(0, |at| source[..at].rfind(';').map_or(0, |at| at + 1));
    let note = decoded
        .report()
        .losses
        .iter()
        .find(|loss| IfcLossCode::EntityRepeated.matches(loss))
        .expect("repeat loss");
    assert!(note.message.contains(&format!("#1 (bytes {start}..{end})")));
}

#[test]
fn emits_noncanonical_syntax_and_unknown_schema_losses() {
    let codec = IfcCodec;
    let missing_hdr = b"ISO-10303-21;\n\
        HEADER;\n\
        FILE_SCHEMA(('IFC2X2_FINAL'));\n\
        ENDSEC;\n\
        DATA;\n\
        #1=IFCPERSON($);\n\
        #1 BAD_STATEMENT;\n\
        ENDSEC;\n\
        END-ISO-10303-21;\n";
    let decoded = codec
        .decode(&mut Cursor::new(missing_hdr), &DecodeOptions::default())
        .expect("decode noncanonical");
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| IfcLossCode::HeaderNoncanonical.matches(l)));
    assert!(losses.iter().any(|l| IfcLossCode::SchemaUnknown.matches(l)));
    assert!(losses.iter().any(|l| IfcLossCode::SyntaxSkipped.matches(l)));
    assert_eq!(
        decoded.ir().source.as_ref().unwrap().attributes["ifc.duplicate_entity_ids"],
        "1"
    );
}

#[test]
fn caps_data_scan_under_exhausted_work_budget() {
    let bytes = rich_ifc("IFC4");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("ctx");
    let work = WorkBudget::new(2);
    let parsed = parse::parse_exchange(view.window(), &ctx, &work).expect("parse");
    ctx.finish_session().expect("finish session");
    assert!(parsed.inventory.scan_capped);
    assert!(parsed
        .losses
        .iter()
        .any(|l| IfcLossCode::DataScanCapped.matches(l)));
}

#[test]
fn handles_ifczip_packages_and_refuses_ifcxml_and_unsafe_paths() {
    let codec = IfcCodec;
    let ifc = rich_ifc("IFC4");
    let zip = make_zip(&[("models/house.ifc", &ifc), ("notes.txt", b"readme")]);
    assert_eq!(confidence(&codec, &zip), Confidence::Medium);
    assert!(codec.is_package(&["models/house.ifc"]));
    assert!(codec.is_package_member("models/house.ifc", Some(&ifc)));
    assert!(!codec.is_package_member("part.stp", Some(&synthetic_step_ap242())));

    let summary = codec
        .inspect(&mut Cursor::new(&zip), &InspectOptions::default())
        .expect("inspect ifczip");
    assert_eq!(summary.container_kind, ContainerKind::Iso10303Zip);
    assert_eq!(summary.dialects().unwrap().primary().dialect(), &IFC_IFC4);
    let root = summary
        .entries
        .iter()
        .find(|entry| entry.role.as_str() == "root-exchange")
        .expect("root exchange");
    assert_eq!(root.name, "models/house.ifc");

    let decoded = codec
        .decode(&mut Cursor::new(&zip), &DecodeOptions::default())
        .expect("decode ifczip");
    let attrs = &decoded.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs["container_kind"], "iso-10303-21-zip");
    assert_eq!(attrs["archive_root"], "models/house.ifc");

    // ifcXML bare and inside .ifczip must be refused as UnsupportedDialect(ifc:ifcxml).
    let xml = synthetic_ifcxml();
    let err = codec
        .inspect(&mut Cursor::new(&xml), &InspectOptions::default())
        .expect_err("refuse bare ifcXML");
    assert!(matches!(
        err,
        CodecError::UnsupportedDialect { ref dialects, .. }
            if dialects.primary().dialect() == &IFC_IFCXML
    ));

    let xml_zip = make_zip(&[("model.ifcxml", &xml)]);
    let err = codec
        .decode(&mut Cursor::new(&xml_zip), &DecodeOptions::default())
        .expect_err("refuse ifcXML in zip");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::UnsupportedDialect { ref dialects, .. })
            if dialects.primary().dialect() == &IFC_IFCXML
    ));

    // Multiple .ifc roots are refused cleanly.
    let multi = make_zip(&[("a.ifc", &ifc), ("b.ifc", &ifc)]);
    let err = codec
        .inspect(&mut Cursor::new(&multi), &InspectOptions::default())
        .expect_err("refuse multi-root ifczip");
    assert!(matches!(err, CodecError::NotImplemented(_)));

    // Unsafe traversal paths are malformed.
    let traversal = make_zip(&[("../escape.ifc", &ifc)]);
    let err = codec
        .inspect(&mut Cursor::new(&traversal), &InspectOptions::default())
        .expect_err("refuse traversal");
    assert!(matches!(err, CodecError::Malformed(_)));

    // Non-IFC Part 21 bytes are refused on forced decode.
    let err = codec
        .decode(
            &mut Cursor::new(&synthetic_step_ap242()),
            &DecodeOptions::default(),
        )
        .expect_err("refuse STEP AP242");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn recovers_damaged_header_and_isolates_corrupt_ifczip_member() {
    use std::io::Write;

    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_ir::unknown::part::Cause;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    let codec = IfcCodec;

    // 1. Missing semicolon after HEADER plus excessive nesting in FILE_DESCRIPTION.
    let nested_open = "(".repeat(24);
    let nested_close = ")".repeat(24);
    let damaged_header = format!(
        "ISO-10303-21;\nHEADER FILE_DESCRIPTION({nested_open}'d'{nested_close},'2;1');\nFILE_NAME('','','','','','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCPROJECT('0001',$,'DamagedHeader',$,$,$,$,$,$);\nENDSEC;\nEND-ISO-10303-21;\n"
    );
    let decoded = codec
        .decode(
            &mut Cursor::new(damaged_header.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("damaged header must still decode DATA");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| IfcLossCode::HeaderNoncanonical.matches(l)));
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(attrs["ifc.project.name"], "DamagedHeader");
    assert_eq!(attrs["ifc.file_schema"], "IFC4");

    // 2. Non-root deflated member with corrupted payload bytes is isolated via give_up_part.
    let ifc = rich_ifc("IFC4");
    let mut zip_bytes = Vec::new();
    {
        let mut writer = ZipWriter::new(Cursor::new(&mut zip_bytes));
        writer
            .start_file(
                "models/house.ifc",
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .expect("start root");
        writer.write_all(&ifc).expect("write root");
        writer
            .start_file(
                "extra/corrupt.bin",
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .expect("start corrupt member");
        writer
            .write_all(&[b'A'; 128])
            .expect("write compressible payload");
        writer.finish().expect("finish zip");
    }
    let marker = b"extra/corrupt.bin";
    let name_pos = zip_bytes
        .windows(marker.len())
        .position(|w| w == marker)
        .expect("find corrupt member local header");
    let extra_len = usize::from(u16::from_le_bytes([
        zip_bytes[name_pos - 2],
        zip_bytes[name_pos - 1],
    ]));
    let data_pos = name_pos + marker.len() + extra_len;
    for byte in &mut zip_bytes[data_pos..data_pos + 4] {
        *byte ^= 0xFF;
    }

    let zip_decoded = codec
        .decode(&mut Cursor::new(&zip_bytes), &DecodeOptions::default())
        .expect("corrupt non-root member must not abort ifczip");
    assert!(zip_decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code == Cause::Unreadable.kind()));
    let zip_attrs = &zip_decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(zip_attrs["archive_root"], "models/house.ifc");

    // 3. Session-scoped limit propagates cleanly instead of being swallowed.
    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_entities = 0;
    let err = codec
        .decode(&mut Cursor::new(&ifc), &session_opts)
        .expect_err("max_entities=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));

    // 4. Truncated slices of bare .ifc and .ifczip never panic.
    for sample in [ifc.as_slice(), zip_bytes.as_slice()] {
        let len = sample.len();
        for cut in [0, 1, 16, len / 2, len - 1] {
            drop(codec.inspect(&mut Cursor::new(&sample[..cut]), &InspectOptions::default()));
            drop(codec.decode(&mut Cursor::new(&sample[..cut]), &DecodeOptions::default()));
        }
    }
}
