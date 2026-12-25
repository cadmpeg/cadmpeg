// SPDX-License-Identifier: Apache-2.0

#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

use crate::test_support::zip_fixture::design_stream_archive;
use cadmpeg_core::decode::u64_from_index;

use std::io::{Cursor, Write};

use zip::CompressionMethod;

use crate::test_support::lp_ascii;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::zip_fixture::with_scan;

#[test]
fn flat_pattern_settings_retain_the_complete_type_table_and_related_headers() {
    use crate::records::sheet_metal_settings::{PAIRED_GUID, SETTINGS_GUID};

    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let meta_name = "FlatPatternAssetSubType/Design1/MetaStream.dat";
    let bulk_name = "FlatPatternAssetSubType/Design1/BulkStream.dat";
    for (version, expected_types) in [(1, 3), (2, 3), (4, 0)] {
        let meta = design_metastream_with_records(
            &[
                (SETTINGS_GUID, "", version, "Fusion", &[50]),
                (PAIRED_GUID, "", 0, "Fusion", &[]),
                (
                    super::FEATURE_TIMELINE_TYPE_GUID,
                    super::FEATURE_TIMELINE_BASE_TYPE_GUID,
                    2,
                    "Fusion",
                    &[35],
                ),
            ],
            &[(50, 0), (35, 11)],
        );
        let mut bulk = Vec::new();
        lp_ascii(&mut bulk, "256");
        bulk.extend_from_slice(&50u32.to_le_bytes());
        lp_ascii(&mut bulk, "258");
        bulk.extend_from_slice(&35u64.to_le_bytes());
        lp_ascii(&mut bulk, "Timeline");
        bulk.extend_from_slice(&[0, 0, 1]);
        bulk.extend_from_slice(&50u64.to_le_bytes());
        bulk.extend_from_slice(&[0, 0]);
        bulk.extend_from_slice(&1u32.to_le_bytes());
        bulk.push(1);
        bulk.extend_from_slice(&50u64.to_le_bytes());
        bulk.extend_from_slice(&[0, 0]);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(meta_name, stored).unwrap();
        zip.write_all(&meta).unwrap();
        zip.start_file(bulk_name, stored).unwrap();
        zip.write_all(&bulk).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        with_scan(&archive, |scan| {
            let _ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let types = super::decode_types(scan).unwrap();
            assert_eq!(types.len(), expected_types);
            let timelines = super::decode_feature_timelines(scan, &mut Vec::new()).unwrap();
            if expected_types != 0 {
                assert_eq!(timelines.len(), 1);
                assert_eq!(timelines[0].record_index.get(), 35);
                assert_eq!(timelines[0].context_record_index.get(), 50);
                assert_eq!(timelines[0].frame().items()[0].value, 50);
                assert_eq!(types[0].type_guid.as_str(), SETTINGS_GUID);
                assert_eq!(types[1].type_guid.as_str(), PAIRED_GUID);
                assert_eq!(
                    types[0].entities.values().copied().collect::<Vec<_>>(),
                    [50]
                );
                let headers = crate::design::decode::sketch::decode_related_record_headers(
                    scan,
                    &[(crate::ids::native_scope(bulk_name), 50)],
                )
                .unwrap();
                assert_eq!(headers.len(), 1);
                assert_eq!(headers[0].record_index, 50);
                assert_eq!(headers[0].byte_offset, 0);
                assert_eq!(headers[0].class_tag.as_str(), "256");
                assert_eq!(
                    crate::ids::native_stream(&headers[0].id),
                    Some(crate::ids::native_scope(bulk_name).as_str())
                );
            } else {
                assert!(timelines.is_empty());
            }
        });
    }
}

use super::decode_component_naming_spaces;

#[test]
fn bulk_metadata_reuses_the_parsed_type_table() {
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let meta = design_metastream_with_records(
        &[(
            "11111111-2222-3333-4444-555555555555",
            "21F379C8-CAFD-4985-B461-767673A4C502",
            0,
            "Component",
            &[17],
        )],
        &[],
    );
    let bulk_name = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(bulk_name, stored).unwrap();
    zip.write_all(&[]).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&meta).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    with_scan(&bytes, |scan| {
        let first = super::metadata_for_bulk_stream(scan, bulk_name)?.unwrap();
        let second = super::metadata_for_bulk_stream(scan, bulk_name)?.unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        assert_eq!(first.types.len(), 1);
        assert_eq!(
            first.types[0]
                .entities
                .values()
                .copied()
                .collect::<Vec<_>>(),
            [17]
        );
        Ok::<_, cadmpeg_core::CodecError>(())
    })
    .unwrap();
}

#[test]
fn design_type_copy_keeps_table_entities_module_and_id() {
    let meta_name = "FusionAssetName[Active]/Design1/MetaStream.dat";
    let meta = design_metastream_with_records(
        &[(
            "11111111-2222-3333-4444-555555555555",
            "21F379C8-CAFD-4985-B461-767673A4C502",
            0,
            "Component",
            &[17],
        )],
        &[],
    );
    let archive =
        design_stream_archive("FusionAssetName[Active]/Design1/BulkStream.dat", &[], &meta);
    let types = with_scan(&archive, super::decode_types).unwrap();
    assert_eq!(types.len(), 1);
    assert_eq!(types[0].module, "Component");
    assert_eq!(
        types[0].entities.values().copied().collect::<Vec<_>>(),
        [17]
    );
    assert_eq!(
        types[0].id(),
        &crate::ids::native_design_type_id(meta_name, types[0].byte_offset)
    );
}

#[test]
fn stream_type_indexes_refuse_limits_and_match_escaped_scope() {
    let prefix = "Fusion% Asset:Name[Active]/Design1/";
    let bulk_name = format!("{prefix}BulkStream.dat");
    let meta_name = format!("{prefix}MetaStream.dat");
    let type_guid = "11111111-2222-3333-4444-555555555555";
    let design_type =
        crate::design::test_support::design_type(type_guid, None, 7, "Fusion", vec![17]);
    let design_type = crate::records::entity_header::SegmentType::try_new(
        crate::ids::native_design_type_id(&meta_name, 0),
        design_type,
    )
    .unwrap();
    let types = [design_type];
    let by_entity = super::stream_types_by_entity(&types, &bulk_name);
    assert_eq!(by_entity.get(17), Some((type_guid, 7)));
    let by_class = super::stream_types_by_class_tag(&types, &bulk_name);
    assert_eq!(
        by_class
            .get(&256)
            .map(|design_type| design_type.type_guid.as_str()),
        Some(type_guid)
    );
    assert!(super::stream_types_by_entity(&types, "other/BulkStream.dat").is_empty());
}

