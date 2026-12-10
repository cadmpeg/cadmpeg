//! The support face of a profile whose plane is a face's plane.

use std::collections::BTreeMap;

use super::super::super::CLASS_MARKER;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputLane, FeatureInputName,
};
use crate::resolved_features::selections::compact_surface_selections;
use crate::resolved_features::selections::COMPACT_EDGE_VECTOR_MARKER;

const CLASS_NAME: &str = "moFaceRefPlnData_c";
const CLASS_OFFSET: usize = 32;

/// A lane whose objects are two operations and the object at `owner_offset`,
/// with `data_classes` declarations of the face-plane data class at the given
/// offsets. The first declaration is followed by a counted path of two
/// components.
fn lane(owner_offset: u64, data_classes: &[usize]) -> FeatureInputLane {
    let class_body = CLASS_OFFSET + 6 + CLASS_NAME.len();
    let marker = class_body + 109;
    let mut payload = vec![0; marker + 18];
    payload[CLASS_OFFSET..CLASS_OFFSET + 4].copy_from_slice(CLASS_MARKER);
    payload[CLASS_OFFSET + 4..CLASS_OFFSET + 6].copy_from_slice(
        &u16::try_from(CLASS_NAME.len())
            .expect("length fits u16")
            .to_le_bytes(),
    );
    payload[CLASS_OFFSET + 6..class_body].copy_from_slice(CLASS_NAME.as_bytes());
    payload[marker - 12..marker - 8].copy_from_slice(&3u32.to_le_bytes());
    payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
    payload[marker..marker + 16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
    for (index, local_id) in [11u32, 7].into_iter().enumerate() {
        let index = u32::try_from(index).expect("test index fits u32");
        payload.extend((0x8038 + u16::try_from(index).expect("fits")).to_le_bytes());
        payload.extend([0, 0]);
        payload.extend([0x23, 0x80, 1, 0]);
        payload.extend((40 + index).to_le_bytes());
        payload.extend((90 + index).to_le_bytes());
        payload.extend(local_id.to_le_bytes());
    }
    let name = |ordinal: u32, offset: u64, object: u32, value: &str| FeatureInputName {
        id: format!("name-{object}"),
        parent: "lane".into(),
        ordinal,
        offset,
        object_id: ObjectId::from_value(object),
        value: value.into(),
    };
    FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: data_classes
            .iter()
            .enumerate()
            .map(|(ordinal, offset)| FeatureInputClass {
                id: format!("face-plane-data-{ordinal}"),
                parent: "lane".into(),
                ordinal: u32::try_from(ordinal).expect("fits"),
                offset: cadmpeg_core::decode::u64_from_index(*offset),
                name: CLASS_NAME.into(),
            })
            .collect(),
        names: vec![
            name(0, 0, 40, "Producer40"),
            name(1, 8, 41, "Producer41"),
            name(2, owner_offset, 37, "Owner"),
        ],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

fn histories(owner_class: &str) -> [FeatureHistory; 1] {
    let feature = |id: &str, source: u32, input_class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        name: id.to_string(),
        kind: "Feature".into(),
        input_class: Some(input_class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature("producer-40", 40, "moExtrusion_c"),
            feature("producer-41", 41, "moExtrusion_c"),
            feature("owner", 37, owner_class),
        ],
    }]
}

fn selections(
    lane: &FeatureInputLane,
    owner_class: &str,
) -> Vec<crate::records::FeatureInputSurfaceSelection> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    compact_surface_selections(&ctx, &histories(owner_class), lane).unwrap()
}

#[test]
fn a_profile_owns_the_support_face_of_its_face_plane() {
    let lane = lane(16, &[CLASS_OFFSET]);
    let owned = selections(&lane, "moProfileFeature_c");
    assert_eq!(owned.len(), 1);
    assert_eq!(owned[0].feature_ref, "owner");
    assert_eq!(
        owned[0].terminal_feature_ref.as_deref(),
        Some("producer-41")
    );
    assert_eq!(
        owned[0]
            .components
            .iter()
            .filter_map(|component| component.local_id)
            .collect::<Vec<_>>(),
        [11, 7]
    );
}

#[test]
fn a_profile_whose_object_starts_after_the_face_plane_owns_no_face() {
    let lane = lane(
        cadmpeg_core::decode::u64_from_index(CLASS_OFFSET + 1),
        &[CLASS_OFFSET],
    );
    assert!(selections(&lane, "moProfileFeature_c").is_empty());
}

#[test]
fn a_profile_with_two_face_plane_declarations_owns_no_face() {
    let lane = lane(16, &[CLASS_OFFSET, CLASS_OFFSET + 1]);
    assert!(selections(&lane, "moProfileFeature_c").is_empty());
}

#[test]
fn a_profile_without_a_face_plane_declaration_owns_no_face() {
    let lane = lane(16, &[]);
    assert!(selections(&lane, "moProfileFeature_c").is_empty());
}

#[test]
fn an_object_of_another_class_does_not_own_the_face_of_a_profile_plane() {
    let lane = lane(16, &[CLASS_OFFSET]);
    assert!(selections(&lane, "moHoleWzd_c").is_empty());
}
