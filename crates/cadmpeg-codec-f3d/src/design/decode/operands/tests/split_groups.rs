// SPDX-License-Identifier: Apache-2.0

use super::super::construction_groups::{parse_construction_operand_group_in_stream, RecordFrame};
use crate::design::test_support::design_type;
use crate::metastream::{MetaStream, RecordIndexEntry};
use crate::test_support::{indexed_header, push_marked_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const SCOPE: u32 = 17;
const GROUP: u32 = 100;
const BODY_GROUP: u32 = 200;
const COMPANION: u32 = 300;

fn scope(kind: DesignFeatureKind, references: Vec<u32>) -> DesignParameterScope {
    let mut draft =
        DesignParameterScope::try_empty("f3d:Design/BulkStream.dat:scope#17", kind, SCOPE)
            .unwrap()
            .into_draft();
    draft.reference_members = ReferenceRun::unlocated(references);
    draft.layout_fixture_frame();
    DesignParameterScope::try_new(draft).unwrap()
}

fn append_group(
    bytes: &mut Vec<u8>,
    index: u32,
    member: u32,
    role: DesignOperandRole,
    flags: [u8; 2],
) -> RecordFrame {
    let byte_offset = u64_from_index(bytes.len());
    indexed_header(bytes, *b"256", index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(bytes, member);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(bytes, index + 40);
    bytes.extend_from_slice(&role.raw().to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    push_marked_reference(bytes, COMPANION);
    bytes.extend_from_slice(&flags);
    push_marked_reference(bytes, index + 1);
    bytes.push(0);
    push_marked_reference(bytes, SCOPE);
    indexed_header(bytes, *b"258", index);
    RecordFrame {
        byte_offset,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: index,
    }
}

fn fusion_type(guid: &str, base: &str, version: u32, entities: Vec<u64>) -> SegmentTypeData {
    design_type(guid, Some(base), version, "Fusion", entities)
}

fn fixture(flags: [u8; 2]) -> (Vec<u8>, MetaStream, [RecordFrame; 2]) {
    let mut bytes = Vec::new();
    let tools = append_group(
        &mut bytes,
        GROUP,
        GROUP + 2,
        DesignOperandRole::ROLE_0X21,
        flags,
    );
    let targets = append_group(
        &mut bytes,
        BODY_GROUP,
        BODY_GROUP + 2,
        DesignOperandRole::BODIES_A,
        [0, 0],
    );
    let companion_offset = u64_from_index(bytes.len());
    indexed_header(&mut bytes, *b"257", COMPANION);
    let metadata = MetaStream {
        types: vec![
            fusion_type(
                "2CA5A1CD-C99B-4C9B-91AF-57989148E841",
                "F8CD0BB3-2CE6-4236-8C1B-6D0638BF215F",
                1,
                vec![u64::from(GROUP), u64::from(BODY_GROUP)],
            ),
            fusion_type(
                "5FBE538E-139B-46D4-BCAF-CC796D1E1F78",
                "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
                0,
                vec![u64::from(COMPANION)],
            ),
        ],
        records: vec![
            RecordIndexEntry {
                entity_id: u64::from(GROUP),
                bulk_offset: tools.byte_offset,
            },
            RecordIndexEntry {
                entity_id: u64::from(BODY_GROUP),
                bulk_offset: targets.byte_offset,
            },
            RecordIndexEntry {
                entity_id: u64::from(COMPANION),
                bulk_offset: companion_offset,
            },
        ],
        secondary_records: Vec::new(),
    };
    (bytes, metadata, [tools, targets])
}

#[test]
fn compact_split_groups_keep_the_ordered_member_runs() {
    let (bytes, metadata, headers) = fixture([0, 0]);
    let owner = scope(
        DesignFeatureKind::Split,
        vec![GROUP, GROUP + 2, BODY_GROUP, BODY_GROUP + 2],
    );
    for (header, ordinal, role) in [
        (&headers[0], 0, DesignOperandRole::ROLE_0X21),
        (&headers[1], 2, DesignOperandRole::BODIES_A),
    ] {
        let offsets = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let group = parse_construction_operand_group_in_stream(
            &bytes,
            &owner,
            ordinal,
            header,
            &offsets,
            Some(&metadata),
        )
        .complete()
        .expect("the registered compact group closes");
        assert_eq!(group.role(), role);
        assert_eq!(group.scope_reference_ordinal, ordinal);
        assert_eq!(
            group
                .members()
                .iter()
                .map(|member| member.value)
                .collect::<Vec<_>>(),
            [header.record_index + 2]
        );
        assert_eq!(
            group.frame.trailing_records()[0].value,
            header.record_index + 40
        );
        assert!(!group.frame.closing_flag);
    }
}
