// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::extrude_selections::{
    decode_extrude_selection_groups, decode_extrude_selection_members,
};
use crate::test_support::read_emboss_construction;
use crate::test_support::{indexed_header, push_marked_reference};
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

fn scope(stream: &str) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#40"),
        DesignFeatureKind::Emboss,
        40,
    )
    .unwrap();
    read_emboss_construction(&mut scope, [7, 9]);
    scope
}

fn compact_group(
    bytes: &mut Vec<u8>,
    stream: &str,
    record: u32,
    member: u32,
) -> DesignRecordHeader {
    let offset = cadmpeg_core::decode::u64_from_index(bytes.len());
    indexed_header(bytes, *b"900", record);
    bytes.extend_from_slice(&[0; 10]);
    push_marked_reference(bytes, 40);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(bytes, member);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0.0f64.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(bytes, record + 2);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_marked_reference(bytes, record + 1);
    bytes.push(0);
    push_marked_reference(bytes, 40);
    indexed_header(bytes, *b"901", record);
    DesignRecordHeader {
        id: format!("{stream}:record#{record}"),
        byte_offset: offset,
        class_tag: "900".to_owned().try_into().unwrap(),
        record_index: record,
    }
}

#[test]
fn emboss_auxiliary_counted_frame_uses_its_table_slot_without_asserting_contours() {
    let name = format!(
        "{}/Design1/BulkStream.dat",
        crate::manifest::GENERATED_DESIGN_ASSET_FOLDER
    );
    let stream = cadmpeg_f3d_native::ids::native_scope(&name);
    let scope = scope(&stream);
    let mut bytes = Vec::new();
    let headers = [
        compact_group(&mut bytes, &stream, 41, 44),
        compact_group(&mut bytes, &stream, 72, 80),
    ];
    let archive = crate::test_support::zip_fixture::f3d_with_configuration(&[], &name, &bytes);
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let groups = decode_extrude_selection_groups(
            scan,
            std::slice::from_ref(&scope),
            &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
        )
        .unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].record_index, 72);
        assert_eq!(groups[0].scope_reference_ordinal, 8);
        assert_eq!(groups[0].members()[0].value, 80);
        assert!(decode_extrude_selection_members(
            scan,
            &[scope],
            &groups,
            &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
        )
        .unwrap()
        .is_empty());
    });
}