#[test]
fn stream_types_cache_shares_table_and_invalidates_on_change() {
    let meta_name = "DesignMeta/MetaStream.dat";
    let bulk_name = "DesignMeta/BulkStream.dat";
    let make_types = |version: u32| -> Vec<crate::records::entity_header::SegmentType> {
        (0_u64..20)
            .map(|i| {
                let guid = format!("11111111-2222-3333-4444-{i:012}");
                let mut design_type = crate::design::test_support::design_type(
                    &guid,
                    None,
                    version,
                    "Fusion",
                    vec![i],
                );
                design_type.byte_offset = i;
                crate::records::entity_header::SegmentType::try_new(
                    crate::ids::native_design_type_id(meta_name, i),
                    design_type,
                )
                .unwrap()
            })
            .collect()
    };
    let mut types = make_types(3);
    let first = super::stream_types_by_entity(&types, bulk_name);
    let second = super::stream_types_by_entity(&types, bulk_name);
    assert_eq!(
        first.get(5),
        Some(("11111111-2222-3333-4444-000000000005", 3))
    );
    match (&first, &second) {
        (
            super::StreamTypes::Cached { by_entity: a, .. },
            super::StreamTypes::Cached { by_entity: b, .. },
        ) => assert!(std::sync::Arc::ptr_eq(a, b)),
        _ => panic!("expected cached StreamTypes for >= 16 types"),
    }
    drop(first);
    drop(second);
    // Replace contents in place and verify invalidation via length/fingerprint.
    types = make_types(9);
    let refreshed = super::stream_types_by_entity(&types, bulk_name);
    assert_eq!(
        refreshed.get(5),
        Some(("11111111-2222-3333-4444-000000000005", 9))
    );
    drop(refreshed);
    // Mutate a non-quartile row in place (index 3 is outside 0, 5, 10, 15, 19).
    types[3].set_version(12);
    let middle_refreshed = super::stream_types_by_entity(&types, bulk_name);
    assert_eq!(
        middle_refreshed.get(3),
        Some(("11111111-2222-3333-4444-000000000003", 12))
    );
}

#[test]
fn design_primary_frames_index_one_registered_frame() {
    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&42_u32.to_le_bytes());
    let meta = crate::metastream::MetaStream {
        types: vec![crate::design::test_support::design_type(
            "00000000-0000-0000-0000-000000000001",
            None,
            0,
            "Test",
            vec![42],
        )],
        records: vec![crate::design::test_support::primary_record(42, 0)],
        secondary_records: Vec::new(),
    };
    let frames = super::design_primary_frames(&bytes, &meta).unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].entity_id, 42);
}

#[test]
fn typed_primary_frames_index_one_typed_frame() {
    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&42_u32.to_le_bytes());
    let type_guid = "00000000-0000-0000-0000-000000000001";
    let meta = crate::metastream::MetaStream {
        types: vec![crate::design::test_support::design_type(
            type_guid,
            None,
            0,
            "Test",
            vec![42],
        )],
        records: vec![crate::design::test_support::primary_record(42, 0)],
        secondary_records: Vec::new(),
    };
    let frames = super::typed_primary_frames(&bytes, &meta, type_guid, "test").unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].entity_id, 42);
}

#[test]
fn unreadable_primary_headers_keep_their_indexed_sibling() {
    const GUID: &str = "00000000-0000-0000-0000-000000000001";
    for (class, stored_entity, registered) in [
        ("bad", 41u32, vec![41, 42]),
        ("257", 41, vec![41, 42]),
        ("256", 43, vec![41, 42]),
        ("256", 41, vec![42]),
    ] {
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, class);
        bytes.extend_from_slice(&stored_entity.to_le_bytes());
        let sibling_start = bytes.len();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&42u32.to_le_bytes());
        let meta = crate::metastream::MetaStream {
            types: vec![crate::design::test_support::design_type(
                GUID, None, 0, "Test", registered,
            )],
            records: vec![
                crate::design::test_support::primary_record(41, 0),
                crate::design::test_support::primary_record(42, sibling_start),
            ],
            secondary_records: Vec::new(),
        };
        let mut given_up = Vec::new();
        let (frames, _) = super::collect_design_primary_frames_with_cache(
            &bytes,
            &meta,
            "Design/BulkStream.dat",
            &mut given_up,
        )
        .unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].entity_id, 42);
        assert_eq!(frames[0].start, sibling_start);
        assert_eq!(
            given_up
                .iter()
                .map(super::super::record::GivenUpFrame::span)
                .collect::<Vec<_>>(),
            [("Design/BulkStream.dat", 0..sibling_start)]
        );
        assert_eq!(
            given_up[0].reason().0,
            cadmpeg_ir::unknown::part::Cause::Unreadable
        );
        let typed = super::typed_primary_frames(&bytes, &meta, GUID, "synthetic").unwrap();
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0].entity_id, 42);
    }
}

#[test]
fn unreadable_nested_header_keeps_its_primary_sibling() {
    let mut bytes = Vec::new();
    for entity in [41u32, 43, 42] {
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&entity.to_le_bytes());
    }
    let meta = crate::metastream::MetaStream {
        types: vec![crate::design::test_support::design_type(
            "00000000-0000-0000-0000-000000000001",
            None,
            0,
            "Test",
            vec![41, 42],
        )],
        records: vec![
            crate::design::test_support::primary_record(41, 0),
            crate::design::test_support::primary_record(42, 22),
        ],
        secondary_records: vec![crate::design::test_support::primary_record(41, 11)],
    };
    let mut given_up = Vec::new();
    let (frames, _) = super::collect_design_primary_frames_with_cache(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut given_up,
    )
    .unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].entity_id, 42);
    assert_eq!(
        given_up
            .iter()
            .map(super::super::record::GivenUpFrame::span)
            .collect::<Vec<_>>(),
        [("Design/BulkStream.dat", 0..22)]
    );
}

#[test]
fn unread_primary_headers_are_given_up_once_for_the_design_stream() {
    const GUID: &str = "00000000-0000-0000-0000-000000000001";
    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, "bad");
    bulk.extend_from_slice(&41u32.to_le_bytes());
    let sibling_start = bulk.len();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&42u32.to_le_bytes());
    let meta = design_metastream_with_records(
        &[(GUID, "", 0, "Test", &[41, 42])],
        &[(41, 0), (42, u64_from_index(sibling_start))],
    );
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&meta).unwrap();
    let source = zip.finish().unwrap().into_inner();
    with_scan(&source, |scan| {
        let given_up = super::primary_frames_given_up(scan).unwrap();
        assert_eq!(
            given_up
                .iter()
                .map(super::super::record::GivenUpFrame::span)
                .collect::<Vec<_>>(),
            [(
                "FusionAssetName[Active]/Design1/BulkStream.dat",
                0..sibling_start
            )]
        );
        let (cause, text) = given_up[0].reason();
        assert_eq!(cause, cadmpeg_ir::unknown::part::Cause::Unreadable);
        assert!(text.contains("record 41"), "{text}");
    });
}

