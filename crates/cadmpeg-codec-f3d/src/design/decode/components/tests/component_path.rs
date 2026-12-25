// SPDX-License-Identifier: Apache-2.0
//! Component-path carriers of any length.

use crate::records::component_path::{
    ComponentPathTransform, DesignComponentPath, DesignComponentPathElement,
    DesignComponentPathElementKind as Kind,
};
use crate::test_support::local_reference;
use crate::test_support::path_carrier::{carrier_record, element, single_closing_reference};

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
