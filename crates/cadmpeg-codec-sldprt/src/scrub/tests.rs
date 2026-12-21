// SPDX-License-Identifier: Apache-2.0
use super::*;

fn patch(xml: &[u8]) -> (Vec<u8>, ScrubReport) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(xml, &arena, &policy).unwrap();
    let mut bytes = xml.to_vec();
    let mut report = ScrubReport {
        clean: false,
        changed: Vec::new(),
        unchecked: Vec::new(),
    };
    xml_properties(&ctx, &mut bytes, "docProps/custom.xml", &mut report);
    (bytes, report)
}

#[test]
fn xml_strings_keep_types_names_and_byte_lengths() {
    let xml = br#"<Properties xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><property name="Finish" pid="2"><v:lpstr>Blue &amp; red</v:lpstr></property></Properties>"#;
    let (bytes, report) = patch(xml);
    let expected = String::from_utf8(xml.to_vec())
        .unwrap()
        .replace("Blue &amp; red", &" ".repeat("Blue &amp; red".len()));
    assert_eq!(bytes, expected.as_bytes());
    assert_eq!(bytes.len(), xml.len());
    assert_eq!(report.changed.len(), 1);
    assert!(!report.unchecked.is_empty());
    let (again, _) = patch(&bytes);
    assert_eq!(bytes, again);
}

#[test]
fn xml_formulas_numeric_values_and_cdata_stay_unchecked() {
    for value in [
        "<property IsEquation=\"True\"><v:lpstr>linked</v:lpstr></property>",
        "<property><v:r8>12.5</v:r8></property>",
        "<property><v:lpstr><![CDATA[private]]></v:lpstr></property>",
    ] {
        let xml = format!("<ConfigProperties xmlns:v=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\">{value}</ConfigProperties>");
        let (bytes, report) = patch(xml.as_bytes());
        assert_eq!(bytes, xml.as_bytes());
        assert!(report.changed.is_empty());
        assert!(!report.unchecked.is_empty());
    }
}

#[test]
fn xml_with_a_document_type_declaration_stays_unchanged() {
    let v = "xmlns:v=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\"";
    for xml in [
        format!("<!DOCTYPE Properties SYSTEM \"d.dtd\"><Properties {v}><property name=\"Finish\"><v:lpstr>&a;&b;&c;&d;&e;&f;&g;&h;&i;&j;</v:lpstr></property></Properties>"),
        format!("<!DOCTYPE Properties [<!ENTITY owner \"private\">]><Properties {v}><property name=\"Finish\"><v:lpstr>by &owner;</v:lpstr></property></Properties>"),
    ] {
        let (bytes, report) = patch(xml.as_bytes());
        assert_eq!(bytes, xml.as_bytes());
        assert!(report.changed.is_empty());
        assert!(report
            .unchecked
            .iter()
            .any(|line| line.ends_with("XML document type declaration")));
    }
}

#[test]
fn malformed_and_utf16_xml_stay_unchanged() {
    for xml in [b"<Properties>".as_slice(), &[0xff, 0xfe, 0, 0]] {
        let (bytes, report) = patch(xml);
        assert_eq!(bytes, xml);
        assert!(report.changed.is_empty());
        assert!(!report.unchecked.is_empty());
    }
}

#[test]
fn xml_carrier_names_are_exact() {
    for name in [
        "docProps/custom.xml",
        "Config-0-Properties",
        "docProps/Config-12-Properties.xml",
    ] {
        assert!(xml_carrier(name));
    }
    for name in [
        "ResolvedFeatures",
        "Preview",
        "Config-user-Properties",
        "custom.xml.backup",
    ] {
        assert!(!xml_carrier(name));
    }
}

#[test]
fn opaque_reference_and_preview_streams_are_preserved() {
    let source = cadmpeg_test_support::compound::compound_fixture();
    let (output, report) = scrub(&source).unwrap();
    assert_eq!(output, source);
    assert!(!report.clean);
    assert!(report.unchecked.iter().any(|item| item == "Payload"));
}

#[test]
fn dictionary_names_are_retained_without_dependency_proof() {
    use crate::layout::{
        oleps_dictionary_entry_prefix as dictionary_entry, oleps_dictionary_header as dictionary,
    };

    let source = crate::test_support::container::scrub_property_fixture(65001, b"Example\0");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&source, &arena, &policy).unwrap();
    let snapshot = CompoundSnapshot::new(&ctx, root).unwrap();
    let stream = snapshot.stream("\u{5}SummaryInformation").unwrap();
    let mut bytes = snapshot.open(&ctx, stream).unwrap().window().to_vec();
    bytes[header::LEN + descriptor::FMTID..header::LEN + descriptor::SECTION_OFFSET]
        .copy_from_slice(&[
            0x05, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b, 0x2c,
            0xf9, 0xae,
        ]);
    let base = word(&bytes, header::LEN + descriptor::SECTION_OFFSET).unwrap();
    let entry = base + set_header::LEN + directory::LEN;
    let value = base + word(&bytes, entry + directory::VALUE_OFFSET).unwrap();
    bytes[entry + directory::PID..entry + directory::PID + size_of::<u32>()]
        .copy_from_slice(&0_u32.to_le_bytes());
    let data = &mut bytes[value..];
    data[..dictionary::LEN + dictionary_entry::LEN + b"Key\0".len()].fill(0);
    data[dictionary::ENTRY_COUNT..dictionary::ENTRY_COUNT + size_of::<u32>()]
        .copy_from_slice(&1_u32.to_le_bytes());
    let entry = dictionary::LEN;
    data[entry + dictionary_entry::PID..entry + dictionary_entry::PID + size_of::<u32>()]
        .copy_from_slice(&2_u32.to_le_bytes());
    data[entry + dictionary_entry::NAME_LENGTH
        ..entry + dictionary_entry::NAME_LENGTH + size_of::<u32>()]
        .copy_from_slice(&4_u32.to_le_bytes());
    let name = entry + dictionary_entry::LEN;
    data[name..name + 4].copy_from_slice(b"Key\0");
    let original = bytes.clone();
    let mut report = ScrubReport {
        clean: false,
        changed: Vec::new(),
        unchecked: Vec::new(),
    };
    assert!(properties(&mut bytes, "DocumentSummaryInformation", &mut report).is_some());
    assert_eq!(bytes, original);
    assert!(report
        .unchecked
        .iter()
        .any(|item| item.contains("design name dependencies not proven absent")));
}
