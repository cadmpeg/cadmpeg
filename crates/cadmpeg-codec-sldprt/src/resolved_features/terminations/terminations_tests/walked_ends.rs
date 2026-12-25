//! The end of an extrusion whose end spec only the archive walk reads.

use super::*;
use crate::carchive::reader::{ForeignEntity, WalkedEndSpec, WalkedEndTarget, WalkedStart};
use crate::resolved_features::extrusion_start::WalkedStartTags;
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::terminations::{
    after_end, end_spec, extrusion_end_specs, reversed_end_specs, single_face_reference,
    walked_face, walked_target, FaceCondition, FaceReference, SecondEnd, Termination,
};

/// Where the end type of the lane's end spec stands.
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
    exact.insert_end_specs(
        &lane.id,
        targets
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
            .collect(),
    );
    (histories, lane, WalkedStartTags::of(&exact))
}

/// The end spec of [`extrusion`] whose first end type is `kind`.
fn walked(
    directions: u32,
    kind: u32,
    targets: &[Option<WalkedEndTarget>],
) -> crate::resolved_features::terminations::EndSpec {
    let (histories, lane, walked) = extrusion(directions, kind, 0, targets);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    extrusion_end_specs(&ctx, &histories, std::slice::from_ref(&lane), &walked)
        .unwrap()
        .remove("extrusion")
        .expect("the extrusion's end spec")
}

/// The writer clears the reversal word of the header, also where a second end after a direction's
/// end states the end type.
#[test]
fn the_reversal_of_a_walked_end_stands_in_its_header() {
    for gap in [0, 18] {
        let face = WalkedEndTarget::Face {
            marker: 120,
            list: None,
            foreign: None,
        };
        let (histories, lane, walked) = extrusion(1, 4, gap, &[Some(face)]);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let lanes = std::slice::from_ref(&lane);
        let spec = extrusion_end_specs(&ctx, &histories, lanes, &walked)
            .unwrap()
            .remove("extrusion")
            .unwrap();
        assert!(matches!(spec.termination, Some(Termination::Face { .. })));
        assert_eq!(spec.reversed, Some(true));
        let anchors = reversed_end_specs(&ctx, &histories, lanes, &walked)
            .unwrap()
            .remove("extrusion")
            .unwrap();
        let [anchor] = anchors.as_slice() else {
            panic!("one end spec: {anchors:?}")
        };
        assert_eq!(anchor.offset + end_spec::REVERSAL, KIND_AT - 6);
        // Without the walk, the writer finds no end spec to clear.
        let unwalked = WalkedStartTags::default();
        assert!(reversed_end_specs(&ctx, &histories, lanes, &unwalked)
            .unwrap()
            .get("extrusion")
            .is_none_or(Vec::is_empty));
    }
}

#[test]
fn a_walked_one_direction_traversal_gives_the_end_and_its_side() {
    let all = walked(1, 1, &[None]);
    assert!(matches!(all.termination, Some(Termination::ThroughAll)));
    assert_eq!(all.reversed, Some(true));
    assert!(!all.outside);
    let next = walked(1, 2, &[None]);
    assert!(matches!(next.termination, Some(Termination::ThroughNext)));
    assert!(next.second.is_none());
    // A second direction ends as the word after the end type states: code 0 is blind.
    let two = walked(0, 1, &[None]);
    assert!(matches!(two.termination, Some(Termination::ThroughAll)));
    assert!(matches!(
        two.second,
        Some(SecondEnd::Read(Termination::Blind { depth_m: None }))
    ));
    // Two end specs, and an end type with no target, give no end.
    assert!(walked(1, 1, &[None, None]).termination.is_none());
    assert!(walked(1, 4, &[None]).termination.is_none());
}

#[test]
fn a_walked_face_keeps_whether_it_is_of_another_part() {
    let face = |foreign: Option<ForeignEntity>| {
        let target = WalkedEndTarget::Face {
            marker: 120,
            list: Some(vec![81, 1123, 7, 0, 1, 1, 0]),
            foreign,
        };
        let Some(Termination::Face {
            condition: FaceCondition::ToFace,
            reference: FaceReference::Lane { reference, .. },
            selection: None,
            walked: Some(face),
            ..
        }) = walked(1, 4, &[Some(target)]).termination
        else {
            panic!("an end at a face")
        };
        assert_eq!(reference, "sldprt:feature-input:single-face-ref:7:120");
        assert_eq!(face.list, [81, 1123, 7, 0, 1, 1, 0]);
        face.foreign
    };
    assert_eq!(face(None), None);
    let foreign = Some(ForeignEntity::default());
    assert_eq!(face(foreign.clone()), foreign);
}

