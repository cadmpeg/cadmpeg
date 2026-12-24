// SPDX-License-Identifier: Apache-2.0
//! Component-path carriers of any length.

use crate::records::component_path::{
    ComponentPathTransform, DesignComponentPath, DesignComponentPathElement,
    DesignComponentPathElementKind as Kind,
};
use crate::test_support::path_carrier::{carrier_record, element, single_closing_reference};
use crate::test_support::{cross_document_reference, local_reference};

/// A `CommonData` component-path carrier with the given local path elements.
fn path_carrier(entity_id: u64, elements: &[(u64, u32)], transform: [[f64; 4]; 4]) -> Vec<u8> {
    path_carrier_with_tail(entity_id, elements, transform, true)
}

/// A carrier whose closing reference run has the tagged u32 run, or the two
/// closing references alone.
fn path_carrier_with_tail(
    entity_id: u64,
    elements: &[(u64, u32)],
    transform: [[f64; 4]; 4],
    tagged: bool,
) -> Vec<u8> {
    let elements: Vec<_> = elements
        .iter()
        .map(|(record, discriminator)| element(local_reference(*record), *discriminator))
        .collect();
    carrier_record(
        b"297",
        entity_id,
        &elements,
        Some(transform),
        &single_closing_reference(8, tagged),
    )
}

fn translation(x: f64) -> [[f64; 4]; 4] {
    crate::test_support::translation(x, 0.0, 0.0)
}

#[test]
fn a_path_of_any_length_keeps_each_element_and_its_discriminator() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    for elements in [
        vec![(159, 61), (200, 0)],
        vec![(159, 61), (300, 0), (400, 1), (500, 2), (600, 0)],
        vec![
            (1, 0),
            (2, 0),
            (3, 0),
            (4, 0),
            (5, 0),
            (6, 0),
            (7, 0),
            (8, 3),
        ],
    ] {
        let bytes = path_carrier(11, &elements, translation(0.5));
        let carrier = crate::xref::component_path_carrier(&bytes, magic).expect("path");
        assert_eq!(carrier.carrier_record_index, 11);
        assert_eq!(carrier.elements, elements);
        assert_eq!(carrier.transform, Some(translation(0.5)));
    }
}

#[test]
fn a_current_stream_admits_the_closing_run_with_or_without_the_tagged_run() {
    let elements = [(578, 0), (582, 0), (592, 1), (624, 0)];
    let modern = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    for tagged in [true, false] {
        let bytes = path_carrier_with_tail(11, &elements, translation(0.5), tagged);
        let carrier = crate::xref::component_path_carrier(&bytes, modern).expect("path");
        assert_eq!(carrier.elements, elements);
        assert_eq!(carrier.transform, Some(translation(0.5)));
        assert!(!crate::xref::local_component_path_unadmitted(
            &bytes, modern
        ));
    }
    // The tagged run belongs to the current serializer magic alone.
    let tagged = path_carrier_with_tail(11, &elements, translation(0.5), true);
    assert!(crate::xref::component_path_carrier(&tagged, Some(1)).is_none());
    assert!(crate::xref::component_path_carrier(&tagged, None).is_none());
    let untagged = path_carrier_with_tail(11, &elements, translation(0.5), false);
    assert!(crate::xref::component_path_carrier(&untagged, Some(1)).is_some());
}

#[test]
fn a_mirrored_matrix_is_a_valid_placement_and_a_skewed_one_is_not() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let mut mirrored = translation(0.5);
    mirrored[0][0] = -1.0;
    let bytes = path_carrier(11, &[(159, 0), (200, 0)], mirrored);
    let carrier = crate::xref::component_path_carrier(&bytes, magic).expect("mirrored");
    assert_eq!(carrier.transform, Some(mirrored));
    // The strict two-element parser keeps its proper-rigid admission.
    assert!(crate::xref::local_component_path_pose(&bytes, magic).is_none());
    let mut skewed = translation(0.5);
    skewed[0][1] = 0.5;
    let bytes = path_carrier(11, &[(159, 0), (200, 0)], skewed);
    assert!(crate::xref::component_path_carrier(&bytes, magic).is_none());
}

