use super::*;
use crate::test_support::mesh_feature::reference;

fn record(index: u32, length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    bytes[..4].copy_from_slice(&3u32.to_le_bytes());
    bytes[4..7].copy_from_slice(b"714");
    bytes[7..11].copy_from_slice(&index.to_le_bytes());
    bytes
}

/// The mesh-operation records of the stream `bytes` that `meta` frames.
pub(super) fn index_records(
    bytes: &[u8],
    meta: std::sync::Arc<crate::metastream::MetaStream>,
) -> MeshOperationRecords<'_> {
    let frames = crate::design::decode::meta::collect_cached_design_primary_frames(bytes, &meta)
        .unwrap_or_default();
    MeshOperationRecords::index(
        View::over_retained(bytes),
        meta,
        std::sync::Arc::new(frames),
    )
}

fn put(bytes: &mut [u8], offset: usize, value: &[u8]) {
    bytes[offset..offset + value.len()].copy_from_slice(value);
}

fn tail(bytes: &mut [u8], offset: usize, output: u32, input: u32, group: u32) {
    put(bytes, offset, &reference(output));
    put(bytes, offset + 11, &reference(input));
    put(bytes, offset + 26, &reference(group));
}

fn flagged(scope: &[u8], word: u32) -> Vec<u8> {
    let mut bytes = scope[..20].to_vec();
    bytes.push(1);
    bytes.extend_from_slice(&word.to_le_bytes());
    bytes.extend_from_slice(&scope[21..]);
    bytes
}

#[test]
fn removal_scope_reads_its_source_before_the_counted_scope_guid() {
    let mut scope = record(7, 108);
    put(&mut scope, 21, &reference(8));
    put(&mut scope, 32, &36u32.to_le_bytes());
    let read = read_scope(MeshOperationKind::Remove, &scope).unwrap();
    assert_eq!(read.fields, MeshOperationFields::Remove);
    assert_eq!(read.source_group, 8);
    assert_eq!(read.input_geometry, 0);
    assert_eq!(read.output_geometry, None);
    assert_eq!(read.tail_error, None);
    assert!(read.deviations.is_empty());
    let read = read_scope(MeshOperationKind::Remove, &flagged(&scope, 9)).unwrap();
    assert_eq!(read.source_group, 8);
    assert_eq!(read.prefix_word, Some(9));
    assert_eq!(read.tail_error, None);
}

#[test]
fn removal_scope_keeps_its_kind_when_the_source_reference_is_truncated() {
    let mut scope = record(7, 31);
    put(&mut scope, 21, &[1, 8, 0, 0, 0]);
    let read = read_scope(MeshOperationKind::Remove, &scope).unwrap();
    assert_eq!(read.fields, MeshOperationFields::Remove);
    assert_eq!(read.source_group, 0);
    assert_eq!(
        read.tail_error,
        Some(MeshOperationFraming("source group reference"))
    );
}

#[test]
fn reverse_normals_scope_stores_its_geometry_tail_at_offset_21() {
    let mut scope = record(7, 128);
    tail(&mut scope, 21, 30, 20, 8);
    let read = read_scope(MeshOperationKind::ReverseNormals, &scope).unwrap();
    assert_eq!(read.fields, MeshOperationFields::ReverseNormals);
    assert_eq!(read.prefix_word, None);
    assert_eq!(read.output_geometry, Some(30));
    assert_eq!(read.input_geometry, 20);
    assert_eq!(read.source_group, 8);
    assert!(read.deviations.is_empty());
}

#[test]
fn flagged_scope_stores_a_prefix_word_and_moves_its_fields_four_bytes() {
    let mut scope = record(7, 128);
    put(&mut scope, 21, &reference(11));
    tail(&mut scope, 32, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Shell, &flagged(&scope, 9)).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Shell {
            thickness_owner: 11
        }
    );
    assert_eq!(read.prefix_word, Some(9));
    assert_eq!(read.source_group, 8);
}

#[test]
fn smooth_scope_stores_its_owner_at_offset_21() {
    let mut scope = record(7, 128);
    put(&mut scope, 21, &reference(11));
    tail(&mut scope, 32, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Smooth, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Smooth {
            smoothness_owner: 11
        }
    );
    assert_eq!(read.input_geometry, 20);
}

