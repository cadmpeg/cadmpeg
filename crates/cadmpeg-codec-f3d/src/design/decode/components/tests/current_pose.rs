// SPDX-License-Identifier: Apache-2.0
//! Component-path poses of local occurrences.

use crate::test_support::path_carrier::{carrier_record, element, single_closing_reference};
use crate::test_support::{cross_document_reference, local_reference};

fn local_component_path_carrier(
    entity_id: u64,
    component_record: u64,
    occurrence_record: u64,
    transform: [[f64; 4]; 4],
) -> Vec<u8> {
    carrier_record(
        b"257",
        entity_id,
        &[
            element(local_reference(component_record), 1),
            element(local_reference(occurrence_record), 2),
        ],
        Some(transform),
        &single_closing_reference(occurrence_record, true),
    )
}

const TRANSLATION_HALF: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.5],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[test]
fn a_local_component_path_carrier_supplies_a_local_occurrence_pose() {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let translation = |x: f64| {
        [
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    };
    let carrier = local_component_path_carrier(11, 159, 10, translation(0.5));
    let pose = crate::xref::local_component_path_pose(&carrier, magic).expect("local pose");
    assert_eq!(
        (
            pose.carrier_record_index,
            pose.component_record_index,
            pose.occurrence_record_index
        ),
        (11, 159, 10)
    );
    assert_eq!(pose.transform, Some(translation(0.5)));
    assert!(crate::xref::component_path_pose(&carrier, magic).is_none());
    let mut external = carrier.clone();
    let document = cross_document_reference(100, "aaaabbbb-cccc-dddd-eeee-ffff00001111");
    let first = local_reference(159);
    let at = external
        .windows(first.len())
        .position(|window| window == first.as_slice())
        .unwrap();
    external.splice(at..at + first.len(), document);
    assert!(crate::xref::local_component_path_pose(&external, magic).is_none());

    let occurrence = |record_index: u32| {
        DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
            id: format!("f3d:Design/BulkStream.dat:design-component-occurrence#{record_index}"),
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "290".to_owned(),
            )
            .unwrap(),
            record_index,
            byte_offset: u64::from(record_index),
            component_record_index: 159,
            component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
                .to_owned()
                .try_into()
                .unwrap(),
            occurrence_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                "9d257e32-3a1f-45da-bbec-cfc658b575dc".to_owned(),
            )
            .unwrap()
            .into(),
            placement: DesignComponentOccurrencePlacement::Base,
            owner_entity: 1,
        })
        .unwrap()
    };
    let mut occurrences = [occurrence(10), occurrence(20)];
    let other = crate::xref::local_component_path_pose(
        &local_component_path_carrier(12, 159, 30, translation(1.0)),
        magic,
    )
    .unwrap();
    let mut ambiguous = crate::loss::named_records::NamedRecords::default();
    super::super::bind_current_poses(&mut occurrences, &[pose.clone(), other], &mut ambiguous);
    assert!(super::super::ambiguous_current_poses_loss(&ambiguous).is_none());
    let current = occurrences[0].current_pose.as_ref().expect("current pose");
    assert_eq!(current.carrier_record_index, 11);
    assert!(occurrences[1].current_pose.is_none());
    assert!(crate::xref::local_current_pose_matches(&occurrences[0]));

    let mut changed = occurrences[0].clone();
    let mut tampered = changed.current_pose.clone().unwrap();
    tampered.transform = Some(translation(0.7).try_into().unwrap());
    changed.current_pose = Some(tampered);
    assert!(!crate::xref::local_current_pose_matches(&changed));
    let mut moved = occurrences[0].clone();
    moved.record_index = 20;
    assert!(!crate::xref::local_current_pose_matches(&moved));

    let mut twice = [occurrence(10)];
    let second = crate::xref::local_component_path_pose(
        &local_component_path_carrier(13, 159, 10, translation(2.0)),
        magic,
    )
    .unwrap();
    super::super::bind_current_poses(&mut twice, &[pose, second], &mut ambiguous);
    assert_eq!(
        ambiguous,
        crate::loss::named_records::NamedRecords::from_iter([twice[0].id.as_str()])
    );
    assert_eq!(
        super::super::ambiguous_current_poses_loss(&ambiguous)
            .unwrap()
            .code,
        crate::loss::F3dLossCode::LocalOccurrenceCurrentPoseAmbiguous.kind()
    );
    assert!(twice[0].current_pose.is_none());
}