#[test]
fn a_path_with_a_cross_document_element_is_not_a_local_path() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let mut bytes = path_carrier(11, &[(159, 0), (200, 0), (300, 0)], translation(0.5));
    let first = local_reference(159);
    let at = bytes
        .windows(first.len())
        .position(|window| window == first.as_slice())
        .unwrap();
    bytes.splice(
        at..at + first.len(),
        cross_document_reference(100, "aaaabbbb-cccc-dddd-eeee-ffff00001111"),
    );
    assert!(crate::xref::component_path_carrier(&bytes, magic).is_none());
}

#[test]
fn a_retained_path_is_checked_against_its_record() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let bytes = path_carrier(11, &[(159, 4), (200, 1)], translation(0.5));
    let carrier = crate::xref::component_path_carrier(&bytes, magic).unwrap();
    let path = DesignComponentPath {
        id: "f3d:Design/BulkStream.dat:design-component-path#11".to_owned(),
        carrier_record_index: carrier.carrier_record_index,
        elements: vec![
            DesignComponentPathElement {
                record_index: 159,
                kind: Kind::Component,
                discriminator: 4,
            },
            DesignComponentPathElement {
                record_index: 200,
                kind: Kind::Occurrence,
                discriminator: 1,
            },
        ],
        transform: Some(ComponentPathTransform::try_from(translation(0.5)).unwrap()),
        frame_bytes: bytes.into(),
    };
    assert!(crate::xref::component_path_matches(&path));
    let mut changed = path.clone();
    changed.elements[1].discriminator = 2;
    assert!(!crate::xref::component_path_matches(&changed));
    let mut moved = path;
    moved.transform = Some(ComponentPathTransform::try_from(translation(0.7)).unwrap());
    assert!(!crate::xref::component_path_matches(&moved));
}

/// The `CommonData` component-path type of the synthetic Design stream.
const PATH_TYPE: &str = "3B6814F4-D87B-46BD-AD9D-0BE07880F7BB";
const DESIGN_BULK: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

/// A path record whose class tag is the registered ordinal `256` and whose
/// primary entity is `entity_id`.
fn registered_path(entity_id: u64, tagged: bool) -> Vec<u8> {
    let mut bytes =
        path_carrier_with_tail(entity_id, &[(10, 0), (11, 0)], translation(0.5), tagged);
    bytes[4..7].copy_from_slice(b"256");
    bytes
}

/// The unread-path count that `decode_local_components` stores for a Design
/// stream holding `records` as component-path records.
fn unread_paths_of(records: &[Vec<u8>]) -> usize {
    use std::io::{Cursor, Write};

    let mut bulk = Vec::new();
    let mut index = Vec::new();
    for (ordinal, record) in records.iter().enumerate() {
        index.push((
            100 + u64::try_from(ordinal).unwrap(),
            cadmpeg_core::decode::u64_from_index(bulk.len()),
        ));
        bulk.extend_from_slice(record);
    }
    let entities = index.iter().map(|(entity, _)| *entity).collect::<Vec<_>>();
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(PATH_TYPE, "", 0, "CommonData", &entities)],
        &index,
    );
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(DESIGN_BULK, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&meta).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let space = crate::records::recipes::DesignComponentNamingSpace {
        id: crate::ids::native_design_component_naming_space_id(DESIGN_BULK, 0),
        byte_offset: 0,
        component_record_index: 10,
        context_uuid: crate::records::mesh::DesignRelaxedGuidText::try_from(
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".to_owned(),
        )
        .unwrap(),
        context_uuid_offset: 12,
        name: None,
        name_offset: None,
        body_context: None,
    };
    let streams = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        super::super::decode_local_components(scan, std::slice::from_ref(&space)).unwrap()
    });
    streams
        .get(&crate::ids::native_scope(DESIGN_BULK))
        .expect("a stream with a naming space")
        .unadmitted_paths
}

