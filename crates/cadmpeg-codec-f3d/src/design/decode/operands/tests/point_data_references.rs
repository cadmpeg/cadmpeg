// SPDX-License-Identifier: Apache-2.0
//! Scope references that the stream's type table registers as point-data
//! records or as placement constructions.

use crate::design::decode::meta::StreamTypes;
use crate::design::decode::operands::construction_groups::{
    parse_construction_operand_group, reference_group_parse, ConstructionOperandGroupParse,
    RecordFrame,
};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const POINT_DATA_TYPE: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
const PLACEMENT_TYPE: &str = "7B6C3C2D-4096-4E6D-B225-699E8C2D9355";
const GROUP_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";

fn frame() -> Vec<u8> {
    crate::test_support::pipe::hole_point_data_frame(355)
}

fn group_parse(
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> ConstructionOperandGroupParse {
    let bytes = frame();
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#343",
        DesignFeatureKind::Hole,
        343,
    );
    let record = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:design-record#355".to_owned(),
        record_index: 355,
        class_tag: "299".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    reference_group_parse(types, 355, || {
        parse_construction_operand_group(&bytes, &scope, 3, &RecordFrame::from(&record))
    })
}

#[test]
fn a_registered_point_data_record_is_no_group() {
    for type_guid in [POINT_DATA_TYPE, &POINT_DATA_TYPE.to_ascii_lowercase()] {
        let types = crate::design::decode::meta::StreamTypes::from_iter([(355, (type_guid, 3))]);
        assert!(matches!(
            group_parse(&types),
            ConstructionOperandGroupParse::NotAGroup
        ));
    }
}

#[test]
fn the_point_data_frame_under_a_group_type_or_without_a_type_row_stays_unclosed() {
    for types in [
        crate::design::decode::meta::StreamTypes::from_iter([(355, (GROUP_TYPE, 1))]),
        crate::design::decode::meta::StreamTypes::default(),
        crate::design::decode::meta::StreamTypes::from_iter([(354, (POINT_DATA_TYPE, 3))]),
    ] {
        assert!(matches!(
            group_parse(&types),
            ConstructionOperandGroupParse::Unclosed
        ));
    }
}

/// A version-6 placement of a primitive on the support selection at record 214.
/// Its first words read as the fields of an empty group with ordinal 1.
fn placement_frame() -> Vec<u8> {
    use crate::test_support::{indexed_header, push_marked_reference};

    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", 218);
    bytes.resize(49, 0);
    bytes.push(1);
    bytes.resize(77, 0);
    for word in [2_u32, 0, 1] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    push_marked_reference(&mut bytes, 214);
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, 245);
    bytes.extend_from_slice(&(4_u64 << 32).to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&110_u32.to_le_bytes());
    bytes.extend_from_slice(&0.25_f64.to_le_bytes());
    bytes.extend_from_slice(&110_u32.to_le_bytes());
    push_marked_reference(&mut bytes, 220);
    bytes.extend_from_slice(&[0; 2]);
    push_marked_reference(&mut bytes, 219);
    bytes.push(0);
    push_marked_reference(&mut bytes, 213);
    indexed_header(&mut bytes, *b"262", 218);
    bytes.extend_from_slice(&[0; 8]);
    push_marked_reference(&mut bytes, 28);
    bytes
}

fn placement_parse(types: &StreamTypes<'_>) -> ConstructionOperandGroupParse {
    let bytes = placement_frame();
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#213",
        DesignFeatureKind::BoxPrimitive,
        213,
    );
    let record = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:design-record#218".to_owned(),
        record_index: 218,
        class_tag: "256".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    reference_group_parse(types, 218, || {
        parse_construction_operand_group(&bytes, &scope, 1, &RecordFrame::from(&record))
    })
}

#[test]
fn a_registered_placement_of_a_primitive_is_no_unclosed_group() {
    for type_guid in [PLACEMENT_TYPE, &PLACEMENT_TYPE.to_ascii_lowercase()] {
        let types = StreamTypes::from_iter([(218, (type_guid, 6))]);
        assert!(matches!(
            placement_parse(&types),
            ConstructionOperandGroupParse::NotAGroup
        ));
    }
    for types in [
        StreamTypes::from_iter([(218, (GROUP_TYPE, 1))]),
        StreamTypes::default(),
    ] {
        assert!(matches!(
            placement_parse(&types),
            ConstructionOperandGroupParse::Unclosed
        ));
    }
}
