// SPDX-License-Identifier: Apache-2.0
//! Compact parameter frames with the null owner.

use super::super::parse_design_parameter_record;
use super::{compact_parameter_record, parameter_type_metadata, CompactParameter};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterKind};

/// A compact null-owner parameter frame with class tag `372`, record index
/// 901, and the twelve-byte tail naming collection 19.
pub(super) fn compact_null_owner_parameter_record(
    expression: &str,
    expression_trailer: [u8; 5],
) -> Vec<u8> {
    compact_null_owner_parameter_record_with_ordinal(expression, expression_trailer, 87)
}

fn compact_null_owner_parameter_record_with_ordinal(
    expression: &str,
    expression_trailer: [u8; 5],
    source_ordinal: u32,
) -> Vec<u8> {
    compact_parameter_record(CompactParameter {
        class_tag: b"372",
        record_index: 901,
        owner: None,
        source_ordinal,
        expression,
        expression_trailer,
        source_kind: "Linear Dimension-2",
        unit: Some("mm"),
        name: "d87",
        evaluated_value: 0.635,
        collection: 19,
    })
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

fn compact_document_parameter_record(class_tag: &[u8; 3], source_kind: &str) -> Vec<u8> {
    compact_parameter_record(CompactParameter {
        class_tag,
        record_index: 901,
        owner: None,
        source_ordinal: 6,
        expression: "200 mm",
        expression_trailer: [0, 0, 0, 0, 1],
        source_kind,
        unit: Some("mm"),
        name: "Ex",
        evaluated_value: 20.0,
        collection: 19,
    })
}

#[test]
fn decode_reads_a_compact_document_parameter_as_a_bound_parameter() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let bulk = compact_document_parameter_record(b"280", "User Parameter");
    let metadata = parameter_type_metadata();
    let archive = crate::test_support::zip_fixture::design_stream_archive(stream, &bulk, &metadata);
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

#[test]
fn the_document_trailer_states_a_document_parameter_in_every_language() {
    for source_kind in ["User Parameter", "Benutzerparameter", "ユーザー パラメータ"] {
        let parameter =
            parse_design_parameter_record(&compact_document_parameter_record(b"280", source_kind))
                .expect("document parameter");
        assert_eq!(parameter.kind(), DesignParameterKind::User);
        assert_eq!(parameter.source_kind(), source_kind);
        let stored = json::to_value(&parameter).unwrap();
        let read: DesignParameter = json::from_value(stored).unwrap();
        assert_eq!(read, parameter);
    }
}
