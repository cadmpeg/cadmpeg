//! The end of an extrusion whose end spec only the archive walk reads.

use super::*;
use crate::carchive::reader::{ForeignEntity, WalkedEndSpec, WalkedEndTarget, WalkedEntity};
use crate::design_read::WalkedStartTags;
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::terminations::{
    after_end, end_spec, extrusion_end_specs, reversed_end_specs, single_face_reference,
    walked_target, FaceCondition, FaceReference, SecondEnd, Termination, WalkedFace,
};
use crate::test_support::carchive::walk_of;
use cadmpeg_test_support::bytes::push_fields;

const KIND_AT: usize = 60;

/// The history and the lane of an extrusion whose end spec has `directions`, the reversal word 1
/// and the end type `kind`, `gap` bytes after the first end type's place. No form of the compact
/// scan follows it, and the walk read one end spec for each of `targets`.
fn extrusion(
    directions: u32,
    kind: u32,
    gap: usize,
    targets: &[Option<WalkedEndTarget>],
) -> (Vec<FeatureHistory>, FeatureInputLane, WalkedStartTags) {
    let mut payload = vec![0_u8; 400];
    payload[KIND_AT - 14..KIND_AT - 10].copy_from_slice(&directions.to_le_bytes());
    payload[KIND_AT - 6] = 1;
    payload[KIND_AT] = 3;
    payload[KIND_AT + gap..KIND_AT + gap + 4].copy_from_slice(&kind.to_le_bytes());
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
    walk_of(&mut exact, &lane.id).end_specs = targets
        .iter()
        .map(|target| WalkedEndSpec {
            header: KIND_AT - 16,
            kind_at: KIND_AT + gap,
            end: 200,
            target: target.clone(),
            marks: [0; 3],
            references: None,
            direction: None,
        })
        .collect();
    (histories, lane, WalkedStartTags::of(&exact))
}

#[test]
fn the_reversal_of_a_walked_end_stands_in_its_header() {
    for gap in [0, 18] {
        let face = WalkedEndTarget::Face {
            marker: 120,
            list: None,
            foreign: None,
        };
        let (histories, lane, walked) = extrusion(1, 4, gap, &[Some(face)]);
        let lanes = std::slice::from_ref(&lane);
        let spec = extrusion_end_specs(&histories, lanes, &walked, None)
            .remove("extrusion")
            .unwrap();
        assert!(matches!(spec.termination, Some(Termination::Face { .. })));
        assert_eq!(spec.reversed, Some(true));
        let anchors = reversed_end_specs(&histories, lanes, &walked)
            .remove("extrusion")
            .unwrap();
        let [anchor] = anchors.as_slice() else {
            panic!("one end spec: {anchors:?}")
        };
        assert_eq!(anchor.offset + end_spec::REVERSAL, KIND_AT - 6);
        let unwalked = WalkedStartTags::default();
        assert!(reversed_end_specs(&histories, lanes, &unwalked)
            .get("extrusion")
            .is_none_or(Vec::is_empty));
    }
}

#[test]
fn two_walked_directions_take_their_references_in_order() {
    let face = |marker: usize| WalkedEndTarget::Face {
        marker,
        list: Some(vec![81, 5, 7, 0, 0, 0, 0]),
        foreign: None,
    };
    let plane = WalkedEndTarget::Plane(3);
    for (kind, code, references, second) in [
        (
            4_u32,
            4_u32,
            vec![Some(face(120)), Some(face(150))],
            "ToFace",
        ),
        (
            4,
            5,
            vec![Some(face(120)), Some(plane.clone())],
            "OffsetFromFace",
        ),
        (4, 1, vec![Some(face(120))], "ThroughAll"),
        (
            7,
            7,
            vec![
                Some(WalkedEndTarget::Body(Box::new(WalkedEntity::Body(Some(
                    vec![74, 5, 7, 0, 1],
                ))))),
                Some(WalkedEndTarget::Body(Box::new(WalkedEntity::Body(Some(
                    vec![74, 6, 7, 0, 1],
                ))))),
            ],
            "ToFace",
        ),
        (4, 4, vec![Some(face(120)), None], "unread"),
        (4, 4, vec![Some(face(120))], "unread"),
    ] {
        let (histories, mut lane, _) = extrusion(0, kind, 0, &[]);
        let mut payload = lane.native_payload.to_vec();
        payload[KIND_AT + 4..KIND_AT + 8].copy_from_slice(&code.to_le_bytes());
        lane.native_payload = payload.into();
        let mut exact = ExactProfiles::default();
        let spec = WalkedEndSpec {
            header: KIND_AT - 16,
            kind_at: KIND_AT,
            end: 200,
            target: None,
            marks: [0; 3],
            references: Some(references),
            direction: None,
        };
        walk_of(&mut exact, &lane.id).end_specs = vec![spec];
        let spec = extrusion_end_specs(
            &histories,
            std::slice::from_ref(&lane),
            &WalkedStartTags::of(&exact),
            None,
        )
        .remove("extrusion")
        .expect("the extrusion's end spec");
        assert!(
            matches!(
                &spec.termination,
                Some(Termination::Face { reference: FaceReference::Lane { reference, .. }, .. })
                    if reference.ends_with(":120")
            ) || matches!(
                &spec.termination,
                Some(Termination::Body { body, .. })
                    if kind == 7 && matches!(&**body, WalkedEntity::Body(Some(list)) if list[1] == 5)
            )
        );
        let stated = match &spec.second {
            Some(SecondEnd::Read(second)) => second.condition(),
            Some(SecondEnd::Unread) => "unread",
            None => "none",
        };
        assert_eq!(stated, second, "codes {kind} and {code}");
    }
}

