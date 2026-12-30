// SPDX-License-Identifier: Apache-2.0
//! Component-path carriers of any length.

use crate::test_support::local_reference;
use crate::test_support::path_carrier::{carrier_record, element, single_closing_reference};
use cadmpeg_f3d_native::records::component_path::{
    ComponentPathTransform, DesignComponentPath, DesignComponentPathElement,
    DesignComponentPathElementKind as Kind,
};

fn path_carrier(entity_id: u64, elements: &[(u64, u32)], transform: [[f64; 4]; 4]) -> Vec<u8> {
    path_carrier_with_tail(entity_id, elements, transform, true)
}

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
fn typed_elements_with_zero_discriminators_keep_an_any_length_path_pose() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let elements = [(159, 0), (200, 0), (300, 0), (400, 0)];
    let mut bytes = path_carrier_with_tail(11, &elements, translation(0.5), false);
    for (record, type_guid) in [
        (159, "E03784ED-5E19-4E14-B9F2-3B07017018CD"),
        (200, "CE2913AA-CFE0-4F04-9102-24424ED3BCFA"),
        (300, "CE2913AA-CFE0-4F04-9102-24424ED3BCFA"),
        (400, "CE2913AA-CFE0-4F04-9102-24424ED3BCFA"),
    ] {
        bytes = retype(&bytes, record, type_guid);
    }
    let carrier = crate::xref::component_path_carrier(&bytes, magic).expect("typed path");
    assert_eq!(carrier.elements, elements);
    assert_eq!(carrier.transform, Some(translation(0.5)));
    assert!(!crate::xref::local_component_path_unadmitted(&bytes, magic));
}