const COMPONENT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const OCCURRENCE_TYPE: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";

fn typed_local_reference(target: u64, type_guid: &str) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    bytes.extend_from_slice(type_guid.as_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

fn with_typed_reference(carrier: &[u8], target: u64, type_guid: &str) -> Vec<u8> {
    let untyped = local_reference(target);
    let at = carrier
        .windows(untyped.len())
        .position(|window| window == untyped.as_slice())
        .unwrap();
    let mut typed = carrier.to_vec();
    typed.splice(
        at..at + untyped.len(),
        typed_local_reference(target, type_guid),
    );
    typed
}

#[test]
fn a_two_element_path_reads_with_the_types_of_the_records_it_names() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let plain = local_component_path_carrier(11, 159, 10, TRANSLATION_HALF);
    let expected = crate::xref::local_component_path_pose(&plain, magic).expect("untyped pose");
    let component_typed = with_typed_reference(&plain, 159, COMPONENT_TYPE);
    let both_typed = with_typed_reference(&component_typed, 10, OCCURRENCE_TYPE);
    for body in [&component_typed, &both_typed] {
        let pose = crate::xref::local_component_path_pose(body, magic).expect("typed pose");
        assert_eq!(pose.component_record_index, expected.component_record_index);
        assert_eq!(
            pose.occurrence_record_index,
            expected.occurrence_record_index
        );
        assert_eq!(pose.transform, expected.transform);
        let carrier = crate::xref::component_path_carrier(body, magic).expect("typed carrier");
        assert_eq!(carrier.elements, [(159, 1), (10, 2)]);
        assert!(!crate::xref::local_component_path_unadmitted(body, magic));
    }
    let carrier = crate::xref::component_path_carrier(&both_typed, magic).unwrap();
    assert_eq!(
        carrier.inline_types,
        [
            Some(cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind::Component),
            Some(cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind::Occurrence),
        ]
    );
    let swapped = with_typed_reference(&plain, 159, OCCURRENCE_TYPE);
    assert!(crate::xref::local_component_path_pose(&swapped, magic).is_none());
    let foreign = with_typed_reference(&plain, 159, "2ad641b3-9ea3-4e5f-a4da-926c3faeccae");
    assert!(crate::xref::local_component_path_pose(&foreign, magic).is_none());
    assert!(crate::xref::component_path_carrier(&foreign, magic).is_none());
    assert!(crate::xref::local_component_path_unadmitted(
        &foreign, magic
    ));
}

#[test]
fn typed_elements_with_zero_discriminators_supply_a_local_pose() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let mut bytes = carrier_record(
        b"257",
        11,
        &[
            element(local_reference(159), 0),
            element(local_reference(10), 0),
        ],
        Some(TRANSLATION_HALF),
        &single_closing_reference(10, true),
    );
    bytes = with_typed_reference(&bytes, 159, COMPONENT_TYPE);
    bytes = with_typed_reference(&bytes, 10, OCCURRENCE_TYPE);
    let pose = crate::xref::local_component_path_pose(&bytes, magic).expect("typed pose");
    assert_eq!(
        (pose.component_record_index, pose.occurrence_record_index),
        (159, 10)
    );
    assert_eq!(pose.transform, Some(TRANSLATION_HALF));
    let carrier = crate::xref::component_path_carrier(&bytes, magic).expect("typed carrier");
    assert_eq!(carrier.elements, [(159, 0), (10, 0)]);
    assert_eq!(carrier.transform, Some(TRANSLATION_HALF));
    assert!(!crate::xref::local_component_path_unadmitted(&bytes, magic));
}