#[test]
fn the_decoder_counts_every_component_path_record_that_no_local_form_reads() {
    // Both closing forms are read.
    assert_eq!(unread_paths_of(&[registered_path(100, true)]), 0);
    assert_eq!(
        unread_paths_of(&[registered_path(100, true), registered_path(101, false)]),
        0
    );
    // A record that does not parse as a path is counted.
    let mut junk = Vec::new();
    junk.extend_from_slice(&3_u32.to_le_bytes());
    junk.extend_from_slice(b"256");
    junk.extend_from_slice(&101_u64.to_le_bytes());
    junk.extend_from_slice(&[0xff; 12]);
    assert_eq!(unread_paths_of(&[registered_path(100, true), junk]), 1);
    // A path with a cross-document first element is counted.
    let mut foreign = registered_path(101, true);
    let first = local_reference(10);
    let at = foreign
        .windows(first.len())
        .position(|window| window == first.as_slice())
        .unwrap();
    foreign.splice(
        at..at + first.len(),
        cross_document_reference(10, "aaaabbbb-cccc-dddd-eeee-ffff00001111"),
    );
    assert_eq!(unread_paths_of(&[registered_path(100, true), foreign]), 1);
}

#[test]
fn a_tag_byte_of_zero_or_one_after_the_counted_references_is_not_the_tagged_run() {
    let modern = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let elements = [(10, 0), (11, 0)];
    let tagged = path_carrier_with_tail(11, &elements, translation(0.5), true);
    let at = tagged.len() - (local_reference(3).len() * 2 + local_reference(8).len() + 4 + 4 + 1);
    assert_eq!(tagged[at], 2);
    for tag in [0_u8, 1] {
        let mut bytes = tagged.clone();
        bytes[at] = tag;
        assert!(crate::xref::component_path_carrier(&bytes, modern).is_none());
        assert!(crate::xref::local_component_path_unadmitted(&bytes, modern));
    }
}

/// `bytes` with the first untyped reference to `target` replaced by the
/// typed reference of `type_guid`.
fn retype(bytes: &[u8], target: u64, type_guid: &str) -> Vec<u8> {
    let untyped = local_reference(target);
    let at = bytes
        .windows(untyped.len())
        .position(|window| window == untyped.as_slice())
        .unwrap();
    let mut typed_reference = vec![1];
    typed_reference.extend_from_slice(&target.to_le_bytes());
    typed_reference.extend_from_slice(&36_u32.to_le_bytes());
    typed_reference.extend_from_slice(type_guid.as_bytes());
    typed_reference.extend_from_slice(&[0, 0]);
    let mut typed = bytes.to_vec();
    typed.splice(at..at + untyped.len(), typed_reference);
    typed
}

#[test]
fn a_typed_element_whose_type_names_the_other_kind_stays_unclassified() {
    const COMPONENT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
    const OCCURRENCE_TYPE: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let plain = path_carrier(11, &[(10, 1), (11, 2)], translation(0.5));
    let agreeing = retype(&retype(&plain, 10, COMPONENT_TYPE), 11, OCCURRENCE_TYPE);
    let disagreeing = retype(&retype(&plain, 10, OCCURRENCE_TYPE), 11, COMPONENT_TYPE);
    let guid = || {
        crate::records::mesh::DesignRelaxedGuidText::try_from(
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".to_owned(),
        )
        .unwrap()
    };
    let occurrences = [
        crate::records::feature::assembly_features::DesignComponentOccurrence::try_new(
            crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: "f3d:Design/BulkStream.dat:design-component-occurrence#0".to_owned(),
                class_tag: "256".to_owned().try_into().unwrap(),
                record_index: 11,
                byte_offset: 0,
                component_record_index: 10,
                component_guid: guid(),
                occurrence_guid: guid().into(),
                placement:
                    crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
                owner_entity: 4,
            },
        )
        .unwrap(),
    ];
    let kinds = |bytes: &[u8]| {
        let carrier = crate::xref::component_path_carrier(bytes, magic).expect("typed path");
        let paths = super::super::component_paths("f3d:Design", &occurrences, vec![carrier]);
        paths[0]
            .elements
            .iter()
            .map(|element| element.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&plain), [Kind::Component, Kind::Occurrence]);
    assert_eq!(kinds(&agreeing), [Kind::Component, Kind::Occurrence]);
    assert_eq!(kinds(&disagreeing), [Kind::Other, Kind::Other]);
}