#[test]
fn reduce_scope_stores_three_owners_and_two_selectors() {
    let mut scope = record(7, 128);
    put(&mut scope, 21, &reference(12));
    put(&mut scope, 32, &1u32.to_le_bytes());
    put(&mut scope, 37, &reference(11));
    put(&mut scope, 48, &2u32.to_le_bytes());
    put(&mut scope, 52, &reference(13));
    tail(&mut scope, 63, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Reduce, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Reduce {
            tolerance_owner: 12,
            distribution: 1,
            proportion_owner: 11,
            target: 2,
            face_count_owner: 13,
        }
    );
    assert_eq!(read.output_geometry, Some(30));
    assert_eq!(read.source_group, 8);
}

#[test]
fn repair_scope_stores_two_owners_and_two_selectors() {
    let mut scope = record(7, 128);
    put(&mut scope, 21, &reference(11));
    put(&mut scope, 32, &reference(12));
    put(&mut scope, 43, &2u32.to_le_bytes());
    put(&mut scope, 47, &3u32.to_le_bytes());
    tail(&mut scope, 51, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Repair, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Repair {
            density_owner: 11,
            offset_owner: 12,
            rebuild_mode: 2,
            method: 3,
        }
    );
    assert_eq!(read.input_geometry, 20);
}

#[test]
fn remesh_scope_stores_its_shape_preservation_owner_before_the_edge_length() {
    let mut scope = record(7, 128);
    put(&mut scope, 27, &reference(11));
    put(&mut scope, 39, &reference(12));
    put(&mut scope, 50, &1u32.to_le_bytes());
    tail(&mut scope, 54, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Remesh, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Remesh {
            density_owner: None,
            preserve_sharp_edges: false,
            distribution: 0,
            shape_preservation_owner: Some(11),
            preserve_boundaries: false,
            edge_length_owner: Some(12),
            target: 1,
        }
    );
    assert!(read.deviations.is_empty());
    assert_eq!(read.source_group, 8);
}

#[test]
fn density_remesh_scope_stores_its_density_owner_first() {
    let mut scope = record(7, 128);
    put(&mut scope, 21, &reference(11));
    put(&mut scope, 32, &[1]);
    put(&mut scope, 37, &reference(12));
    put(&mut scope, 48, &[1]);
    tail(&mut scope, 54, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Remesh, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Remesh {
            density_owner: Some(11),
            preserve_sharp_edges: true,
            distribution: 0,
            shape_preservation_owner: Some(12),
            preserve_boundaries: true,
            edge_length_owner: None,
            target: 0,
        }
    );
    assert!(read.deviations.is_empty());
    assert_eq!(read.source_group, 8);
}

#[test]
fn a_remesh_flag_other_than_zero_or_one_is_a_deviation() {
    let mut scope = record(7, 128);
    put(&mut scope, 21, &reference(11));
    put(&mut scope, 32, &[2]);
    put(&mut scope, 37, &reference(12));
    put(&mut scope, 48, &[3]);
    tail(&mut scope, 54, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Remesh, &scope).unwrap();
    assert_eq!(
        read.deviations,
        [("sharp-edges flag", 2), ("preserve-boundaries flag", 3)]
    );
    assert_eq!(read.source_group, 8);
}

#[test]
fn uniform_remesh_scope_stores_a_null_shape_preservation_reference() {
    let mut scope = record(7, 128);
    put(&mut scope, 23, &1u32.to_le_bytes());
    put(&mut scope, 29, &reference(12));
    put(&mut scope, 40, &1u32.to_le_bytes());
    tail(&mut scope, 44, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Remesh, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Remesh {
            density_owner: None,
            preserve_sharp_edges: false,
            distribution: 1,
            shape_preservation_owner: None,
            preserve_boundaries: false,
            edge_length_owner: Some(12),
            target: 1,
        }
    );
    assert!(read.deviations.is_empty());
}

