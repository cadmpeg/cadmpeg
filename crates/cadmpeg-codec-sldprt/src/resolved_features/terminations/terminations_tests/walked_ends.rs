//! The end of an extrusion whose end spec only the archive walk reads.

use super::*;
use crate::carchive::reader::{WalkedEndSpec, WalkedEndTarget};
use crate::resolved_features::extrusion_start::WalkedStartTags;
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::terminations::{
    extrusion_end_specs, FaceCondition, FaceReference, Termination,
};

/// Where the end type of the lane's end spec stands.
const KIND_AT: usize = 60;

/// The end spec that the lane of an extrusion gives, where its header has `directions`, the
/// reversal word 1 and the end type `kind`, no form of the compact scan follows it, and the walk
/// read one end spec for each of `targets`.
fn walked(
    directions: u32,
    kind: u32,
    targets: &[Option<WalkedEndTarget>],
) -> crate::resolved_features::terminations::EndSpec {
    let mut payload = vec![0_u8; 400];
    payload[KIND_AT - 14..KIND_AT - 10].copy_from_slice(&directions.to_le_bytes());
    payload[KIND_AT - 6] = 1;
    payload[KIND_AT..KIND_AT + 4].copy_from_slice(&kind.to_le_bytes());
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![Feature {
            id: "extrusion".into(),
            parent: "history".into(),
            xml_tag: "Extrusion".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(10),
            ordinal: 10,
            name: "extrusion".into(),
            kind: "Boss-Extrude".into(),
            input_class: Some("moExtrusion_c".into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }];
    let lane = FeatureInputLane {
        id: "lane#7".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "extrusion-name".into(),
            parent: "lane#7".into(),
            ordinal: 0,
            offset: 10,
            value: "extrusion".into(),
            object_id: ObjectId::from_value(10),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let mut exact = ExactProfiles::default();
    exact.insert_end_specs(
        &lane.id,
        targets
            .iter()
            .map(|target| WalkedEndSpec {
                kind_at: KIND_AT,
                end: 200,
                target: target.clone(),
            })
            .collect(),
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut specs = extrusion_end_specs(
        &ctx,
        &histories,
        std::slice::from_ref(&lane),
        &WalkedStartTags::of(&exact),
    )
    .unwrap();
    specs.remove("extrusion").expect("the extrusion's end spec")
}

#[test]
fn a_walked_one_direction_traversal_gives_the_end_and_its_side() {
    let all = walked(1, 1, &[None]);
    assert!(matches!(all.termination, Some(Termination::ThroughAll)));
    assert_eq!(all.reversed, Some(true));
    assert!(!all.outside);
    let next = walked(1, 2, &[None]);
    assert!(matches!(next.termination, Some(Termination::ThroughNext)));
    // A second direction, two end specs, and an end type with no target give no end.
    assert!(walked(0, 1, &[None]).termination.is_none());
    assert!(walked(1, 1, &[None, None]).termination.is_none());
    assert!(walked(1, 4, &[None]).termination.is_none());
}

#[test]
fn a_walked_face_of_another_part_keeps_no_identity_of_this_part() {
    let face = |foreign| {
        let target = WalkedEndTarget::Face {
            marker: 120,
            list: Some(vec![81, 1123, 7, 0, 1, 1, 0]),
            foreign,
        };
        let Some(Termination::Face {
            condition: FaceCondition::ToFace,
            reference: FaceReference::Lane { reference, .. },
            selection: None,
            list,
            ..
        }) = walked(1, 4, &[Some(target)]).termination
        else {
            panic!("an end at a face")
        };
        assert_eq!(reference, "sldprt:feature-input:single-face-ref:7:120");
        list
    };
    assert_eq!(face(false), Some(vec![81, 1123, 7, 0, 1, 1, 0]));
    assert_eq!(face(true), None);
}