#[test]
fn an_unadmitted_component_path_marks_only_the_occurrence_and_component_it_names() {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let occurrence = |record_index, component_record_index| {
        DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
            id: format!("f3d:Design/BulkStream.dat:design-component-occurrence#{record_index}"),
            class_tag: "290".to_owned().try_into().unwrap(),
            record_index,
            byte_offset: u64::from(record_index),
            component_record_index,
            component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
                .to_owned()
                .try_into()
                .unwrap(),
            occurrence_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                "9d257e32-3a1f-45da-bbec-cfc658b575dc".to_owned(),
            )
            .unwrap()
            .into(),
            placement: DesignComponentOccurrencePlacement::Base,
            owner_entity: 1,
        })
        .unwrap()
    };
    let carrier = local_component_path_carrier(11, 159, 10, TRANSLATION_HALF);
    assert_eq!(
        crate::xref::unadmitted_local_component_path(&carrier, magic),
        None
    );
    let foreign = with_typed_reference(&carrier, 159, "2ad641b3-9ea3-4e5f-a4da-926c3faeccae");
    assert!(crate::xref::local_component_path_pose(&foreign, magic).is_none());
    assert!(crate::xref::component_path_carrier(&foreign, magic).is_none());
    let path = crate::xref::unadmitted_local_component_path(&foreign, magic).unwrap();
    assert_eq!(path.carrier_record_index, 11);
    assert_eq!(path.elements, [159, 10]);
    let mut occurrences = [
        occurrence(10, 159),
        occurrence(20, 159),
        occurrence(10, 160),
    ];
    let stored = occurrences[0].clone();
    super::super::bind_unread_poses(&mut occurrences, &[path]);
    assert_eq!(occurrences[0].unread_pose_records, [11]);
    assert!(occurrences[1].unread_pose_records.is_empty());
    assert!(occurrences[2].unread_pose_records.is_empty());
    assert_eq!(occurrences[0].placement(), stored.placement());
    assert_eq!(occurrences[0].current_pose, None);
    assert_eq!(
        super::super::unadmitted_paths_loss(1, "f3d:Design/BulkStream.dat")
            .unwrap()
            .code,
        crate::loss::F3dLossCode::LocalComponentPathNative.kind(),
    );
}

#[test]
fn a_design_retains_unadmitted_path_indices_on_the_named_occurrence() {
    use crate::test_support::component_design::{nested_local_component_design_with, ExtraRecord};
    use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement;

    let foreign = with_typed_reference(
        &local_component_path_carrier(600, 300, 402, TRANSLATION_HALF),
        300,
        "2ad641b3-9ea3-4e5f-a4da-926c3faeccae",
    );
    let (bulk, meta) = nested_local_component_design_with(
        &[],
        &[],
        &[ExtraRecord {
            type_guid: crate::xref::COMPONENT_PATH_TYPE_GUID,
            version: 0,
            module: "CommonData",
            entity: 600,
            payload: foreign[crate::layout::indexed_design_record_header::LEN..].to_vec(),
        }],
    );
    let archive = crate::test_support::zip_fixture::design_stream_archive(
        "FusionAssetName[Active]/Design1/BulkStream.dat",
        &bulk,
        &meta,
    );
    let decoded = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::test_support::with_decode_context(|ctx| {
            super::super::decode_component_occurrences(ctx, scan).unwrap()
        })
    });
    assert_eq!(
        decoded
            .occurrences
            .iter()
            .map(|occurrence| occurrence.record_index)
            .collect::<std::collections::BTreeSet<_>>(),
        [401, 402, 403, 404].into_iter().collect()
    );
    assert!(decoded.paths.is_empty());
    for occurrence in &decoded.occurrences {
        if occurrence.record_index == 402 {
            assert_eq!(occurrence.component_record_index, 300);
            assert_eq!(occurrence.unread_pose_records, [600]);
            assert!(occurrence.current_pose.is_none());
            assert_eq!(
                occurrence.placement(),
                &DesignComponentOccurrencePlacement::Base
            );
        } else {
            assert!(occurrence.unread_pose_records.is_empty());
        }
    }
    assert_eq!(
        decoded
            .losses
            .iter()
            .filter(|loss| loss.code == crate::loss::F3dLossCode::LocalComponentPathNative.kind())
            .count(),
        1,
    );
}