#[test]
fn section_scope_stores_a_null_output_geometry_reference() {
    let mut scope = record(7, 128);
    put(&mut scope, 21, &reference(8));
    put(&mut scope, 32, &reference(5));
    put(&mut scope, 44, &reference(20));
    put(&mut scope, 59, &reference(8));
    let read = read_scope(MeshOperationKind::Section, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Section {
            section_group: 8,
            sketch_scope: 5,
        }
    );
    assert_eq!(read.output_geometry, None);
    assert_eq!(read.input_geometry, 20);
    assert_eq!(read.source_group, 8);
}

#[test]
fn scope_framing_failures_name_the_field() {
    let mut scope = record(7, 128);
    tail(&mut scope, 21, 30, 20, 8);
    let mut nonzero = scope.clone();
    nonzero[15] = 1;
    assert_eq!(
        read_scope(MeshOperationKind::ReverseNormals, &nonzero),
        Err(MeshOperationFraming("scope zero run"))
    );
    let mut flag = scope.clone();
    flag[20] = 2;
    assert_eq!(
        read_scope(MeshOperationKind::ReverseNormals, &flag),
        Err(MeshOperationFraming("scope flag"))
    );
    assert_eq!(
        read_scope(MeshOperationKind::ReverseNormals, &scope[..40])
            .unwrap()
            .tail_error,
        Some(MeshOperationFraming("input geometry reference"))
    );
    let mut null_input = scope;
    put(&mut null_input, 32, &[0; 11]);
    assert_eq!(
        read_scope(MeshOperationKind::ReverseNormals, &null_input)
            .unwrap()
            .tail_error,
        Some(MeshOperationFraming("input geometry reference"))
    );
}

/// The tail of a source member after its body reference.
fn selection_tail(words: [u32; 2]) -> Vec<u8> {
    let mut bytes = reference(395).to_vec();
    bytes.extend_from_slice(&words[0].to_le_bytes());
    for guid in [
        "11111111-2222-4333-8444-555555555555",
        "66666666-7777-4888-8999-aaaaaaaaaaaa",
    ] {
        crate::test_support::lp_utf16(&mut bytes, guid);
    }
    bytes.extend_from_slice(&words[1].to_le_bytes());
    bytes
}

#[test]
fn a_source_member_tail_gives_its_two_selection_words() {
    let words = |bytes: &[u8]| {
        selection_words(&mut Cursor {
            bytes,
            at: 0,
            deviations: Vec::new(),
        })
    };
    for stored in [[1, 2], [3, 0]] {
        assert_eq!(words(&selection_tail(stored)), Some(stored));
    }
    let tail = selection_tail([1, 2]);
    assert_eq!(words(&tail[..tail.len() - 1]), None);
    let mut no_reference = tail.clone();
    no_reference[0] = 0;
    assert_eq!(words(&no_reference), None);
    let mut no_guid = tail;
    no_guid[19] = b'x';
    assert_eq!(words(&no_guid), None);
}

fn source_stream(
    count: u32,
    members: &[(u32, u32)],
) -> (Vec<u8>, std::sync::Arc<crate::metastream::MetaStream>) {
    use crate::metastream::{MetaStream, RecordIndexEntry};
    use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData};
    use crate::records::identity::ReferenceRun;

    let mut stream = record(8, 25 + 11 * members.len());
    stream[4..7].copy_from_slice(b"256");
    let mut records = vec![RecordIndexEntry {
        entity_id: 8,
        bulk_offset: 0,
    }];
    put(&mut stream, 21, &count.to_le_bytes());
    for (ordinal, (member, _)) in members.iter().enumerate() {
        put(&mut stream, 25 + 11 * ordinal, &reference(*member));
    }
    for (member, body) in members {
        let mut bytes = record(*member, 32);
        bytes[4..7].copy_from_slice(b"257");
        put(&mut bytes, 21, &reference(*body));
        bytes.extend_from_slice(&selection_tail([1, 2]));
        records.push(RecordIndexEntry {
            entity_id: u64::from(*member),
            bulk_offset: u64::try_from(stream.len()).unwrap(),
        });
        stream.extend_from_slice(&bytes);
    }
    for (_, body) in members {
        let mut bytes = record(*body, 11);
        bytes[4..7].copy_from_slice(b"258");
        records.push(RecordIndexEntry {
            entity_id: u64::from(*body),
            bulk_offset: u64::try_from(stream.len()).unwrap(),
        });
        stream.extend_from_slice(&bytes);
    }
    let row = |guid: &str, base: &str, entities: Vec<u64>| SegmentTypeData {
        byte_offset: 0,
        type_guid: guid.to_owned().try_into().unwrap(),
        type_guid_offset: 0,
        base_type_guid: BaseTypeGuid::Guid {
            value: base.to_owned().try_into().unwrap(),
            offset: 0,
        },
        version: 0,
        version_offset: 0,
        module: "Fusion".into(),
        entities: ReferenceRun::unlocated(entities),
    };
    let mut body_row = row(
        "EA90DA22-556C-4C61-89BB-20C2681B7A9D",
        "CB844AB6-240D-4FC9-9C9F-3679DC896D6F",
        members.iter().map(|(_, body)| u64::from(*body)).collect(),
    );
    body_row.module = "ParaMesh".into();
    let meta = MetaStream {
        types: vec![
            row(
                "22975A91-16AD-4CC9-A5E4-B4F8B4C27881",
                "2CA5A1CD-C99B-4C9B-91AF-57989148E841",
                vec![8],
            ),
            row(
                "1AA9CC7B-5C34-45DA-AE14-0444E7F966F2",
                "6144EA59-3ACA-4172-9F14-A6531E94D69B",
                members.iter().map(|(index, _)| u64::from(*index)).collect(),
            ),
            body_row,
        ],
        records,
        secondary_records: Vec::new(),
    };
    (stream, std::sync::Arc::new(meta))
}

