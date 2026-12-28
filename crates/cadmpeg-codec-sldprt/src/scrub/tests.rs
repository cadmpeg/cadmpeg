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

fn scrubbed_set(
    code_page: u16,
    text: &[u8],
    edit: impl FnOnce(&mut [u8]),
) -> (Vec<u8>, Vec<u8>, ScrubReport) {
    let source = crate::test_support::container::scrub_property_fixture(code_page, text);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&source, &arena, &policy).unwrap();
    let snapshot = CompoundSnapshot::new(&ctx, root).unwrap();
    let stream = snapshot.stream("\u{5}SummaryInformation").unwrap();
    let mut bytes = snapshot.open(&ctx, stream).unwrap().window().to_vec();
    edit(&mut bytes);
    let mut patched = bytes.clone();
    let mut report = ScrubReport {
        clean: false,
        changed: Vec::new(),
        unchecked: Vec::new(),
    };
    let stream = View::over_retained(&bytes);
    properties(
        &ctx,
        stream,
        crate::property_sections::open(stream).unwrap(),
        &mut patched,
        "SummaryInformation",
        &mut report,
    )
    .unwrap();
    (bytes, patched, report)
}

#[test]
fn dictionary_names_are_retained_without_dependency_proof() {
    let (original, bytes, report) = scrubbed_set(65001, b"Example\0", |bytes| {
        bytes[28..44].copy_from_slice(&USER_DEFINED_PROPERTIES);
        bytes[64..68].copy_from_slice(&PID_DICTIONARY.to_le_bytes());
        bytes[80..96].copy_from_slice(b"\x01\0\0\0\x02\0\0\0\x04\0\0\0Key\0");
    });
    assert_eq!(bytes, original);
    assert!(report
        .unchecked
        .iter()
        .any(|item| item.contains("design name dependencies not proven absent")));
}

#[test]
fn text_in_any_code_page_with_a_decoder_is_blanked() {
    let (original, bytes, report) = scrubbed_set(1252, b"Caf\xe9 12\0", |_| {});
    assert_eq!(&bytes[88..96], b"       \0");
    assert_eq!(
        (&bytes[..88], &bytes[96..]),
        (&original[..88], &original[96..])
    );
    assert_eq!(report.changed, ["SummaryInformation: section 0: PID 2"]);
}

#[test]
fn a_string_of_size_zero_has_nothing_to_blank() {
    for code_page in [65001, 1200] {
        let (original, bytes, report) = scrubbed_set(code_page, b"", |_| {});
        assert_eq!(bytes, original);
        assert!(report.changed.is_empty());
    }
}

#[test]
fn text_after_a_size_that_is_too_small_is_blanked() {
    let text: Vec<u8> = "Private\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for size in [8, 7, 0] {
        let (original, bytes, report) = scrubbed_set(1200, &text, |bytes| {
            bytes[84..88].copy_from_slice(&u32::to_le_bytes(size));
        });
        assert!(bytes[88..104].iter().all(|byte| [0, b' '].contains(byte)));
        assert_eq!(
            (&bytes[..88], &bytes[104..]),
            (&original[..88], &original[104..])
        );
        assert_eq!(report.changed, ["SummaryInformation: section 0: PID 2"]);
    }
}

#[test]
fn numbers_are_blanked_and_other_values_stay_unchecked() {
    for (type_code, changed) in [(6_u32, 1), (22, 1), (64, 1), (65, 0), (0x1003, 0)] {
        let (original, bytes, report) = scrubbed_set(65001, b"Example\0", |bytes| {
            bytes[80..84].copy_from_slice(&type_code.to_le_bytes());
        });
        assert_eq!(report.changed.len(), changed, "{type_code:#x}");
        assert_eq!(bytes == original, changed == 0, "{type_code:#x}");
        assert_eq!(
            report
                .unchecked
                .iter()
                .any(|item| item.ends_with("PID 2: unsupported type")),
            changed == 0
        );
    }
}

#[test]
fn sections_in_descending_order_are_scrubbed() {
    let (original, bytes, report) = scrubbed_set(65001, b"Name\0\0\0\0", |stream| {
        let section = stream[48..96].to_vec();
        stream[24..28].copy_from_slice(&2_u32.to_le_bytes());
        stream[44..48].copy_from_slice(&116_u32.to_le_bytes());
        stream[48..64].copy_from_slice(&USER_DEFINED_PROPERTIES);
        stream[64..68].copy_from_slice(&68_u32.to_le_bytes());
        stream[68..116].copy_from_slice(&section);
        stream[116..164].copy_from_slice(&section);
    });
    assert_ne!(bytes, original);
    assert_eq!(report.changed.len(), 2);
    assert!(!bytes.windows(4).any(|window| window == b"Name"));
}

#[test]
fn compound_binary_saved_property_streams_are_scrubbed() {
    for name in ["Config-0-Properties", "ISolidWorksInformation"] {
        let mut source =
            crate::test_support::container::scrub_property_fixture(65001, b"SecretName\0");
        let entry = &mut source[640..768];
        entry[..64].fill(0);
        for (index, unit) in name.encode_utf16().chain(std::iter::once(0)).enumerate() {
            entry[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        entry[64..66].copy_from_slice(
            &((u16::try_from(name.encode_utf16().count()).unwrap() + 1) * 2).to_le_bytes(),
        );
        let (output, report) = scrub(&source).unwrap();
        assert!(
            !output
                .windows(b"SecretName".len())
                .any(|w| w == b"SecretName"),
            "{name} left SecretName unscrubbed: unchecked={:?}",
            report.unchecked
        );
        assert_eq!(report.changed.len(), 1, "{name}");
    }
}

#[test]
fn xml_property_with_fpvals_cache_is_scrubbed() {
    let xml = br#"<Properties xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><property IsEquation="False" name="Author" pid="2"><v:lpwstr>Private</v:lpwstr><FPVals><FPVal>Cached</FPVal></FPVals></property><property IsEquation="False" name="Note" pid="3"><v:lpstr>Value</v:lpstr><FPVals><v:lpstr>CachedTwo</v:lpstr></FPVals></property></Properties>"#;
    let (bytes, report) = patch(xml);
    for needle in [b"Private".as_slice(), b"Cached", b"Value", b"CachedTwo"] {
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle),
            "left {:?} unscrubbed in {}",
            std::str::from_utf8(needle),
            String::from_utf8_lossy(&bytes)
        );
    }
    assert_eq!(report.changed.len(), 4);
}

#[test]
fn malformed_binary_saved_property_stream_reports_property_set() {
    let mut source = crate::test_support::container::scrub_property_fixture(65001, b"SecretName\0");
    let entry = &mut source[640..768];
    let name = "Config-0-Properties";
    entry[..64].fill(0);
    for (index, unit) in name.encode_utf16().chain(std::iter::once(0)).enumerate() {
        entry[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    entry[64..66].copy_from_slice(
        &((u16::try_from(name.encode_utf16().count()).unwrap() + 1) * 2).to_le_bytes(),
    );
    // Corrupt the section count (bytes 24..28 of the property stream) while keeping 0xfe 0xff.
    source[1024 + 24..1024 + 28].copy_from_slice(&0_u32.to_le_bytes());
    let (_, report) = scrub(&source).unwrap();
    assert!(
        report
            .unchecked
            .iter()
            .any(|item| item == "Config-0-Properties: malformed property set"),
        "{:?}",
        report.unchecked
    );
}