#[test]
fn feature_timeline_items_follow_the_counted_vector() {
    use std::collections::HashMap;

    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0]);
    for target in [17_u64, 101, 102] {
        bulk.push(1);
        bulk.extend_from_slice(&target.to_le_bytes());
        bulk.extend_from_slice(&[0, 0]);
        if target == 17 {
            bulk.extend_from_slice(&2_u32.to_le_bytes());
        }
    }
    let frame = 0..bulk.len();
    let admitted = super::parse_feature_timeline_record(
        &bulk,
        "Design/BulkStream.dat",
        frame,
        ("256", 35),
        0,
        &HashMap::new(),
    )
    .unwrap()
    .0;
    assert_eq!(
        admitted
            .frame()
            .items()
            .iter()
            .map(|item| item.value)
            .collect::<Vec<_>>(),
        [101, 102]
    );
}

/// A timeline record whose item run is `items`, where `None` is a null item.
fn timeline_with_items(items: &[Option<u64>]) -> Vec<u8> {
    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0, 1]);
    bulk.extend_from_slice(&17_u64.to_le_bytes());
    bulk.extend_from_slice(&[0, 0]);
    bulk.extend_from_slice(&u32::try_from(items.len()).unwrap().to_le_bytes());
    for item in items {
        match item {
            Some(target) => {
                bulk.push(1);
                bulk.extend_from_slice(&target.to_le_bytes());
                bulk.extend_from_slice(&[0, 0]);
            }
            None => bulk.push(0),
        }
    }
    bulk
}

fn timeline_item_values(bulk: &[u8]) -> Option<Vec<u64>> {
    super::parse_feature_timeline_record(
        bulk,
        "Design/BulkStream.dat",
        0..bulk.len(),
        ("256", 35),
        0,
        &std::collections::HashMap::new(),
    )
    .map(|(timeline, _)| {
        timeline
            .frame()
            .items()
            .iter()
            .map(|item| item.value)
            .collect()
    })
}

#[test]
fn feature_timeline_trailing_null_items_take_no_position() {
    assert_eq!(
        timeline_item_values(&timeline_with_items(&[Some(101), Some(102), None])),
        Some(vec![101, 102])
    );
    assert_eq!(
        timeline_item_values(&timeline_with_items(&[Some(101), None, None])),
        Some(vec![101])
    );
}

#[test]
fn feature_timeline_reads_references_after_null_items() {
    assert_eq!(
        timeline_item_values(&timeline_with_items(&[
            None,
            Some(101),
            None,
            None,
            Some(102),
            None
        ])),
        Some(vec![101, 102])
    );
}

#[test]
fn feature_timeline_id_escapes_its_stream_scope() {
    use std::collections::HashMap;

    let stream = "Fusion% Asset:Name[Active]/Design1/BulkStream.dat";
    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0, 1]);
    bulk.extend_from_slice(&17_u64.to_le_bytes());
    bulk.extend_from_slice(&[0, 0]);
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    let timeline = super::parse_feature_timeline_record(
        &bulk,
        stream,
        0..bulk.len(),
        ("256", 35),
        0,
        &HashMap::new(),
    )
    .unwrap()
    .0;
    let expected_id = crate::ids::native_design_feature_timeline_id(stream, 0);
    assert_eq!(timeline.id(), &expected_id);
}

#[test]
fn feature_timeline_null_slot_assumption_is_reported_only_for_a_complete_frame() {
    let meta = design_metastream_with_records(
        &[(
            super::FEATURE_TIMELINE_TYPE_GUID,
            super::FEATURE_TIMELINE_BASE_TYPE_GUID,
            3,
            "Fusion",
            &[35],
        )],
        &[(35, 0)],
    );
    let archive = |bulk: &[u8]| {
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(bulk).unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(&meta).unwrap();
        zip.finish().unwrap().into_inner()
    };
    for (items, expected_losses) in [
        (vec![Some(101), None, Some(102)], 1),
        (vec![None, Some(101)], 1),
        (vec![Some(101), None], 0),
        (vec![None, None], 0),
    ] {
        let bulk = timeline_with_items(&items);
        let mut losses = Vec::new();
        let timelines = with_scan(&archive(&bulk), |scan| {
            super::decode_feature_timelines(scan, &mut losses)
        })
        .unwrap();
        assert_eq!(timelines.len(), 1);
        assert_eq!(losses.len(), expected_losses);
        if expected_losses != 0 {
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::FeatureTimelineNullSlotAssumed
                    .note("")
                    .code
            );
        }
        let mut invalid = bulk;
        invalid.push(1);
        let mut invalid_losses = Vec::new();
        let decoded = with_scan(&archive(&invalid), |scan| {
            super::decode_feature_timelines(scan, &mut invalid_losses)
        })
        .unwrap();
        assert!(decoded.is_empty());
        assert_eq!(
            crate::test_support::loss_codes(&invalid_losses),
            [cadmpeg_ir::unknown::part::record_undecoded_kind()]
        );
    }
}

#[test]
fn feature_timelines_decode_one_timeline_record() {
    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0, 1]);
    bulk.extend_from_slice(&17_u64.to_le_bytes());
    bulk.extend_from_slice(&[0, 0]);
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    let meta = design_metastream_with_records(
        &[
            (
                super::FEATURE_TIMELINE_TYPE_GUID,
                super::FEATURE_TIMELINE_BASE_TYPE_GUID,
                super::FEATURE_TIMELINE_TYPE_VERSIONS[0],
                "Fusion",
                &[35],
            ),
            (
                "11111111-2222-3333-4444-555555555555",
                "",
                0,
                "Fusion",
                &[17],
            ),
        ],
        &[(35, 0)],
    );
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&meta).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let admitted = with_scan(&archive, |scan| {
        super::decode_feature_timelines(scan, &mut Vec::new())
    })
    .unwrap();
    assert_eq!(admitted.len(), 1);
    assert_eq!(admitted[0].record_index.get(), 35);
}