#[test]
fn a_mirrored_matrix_is_a_valid_placement_and_a_skewed_one_is_not() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let mut mirrored = translation(0.5);
    mirrored[0][0] = -1.0;
    let bytes = path_carrier(11, &[(159, 0), (200, 0)], mirrored);
    let carrier = crate::xref::component_path_carrier(&bytes, magic).expect("mirrored");
    assert_eq!(carrier.transform, Some(mirrored));
    assert!(crate::xref::local_component_path_pose(&bytes, magic).is_none());
    let mut skewed = translation(0.5);
    skewed[0][1] = 0.5;
    let bytes = path_carrier(11, &[(159, 0), (200, 0)], skewed);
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
        closing_chain: crate::xref::component_path_closing_chain(&bytes)
            .and_then(|chain| chain.to_design_closing_chain()),
        frame_bytes: bytes.into(),
    };
    assert!(crate::xref::component_path_matches(&path));
    let mut changed = path.clone();
    changed.elements[1].discriminator = 2;
    assert!(!crate::xref::component_path_matches(&changed));
    let mut altered = path.clone();
    altered.closing_chain = None;
    assert!(!crate::xref::component_path_matches(&altered));
    let mut moved = path;
    moved.transform = Some(ComponentPathTransform::try_from(translation(0.7)).unwrap());
    assert!(!crate::xref::component_path_matches(&moved));
}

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
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".to_owned(),
        )
        .unwrap()
    };
    let occurrences = [
        cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence::try_new(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: "f3d:Design/BulkStream.dat:design-component-occurrence#0".to_owned(),
                class_tag: "256".to_owned().try_into().unwrap(),
                record_index: 11,
                byte_offset: 0,
                component_record_index: 10,
                component_guid: guid(),
                occurrence_guid: guid().into(),
                placement:
                    cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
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

/// The occurrence records that the decoder keeps of a design with the
/// occurrences 401 to 404 of the components 200 and 300, the root component 100
/// and the record 600: a frame with a source reference that places `component`.
/// The count is of the losses that name its unregistered source record.
fn kept_beside_a_sourced_frame(component: u64) -> (Vec<u32>, usize) {
    use std::io::{Cursor, Write};

    let mut frame = super::plain_fixed_frame(true);
    frame[25..33].copy_from_slice(&component.to_le_bytes());
    frame[198..206].copy_from_slice(&component.to_le_bytes());
    let frame = super::with_source_reference(frame, 196);
    // The primary extent of the record ends before its paired header.
    let end = crate::metastream::next_indexed_record_offset(&frame, 1).unwrap();
    let (bulk, meta) = crate::test_support::component_design::nested_local_component_design_with(
        &[],
        &[],
        &[crate::test_support::component_design::ExtraRecord {
            type_guid: "11111111-2222-3333-4444-555555555555",
            version: 0,
            module: "Component",
            entity: 600,
            payload: frame[crate::layout::indexed_design_record_header::LEN..end].to_vec(),
        }],
    );
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    for (name, bytes) in [
        ("FusionAssetName[Active]/Design1/BulkStream.dat", &bulk),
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
    let mut kept = decoded
        .occurrences
        .iter()
        .map(|occurrence| occurrence.record_index)
        .collect::<Vec<_>>();
    kept.sort_unstable();
    let code = crate::loss::F3dLossCode::LocalOccurrenceSourceUnregistered.kind();
    let unregistered = decoded.losses.iter().filter(|loss| loss.code == code);
    (kept, unregistered.count())
}

/// The decoder drops a frame with a source reference that places a component of
/// another frame, or the root component, which only the definition records name.
/// Only a frame that it keeps states that its source is not registered.
#[test]
fn a_design_keeps_a_sourced_frame_only_of_a_component_that_no_other_frame_places() {
    const OTHERS: [u32; 4] = [401, 402, 403, 404];
    for placed in [300, 100] {
        assert_eq!(
            kept_beside_a_sourced_frame(placed),
            (OTHERS.to_vec(), 0),
            "{placed}"
        );
    }
    assert_eq!(
        kept_beside_a_sourced_frame(700),
        (vec![401, 402, 403, 404, 600], 1)
    );
}

fn carriers_of(records: &[Vec<u8>]) -> Vec<crate::xref::ComponentPathCarrier> {
    let mut bulk = Vec::new();
    let mut rows = Vec::new();
    for (entity, record) in (100_u64..).zip(records) {
        rows.push((entity, cadmpeg_core::decode::u64_from_index(bulk.len())));
        bulk.extend_from_slice(record);
    }
    let entities: Vec<_> = rows.iter().map(|(entity, _)| *entity).collect();
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            crate::xref::COMPONENT_PATH_TYPE_GUID,
            "",
            0,
            "CommonData",
            &entities,
        )],
        &rows,
    );
    let meta = crate::metastream::parse(&meta, "MetaStream.dat").unwrap();
    let index = crate::metastream::RecordIndex::new(&bulk, &meta).unwrap();
    crate::xref::component_path_carriers(&index, Some(crate::metastream::MODERN_SERIALIZER_MAGIC))
}

#[test]
fn bytes_after_the_last_component_path_record_are_no_part_of_it() {
    let record = |entity: u64, tagged: bool| {
        let mut bytes =
            path_carrier_with_tail(entity, &[(10, 0), (11, 0)], translation(0.5), tagged);
        bytes[4..7].copy_from_slice(b"256");
        bytes
    };
    for tagged in [true, false] {
        let first = record(100, tagged);
        let last = record(101, tagged);
        for residue in [
            vec![0; 11],
            vec![0, 0, 1],
            vec![0xff; 40],
            local_reference(9),
            // The end of an earlier copy of the record.
            last[last.len() - 60..].to_vec(),
            // A whole earlier copy.
            last.clone(),
        ] {
            let carriers = carriers_of(&[first.clone(), [last.as_slice(), &residue].concat()]);
            let [_, carrier] = &carriers[..] else {
                panic!("{} carriers", carriers.len());
            };
            assert_eq!(carrier.carrier_record_index, 101);
            assert_eq!(carrier.transform, Some(translation(0.5)));
            assert_eq!(carrier.frame_bytes, last);
            // Before another primary record the same bytes belong to the record.
            let carriers = carriers_of(&[[first.as_slice(), &residue].concat(), last.clone()]);
            assert_eq!(carriers.len(), 1);
        }
    }
}