#[test]
fn scope_validation_requires_the_operation_type_and_version() {
    let (stream, mut meta) = source_stream(1, &[(41, 9)]);
    let row = &mut std::sync::Arc::make_mut(&mut meta).types[0];
    row.type_guid = "4AB7A6BD-C40C-4C44-B7CA-0D415B6E4412"
        .to_owned()
        .try_into()
        .unwrap();
    row.base_type_guid = crate::records::entity_header::BaseTypeGuid::Guid {
        value: "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF"
            .to_owned()
            .try_into()
            .unwrap(),
        offset: 0,
    };
    let records = index_records(&stream, meta.clone());
    assert_eq!(
        records
            .validate_scope(MeshOperationKind::ReverseNormals, 8)
            .map(View::window),
        Ok(&stream[..36])
    );
    assert!(records
        .validate_scope(MeshOperationKind::Section, 8)
        .is_err());
    std::sync::Arc::make_mut(&mut meta).types[0].version = 1;
    assert!(index_records(&stream, meta)
        .validate_scope(MeshOperationKind::ReverseNormals, 8)
        .is_err());
}

#[test]
fn smooth_controls_survive_a_truncated_geometry_tail() {
    let mut scope = record(7, 34);
    put(&mut scope, 21, &reference(11));
    let read = read_scope(MeshOperationKind::Smooth, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Smooth {
            smoothness_owner: 11
        }
    );
    assert_eq!(
        read.tail_error,
        Some(MeshOperationFraming("input geometry reference"))
    );
}

#[test]
fn null_smoothness_owner_retains_geometry_and_source_references() {
    let mut scope = record(7, 60);
    tail(&mut scope, 22, 30, 20, 8);
    let read = read_scope(MeshOperationKind::Smooth, &scope).unwrap();
    assert_eq!(
        read.fields,
        MeshOperationFields::Smooth {
            smoothness_owner: 0
        }
    );
    assert_eq!(read.output_geometry, Some(30));
    assert_eq!(read.input_geometry, 20);
    assert_eq!(read.source_group, 8);
    assert_eq!(read.tail_error, None);
}