#[test]
fn component_naming_space_binds_component_entity_to_context_uuid() {
    const COMPONENT_TYPE_GUID: &str = "11111111-2222-3333-4444-555555555555";
    const CONTEXT_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    fn archive(bulk: &[u8]) -> Vec<u8> {
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let meta = design_metastream_with_records(
            &[(
                COMPONENT_TYPE_GUID,
                "21F379C8-CAFD-4985-B461-767673A4C502",
                0,
                "Component",
                &[17],
            )],
            &[],
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(bulk).unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(&meta).unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn binding(out: &mut Vec<u8>, component: u64, reserved_len: usize, context_uuid: &str) {
        out.push(1);
        out.extend_from_slice(&component.to_le_bytes());
        out.extend(std::iter::repeat_n(0, reserved_len));
        out.extend_from_slice(&36_u32.to_le_bytes());
        for code_unit in context_uuid.encode_utf16() {
            out.extend_from_slice(&code_unit.to_le_bytes());
        }
    }

    fn typed_binding(out: &mut Vec<u8>, component: u64, reserved_len: usize, context_uuid: &str) {
        out.push(1);
        out.extend_from_slice(&component.to_le_bytes());
        out.extend_from_slice(
            &(u32::try_from(COMPONENT_TYPE_GUID.len()).expect("fixture value fits u32"))
                .to_le_bytes(),
        );
        out.extend_from_slice(COMPONENT_TYPE_GUID.as_bytes());
        out.extend(std::iter::repeat_n(0, reserved_len));
        out.extend_from_slice(&36_u32.to_le_bytes());
        for code_unit in context_uuid.encode_utf16() {
            out.extend_from_slice(&code_unit.to_le_bytes());
        }
    }

    for reserved_len in [2, 3] {
        let mut bulk = vec![0xaa, 0xbb];
        let marker = bulk.len();
        binding(&mut bulk, 17, reserved_len, CONTEXT_UUID);
        let decoded = with_scan(&archive(&bulk), decode_component_naming_spaces)
            .expect("component naming space")
            .spaces;
        let [space] = decoded.as_slice() else {
            panic!("expected one component naming space");
        };
        assert_eq!(space.component_record_index, 17);
        assert_eq!(space.context_uuid.as_str(), CONTEXT_UUID);
        assert_eq!(space.byte_offset, u64_from_index(marker));
        assert_eq!(
            space.context_uuid_offset,
            u64_from_index(marker + 9 + reserved_len)
        );
    }

    for reserved_len in [2, 3] {
        let mut typed = vec![0xaa, 0xbb];
        let typed_marker = typed.len();
        typed_binding(&mut typed, 17, reserved_len, CONTEXT_UUID);
        let decoded = with_scan(&archive(&typed), |scan| {
            decode_component_naming_spaces(scan).map(|decoded| decoded.spaces)
        })
        .expect("typed component naming space");
        let [space] = decoded.as_slice() else {
            panic!("expected one typed component naming space");
        };
        assert_eq!(space.component_record_index, 17);
        assert_eq!(space.context_uuid.as_str(), CONTEXT_UUID);
        assert_eq!(space.byte_offset, u64_from_index(typed_marker));
        assert_eq!(
            space.context_uuid_offset,
            u64_from_index(typed_marker + 9 + 4 + COMPONENT_TYPE_GUID.len() + reserved_len)
        );
    }

    // The component's definition record ends with its name after the UUID;
    // a name that does not end the record is not the component's.
    for (record_end, expected) in [(true, Some("Base0")), (false, None)] {
        let mut named = vec![0xaa, 0xbb];
        binding(&mut named, 17, 2, CONTEXT_UUID);
        let name_at = named.len();
        named.extend_from_slice(&5_u32.to_le_bytes());
        for code_unit in "Base0".encode_utf16() {
            named.extend_from_slice(&code_unit.to_le_bytes());
        }
        named.extend_from_slice(&[0, 0]);
        if record_end {
            named.extend_from_slice(&3_u32.to_le_bytes());
            named.extend_from_slice(b"262");
            named.extend_from_slice(&18_u32.to_le_bytes());
        } else {
            named.extend_from_slice(&[7; 11]);
        }
        let decoded = with_scan(&archive(&named), decode_component_naming_spaces)
            .expect("named component naming space")
            .spaces;
        let [space] = decoded.as_slice() else {
            panic!("expected one component naming space");
        };
        assert_eq!(space.name.as_deref(), expected);
        assert_eq!(space.name_offset, expected.map(|_| u64_from_index(name_at)));
    }

    for reference_first in [false, true] {
        let mut definition = Vec::new();
        binding(&mut definition, 17, 2, CONTEXT_UUID);
        definition.extend_from_slice(&4_u32.to_le_bytes());
        for code_unit in "Base".encode_utf16() {
            definition.extend_from_slice(&code_unit.to_le_bytes());
        }
        definition.extend_from_slice(&[0, 0]);
        definition.extend_from_slice(&3_u32.to_le_bytes());
        definition.extend_from_slice(b"262");
        definition.extend_from_slice(&18_u32.to_le_bytes());
        let mut reference = Vec::new();
        binding(
            &mut reference,
            17,
            3,
            "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb",
        );
        let bulk = if reference_first {
            [reference, definition].concat()
        } else {
            [definition, reference].concat()
        };
        let decoded = with_scan(&archive(&bulk), decode_component_naming_spaces)
            .expect("definition selects the local namespace");
        assert_eq!(decoded.reference_contexts, 1);
        let spaces = decoded.spaces;
        assert_eq!(spaces.len(), 1);
        assert_eq!(spaces[0].context_uuid.as_str(), CONTEXT_UUID);
        assert_eq!(spaces[0].name.as_deref(), Some("Base"));
    }

    let mut overlapping_reference = vec![1];
    binding(
        &mut overlapping_reference,
        17,
        2,
        "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb",
    );
    typed_binding(&mut overlapping_reference, 17, 2, CONTEXT_UUID);
    let decoded = with_scan(&archive(&overlapping_reference), |scan| {
        decode_component_naming_spaces(scan).map(|decoded| decoded.spaces)
    })
    .expect("typed binding beside an overlapping 01 01 reference");
    let [space] = decoded.as_slice() else {
        panic!("expected one component naming space");
    };
    assert_eq!(space.context_uuid.as_str(), CONTEXT_UUID);

    // A component definition stored as two records that repeat one record
    // index, each naming the component, binds one context UUID in each.
    let revised_uuid = "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb";
    let header = |out: &mut Vec<u8>, class_tag: &[u8; 3], record_index: u32| {
        out.extend_from_slice(&3_u32.to_le_bytes());
        out.extend_from_slice(class_tag);
        out.extend_from_slice(&record_index.to_le_bytes());
    };
    let named = |out: &mut Vec<u8>, name: &str| {
        out.extend_from_slice(
            &(u32::try_from(name.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        for code_unit in name.encode_utf16() {
            out.extend_from_slice(&code_unit.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    };
    let revisions = |second_index: u32, second_name: &str| {
        let mut bulk = Vec::new();
        header(&mut bulk, b"290", 16);
        binding(&mut bulk, 17, 3, CONTEXT_UUID);
        named(&mut bulk, "Feet");
        header(&mut bulk, b"334", second_index);
        binding(&mut bulk, 17, 3, revised_uuid);
        named(&mut bulk, second_name);
        header(&mut bulk, b"300", 99);
        bulk
    };
    let decoded = with_scan(
        &archive(&revisions(16, "Feet")),
        decode_component_naming_spaces,
    )
    .expect("one binding per revision")
    .spaces;
    let mut bound = decoded
        .iter()
        .map(|space| (space.context_uuid.as_str(), space.name.as_deref()))
        .collect::<Vec<_>>();
    bound.sort_unstable();
    assert_eq!(
        bound,
        [(CONTEXT_UUID, Some("Feet")), (revised_uuid, Some("Feet"))]
    );
    // A second UUID in a record with another index, or under another name,
    // is no revision.
    assert!(with_scan(
        &archive(&revisions(18, "Feet")),
        decode_component_naming_spaces
    )
    .is_err());
    assert!(with_scan(
        &archive(&revisions(16, "Legs")),
        decode_component_naming_spaces
    )
    .is_err());

    let mut conflicting = Vec::new();
    binding(&mut conflicting, 17, 3, CONTEXT_UUID);
    binding(
        &mut conflicting,
        17,
        3,
        "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb",
    );
    let error = with_scan(&archive(&conflicting), |scan| {
        decode_component_naming_spaces(scan)
    })
    .expect_err("conflicting component UUIDs must be rejected");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
}

#[test]
fn component_naming_space_binds_through_a_linked_entity() {
    const CONTEXT_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    /// The link entity 5 is registered to `link_type_guid`, or to no type.
    fn archive(link_type_guid: Option<&str>) -> Vec<u8> {
        let component = (
            "11111111-2222-3333-4444-555555555555",
            "21F379C8-CAFD-4985-B461-767673A4C502",
            0,
            "Component",
            &[17_u64][..],
        );
        let types = match link_type_guid {
            Some(link_type_guid) => vec![
                component,
                (
                    link_type_guid,
                    "046D6232-EDAB-414D-9CB0-A2E3F115AE1C",
                    4,
                    "Fusion",
                    &[5_u64][..],
                ),
            ],
            None => vec![component],
        };
        let meta = design_metastream_with_records(&types, &[]);
        let mut bulk = vec![0xaa, 0xbb, 1];
        bulk.extend_from_slice(&17_u64.to_le_bytes());
        bulk.extend_from_slice(&[0, 0, 1]);
        bulk.extend_from_slice(&5_u64.to_le_bytes());
        bulk.extend_from_slice(&[0, 0]);
        crate::test_support::lp_utf16(&mut bulk, CONTEXT_UUID);
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(&bulk).unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(&meta).unwrap();
        zip.finish().unwrap().into_inner()
    }

    let spaces = with_scan(
        &archive(Some("8ACBA2E5-5A4C-4438-8351-276DE96E6982")),
        decode_component_naming_spaces,
    )
    .expect("linked component naming space")
    .spaces;
    let [space] = spaces.as_slice() else {
        panic!("expected one component naming space");
    };
    assert_eq!(space.component_record_index, 17);
    assert_eq!(space.context_uuid.as_str(), CONTEXT_UUID);
    assert_eq!(space.byte_offset, 2);
    assert_eq!(space.context_uuid_offset, u64_from_index(2 + 11 + 11));

    // A link entity the stream registers to no type binds the same way.
    let unregistered = with_scan(&archive(None), decode_component_naming_spaces)
        .expect("component naming space through an unregistered entity")
        .spaces;
    assert_eq!(unregistered, spaces);

    let unbound = with_scan(
        &archive(Some("99999999-8888-7777-6666-555555555555")),
        decode_component_naming_spaces,
    )
    .expect("a link entity of another type leaves the component unbound");
    assert!(unbound.spaces.is_empty());
    assert_eq!(unbound.unbound, 1);
}

#[test]
fn component_naming_space_keeps_context_and_id() {
    let bulk_name = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let context_uuid = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let meta = design_metastream_with_records(
        &[(
            "11111111-2222-3333-4444-555555555555",
            "21F379C8-CAFD-4985-B461-767673A4C502",
            0,
            "Component",
            &[17],
        )],
        &[],
    );
    let mut bulk = vec![0xaa, 0xbb, 1];
    bulk.extend_from_slice(&17_u64.to_le_bytes());
    bulk.extend_from_slice(&[0, 0]);
    crate::test_support::lp_utf16(&mut bulk, context_uuid);
    let archive = design_stream_archive(bulk_name, &bulk, &meta);
    let spaces = with_scan(&archive, super::decode_component_naming_spaces)
        .unwrap()
        .spaces;
    assert_eq!(spaces.len(), 1);
    assert_eq!(spaces[0].context_uuid.as_str(), context_uuid);
    assert_eq!(
        spaces[0].id,
        crate::ids::native_design_component_naming_space_id(bulk_name, 2)
    );
}

#[test]
fn unbound_component_entity_is_tolerated_and_reported() {
    fn archive(bulk: &[u8]) -> Vec<u8> {
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let meta = design_metastream_with_records(
            &[(
                "11111111-2222-3333-4444-555555555555",
                "21F379C8-CAFD-4985-B461-767673A4C502",
                0,
                "Component",
                &[17],
            )],
            &[],
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(bulk).unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(&meta).unwrap();
        zip.finish().unwrap().into_inner()
    }

    let decoded = with_scan(&archive(&[]), decode_component_naming_spaces)
        .expect("an unbound component entity is tolerated");
    assert!(decoded.spaces.is_empty());
    assert_eq!(decoded.unbound, 1);
}

#[test]
fn partially_unbound_stream_keeps_the_bound_component() {
    const COMPONENT_TYPE_GUID: &str = "11111111-2222-3333-4444-555555555555";
    const CONTEXT_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    fn archive(bulk: &[u8], entities: &[u64]) -> Vec<u8> {
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let meta = design_metastream_with_records(
            &[(
                COMPONENT_TYPE_GUID,
                "21F379C8-CAFD-4985-B461-767673A4C502",
                0,
                "Component",
                entities,
            )],
            &[],
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(bulk).unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(&meta).unwrap();
        zip.finish().unwrap().into_inner()
    }

    let mut bulk = vec![0xaa, 0xbb, 1];
    bulk.extend_from_slice(&17_u64.to_le_bytes());
    bulk.extend_from_slice(&[0, 0]);
    crate::test_support::lp_utf16(&mut bulk, CONTEXT_UUID);
    let decoded = with_scan(&archive(&bulk, &[17, 18]), decode_component_naming_spaces)
        .expect("a partially unbound stream keeps its bound component");
    let [space] = decoded.spaces.as_slice() else {
        panic!("expected one component naming space");
    };
    assert_eq!(space.component_record_index, 17);
    assert_eq!(space.context_uuid.as_str(), CONTEXT_UUID);
    assert_eq!(decoded.unbound, 1);
}

#[test]
fn design_feature_timeline_versions_share_variable_width_local_references() {
    const INLINE_TYPE_GUID: &str = "11111111-2222-3333-4444-555555555555";

    fn local_reference(out: &mut Vec<u8>, target: u64, inline_type: bool) {
        out.push(1);
        out.extend_from_slice(&target.to_le_bytes());
        if inline_type {
            lp_ascii(out, INLINE_TYPE_GUID);
        }
        out.extend_from_slice(&[0, 0]);
    }
    fn archive(meta: &[u8], bulk: &[u8]) -> Vec<u8> {
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(bulk).unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(meta).unwrap();
        zip.finish().unwrap().into_inner()
    }

    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0]);
    local_reference(&mut bulk, 17, false);
    bulk.extend_from_slice(&2_u32.to_le_bytes());
    local_reference(&mut bulk, 101, false);
    local_reference(&mut bulk, 102, true);
    for version in crate::design::decode::meta::FEATURE_TIMELINE_TYPE_VERSIONS {
        let meta = design_metastream_with_records(
            &[
                (
                    crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID,
                    crate::design::decode::meta::FEATURE_TIMELINE_BASE_TYPE_GUID,
                    version,
                    "Fusion",
                    &[35],
                ),
                (INLINE_TYPE_GUID, "", 0, "Fusion", &[17, 101, 102]),
            ],
            &[(35, 0)],
        );
        let decoded = with_scan(&archive(&meta, &bulk), |scan| {
            crate::design::decode::meta::decode_feature_timelines(scan, &mut Vec::new())
        })
        .expect("exact feature timeline");
        let [timeline] = decoded.as_slice() else {
            panic!("expected one timeline record");
        };
        assert_eq!(timeline.record_index.get(), 35);
        assert_eq!(timeline.context_record_index.get(), 17);
        assert_eq!(
            timeline
                .frame()
                .items()
                .iter()
                .map(|item| item.value)
                .collect::<Vec<_>>(),
            [101, 102]
        );
        assert_eq!(timeline.frame().frame_length(), u64_from_index(bulk.len()));
        for item in timeline.frame().items() {
            assert_eq!(
                u64::from_le_bytes(
                    bulk[usize::try_from(item.offset).expect("fixture offset fits address space")
                        ..usize::try_from(item.offset).expect("fixture offset fits address space")
                            + 8]
                        .try_into()
                        .expect("timeline target")
                ),
                item.value
            );
        }

        let mut duplicate = bulk.clone();
        let second_offset = usize::try_from(timeline.frame().items()[1].offset)
            .expect("fixture offset fits address space");
        duplicate[second_offset..second_offset + 8].copy_from_slice(&101_u64.to_le_bytes());
        let mut losses = Vec::new();
        let decoded = with_scan(&archive(&meta, &duplicate), |scan| {
            crate::design::decode::meta::decode_feature_timelines(scan, &mut losses)
        })
        .unwrap();
        assert!(decoded.is_empty());
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [cadmpeg_ir::unknown::part::record_undecoded_kind()]
        );

        let mut sibling = bulk.clone();
        sibling[7..15].copy_from_slice(&36u64.to_le_bytes());
        let sibling_start = duplicate.len();
        duplicate.extend_from_slice(&sibling);
        let sibling_meta = design_metastream_with_records(
            &[
                (
                    super::FEATURE_TIMELINE_TYPE_GUID,
                    super::FEATURE_TIMELINE_BASE_TYPE_GUID,
                    version,
                    "Fusion",
                    &[35, 36],
                ),
                (INLINE_TYPE_GUID, "", 0, "Fusion", &[17, 101, 102]),
            ],
            &[(35, 0), (36, u64_from_index(sibling_start))],
        );
        let mut losses = Vec::new();
        let decoded = with_scan(&archive(&sibling_meta, &duplicate), |scan| {
            super::decode_feature_timelines(scan, &mut losses)
        })
        .unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].record_index.get(), 36);
        assert_eq!(
            decoded[0]
                .frame()
                .items()
                .iter()
                .map(|item| item.value)
                .collect::<Vec<_>>(),
            [101, 102]
        );
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [cadmpeg_ir::unknown::part::record_undecoded_kind()]
        );

        let mut mismatched_inline_type = bulk.clone();
        let inline_type_at = mismatched_inline_type
            .windows(INLINE_TYPE_GUID.len())
            .position(|window| window == INLINE_TYPE_GUID.as_bytes())
            .expect("inline type GUID");
        mismatched_inline_type[inline_type_at] = b'2';
        let mut losses = Vec::new();
        let decoded = with_scan(&archive(&meta, &mismatched_inline_type), |scan| {
            crate::design::decode::meta::decode_feature_timelines(scan, &mut losses)
        })
        .unwrap();
        assert!(decoded.is_empty());
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [cadmpeg_ir::unknown::part::record_undecoded_kind()]
        );
    }

    let unsupported_meta = design_metastream_with_records(
        &[(
            crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID,
            crate::design::decode::meta::FEATURE_TIMELINE_BASE_TYPE_GUID,
            4,
            "Fusion",
            &[35],
        )],
        &[(35, 0)],
    );
    let mut losses = Vec::new();
    let decoded = with_scan(&archive(&unsupported_meta, &bulk), |scan| {
        crate::design::decode::meta::decode_feature_timelines(scan, &mut losses)
    })
    .unwrap();
    assert!(decoded.is_empty());
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()]
    );

    for (base_type_guid, module) in [
        ("22222222-3333-4444-5555-666666666666", "Fusion"),
        (
            crate::design::decode::meta::FEATURE_TIMELINE_BASE_TYPE_GUID,
            "Other",
        ),
    ] {
        let incompatible_meta = design_metastream_with_records(
            &[(
                crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID,
                base_type_guid,
                crate::design::decode::meta::FEATURE_TIMELINE_TYPE_VERSIONS[1],
                module,
                &[35],
            )],
            &[(35, 0)],
        );
        let mut losses = Vec::new();
        let decoded = with_scan(&archive(&incompatible_meta, &bulk), |scan| {
            crate::design::decode::meta::decode_feature_timelines(scan, &mut losses)
        })
        .unwrap();
        assert!(decoded.is_empty());
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [cadmpeg_ir::unknown::part::record_undecoded_kind()]
        );
    }
}

