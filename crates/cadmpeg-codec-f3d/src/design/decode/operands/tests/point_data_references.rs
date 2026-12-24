// SPDX-License-Identifier: Apache-2.0
//! Scope references that the stream's type table registers as point-data
//! records.

use crate::design::decode::operands::construction_groups::{
    parse_construction_operand_group, reference_group_parse, ConstructionOperandGroupParse,
    RecordFrame,
};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const POINT_DATA_TYPE: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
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
