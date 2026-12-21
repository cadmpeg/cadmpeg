// SPDX-License-Identifier: Apache-2.0
//! Scope references that the stream's type table registers as point-data
//! records.

use std::collections::HashMap;

use crate::design::decode::operands::construction_groups::{
    parse_construction_operand_group, reference_group_parse, ConstructionOperandGroupParse,
    RecordFrame,
};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const POINT_DATA_TYPE: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
const GROUP_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";

/// A Hole point-data record (index 355, class tag 299) with its point and
/// direction lanes, its paired header, and the records that follow it, as a
/// version-3 point-data record stores them.
const POINT_DATA_FRAME: [&str; 13] = [
    "0300000032393963010000000000000000000000000000000000000000000000",
    "000000000000000000000000000000000040000000000000f83f000000000000",
    "00400a000000000000000000f0bf000000000000f0bf000000000000f0bf0100",
    "0000015f01000000000000000000000100000001820100000000000000000000",
    "0000040000000000000000000000000004010000601b5d4a0279fb3e04010000",
    "0165010000000000000000010000016401000000000000000000015701000000",
    "000000000003000000323538630100000000000000000000011b000000000000",
    "0000000300000032393164010000000000000000000000000000000001010100",
    "0000015f010000000000000000f48c2a91286006000163010000000000000000",
    "108d2a9128600600000000000000000003000000333938650100000000000000",
    "0000000001000000000000000000000000030000003330376601000000000000",
    "0000000000010000000001670100000000000000000003000000333937670100",
    "00000000000000000000001a010000000000007600000000000000",
];

fn frame() -> Vec<u8> {
    let hex = POINT_DATA_FRAME.concat();
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

fn group_parse(types: &HashMap<u64, (&str, u32)>) -> ConstructionOperandGroupParse {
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
        let types = HashMap::from([(355, (type_guid, 3))]);
        assert!(matches!(
            group_parse(&types),
            ConstructionOperandGroupParse::NotAGroup
        ));
    }
}

#[test]
fn the_point_data_frame_under_a_group_type_or_without_a_type_row_stays_unclosed() {
    for types in [
        HashMap::from([(355, (GROUP_TYPE, 1))]),
        HashMap::new(),
        HashMap::from([(354, (POINT_DATA_TYPE, 3))]),
    ] {
        assert!(matches!(
            group_parse(&types),
            ConstructionOperandGroupParse::Unclosed
        ));
    }
}