#[test]
fn a_design_bulk_stream_ends_before_an_unindexed_record_run() {
    fn record(out: &mut Vec<u8>, class: &[u8; 3], record_index: u32) {
        out.extend_from_slice(&3_u32.to_le_bytes());
        out.extend_from_slice(class);
        out.extend_from_slice(&record_index.to_le_bytes());
        out.extend_from_slice(&[0; 10]);
    }
    fn archive(trailing_index: u32) -> Vec<u8> {
        let mut bulk = Vec::new();
        record(&mut bulk, b"300", 1);
        record(&mut bulk, b"300", 2);
        record(&mut bulk, b"301", trailing_index);
        record(&mut bulk, b"302", trailing_index + 1);
        let meta = design_metastream_with_records(&[], &[(1, 0), (2, 21)]);
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(&bulk).unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(&meta).unwrap();
        zip.finish().unwrap().into_inner()
    }
    let bulk = "FusionAssetName[Active]/Design1/BulkStream.dat";

    with_scan(&archive(1), |scan| {
        assert_eq!(scan.entry_bytes(bulk).unwrap().len(), 42);
        let [(name, run, stored)] = scan.unindexed_record_runs.as_slice() else {
            panic!("one unindexed record run");
        };
        assert_eq!(name, bulk);
        assert_eq!(
            *run,
            crate::metastream::UnindexedRecordRun {
                start: 42,
                first_record_index: 1,
                headers: 2,
            }
        );
        assert_eq!(*stored, 84);
        let mut losses = Vec::new();
        crate::report::header_losses(scan, &mut losses).unwrap();
        assert!(losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::UnindexedRecordsRetained.kind()));
    });

    with_scan(&archive(2), |scan| {
        assert_eq!(scan.entry_bytes(bulk).unwrap().len(), 84);
        assert!(scan.unindexed_record_runs.is_empty());
    });
}

