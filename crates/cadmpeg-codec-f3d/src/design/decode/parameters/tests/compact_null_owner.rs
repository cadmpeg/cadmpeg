// SPDX-License-Identifier: Apache-2.0
//! Compact parameter frames with the null owner.

use super::super::parse_design_parameter_record;
use crate::test_support::lp_utf16;

/// A compact null-owner parameter frame with class tag `372`, record index
/// 901, and the twelve-byte tail naming collection 19.
pub(super) fn compact_null_owner_parameter_record(
    expression: &str,
    expression_trailer: [u8; 5],
) -> Vec<u8> {
    compact_null_owner_parameter_record_with_ordinal(expression, expression_trailer, 87)
}

/// [`compact_null_owner_parameter_record`] with `source_ordinal`.
fn compact_null_owner_parameter_record_with_ordinal(
    expression: &str,
    expression_trailer: [u8; 5],
    source_ordinal: u32,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"372");
    out.extend_from_slice(&901u32.to_le_bytes());
    out.extend_from_slice(&[0; 15]);
    out.extend_from_slice(&source_ordinal.to_le_bytes());
    out.push(0);
    lp_utf16(&mut out, expression);
    out.extend_from_slice(&expression_trailer);
    lp_utf16(&mut out, "Linear Dimension-2");
    lp_utf16(&mut out, "mm");
    lp_utf16(&mut out, "d87");
    out.extend_from_slice(&0.635f64.to_le_bytes());
    out.extend_from_slice(&[0, 1, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out
}

#[test]
fn compact_null_owner_parameter_has_no_owner_binding() {
    for trailer in [[0, 0, 0, 1, 0], [0; 5]] {
        let parameter =
            parse_design_parameter_record(&compact_null_owner_parameter_record("6.35 mm", trailer))
                .expect("compact null-owner parameter");
        assert_eq!(parameter.class_tag.as_str(), "372");
        assert_eq!(parameter.record_index, 901);
        assert_eq!(parameter.source_ordinal, 87);
        assert_eq!(parameter.owner_record_index(), None);
        assert_eq!(parameter.expression(), "6.35 mm");
        assert_eq!(parameter.expression_offset(), 35);
        assert_eq!(parameter.source_kind(), "Linear Dimension-2");
        assert_eq!(
            parameter.unit().map(|field| field.value.as_str()),
            Some("mm")
        );
        assert_eq!(parameter.name(), "d87");
        assert_eq!(parameter.evaluated_value().get(), 0.635);
    }
}

#[test]
fn compact_null_owner_parameter_reads_a_low_source_ordinal() {
    for source_ordinal in [0, 1] {
        let parameter = parse_design_parameter_record(
            &compact_null_owner_parameter_record_with_ordinal("d87", [0; 5], source_ordinal),
        )
        .expect("compact null-owner parameter with a low ordinal");
        assert_eq!(parameter.source_ordinal, source_ordinal);
        assert_eq!(parameter.owner_record_index(), None);
        assert_eq!(parameter.expression(), "d87");
        assert_eq!(parameter.expression_offset(), 35);
    }
}

#[test]
fn compact_null_owner_parameter_requires_its_zero_run_trailer_and_tail() {
    let malformed = compact_null_owner_parameter_record("6.35 mm", [0, 0, 0, 2, 0]);
    assert!(parse_design_parameter_record(&malformed).is_none());

    let mut frame = compact_null_owner_parameter_record("6.35 mm", [0, 0, 0, 1, 0]);
    frame[23] = 1;
    assert!(parse_design_parameter_record(&frame).is_none());

    let mut frame = compact_null_owner_parameter_record("6.35 mm", [0, 0, 0, 1, 0]);
    frame[30] = 2;
    assert!(parse_design_parameter_record(&frame).is_none());

    let mut frame = compact_null_owner_parameter_record("6.35 mm", [0, 0, 0, 1, 0]);
    frame.push(0);
    assert!(parse_design_parameter_record(&frame).is_none());
}

#[test]
fn compact_null_owner_feature_parameter_reads_under_each_class_tag() {
    for class_tag in [b"256", b"373", b"999"] {
        for trailer in [[0, 0, 0, 1, 0], [0; 5]] {
            let mut frame = compact_null_owner_parameter_record("6.35 mm", trailer);
            frame[4..7].copy_from_slice(class_tag);
            let parameter =
                parse_design_parameter_record(&frame).expect("compact null-owner parameter");
            assert_eq!(parameter.class_tag.as_str().as_bytes(), class_tag);
            assert_eq!(parameter.record_index, 901);
            assert_eq!(parameter.source_ordinal, 87);
            assert_eq!(parameter.owner_record_index(), None);
            assert_eq!(parameter.expression(), "6.35 mm");
            assert_eq!(parameter.source_kind(), "Linear Dimension-2");
            assert_eq!(parameter.name(), "d87");
            assert_eq!(parameter.evaluated_value().get(), 0.635);
        }
    }
}

/// A compact document parameter frame: the null owner, the document
/// expression trailer, record index 901, and the tail naming collection 19.
fn compact_document_parameter_record(class_tag: &[u8; 3], source_kind: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(class_tag);
    out.extend_from_slice(&901u32.to_le_bytes());
    out.extend_from_slice(&[0; 15]);
    out.extend_from_slice(&6u32.to_le_bytes());
    out.push(0);
    lp_utf16(&mut out, "200 mm");
    out.extend_from_slice(&[0, 0, 0, 0, 1]);
    lp_utf16(&mut out, source_kind);
    lp_utf16(&mut out, "mm");
    lp_utf16(&mut out, "Ex");
    out.extend_from_slice(&20f64.to_le_bytes());
    out.extend_from_slice(&[0, 1, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out
}

#[test]
fn compact_document_parameter_reads_under_each_class_tag() {
    for class_tag in [b"280", b"372"] {
        let parameter = parse_design_parameter_record(&compact_document_parameter_record(
            class_tag,
            "User Parameter",
        ))
        .expect("compact document parameter");
        assert!(matches!(
            parameter.source(),
            crate::records::parameters::DesignParameterSource::User {
                family_discriminator: None,
                ..
            }
        ));
        assert_eq!(parameter.record_index, 901);
        assert_eq!(parameter.source_ordinal, 6);
        assert_eq!(parameter.owner_record_index(), None);
        assert_eq!(parameter.expression(), "200 mm");
        assert_eq!(parameter.expression_offset(), 35);
        assert_eq!(parameter.source_kind(), "User Parameter");
        assert_eq!(
            parameter.unit().map(|field| field.value.as_str()),
            Some("mm")
        );
        assert_eq!(parameter.name(), "Ex");
        assert_eq!(parameter.evaluated_value().get(), 20.0);
    }
}

#[test]
fn compact_document_trailer_requires_a_document_source_kind() {
    let frame = compact_document_parameter_record(b"280", "Linear Dimension-2");
    assert!(parse_design_parameter_record(&frame).is_none());

    let mut frame = compact_document_parameter_record(b"280", "User Parameter");
    let trailer = 31 + 4 + 2 * "200 mm".len();
    assert_eq!(frame[trailer..trailer + 5], [0, 0, 0, 0, 1]);
    frame[trailer + 2] = 1;
    assert!(parse_design_parameter_record(&frame).is_none());

    let mut frame = compact_document_parameter_record(b"280", "User Parameter");
    frame[trailer + 4] = 2;
    assert!(parse_design_parameter_record(&frame).is_none());
}

#[test]
fn compact_null_owner_feature_trailer_reads_a_document_source_kind() {
    for class_tag in [b"280", b"372"] {
        let mut frame = compact_document_parameter_record(class_tag, "User Parameter");
        let trailer = 31 + 4 + 2 * "200 mm".len();
        frame[trailer + 4] = 0;
        let parameter = parse_design_parameter_record(&frame).expect("compact null-owner form");
        assert!(matches!(
            parameter.source(),
            crate::records::parameters::DesignParameterSource::User {
                family_discriminator: None,
                ..
            }
        ));
        assert_eq!(parameter.owner_record_index(), None);
        assert_eq!(parameter.expression(), "200 mm");
        assert_eq!(parameter.source_kind(), "User Parameter");
        assert_eq!(parameter.name(), "Ex");
    }
}

#[test]
fn decode_reads_a_compact_document_parameter_as_a_bound_parameter() {
    use std::io::Write;
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let bulk = compact_document_parameter_record(b"280", "User Parameter");
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(stream, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            "B0556F58-EE09-46A7-B18F-E296F48E5B13",
            "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
            3,
            "CommonData",
            &[19],
        )],
        &[],
    );
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&metadata).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let decoded =
        crate::test_support::zip_fixture::with_scan(&archive, super::super::decode_parameters)
            .unwrap();
    let [parameter] = decoded.parameters.as_slice() else {
        panic!("expected the document parameter");
    };
    assert_eq!(parameter.name(), "Ex");
    assert!(decoded.unparsed.is_empty());
    assert!(decoded.trailer_flags.is_empty());
    assert!(decoded.null_owners.is_empty());
}