#[test]
fn a_compact_face_takes_the_walked_face_of_another_part_at_its_reference() {
    let walked = |marker: usize, foreign: Option<ForeignEntity>| {
        let mut vote = Termination::Face {
            condition: FaceCondition::ToFace,
            reference: FaceReference::Lane {
                reference: single_face_reference("7", 120),
                canonical: Some("component ids".into()),
            },
            selection: Some("selection".into()),
            walked: None,
            identity: "component ids||".into(),
        };
        let end = WalkedEndSpec {
            header: 44,
            kind_at: 60,
            end: 200,
            marks: [0; 3],
            references: None,
            direction: None,
            target: Some(WalkedEndTarget::Face {
                marker,
                list: Some(vec![81, 1123, 7]),
                foreign,
            }),
        };
        walked_target(&mut vote, "7", &end);
        let Termination::Face { walked, .. } = vote else {
            panic!("an end at a face")
        };
        walked
    };
    let foreign = Some(ForeignEntity::default());
    let face = walked(120, foreign.clone()).expect("the face of another part");
    assert_eq!(face.list, [81, 1123, 7]);
    assert_eq!(face.foreign, foreign);
    // A face of this part keeps its list beside the selection of the compact scan.
    let own = walked(120, None).expect("the face of this part");
    assert_eq!((own.list, own.foreign), (vec![81, 1123, 7], None));
    assert_eq!(walked(121, foreign), None);
}

