use super::super::MeshReference as CombineReference;
use super::*;
use crate::test_support::mesh_feature::reference;

fn scope(version: u32, flagged: bool) -> Vec<u8> {
    let mut bytes = vec![0; 21];
    if flagged {
        bytes[20] = 1;
        bytes.extend_from_slice(&77u32.to_le_bytes());
    }
    bytes.extend_from_slice(&2u32.to_le_bytes());
    if version == 2 {
        bytes.extend_from_slice(&19u32.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&reference(43));
    bytes.extend_from_slice(&reference(41));
    bytes.extend_from_slice(&reference(51));
    bytes.extend_from_slice(&reference(52));
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&reference(42));
    bytes
}

fn read(bytes: &[u8], version: u32) -> MeshCombineScope<'_> {
    crate::test_support::with_decode_context(|ctx| {
        read_scope(ctx, View::over_retained(bytes), version)
    })
    .unwrap()
}

#[test]
fn a_complete_combine_states_its_target_group_before_its_tool_groups() {
    for version in [1, 2] {
        let mut bytes = scope(version, false);
        let (groups, operation) = read(&bytes, version).operation().unwrap();
        assert_eq!(groups, [Some(42), Some(43), Some(41)]);
        assert_eq!(operation.output_geometry, Some(51));
        assert_eq!(operation.input_geometry, Some(52));
        assert_eq!(
            operation.settings,
            DesignMeshSettings::Combine {
                operation: 2,
                algorithm: (version == 2).then_some(19),
                keep_tools: 0,
            }
        );
        bytes.pop();
        assert!(read(&bytes, version).operation().is_none());
    }
}

#[test]
fn combine_oversized_count_keeps_the_declared_count_and_readable_prefix() {
    let mut bytes = scope(2, false);
    bytes[30..34].copy_from_slice(&u32::MAX.to_le_bytes());
    bytes.truncate(45);
    let parsed = read(&bytes, 2);
    assert_eq!(parsed.tool_count, Some(u32::MAX));
    assert_eq!(parsed.tools, [CombineReference::Local(43)]);
    assert!(parsed.framing.is_some());
    assert_eq!(parsed.target, None);
}

#[test]
fn combine_registered_versions_select_their_own_grammar() {
    use crate::metastream::{MetaStream, RecordIndexEntry};
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentTypeData};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;
    for version in [1, 2, 3] {
        let mut bytes = scope(version, false);
        bytes[..4].copy_from_slice(&3u32.to_le_bytes());
        bytes[4..7].copy_from_slice(b"256");
        bytes[7..11].copy_from_slice(&7u32.to_le_bytes());
        let meta = std::sync::Arc::new(MetaStream {
            types: vec![SegmentTypeData {
                byte_offset: 0,
                type_guid: "EE0E56E8-5894-4D65-BAF4-9DAAF811307F"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Guid {
                    value: "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF"
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    offset: 0,
                },
                version,
                version_offset: 0,
                module: "Fusion".into(),
                entities: ReferenceRun::unlocated(vec![7]),
            }],
            records: vec![RecordIndexEntry {
                entity_id: 7,
                bulk_offset: 0,
            }],
            secondary_records: Vec::new(),
        });
        let records = crate::design::decode::mesh_operations::tests::index_records(&bytes, meta);
        let parsed =
            crate::test_support::with_decode_context(|ctx| records.combine_scope(ctx, 7)).unwrap();
        if version == 3 {
            assert_eq!(parsed, Err(MeshOperationFraming("combine scope record")));
        } else {
            let parsed = parsed.unwrap();
            assert_eq!(parsed.version, version);
            assert_eq!(parsed.control, Some(2));
            assert_eq!(parsed.target, Some(CombineReference::Local(42)));
            assert_eq!(parsed.framing, None);
        }
    }
}