#[test]
fn truncated_conversion_does_not_state_an_unread_wrapper_as_zero() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

    const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut stream = record(7, 25);
    stream[4..7].copy_from_slice(b"256");
    stream.extend_from_slice(&2u32.to_le_bytes());
    stream.extend_from_slice(&reference(12));
    stream.push(1);
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            "62B85DC3-27B5-47BA-9F13-B2527B72EE49",
            "2EDC2536-D95B-4469-8ACA-DC07124D9C43",
            4,
            "Fusion",
            &[7],
        )],
        &[(7, 0)],
    );
    let archive =
        crate::test_support::zip_fixture::design_stream_archive(ENTRY, &stream, &metadata);
    let scope = DesignParameterScope::empty(
        &format!("f3d:{ENTRY}:design-parameter-scope#0"),
        DesignFeatureKind::try_from("Convert Mesh".to_owned()).unwrap(),
        7,
    );
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let held = crate::test_support::with_decode_context(|ctx| {
            read(
                ctx,
                scan,
                std::slice::from_ref(&scope),
                &HashSet::from([scope.id.clone()]),
            )
        })
        .unwrap();
        let [(_, sources)] = held.sources.as_slice() else {
            panic!("conversion sources")
        };
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].wrapper, Some(12));
        assert_eq!(sources[1].wrapper, None);
        assert!(!held
            .losses
            .iter()
            .any(|loss| loss.message.contains("output wrapper references")));
    });
}

#[test]
fn repair_remesh_and_shell_state_the_owners_that_they_name() {
    assert_eq!(
        stated_settings(MeshOperationFields::Repair {
            density_owner: 11,
            offset_owner: 0,
            rebuild_mode: 2,
            method: 3,
        }),
        Some(DesignMeshSettings::Repair {
            density_owner: Some(11),
            offset_owner: None,
            rebuild_mode: 2,
            method: 3,
        })
    );
    assert_eq!(
        stated_settings(MeshOperationFields::Remesh {
            density_owner: None,
            preserve_sharp_edges: true,
            distribution: 1,
            shape_preservation_owner: Some(13),
            preserve_boundaries: false,
            edge_length_owner: Some(12),
            target: 1,
        }),
        Some(DesignMeshSettings::Remesh {
            density_owner: None,
            preserve_sharp_edges: true,
            distribution: 1,
            shape_preservation_owner: Some(13),
            preserve_boundaries: false,
            edge_length_owner: Some(12),
            target: 1,
        })
    );
    assert_eq!(
        stated_settings(MeshOperationFields::Shell { thickness_owner: 0 }),
        Some(DesignMeshSettings::Shell {
            thickness_owner: None
        })
    );
    assert_eq!(
        stated_settings(MeshOperationFields::Section {
            section_group: 8,
            sketch_scope: 9,
        }),
        None
    );
}

#[test]
fn combine_and_plane_cut_charge_only_the_source_fields_read() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

    const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
    for (kind, guid, version) in [
        ("MeshCombine", "EE0E56E8-5894-4D65-BAF4-9DAAF811307F", 2),
        ("MeshPlaneCut", "E3EB3760-4362-48D6-ABF3-698B0C12C5A9", 1),
    ] {
        for partial in [false, true] {
            let mut stream = record(
                7,
                if partial {
                    25
                } else if kind == "MeshCombine" {
                    50
                } else {
                    170
                },
            );
            stream[4..7].copy_from_slice(b"256");
            put(&mut stream, 21, &2u32.to_le_bytes());
            if !partial && kind == "MeshPlaneCut" {
                put(&mut stream, 25, &16u32.to_le_bytes());
            }
            let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
                &[(
                    guid,
                    "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF",
                    version,
                    "Fusion",
                    &[7],
                )],
                &[(7, 0)],
            );
            let archive =
                crate::test_support::zip_fixture::design_stream_archive(ENTRY, &stream, &metadata);
            let scope = DesignParameterScope::empty(
                &format!("f3d:{ENTRY}:design-parameter-scope#7"),
                DesignFeatureKind::try_from(kind.to_owned()).unwrap(),
                7,
            );
            crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let read_with = |timeline| {
                    crate::test_support::with_decode_context(|ctx| {
                        read(ctx, scan, std::slice::from_ref(&scope), &timeline)
                    })
                    .unwrap()
                };
                let held = read_with(HashSet::from([scope.id.clone()]));
                let [loss] = held.losses.as_slice() else {
                    panic!("one source loss for {kind}")
                };
                if kind == "MeshCombine" {
                    assert!(loss.message.contains("combine control"));
                    assert_eq!(loss.message.contains("combine tool count"), !partial);
                } else {
                    assert!(loss.message.contains("plane-cut mode"));
                    assert_eq!(loss.message.contains("plane-cut matrix values"), !partial);
                }
                assert!(read_with(HashSet::new()).losses.is_empty());
            });
        }
    }
}
