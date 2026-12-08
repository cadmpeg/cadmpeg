// SPDX-License-Identifier: Apache-2.0
//! Component-path poses of local occurrences.

use crate::test_support::{cross_document_reference, local_reference};

/// A `CommonData` component-path carrier whose path is two local elements: a
/// component record, then a local occurrence carrier of that component.
fn local_component_path_carrier(
    entity_id: u64,
    component_record: u64,
    occurrence_record: u64,
    transform: [[f64; 4]; 4],
) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"257");
    bytes.extend_from_slice(&entity_id.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend(local_reference(component_record));
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend(local_reference(occurrence_record));
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.push(0);
    bytes.push(0);
    for value in transform.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend(local_reference(occurrence_record));
    bytes.push(2);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&42_u32.to_le_bytes());
    bytes.extend(local_reference(8));
    bytes.extend(local_reference(3));
    bytes.extend(local_reference(6));
    bytes
}

const TRANSLATION_HALF: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.5],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[test]
fn a_current_stream_reads_a_two_element_path_closed_without_the_tagged_run() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let carrier = local_component_path_carrier(11, 159, 10, TRANSLATION_HALF);
    // Remove the tagged run: tag byte, u32 count, one u32 value, one reference.
    let closing = local_reference(3).len() + local_reference(6).len();
    let tagged_len = 1 + 4 + 4 + local_reference(8).len();
    let end = carrier.len() - closing;
    let mut plain = carrier[..end - tagged_len].to_vec();
    plain.extend_from_slice(&carrier[end..]);
    for body in [&carrier, &plain] {
        let pose = crate::xref::local_component_path_pose(body, magic).expect("local pose");
        assert_eq!(
            (pose.component_record_index, pose.occurrence_record_index),
            (159, 10)
        );
        assert_eq!(pose.transform, Some(TRANSLATION_HALF));
    }
}

#[test]
fn a_local_component_path_carrier_supplies_a_local_occurrence_pose() {
    use crate::records::feature::assembly_features::{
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
    // Neither parser admits the other's path.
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
            class_tag: crate::records::references::DesignClassTag::try_from("290".to_owned())
                .unwrap(),
            record_index,
            byte_offset: u64::from(record_index),
            component_record_index: 159,
            component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
                .to_owned()
                .try_into()
                .unwrap(),
            occurrence_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(
                "9d257e32-3a1f-45da-bbec-cfc658b575dc".to_owned(),
            )
            .unwrap()
            .into(),
            placement: DesignComponentOccurrencePlacement::Base,
            owner_entity: 1,
        })
        .unwrap()
    };
    // The carrier that names the occurrence's component and record binds; one
    // naming another record does not, and two leave the occurrence unposed.
    let mut occurrences = [occurrence(10), occurrence(20)];
    let other = crate::xref::local_component_path_pose(
        &local_component_path_carrier(12, 159, 30, translation(1.0)),
        magic,
    )
    .unwrap();
    let ambiguous = super::super::bind_current_poses(&mut occurrences, &[pose.clone(), other]);
    assert_eq!(ambiguous, 0);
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
    assert_eq!(
        super::super::bind_current_poses(&mut twice, &[pose, second]),
        1
    );
    assert!(twice[0].current_pose.is_none());
}

#[test]
fn a_local_component_path_with_typed_references_is_reported_unadmitted() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let carrier = local_component_path_carrier(11, 159, 10, identity);
    assert!(!crate::xref::local_component_path_unadmitted(
        &carrier, magic
    ));
    // The 51-byte local reference stores u32 36 and the ASCII type GUID
    // between the target and the two flag bytes.
    let mut typed = vec![1];
    typed.extend_from_slice(&159_u64.to_le_bytes());
    typed.extend_from_slice(&36_u32.to_le_bytes());
    typed.extend_from_slice(b"2ad641b3-9ea3-4e5f-a4da-926c3faeccae");
    typed.extend_from_slice(&[0, 0]);
    let untyped = local_reference(159);
    let mut retyped = carrier.clone();
    let at = retyped
        .windows(untyped.len())
        .position(|window| window == untyped.as_slice())
        .unwrap();
    retyped.splice(at..at + untyped.len(), typed);
    assert!(crate::xref::local_component_path_pose(&retyped, magic).is_none());
    assert!(crate::xref::component_path_carrier(&retyped, magic).is_none());
    assert!(crate::xref::local_component_path_unadmitted(
        &retyped, magic
    ));
}

const COMPONENT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const OCCURRENCE_TYPE: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";

/// The 51-byte typed same-segment reference to `target`.
fn typed_local_reference(target: u64, type_guid: &str) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    bytes.extend_from_slice(type_guid.as_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// `carrier` with the first untyped reference to `target` replaced by the
/// typed reference of `type_guid`.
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
            Some(crate::records::component_path::DesignComponentPathElementKind::Component),
            Some(crate::records::component_path::DesignComponentPathElementKind::Occurrence),
        ]
    );
    // A type that names the other kind is no current pose of that pair, and
    // a type outside both kinds reads in no form.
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
fn a_typed_element_with_a_zero_instance_discriminator_reads_in_no_pose_form() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let plain = local_component_path_carrier(11, 159, 10, TRANSLATION_HALF);
    let both_typed = with_typed_reference(
        &with_typed_reference(&plain, 159, COMPONENT_TYPE),
        10,
        OCCURRENCE_TYPE,
    );
    let occurrence = typed_local_reference(10, OCCURRENCE_TYPE);
    let at = both_typed
        .windows(occurrence.len())
        .position(|window| window == occurrence.as_slice())
        .unwrap()
        + occurrence.len();
    assert_eq!(both_typed[at..at + 4], 2_u32.to_le_bytes());
    let mut zeroed = both_typed.clone();
    zeroed[at..at + 4].copy_from_slice(&0_u32.to_le_bytes());
    assert!(crate::xref::local_component_path_pose(&zeroed, magic).is_none());
    assert!(crate::xref::component_path_carrier(&zeroed, magic).is_none());
    assert!(crate::xref::local_component_path_unadmitted(&zeroed, magic));
    // The untyped form states no such condition.
    let mut untyped = plain.clone();
    let at = untyped
        .windows(local_reference(10).len())
        .position(|window| window == local_reference(10).as_slice())
        .unwrap()
        + local_reference(10).len();
    untyped[at..at + 4].copy_from_slice(&0_u32.to_le_bytes());
    assert!(crate::xref::local_component_path_pose(&untyped, magic).is_some());
}