/// The occurrence records and the paths that the decoder keeps of a stream with
/// `frames` as occurrence records 20, 21 and so on, a path to record 21, and two
/// component definition records 10 and 12 of the component entity 17.
fn kept_of(frames: &[Vec<u8>]) -> (Vec<u32>, usize) {
    use std::io::{Cursor, Write};

    const COMPONENT_TYPE: &str = "11111111-2222-3333-4444-555555555555";
    const OCCURRENCE_TYPE: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
    let mut bulk = Vec::new();
    let mut index = Vec::new();
    let mut add = |entity: u64, tag: &[u8; 3], record: &[u8]| {
        let start = bulk.len();
        index.push((entity, cadmpeg_core::decode::u64_from_index(start)));
        bulk.extend_from_slice(record);
        bulk[start + 4..start + 7].copy_from_slice(tag);
        bulk[start + 7..start + 15].copy_from_slice(&entity.to_le_bytes());
    };
    for (definition, uuid) in [
        (10, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee1"),
        (12, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee2"),
    ] {
        let mut record = 3_u32.to_le_bytes().to_vec();
        record.extend_from_slice(&[0; 13]);
        record.push(1);
        record.extend_from_slice(&17_u64.to_le_bytes());
        record.extend_from_slice(&[0; 2]);
        record.extend_from_slice(&36_u32.to_le_bytes());
        record.extend(uuid.encode_utf16().flat_map(u16::to_le_bytes));
        add(definition, b"256", &record);
    }
    let occurrences = (20_u64..).take(frames.len()).collect::<Vec<_>>();
    for (record, frame) in occurrences.iter().zip(frames) {
        add(*record, b"257", frame);
    }
    let path = path_carrier_with_tail(100, &[(10, 0), (21, 0)], translation(0.5), true);
    add(100, b"258", &path);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[
            (
                COMPONENT_TYPE,
                "21F379C8-CAFD-4985-B461-767673A4C502",
                0,
                "Component",
                &[10, 12, 17],
            ),
            (OCCURRENCE_TYPE, "", 0, "Component", &occurrences),
            (PATH_TYPE, "", 0, "CommonData", &[100]),
        ],
        &index,
    );
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    for (name, bytes) in [
        (DESIGN_BULK, &bulk),
        ("FusionAssetName[Active]/Design1/MetaStream.dat", &meta),
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let decoded = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::test_support::with_decode_context(|ctx| {
            super::super::decode_component_occurrences(ctx, scan).unwrap()
        })
    });
    (
        decoded
            .occurrences
            .iter()
            .map(|occurrence| occurrence.record_index)
            .collect(),
        decoded.paths.len(),
    )
}

/// A frame with a source reference that places the component of another frame
/// leaves the stream before the paths bind, by the definition records of the
/// stream.
#[test]
fn a_stream_keeps_one_frame_form_for_each_component() {
    use super::{plain_fixed_frame, with_source_reference};
    let plain = plain_fixed_frame(false);
    let frame = |component: u64| {
        let mut frame = plain_fixed_frame(true);
        frame[25..33].copy_from_slice(&component.to_le_bytes());
        frame[198..206].copy_from_slice(&component.to_le_bytes());
        // Another component GUID and another occurrence key.
        frame[48] ^= 1;
        frame[124] ^= 1;
        with_source_reference(frame, 196)
    };
    assert_eq!(kept_of(&[plain.clone(), frame(12)]), (vec![20], 0));
    assert_eq!(kept_of(&[plain, frame(14)]), (vec![20, 21], 1));
}