#[test]
fn origin_entities_follow_the_type_table_of_their_stream() {
    use super::{classify_origin_entity, OriginClassification as Class, OriginEntity};
    let types =
        crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 40);
    let bulk = "f3d:Design/BulkStream.dat";
    let class = |identity| classify_origin_entity(&types, bulk, identity);
    assert_eq!(class(39), Class::NotOrigin);
    assert_eq!(class(40), Class::Origin(OriginEntity::Axis(0)));
    assert_eq!(class(42), Class::Origin(OriginEntity::Axis(2)));
    assert_eq!(class(43), Class::Origin(OriginEntity::Plane(0)));
    assert_eq!(class(45), Class::Origin(OriginEntity::Plane(2)));
    assert_eq!(class(46), Class::NotOrigin);
}

#[test]
fn origin_classification_is_unknown_without_a_complete_run() {
    use super::{classify_origin_entity, OriginClassification as Class};
    let types =
        crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 40);
    let bulk = "f3d:Design/BulkStream.dat";
    assert_eq!(
        classify_origin_entity(&types, "f3d:Other/BulkStream.dat", 40),
        Class::Unknown
    );
    assert_eq!(classify_origin_entity(&[], bulk, 42), Class::Unknown);
    assert_eq!(
        classify_origin_entity(&types[..1], bulk, 40),
        Class::Unknown
    );
    assert_eq!(
        classify_origin_entity(&types[..1], bulk, 900),
        Class::Unknown
    );
    assert_eq!(
        classify_origin_entity(&types, "not-a-stream", 40),
        Class::Unknown
    );
}