/// A handle block that ends with i32 `-1` gives no position; one without it does.
#[test]
fn a_first_vertex_does_not_take_the_position_of_the_second() {
    const RUN: &str = "i32:-12345 i32:-12345 i32:-12345 00*4 u32:17000 00*12";
    let vertex = |at: usize| {
        Some(WalkedEndTarget::Vertex {
            at,
            entity: None,
            foreign: None,
        })
    };
    let (histories, mut lane, _) = extrusion(0, 3, 0, &[]);
    let mut payload = lane.native_payload.to_vec();
    for (at, fields) in [
        (KIND_AT + 4, "u32:3".to_owned()),
        (110, format!("{RUN} ff*4 f64:0.5 f64:0.25 f64:0.125")),
        (190, format!("{RUN} f64:1.5 f64:1.25 f64:1.125")),
    ] {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, &fields);
        payload[at..at + bytes.len()].copy_from_slice(&bytes);
    }
    lane.native_payload = payload.into();
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).end_specs = vec![WalkedEndSpec {
        header: KIND_AT - 16,
        kind_at: KIND_AT,
        end: 300,
        target: None,
        marks: [0; 3],
        references: Some(vec![vertex(100), vertex(180)]),
        direction: None,
    }];
    let spec = extrusion_end_specs(
        &histories,
        std::slice::from_ref(&lane),
        &WalkedStartTags::of(&exact),
        None,
    )
    .remove("extrusion")
    .expect("the extrusion's end spec");
    assert!(matches!(
        spec.termination,
        Some(Termination::ToVertex { point: None, .. })
    ));
    let Some(SecondEnd::Read(Termination::ToVertex { point, .. })) = spec.second else {
        panic!("a second vertex")
    };
    assert_eq!(point, Some([1.5, 1.25, 1.125]));
}

#[test]
fn a_face_after_the_end_spec_is_not_its_target() {
    let vote = |marker: usize| Termination::Face {
        condition: FaceCondition::ToFace,
        reference: FaceReference::Lane {
            reference: single_face_reference("7", marker),
            canonical: None,
        },
        selection: None,
        walked: None,
        identity: String::new(),
    };
    let end = WalkedEndSpec {
        header: 44,
        kind_at: 60,
        end: 200,
        marks: [0; 3],
        references: None,
        direction: None,
        target: None,
    };
    assert!(!after_end(&vote(120), "7", &end));
    assert!(after_end(&vote(200), "7", &end));
    assert!(!after_end(&vote(200), "8", &end));
    assert!(!after_end(&Termination::ThroughAll, "7", &end));
}

#[test]
fn a_scan_that_names_only_the_reference_takes_the_face_that_the_walk_reads_in_it() {
    let list = vec![77, 5, 7, 0, 268];
    let end = WalkedEndSpec {
        header: 44,
        kind_at: 60,
        end: 200,
        marks: [0; 3],
        references: None,
        direction: None,
        target: Some(WalkedEndTarget::Face {
            marker: 150,
            list: Some(list.clone()),
            foreign: Some(ForeignEntity::default()),
        }),
    };
    for (scanned, named) in [(100, true), (150, true), (160, false), (30, false)] {
        let mut vote = Termination::Face {
            condition: FaceCondition::ToFace,
            reference: FaceReference::Lane {
                reference: single_face_reference("7", scanned),
                canonical: None,
            },
            selection: None,
            walked: None,
            identity: String::new(),
        };
        walked_target(&mut vote, "7", &end);
        let Termination::Face { walked, .. } = vote else {
            panic!("a face")
        };
        let face = named.then(|| WalkedFace {
            list: list.clone(),
            foreign: Some(ForeignEntity::default()),
        });
        assert_eq!(walked, face, "a reference scanned at {scanned}");
    }
}
