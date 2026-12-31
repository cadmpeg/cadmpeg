// SPDX-License-Identifier: Apache-2.0

#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

use cadmpeg_core::decode::u64_from_index;

use std::io::{Cursor, Write};

use zip::CompressionMethod;

use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_test_support::bytes::push_lp;

use super::decode_component_naming_spaces;
use cadmpeg_f3d_native::records::entity_header::{SegmentType, SegmentTypeData};

#[test]
fn stream_type_indexes_refuse_limits_and_match_escaped_scope() {
    let prefix = "Fusion% Asset:Name[Active]/Design1/";
    let bulk_name = format!("{prefix}BulkStream.dat");
    let meta_name = format!("{prefix}MetaStream.dat");
    let type_guid = "11111111-2222-3333-4444-555555555555";
    let design_type =
        crate::design::test_support::design_type(type_guid, None, 7, "Fusion", vec![17]);
    let design_type = cadmpeg_f3d_native::records::entity_header::SegmentType::try_new(
        cadmpeg_f3d_native::ids::native_design_type_id(&meta_name, 0),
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
fn a_linked_member_finds_its_types_whatever_its_path_escapes() {
    for path in [
        "Part (1).f3d",
        "a+b.f3d",
        "\u{e9},1.f3d",
        "sub dir/p@rt%.f3d",
    ] {
        let member = cadmpeg_ir::ids::IdentityKey::encode_segment(path);
        let scope = |entry: &str| format!("f3d:{}@Design1/{entry}", member.as_str());
        let design_type = cadmpeg_f3d_native::records::entity_header::SegmentType::try_new(
            format!("{}:design-type#0", scope("MetaStream.dat")),
            crate::design::test_support::design_type(
                "11111111-2222-3333-4444-555555555555",
                Some(super::COMPONENT_NAMING_SPACE_BASE_TYPE_GUID),
                0,
                super::COMPONENT_MODULE,
                vec![17],
            ),
        )
        .unwrap();
        let types = [design_type];
        let stream = scope("BulkStream.dat");
        assert!(
            super::registers_other_component(&types, &stream, 18),
            "{path}"
        );
        assert!(!super::registers_other_component(&types, &stream, 17));
        let other = "f3d:other.f3d@Design1/BulkStream.dat";
        assert!(!super::registers_other_component(&types, other, 18));
    }
}

#[test]
fn stream_types_cache_shares_table_and_invalidates_on_change() {
    let meta_name = "DesignMeta/MetaStream.dat";
    let bulk_name = "DesignMeta/BulkStream.dat";
    let make_types =
        |version: u32| -> Vec<cadmpeg_f3d_native::records::entity_header::SegmentType> {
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
                    cadmpeg_f3d_native::records::entity_header::SegmentType::try_new(
                        cadmpeg_f3d_native::ids::native_design_type_id(meta_name, i),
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
    types = make_types(9);
    let refreshed = super::stream_types_by_entity(&types, bulk_name);
    assert_eq!(
        refreshed.get(5),
        Some(("11111111-2222-3333-4444-000000000005", 9))
    );
    drop(refreshed);
    types[3].set_version(12);
    let middle_refreshed = super::stream_types_by_entity(&types, bulk_name);
    assert_eq!(
        middle_refreshed.get(3),
        Some(("11111111-2222-3333-4444-000000000003", 12))
    );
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
        push_lp(&mut bytes, class);
        bytes.extend_from_slice(&stored_entity.to_le_bytes());
        let sibling_start = bytes.len();
        push_lp(&mut bytes, "256");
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
        let cached = super::collect_design_primary_frames_with_cache(
            &bytes,
            &meta,
            "Design/BulkStream.dat",
            &mut given_up,
        )
        .unwrap();
        let frames = super::materialize_primary_frames(&cached, &meta).unwrap();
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
        let frames = super::design_primary_frames(&bytes, &meta).unwrap();
        let typed = super::PrimaryRecords::new(&frames, &meta)
            .typed(GUID, "synthetic")
            .frames;
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0].entity_id, 42);
    }
}

#[test]
fn unread_primary_headers_are_given_up_once_for_the_design_stream() {
    const GUID: &str = "00000000-0000-0000-0000-000000000001";
    let mut bulk = Vec::new();
    push_lp(&mut bulk, "bad");
    bulk.extend_from_slice(&41u32.to_le_bytes());
    let sibling_start = bulk.len();
    push_lp(&mut bulk, "256");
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

fn timeline_with_items(items: &[Option<u64>]) -> Vec<u8> {
    let mut bulk = Vec::new();
    push_lp(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    push_lp(&mut bulk, "Timeline");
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

#[test]
fn feature_timeline_id_escapes_its_stream_scope() {
    let stream = "Fusion% Asset:Name[Active]/Design1/BulkStream.dat";
    let mut bulk = Vec::new();
    push_lp(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    push_lp(&mut bulk, "Timeline");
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
        &crate::metastream::RegisteredTypes::default(),
    )
    .unwrap()
    .0;
    let expected_id = cadmpeg_f3d_native::ids::native_design_feature_timeline_id(stream, 0);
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
        assert_eq!(
            decoded.reference_contexts,
            crate::loss::named_records::NamedRecords::from_iter([
                "component 17 of FusionAssetName[Active]/Design1/BulkStream.dat"
            ])
        );
        assert_eq!(
            crate::design::decode::components::reference_contexts_loss(&decoded.reference_contexts)
                .unwrap()
                .code,
            crate::loss::F3dLossCode::ComponentReferenceContextAssumed.kind()
        );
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
    assert_eq!(decoded.unbound.count(), 1);
    assert_eq!(
        crate::design::decode::components::unbound_naming_spaces_loss(&decoded.unbound)
            .unwrap()
            .code,
        crate::loss::F3dLossCode::ComponentNamingSpaceUnbound.kind()
    );
}

#[test]
fn design_feature_timeline_versions_share_variable_width_local_references() {
    const INLINE_TYPE_GUID: &str = "11111111-2222-3333-4444-555555555555";

    fn local_reference(out: &mut Vec<u8>, target: u64, inline_type: bool) {
        out.push(1);
        out.extend_from_slice(&target.to_le_bytes());
        if inline_type {
            push_lp(out, INLINE_TYPE_GUID);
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
    push_lp(&mut bulk, "256");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    push_lp(&mut bulk, "Timeline");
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
fn origin_classification_does_not_overflow_at_the_identity_limit() {
    use super::{classify_origin_entity, OriginClassification as Class};
    let meta = "f3d:Design/MetaStream.dat";
    let bulk = "f3d:Design/BulkStream.dat";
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
fn component_origins_pairs_strictly_interleaved_complete_runs() {
    use super::{component_origins, OriginEntity};
    use crate::test_support::origin_types::{component_row, origin_design_types};
    use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
    use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;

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

    let mut single_types = origin_design_types(meta, 40);
    single_types.push(component_row(meta, [4]));
    assert!(component_origins(&single_types, bulk, &spaces[1..]).is_empty());

    assert!(component_origins(&types, bulk, &spaces[..1]).is_empty());

    let dup_index = vec![
        space(4, "aaaaaaaa-bbbb-4ccc-8ddd-000000000000"),
        space(4, "aaaaaaaa-bbbb-4ccc-8ddd-111111111111"),
    ];
    assert!(component_origins(&types, bulk, &dup_index).is_empty());

    let dup_uuid = vec![
        space(4, "AAAAAAAA-BBBB-4CCC-8DDD-000000000000"),
        space(1887, "aaaaaaaa-bbbb-4ccc-8ddd-000000000000"),
    ];
    assert!(component_origins(&types, bulk, &dup_uuid).is_empty());

    let non_interleaved = vec![
        space(4, "aaaaaaaa-bbbb-4ccc-8ddd-000000000000"),
        space(42, "aaaaaaaa-bbbb-4ccc-8ddd-111111111111"),
    ];
    assert!(component_origins(&types, bulk, &non_interleaved).is_empty());

    let mut missing_run = origin_design_types(meta, 40);
    missing_run.push(component_row(meta, [4, 1887]));
    assert!(component_origins(&missing_run, bulk, &spaces).is_empty());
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

#[test]
fn origin_role_cache_reflects_unsampled_changes_at_the_same_address() {
    let make = |guid: &str| {
        let mut rows = (0..16_u64)
            .map(|i| {
                SegmentType::try_new(
                    format!("f3d:Design/MetaStream.dat:design-type#{i}"),
                    SegmentTypeData {
                        byte_offset: i,
                        entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                            vec![cadmpeg_f3d_native::records::identity::Located {
                                value: 100 + i,
                                offset: 0,
                            }],
                        ),
                        ..crate::design::test_support::design_type(
                            "11111111-1111-1111-1111-111111111111",
                            None,
                            1,
                            "Fusion",
                            Vec::new(),
                        )
                    },
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        rows[1] = SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#1".to_owned(),
            SegmentTypeData {
                byte_offset: 1,
                entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(vec![
                    cadmpeg_f3d_native::records::identity::Located {
                        value: 101,
                        offset: 0,
                    },
                ]),
                ..crate::design::test_support::design_type(guid, None, 1, "Fusion", Vec::new())
            },
        )
        .unwrap();
        rows
    };
    let mut rows = make("11111111-1111-1111-1111-111111111111");
    let first = super::classify_origin_entity(&rows, "f3d:Design/BulkStream.dat", 101);
    assert_eq!(first, super::OriginClassification::NotOrigin);
    // Replace index 1 in place (same ptr, len, and 5-point sample at 0, 4, 8, 12, 15).
    let updated = make(super::ORIGIN_AXIS_TYPE_GUID);
    rows[1] = updated[1].clone();
    let second = super::classify_origin_entity(&rows, "f3d:Design/BulkStream.dat", 101);
    assert_eq!(second, super::OriginClassification::Unknown);
}

#[test]
fn a_cached_type_table_follows_a_row_whose_entity_is_listed_twice() {
    let make = |entity: u64| {
        (0..16_u64)
            .map(|i| {
                let entities = if i == 1 {
                    vec![entity, entity]
                } else {
                    vec![200 + i]
                };
                crate::design::test_support::segment_type(
                    format!("f3d:Design/MetaStream.dat:design-type#{i}"),
                    i,
                    "11111111-1111-1111-1111-111111111111",
                    1,
                    entities,
                )
            })
            .collect::<Vec<_>>()
    };
    let mut rows = make(101);
    let stream = "f3d:Design/BulkStream.dat";
    let bulk = "Design/BulkStream.dat";
    assert_eq!(
        super::classify_origin_entity(&rows, stream, 101),
        super::OriginClassification::NotOrigin
    );
    assert!(super::stream_types_by_entity(&rows, bulk)
        .get(101)
        .is_some());
    rows[1] = make(102)[1].clone();
    assert_eq!(
        super::classify_origin_entity(&rows, stream, 101),
        super::OriginClassification::Unknown
    );
    assert!(super::stream_types_by_entity(&rows, bulk)
        .get(101)
        .is_none());
}

#[test]
fn stream_types_fingerprint_hashes_module_and_base_type_guid() {
    let make = |module: &str, base: Option<&str>| {
        vec![SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
            SegmentTypeData {
                byte_offset: 0,
                entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(vec![
                    cadmpeg_f3d_native::records::identity::Located {
                        value: 100,
                        offset: 0,
                    },
                ]),
                ..crate::design::test_support::design_type(
                    "11111111-1111-1111-1111-111111111111",
                    base,
                    1,
                    module,
                    Vec::new(),
                )
            },
        )
        .unwrap()]
    };
    let a = super::full_stream_types_fingerprint(&make("Fusion", None));
    let b = super::full_stream_types_fingerprint(&make("Other", None));
    let c = super::full_stream_types_fingerprint(&make(
        "Fusion",
        Some("22222222-2222-2222-2222-222222222222"),
    ));
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_ne!(b, c);
}