#[test]
fn origin_classification_keeps_an_incomplete_run_beside_a_complete_one_unknown() {
    use super::{classify_origin_entity, OriginClassification as Class};
    let meta = "f3d:Design/MetaStream.dat";
    let mut types = crate::test_support::origin_types::origin_design_types(meta, 40);
    types.extend(crate::test_support::origin_types::origin_design_types(
        meta, 900,
    ));
    // Only the axis row of the second run stays in the table.
    types.pop();
    assert_eq!(
        classify_origin_entity(&types, "f3d:Design/BulkStream.dat", 901),
        Class::Unknown
    );
}

#[test]
fn an_unlisted_member_of_a_partial_run_stays_unknown() {
    use super::{classify_origin_entity, OriginClassification as Class};
    let meta = "f3d:Design/MetaStream.dat";
    let mut types = crate::test_support::origin_types::origin_design_types(meta, 40);
    types.extend(crate::test_support::origin_types::origin_design_types(
        meta, 900,
    ));
    types.pop();
    let class = |identity| classify_origin_entity(&types, "f3d:Design/BulkStream.dat", identity);
    for identity in [903, 904, 905] {
        assert_eq!(class(identity), Class::Unknown);
    }
    assert_eq!(class(899), Class::NotOrigin);
    assert_eq!(class(908), Class::NotOrigin);
}

#[test]
fn a_conflicting_registration_is_unknown_in_both_row_orders() {
    use super::{classify_origin_entity, OriginClassification as Class};
    let meta = "f3d:Design/MetaStream.dat";
    let bulk = "f3d:Design/BulkStream.dat";
    let origin = crate::test_support::origin_types::origin_design_types(meta, 40);
    let other = crate::test_support::origin_types::other_type_row(meta, 43);
    let mut first = vec![other.clone()];
    first.extend(origin.iter().cloned());
    let mut last = origin;
    last.push(other);
    for types in [first, last] {
        for identity in [40, 43, 45] {
            assert_eq!(
                classify_origin_entity(&types, bulk, identity),
                Class::Unknown
            );
        }
    }
}

#[test]
fn a_listed_other_type_is_not_an_origin_without_a_complete_run() {
    use super::{classify_origin_entity, OriginClassification as Class};
    let meta = "f3d:Design/MetaStream.dat";
    let other = crate::test_support::origin_types::other_type_row(meta, 90);
    assert_eq!(
        classify_origin_entity(&[other], "f3d:Design/BulkStream.dat", 90),
        Class::NotOrigin
    );
}

#[test]
fn origin_classification_does_not_overflow_at_the_identity_limit() {
    use super::{classify_origin_entity, OriginClassification as Class};
    let meta = "f3d:Design/MetaStream.dat";
    let bulk = "f3d:Design/BulkStream.dat";
    // A run from the last identity would pass the limit, so it cannot complete.
    let edge = crate::test_support::origin_types::axis_row(meta, u64::MAX);
    assert_eq!(
        classify_origin_entity(&[edge], bulk, u64::MAX),
        Class::Unknown
    );
    let mut types = crate::test_support::origin_types::origin_design_types(meta, 40);
    types.push(crate::test_support::origin_types::axis_row(meta, u64::MAX));
    assert_eq!(
        classify_origin_entity(&types, bulk, u64::MAX),
        Class::NotOrigin
    );
}

#[test]
fn a_plane_beside_every_listed_origin_is_not_an_origin() {
    use super::{
        classify_origin_entity, is_construction_plane_entity, OriginClassification as Class,
    };
    use crate::test_support::origin_types::{component_row, origin_design_types, plane_row};
    let meta = "f3d:Design/MetaStream.dat";
    let bulk = "f3d:Design/BulkStream.dat";
    let mut types = origin_design_types(meta, 40);
    types.push(plane_row(meta, 900));
    types.push(component_row(meta, [1]));
    assert_eq!(classify_origin_entity(&types, bulk, 900), Class::NotOrigin);
    assert!(is_construction_plane_entity(&types, bulk, 900));
    assert_eq!(
        classify_origin_entity(&types, bulk, 43),
        Class::Origin(super::OriginEntity::Plane(0))
    );
}