/// Each direction whose end needs a target takes the next reference after the header.
/// The surface selection beside a face of another part holds identifiers of that part.
#[test]
fn a_walked_face_of_another_part_stands_beside_a_surface_selection() {
    let list = vec![81, 255, 7, 0, 1];
    let walked = |foreign: Option<&ForeignEntity>| {
        let vote = Termination::Face {
            condition: FaceCondition::ToFace,
            reference: FaceReference::Lane {
                reference: single_face_reference("7", 120),
                canonical: None,
            },
            selection: Some("selection".into()),
            walked: None,
            identity: "component ids".into(),
        };
        let Termination::Face { walked, .. } = walked_face(vote, Some(&list), foreign) else {
            panic!("an end at a face")
        };
        walked
    };
    let foreign = ForeignEntity::default();
    let face = walked(Some(&foreign)).expect("the face of the other part");
    assert_eq!((face.list, face.foreign), (list.clone(), Some(foreign)));
    assert_eq!(walked(None), None);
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
                Some(WalkedEndTarget::Body(vec![74, 5, 7, 0, 1])),
                Some(WalkedEndTarget::Body(vec![74, 6, 7, 0, 1])),
            ],
            "ToFace",
        ),
        // A reference that the walk does not resolve, and a missing one, leave the end unread.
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
        exact.insert_end_specs(&lane.id, vec![spec]);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let spec = extrusion_end_specs(
            &ctx,
            &histories,
            std::slice::from_ref(&lane),
            &WalkedStartTags::of(&exact),
        )
        .unwrap()
        .remove("extrusion")
        .expect("the extrusion's end spec");
        assert!(
            matches!(
                &spec.termination,
                Some(Termination::Face { reference: FaceReference::Lane { reference, .. }, .. })
                    if reference.ends_with(":120")
            ) || matches!(
                &spec.termination,
                Some(Termination::Body { list, .. }) if kind == 7 && list[1] == 5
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

/// A start of type 1 states the face that the walk read at its type word. A lane whose walk did
/// not read the start states none.
#[test]
fn a_walked_start_of_type_1_states_its_face() {
    use crate::resolved_features::extrusion_start::StartCondition;

    let (histories, mut lane, _) = extrusion(1, 1, 0, &[]);
    let declaration = b"\xff\xff\x01\x00\x0f\x00moFromEndSpec_c";
    let kind_at = 200 + declaration.len();
    let mut payload = lane.native_payload.to_vec();
    payload[200..kind_at].copy_from_slice(declaration);
    payload[kind_at..kind_at + 4].copy_from_slice(&1_u32.to_le_bytes());
    payload[kind_at + 4..kind_at + 6].copy_from_slice(&[0xff; 2]);
    lane.native_payload = payload.into();
    let list = vec![81, 5, 7, 0, 1, 0, 0];
    for read in [true, false] {
        let mut exact = ExactProfiles::default();
        let start = WalkedStart {
            kind_at: if read { kind_at } else { kind_at + 9 },
            end: 300,
            target: WalkedEndTarget::Face {
                marker: 230,
                list: Some(list.clone()),
                foreign: None,
            },
        };
        exact.insert_starts(&lane.id, vec![start]);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let spec = extrusion_end_specs(
            &ctx,
            &histories,
            std::slice::from_ref(&lane),
            &WalkedStartTags::of(&exact),
        )
        .unwrap()
        .remove("extrusion")
        .expect("the extrusion's end spec");
        assert_eq!(spec.start, Some(StartCondition::Unresolved));
        assert_eq!(
            spec.start_face.map(|face| face.list),
            read.then(|| list.clone())
        );
    }
}

/// A blind first end of the compact form takes a second end that the form does not know from
/// the walk.
#[test]
fn a_compact_blind_end_takes_its_second_end_from_the_walk() {
    let anchor = 100;
    let mut payload = vec![0; anchor + 26];
    payload[anchor..anchor + 2].copy_from_slice(&[0x0c, 0x8e]);
    payload[anchor + 22] = 5;
    payload.extend_from_slice(b"\xff\xff\x01\x00\x16\x00moDisplayDistanceDim_c");
    let block = payload.len();
    payload.resize(block + 16, 0);
    payload[block + 9] = 0x20;
    payload.extend_from_slice(&[0xff, 0xff, 0, 0, 3]);
    payload.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    payload.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x80, 0xbf]);
    payload.resize(anchor + 200, 0);
    let (histories, lane) = extrusion_lane(payload);
    let face = WalkedEndTarget::Face {
        marker: 150,
        list: Some(vec![81, 5, 7, 0, 0, 0, 0]),
        foreign: None,
    };
    let mut other = lane.clone();
    other.id = "other".into();
    let lanes = [lane, other];
    // The walk of each lane reads one end spec.
    let read = |references: [Vec<Option<WalkedEndTarget>>; 2]| {
        let mut exact = ExactProfiles::default();
        for (lane, references) in lanes.iter().zip(references) {
            let spec = WalkedEndSpec {
                header: anchor + end_spec::ZERO_AFTER_CLASS,
                kind_at: anchor + 18,
                end: anchor + 190,
                target: None,
                marks: [0; 3],
                references: Some(references),
                direction: None,
            };
            exact.insert_end_specs(&lane.id, vec![spec]);
        }
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let id = &histories[0].features[0].id;
        extrusion_end_specs(&ctx, &histories, &lanes, &WalkedStartTags::of(&exact))
            .unwrap()
            .remove(id)
            .expect("the extrusion's end spec")
    };
    let known = read([vec![Some(face.clone())], vec![Some(face.clone())]]);
    assert!(matches!(known.termination, Some(Termination::Blind { .. })));
    assert!(
        matches!(&known.second, Some(SecondEnd::Read(end)) if end.condition() == "OffsetFromFace")
    );
    // A second end that one lane does not read stays unresolved, and the first end stands.
    for unread in [[vec![None], vec![None]], [vec![Some(face)], vec![None]]] {
        let unknown = read(unread);
        assert!(matches!(
            unknown.termination,
            Some(Termination::BlindTwoDirections { .. })
        ));
        assert!(unknown.second.is_none());
    }
}

/// A start object after a block that the scan does not know has its type from the walk.
#[test]
fn a_walked_start_type_gives_the_start_condition() {
    use crate::resolved_features::extrusion_start::StartCondition;

    let (histories, lane, _) = extrusion(1, 1, 0, &[]);
    let span_end = lane.native_payload.len();
    for (types, start) in [
        (vec![(200, 5)], Some(StartCondition::Offset)),
        (vec![(200, 0)], Some(StartCondition::ProfilePlane)),
        (vec![(span_end, 5)], None),
        (vec![], None),
    ] {
        let mut exact = ExactProfiles::default();
        exact.insert_start_types(&lane.id, types);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let spec = extrusion_end_specs(
            &ctx,
            &histories,
            std::slice::from_ref(&lane),
            &WalkedStartTags::of(&exact),
        )
        .unwrap()
        .remove("extrusion")
        .expect("the extrusion's end spec");
        assert_eq!(spec.start, start);
    }
}

/// The compact scan can pass over a target that it cannot read and take the face of the start.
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