#[test]
fn component_origins_pairs_strictly_interleaved_complete_runs() {
    use super::{component_origins, OriginEntity};
    use crate::records::mesh::DesignRelaxedGuidText;
    use crate::records::recipes::DesignComponentNamingSpace;
    use crate::test_support::origin_types::{component_row, origin_design_types};

    let meta = "f3d:Design/MetaStream.dat";
    let bulk = "f3d:Design/BulkStream.dat";
    let space = |record: u64, uuid: &str| DesignComponentNamingSpace {
        id: format!("{bulk}:design-component-naming-space#{record}"),
        byte_offset: 0,
        component_record_index: record,
        context_uuid: DesignRelaxedGuidText::try_from(uuid.to_owned()).unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: None,
    };

    let mut types = origin_design_types(meta, 40);
    types.extend(origin_design_types(meta, 1921));
    types.push(component_row(meta, [4, 1887]));

    let spaces = vec![
        space(1887, "AAAAAAAA-BBBB-4CCC-8DDD-111111111111"),
        space(4, "aaaaaaaa-bbbb-4ccc-8ddd-000000000000"),
    ];
    let origins = component_origins(&types, bulk, &spaces);
    assert_eq!(origins.len(), 2);
    assert_eq!(
        origins["aaaaaaaa-bbbb-4ccc-8ddd-000000000000"].get(&43),
        Some(&OriginEntity::Plane(0))
    );
    assert_eq!(
        origins["aaaaaaaa-bbbb-4ccc-8ddd-111111111111"].get(&1926),
        Some(&OriginEntity::Plane(2))
    );
    assert_eq!(
        origins["aaaaaaaa-bbbb-4ccc-8ddd-111111111111"].get(&43),
        None
    );

    // Single-component stream is handled by sole_origin, not component_origins.
    let mut single_types = origin_design_types(meta, 40);
    single_types.push(component_row(meta, [4]));
    assert!(component_origins(&single_types, bulk, &spaces[1..]).is_empty());

    // Missing or extra naming space rejects.
    assert!(component_origins(&types, bulk, &spaces[..1]).is_empty());

    // Duplicate component record index rejects.
    let dup_index = vec![
        space(4, "aaaaaaaa-bbbb-4ccc-8ddd-000000000000"),
        space(4, "aaaaaaaa-bbbb-4ccc-8ddd-111111111111"),
    ];
    assert!(component_origins(&types, bulk, &dup_index).is_empty());

    // Duplicate context UUID (case-insensitive) rejects.
    let dup_uuid = vec![
        space(4, "AAAAAAAA-BBBB-4CCC-8DDD-000000000000"),
        space(1887, "aaaaaaaa-bbbb-4ccc-8ddd-000000000000"),
    ];
    assert!(component_origins(&types, bulk, &dup_uuid).is_empty());

    // Non-interleaved run (first component origin after second component) rejects.
    let non_interleaved = vec![
        space(4, "aaaaaaaa-bbbb-4ccc-8ddd-000000000000"),
        space(42, "aaaaaaaa-bbbb-4ccc-8ddd-111111111111"),
    ];
    assert!(component_origins(&types, bulk, &non_interleaved).is_empty());

    // Missing complete run rejects.
    let mut missing_run = origin_design_types(meta, 40);
    missing_run.push(component_row(meta, [4, 1887]));
    assert!(component_origins(&missing_run, bulk, &spaces).is_empty());
}

#[test]
fn a_plane_stays_unknown_while_a_component_origin_is_unlisted() {
    use super::{classify_origin_entity, OriginClassification as Class};
    use crate::test_support::origin_types::{component_row, origin_design_types, plane_row};
    let meta = "f3d:Design/MetaStream.dat";
    let bulk = "f3d:Design/BulkStream.dat";
    let mut types = origin_design_types(meta, 40);
    types.push(plane_row(meta, 900));
    assert_eq!(classify_origin_entity(&types, bulk, 900), Class::Unknown);
    types.push(component_row(meta, [1, 2]));
    assert_eq!(classify_origin_entity(&types, bulk, 900), Class::Unknown);
}

#[test]
fn a_member_meta_scope_matches_its_decoded_bulk_sibling() {
    let local = "Design@1/MetaStream.dat";
    let direct = crate::ids::native_scope(local);
    assert!(direct.ends_with("Design%401/MetaStream.dat"));
    assert!(super::meta_scope_matches_bulk(
        &direct,
        "Design@1/BulkStream.dat"
    ));
    let member = crate::ids::qualify(&direct, "role-a/reference-0/occurrence-0").unwrap();
    assert!(super::meta_scope_matches_bulk(
        &member,
        "role-a/reference-0/occurrence-0@Design@1/BulkStream.dat"
    ));
    assert!(!super::meta_scope_matches_bulk(
        &member,
        "Design@1/BulkStream.dat"
    ));
    assert!(!super::meta_scope_matches_bulk(
        &member,
        "role-b/reference-0/occurrence-0@Design@1/BulkStream.dat"
    ));
}

#[test]
fn only_one_row_with_one_record_registers_the_settings_record() {
    let meta = |rows: Vec<Vec<u64>>| crate::metastream::MetaStream {
        types: rows
            .into_iter()
            .map(|ids| {
                crate::design::test_support::design_type(
                    super::ASSET_SETTINGS_TYPE_GUID,
                    None,
                    18,
                    "CommonData",
                    ids,
                )
            })
            .collect(),
        records: Vec::new(),
        secondary_records: Vec::new(),
    };
    assert_eq!(
        super::registered_asset_settings(&meta(vec![vec![4]])),
        super::AssetSettingsRegistration::Record(4)
    );
    assert_eq!(
        super::registered_asset_settings(&meta(vec![vec![]])),
        super::AssetSettingsRegistration::Unregistered
    );
    assert_eq!(
        super::registered_asset_settings(&meta(vec![vec![4, 5]])),
        super::AssetSettingsRegistration::Unregistered
    );
    assert_eq!(
        super::registered_asset_settings(&meta(vec![vec![4], vec![4]])),
        super::AssetSettingsRegistration::Unregistered
    );
    assert_eq!(
        super::registered_asset_settings(&meta(Vec::new())),
        super::AssetSettingsRegistration::Unregistered
    );
    let lower = crate::metastream::MetaStream {
        types: vec![crate::design::test_support::design_type(
            &super::ASSET_SETTINGS_TYPE_GUID.to_ascii_lowercase(),
            None,
            18,
            "CommonData",
            vec![4],
        )],
        records: Vec::new(),
        secondary_records: Vec::new(),
    };
    assert_eq!(
        super::registered_asset_settings(&lower),
        super::AssetSettingsRegistration::Record(4)
    );
}
