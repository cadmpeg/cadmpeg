//! Source records that identify hole position and profile sketches.

use super::{lane, lane_with_position_reference, native_history};
use crate::records::{
    Feature, FeatureInputClass, FeatureInputLane, FeatureInputName, FeatureInputScalar,
    FeatureInputScalarRole, FeatureSource, ObjectId,
};
use crate::resolved_features::holes::{
    enrich_history_hole_constructions, hole_position_sketch_source, serialized_hole_profiles,
    HolePositionSketches,
};
use crate::resolved_features::parameters::enrich_history_parameters;
use crate::resolved_features::scalars::FeatureObjectNames;
use crate::resolved_features::stream_votes::StreamVotes;
use std::collections::BTreeMap;

fn position_source(hole: &Feature, lane: &FeatureInputLane) -> Option<u32> {
    let names = FeatureObjectNames::new(&lane.names);
    hole_position_sketch_source(hole, &(lane, names))
}

#[test]
fn hole_position_carrier_presence_requires_a_serialized_position_source() {
    let history = native_history();
    let hole = &history.features[0];
    assert_eq!(position_source(hole, &lane()), None);
    assert_eq!(
        position_source(hole, &lane_with_position_reference(12)),
        Some(12)
    );
}

#[test]
fn position_sketch_index_matches_the_candidate_scan() {
    use crate::classification::FeatureClass;
    use crate::records::classify;
    use crate::records::FeatureHistory;

    fn linear<'a>(
        source: u32,
        histories: &'a [FeatureHistory],
        lanes: &[FeatureInputLane],
    ) -> Option<&'a crate::records::Feature> {
        let lane_names = lanes
            .iter()
            .map(|lane| FeatureObjectNames::new(&lane.names))
            .collect::<Vec<_>>();
        let mut position = None;
        for candidate in histories.iter().flat_map(|history| &history.features) {
            if classify(candidate) != Some(FeatureClass::Sketch) {
                continue;
            }
            let matches = lane_names.iter().any(|names| {
                candidate.source_value().or_else(|| {
                    names
                        .of(candidate)
                        .and_then(|name| name.object_id.and_then(ObjectId::value))
                }) == Some(source)
            });
            if matches {
                if position.is_some() {
                    return None;
                }
                position = Some(candidate);
            }
        }
        position
    }

    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((state >> 33) % bound).unwrap()
    };
    let hole = native_history().features[0].clone();
    let (mut found, mut ambiguous) = (0, 0);
    for _ in 0..64 {
        let history = FeatureHistory {
            features: (0..24)
                .map(|ordinal| {
                    let mut feature = crate::records::Feature {
                        id: format!("native-{ordinal}"),
                        xml_tag: "Sketch".into(),
                        source_id: None,
                        ordinal,
                        name: format!("Sketch{}", next(8)),
                        kind: "Sketch".into(),
                        input_class: Some("moProfileFeature_c".into()),
                        ..hole.clone()
                    };
                    match next(6) {
                        0 => feature = crate::records::Feature { ..hole.clone() },
                        1 | 2 => feature.source_id = FeatureSource::from_value(1 + next(6)),
                        _ => {}
                    }
                    feature
                })
                .collect(),
            ..native_history()
        };
        let lanes = (0..=next(3))
            .map(|lane_index| FeatureInputLane {
                id: format!("lane-{lane_index}"),
                names: (0..next(12))
                    .map(|ordinal| FeatureInputName {
                        id: format!("name-{lane_index}-{ordinal}"),
                        parent: format!("lane-{lane_index}"),
                        ordinal,
                        offset: u64::from(ordinal) * 8,
                        object_id: ObjectId::from_value(1 + next(6)),
                        value: format!("Sketch{}", next(8)),
                    })
                    .collect(),
                ..lane()
            })
            .collect::<Vec<_>>();
        let histories = std::slice::from_ref(&history);
        let index = HolePositionSketches::new(histories, &lanes);
        for source in 0..8 {
            assert!(
                match (index.named(source), linear(source, histories, &lanes)) {
                    (Some(indexed), Some(scanned)) => std::ptr::eq(indexed, scanned),
                    (indexed, scanned) => indexed.is_none() && scanned.is_none(),
                },
                "source {source}"
            );
            found += usize::from(index.named(source).is_some());
            ambiguous += usize::from(index.by_source.get(&source) == Some(&None));
        }
    }
    assert!(found > 0 && ambiguous > 0);
}

#[test]
fn serialized_position_successor_owns_legacy_hole_profile() {
    let mut history = native_history();
    let mut position = history.features[0].clone();
    position.id = "native-position-sketch".into();
    position.source_id = FeatureSource::from_value(12);
    position.ordinal = 5;
    position.xml_tag = "Sketch".into();
    position.kind = "Sketch".into();
    position.input_class = Some("moProfileFeature_c".into());
    position.parameters.clear();
    position.content.clear();
    history.features.push(position);
    let profile = crate::records::Feature {
        id: "native-profile-sketch".into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(58),
        ordinal: 9,
        name: "Profile".into(),
        kind: "Sketch".into(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: [
            (
                cadmpeg_core::nonblank_literal!("bore"),
                "<MOD-DIAM>9".into(),
            ),
            (cadmpeg_core::nonblank_literal!("depth"), "30".into()),
        ]
        .into(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: vec![
            crate::records::FeatureContent::Dimension("bore".into()),
            crate::records::FeatureContent::Dimension("depth".into()),
        ],
    };
    history.features.push(profile.clone());

    let mut lane = lane_with_position_reference(12);
    lane.native_payload.resize(300, 0);
    lane.names.extend([
        FeatureInputName {
            id: "position-name".into(),
            parent: "lane".into(),
            ordinal: 1,
            offset: 100,
            value: "Position".into(),
            object_id: ObjectId::from_value(12),
        },
        FeatureInputName {
            id: "profile-name".into(),
            parent: "lane".into(),
            ordinal: 2,
            offset: 200,
            value: "Profile".into(),
            object_id: ObjectId::from_value(58),
        },
    ]);

    assert!(
        serialized_hole_profiles(&history, &[lane.clone()], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .is_empty()
    );
    let mut bounded = history.clone();
    bounded.features[2].source_id = FeatureSource::from_value(8);
    let mut bounded_lane = lane.clone();
    bounded_lane.names[2].object_id = ObjectId::from_value(8);
    let profiles = serialized_hole_profiles(&bounded, &[bounded_lane.clone()], &|candidate| {
        candidate.id == "native-profile-sketch"
    });
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].0.id, "native-hole");
    assert_eq!(profiles[0].1.id, "native-profile-sketch");
    assert!(serialized_hole_profiles(&bounded, &[bounded_lane.clone()], &|_| false).is_empty());

    let mut preceding = history.clone();
    preceding.features[0].source_id = FeatureSource::from_value(13);
    preceding.features[2].source_id = FeatureSource::from_value(11);
    let mut preceding_lane = lane.clone();
    preceding_lane.names[0].object_id = ObjectId::from_value(13);
    preceding_lane.names[2].object_id = ObjectId::from_value(11);
    let hole_trailer = 6 + "Hole".encode_utf16().count() * 2;
    preceding_lane.native_payload[hole_trailer + 8..hole_trailer + 12]
        .copy_from_slice(&13u32.to_le_bytes());
    let profiles = serialized_hole_profiles(&preceding, &[preceding_lane], &|candidate| {
        candidate.id == "native-profile-sketch"
    });
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].1.id, "native-profile-sketch");

    preceding.features[0].source_id = FeatureSource::from_value(20);
    let mut distant_lane = lane.clone();
    distant_lane.names[0].object_id = ObjectId::from_value(20);
    distant_lane.names[2].object_id = ObjectId::from_value(11);
    distant_lane.native_payload[hole_trailer + 8..hole_trailer + 12]
        .copy_from_slice(&20u32.to_le_bytes());
    assert_eq!(
        serialized_hole_profiles(&preceding, &[distant_lane], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .len(),
        1
    );

    preceding.features[0].source_id = FeatureSource::from_value(13);
    preceding.features[2].source_id = FeatureSource::from_value(14);
    let mut following_lane = lane.clone();
    following_lane.names[0].object_id = ObjectId::from_value(13);
    following_lane.names[2].object_id = ObjectId::from_value(14);
    following_lane.native_payload[hole_trailer + 8..hole_trailer + 12]
        .copy_from_slice(&13u32.to_le_bytes());
    assert_eq!(
        serialized_hole_profiles(&preceding, &[following_lane.clone()], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .len(),
        1
    );
    preceding.features[2].source_id = FeatureSource::from_value(16);
    following_lane.names[2].object_id = ObjectId::from_value(16);
    assert_eq!(
        serialized_hole_profiles(&preceding, &[following_lane.clone()], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .len(),
        1
    );
    preceding.features[0].source_id = FeatureSource::from_value(14);
    following_lane.names[0].object_id = ObjectId::from_value(14);
    following_lane.native_payload[hole_trailer + 8..hole_trailer + 12]
        .copy_from_slice(&14u32.to_le_bytes());
    preceding.features[2].source_id = FeatureSource::from_value(17);
    following_lane.names[2].object_id = ObjectId::from_value(17);
    assert!(
        serialized_hole_profiles(&preceding, &[following_lane], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .is_empty()
    );

    preceding.features[0].source_id = FeatureSource::from_value(11);
    preceding.features[2].source_id = FeatureSource::from_value(14);
    let mut following_position_lane = lane.clone();
    following_position_lane.names[0].object_id = ObjectId::from_value(11);
    following_position_lane.names[2].object_id = ObjectId::from_value(14);
    following_position_lane.native_payload[hole_trailer + 8..hole_trailer + 12]
        .copy_from_slice(&11u32.to_le_bytes());
    assert_eq!(
        serialized_hole_profiles(
            &preceding,
            &[following_position_lane.clone()],
            &|candidate| { candidate.id == "native-profile-sketch" }
        )
        .len(),
        1
    );
    preceding.features[2].source_id = FeatureSource::from_value(15);
    following_position_lane.names[2].object_id = ObjectId::from_value(15);
    assert!(
        serialized_hole_profiles(&preceding, &[following_position_lane], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .is_empty()
    );

    let mut threaded = history.clone();
    threaded.features[0].source_id = FeatureSource::from_value(14);
    let mut thread = threaded.features[0].clone();
    thread.id = "thread".into();
    thread.source_id = FeatureSource::from_value(15);
    thread.xml_tag = "CosmeticThread".into();
    thread.kind = "CosmeticThread".into();
    thread.input_class = Some("moCosmeticThread_c".into());
    threaded.features.push(thread);
    let mut next_hole = threaded.features[0].clone();
    next_hole.id = "next-hole".into();
    next_hole.source_id = FeatureSource::from_value(20);
    next_hole.properties.insert(
        cadmpeg_core::nonblank_literal!("DissectableChildren"),
        "unrelated".into(),
    );
    threaded.features.push(next_hole);
    let mut thread_lane = lane.clone();
    thread_lane.names[0].object_id = ObjectId::from_value(14);
    thread_lane.native_payload[hole_trailer + 8..hole_trailer + 12]
        .copy_from_slice(&14u32.to_le_bytes());
    thread_lane.names.push(FeatureInputName {
        id: "thread-name".into(),
        parent: "lane".into(),
        ordinal: 3,
        offset: 150,
        value: "Thread".into(),
        object_id: ObjectId::from_value(15),
    });
    assert_eq!(
        serialized_hole_profiles(&threaded, &[thread_lane.clone()], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .len(),
        1
    );
    threaded.features[3].kind = "Extrusion".into();
    threaded.features[3].xml_tag = "Extrusion".into();
    threaded.features[3].input_class = Some("moExtrusion_c".into());
    assert!(
        serialized_hole_profiles(&threaded, &[thread_lane.clone()], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .is_empty()
    );
    threaded.features[3].kind = "CosmeticThread".into();
    threaded.features[3].xml_tag = "CosmeticThread".into();
    threaded.features[3].input_class = Some("moCosmeticThread_c".into());
    threaded.features[3].source_id = FeatureSource::from_value(21);
    thread_lane.names[3].object_id = ObjectId::from_value(21);
    assert!(
        serialized_hole_profiles(&threaded, &[thread_lane], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .is_empty()
    );

    let mut competing = bounded.clone();
    let mut second_hole = competing.features[0].clone();
    second_hole.id = "other-hole".into();
    competing.features.push(second_hole);
    assert!(
        serialized_hole_profiles(&competing, &[bounded_lane.clone()], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .is_empty()
    );
    competing.features.last_mut().unwrap().properties.insert(
        cadmpeg_core::nonblank_literal!("DissectableChildren"),
        "8".into(),
    );
    assert!(
        serialized_hole_profiles(&competing, &[bounded_lane], &|candidate| {
            candidate.id == "native-profile-sketch"
        })
        .is_empty()
    );

    enrich_history_hole_constructions(std::slice::from_mut(&mut history), &[lane.clone()]);
    assert_eq!(
        history.features[0]
            .properties
            .get("DissectableChildren")
            .map(String::as_str),
        Some("58")
    );

    history.features[0].properties.remove("DissectableChildren");
    let mut alternate_profile = profile;
    alternate_profile.id = "alternate-profile-sketch".into();
    alternate_profile.source_id = FeatureSource::from_value(59);
    alternate_profile.ordinal = 10;
    history.features.push(alternate_profile);
    let mut alternate_lane = lane_with_position_reference(12);
    alternate_lane.native_payload.resize(300, 0);
    alternate_lane.names.extend([
        FeatureInputName {
            id: "alternate-position-name".into(),
            parent: "lane".into(),
            ordinal: 1,
            offset: 100,
            value: "Position".into(),
            object_id: ObjectId::from_value(12),
        },
        FeatureInputName {
            id: "alternate-profile-name".into(),
            parent: "lane".into(),
            ordinal: 2,
            offset: 150,
            value: "Alternate profile".into(),
            object_id: ObjectId::from_value(59),
        },
        FeatureInputName {
            id: "later-profile-name".into(),
            parent: "lane".into(),
            ordinal: 3,
            offset: 200,
            value: "Profile".into(),
            object_id: ObjectId::from_value(58),
        },
    ]);
    let mut conflicting_history = history.clone();
    conflicting_history.features[2].source_id = FeatureSource::from_value(8);
    conflicting_history.features[3].source_id = FeatureSource::from_value(9);
    let mut first_lane = lane.clone();
    first_lane.names[2].object_id = ObjectId::from_value(8);
    let mut second_lane = alternate_lane.clone();
    second_lane.names[2].object_id = ObjectId::from_value(9);
    second_lane.names[3].object_id = ObjectId::from_value(8);
    assert!(serialized_hole_profiles(
        &conflicting_history,
        &[first_lane, second_lane],
        &|candidate| {
            candidate.id == "native-profile-sketch" || candidate.id == "alternate-profile-sketch"
        }
    )
    .is_empty());
    enrich_history_hole_constructions(std::slice::from_mut(&mut history), &[lane, alternate_lane]);
    assert!(!history.features[0]
        .properties
        .contains_key("DissectableChildren"));
}

/// A profile of the identity next after a hole's goes to that hole, unless a
/// hole claims it by the interval between the hole and its position sketch.
#[test]
fn a_profile_next_after_a_hole_yields_to_an_interval_claim() {
    let mut history = native_history();
    let template = history.features[0].clone();
    history.features[0].source_id = FeatureSource::from_value(19);
    for (id, name, source) in [("position", "Position", 7), ("profile", "Profile", 20)] {
        history.features.push(crate::records::Feature {
            id: id.into(),
            name: name.into(),
            source_id: FeatureSource::from_value(source),
            xml_tag: "Sketch".into(),
            kind: "Sketch".into(),
            input_class: Some("moProfileFeature_c".into()),
            ..template.clone()
        });
    }
    let mut lane = lane();
    lane.native_payload.resize(700, 0);
    for (ordinal, (name, source, offset)) in [
        ("Hole", 19_u32, 0_usize),
        ("Position", 7, 200),
        ("Profile", 20, 300),
        ("Later", 25, 400),
    ]
    .into_iter()
    .enumerate()
    {
        lane.names.push(FeatureInputName {
            id: format!("name-{ordinal}"),
            parent: "lane".into(),
            ordinal: u32::try_from(ordinal).unwrap(),
            offset: cadmpeg_core::decode::u64_from_index(offset),
            value: name.into(),
            object_id: ObjectId::from_value(source),
        });
        if matches!(name, "Hole" | "Later") {
            let trailer = offset + 6 + name.encode_utf16().count() * 2;
            lane.native_payload[trailer + 7] = 0x40;
            lane.native_payload[trailer + 8..trailer + 12].copy_from_slice(&source.to_le_bytes());
            lane.native_payload[trailer + 49] = 0xc0;
            lane.native_payload[trailer + 50..trailer + 54].copy_from_slice(&7_u32.to_le_bytes());
        }
    }
    let owners = |history: &crate::records::FeatureHistory| {
        let is_profile = |sketch: &crate::records::Feature| sketch.id == "profile";
        serialized_hole_profiles(history, std::slice::from_ref(&lane), &is_profile)
            .into_iter()
            .map(|(hole, _)| hole.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(owners(&history), ["native-hole"]);

    history.features.push(crate::records::Feature {
        id: "later-hole".into(),
        name: "Later".into(),
        source_id: FeatureSource::from_value(25),
        ..template
    });
    assert_eq!(owners(&history), ["later-hole"]);
}

fn reordered_sketch(
    template: &crate::records::Feature,
    serialized: u32,
    construction: u32,
    bore: Option<&str>,
) -> crate::records::Feature {
    let mut sketch = template.clone();
    sketch.id = format!("sldprt:history:feature#0:{serialized}");
    sketch.source_id = None;
    sketch.ordinal = construction;
    sketch.xml_tag = "Sketch".into();
    sketch.kind = "Sketch".into();
    sketch.input_class = Some("moProfileFeature_c".into());
    sketch.parameters.clear();
    sketch.content.clear();
    if let Some(bore) = bore {
        sketch.parameters = [
            (cadmpeg_core::nonblank_literal!("bore"), bore.into()),
            (cadmpeg_core::nonblank_literal!("depth"), "6.8".into()),
        ]
        .into();
        sketch.content = vec![
            crate::records::FeatureContent::Dimension("bore".into()),
            crate::records::FeatureContent::Dimension("depth".into()),
        ];
    }
    sketch
}

#[test]
fn hole_position_sketch_binds_by_serialized_position_after_construction_order() {
    let mut history = native_history();
    let template = history.features[0].clone();
    history.features[0].id = "sldprt:history:feature#0:0".into();
    history.features[0].ordinal = 9;
    history
        .features
        .push(reordered_sketch(&template, 12, 30, None));
    history
        .features
        .push(reordered_sketch(&template, 13, 2, Some("<MOD-DIAM>4.2")));
    history
        .features
        .push(reordered_sketch(&template, 40, 12, None));

    enrich_history_hole_constructions(
        std::slice::from_mut(&mut history),
        &[lane_with_position_reference(12)],
    );

    assert_eq!(
        history.features[0]
            .properties
            .get("DissectableChildren")
            .map(String::as_str),
        Some("sldprt:history:feature#0:13")
    );
}

#[test]
fn parameter_class_supplies_an_operandless_scalar_unit() {
    let mut history = native_history();
    let mut lane = lane_with_position_reference(6);
    lane.classes.push(FeatureInputClass {
        id: "angle-parameter-class".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 100,
        name: "moAngleParameter_c".into(),
    });
    lane.names.push(FeatureInputName {
        id: "angle-name".into(),
        parent: "lane".into(),
        ordinal: 1,
        offset: 120,
        value: "D1".into(),
        object_id: None,
    });
    lane.scalars.push(FeatureInputScalar {
        id: "angle-scalar".into(),
        parent: "lane".into(),
        feature_ref: Some("native-hole".into()),
        ordinal: 0,
        offset: 150,
        object_id: Some(1),
        name: "angle-name".into(),
        value: Some(
            cadmpeg_ir::scalar::FiniteReal::new(std::f64::consts::TAU).expect("finite test scalar"),
        ),
        role: FeatureInputScalarRole::Native,
        operands: Vec::new(),
        archive_class: None,
        archive_object_id: None,
    });

    enrich_history_parameters(
        std::slice::from_mut(&mut history),
        [&lane],
        true,
        &mut StreamVotes::default(),
    );
    assert_eq!(
        history.features[0].parameters.get("D1").map(String::as_str),
        Some("6.283185307179586rad")
    );
}

#[test]
fn all_three_hole_profile_fallbacks_continue_past_a_tie() {
    let mut history = native_history();
    let template = history.features[0].clone();
    history.features[0].source_id = FeatureSource::from_value(7);
    history.features[0].ordinal = 1;
    let mut pos = reordered_sketch(&template, 15, 10, None);
    pos.id = "pos-15".into();
    pos.source_id = FeatureSource::from_value(15);
    // Two adjacent sketches both at source 16 (outside (7, 15)) tie at step 1
    // without polluting the bounded range (7, 15) in step 2.
    let mut adj_a = reordered_sketch(&template, 16, 20, Some("<MOD-DIAM>4.2"));
    adj_a.id = "adj-a".into();
    adj_a.source_id = FeatureSource::from_value(16);
    let mut adj_b = reordered_sketch(&template, 16, 30, Some("<MOD-DIAM>5.0"));
    adj_b.id = "adj-b".into();
    adj_b.source_id = FeatureSource::from_value(16);
    let mut middle = reordered_sketch(&template, 11, 40, Some("<MOD-DIAM>6.0"));
    middle.id = "middle-11".into();
    middle.source_id = FeatureSource::from_value(11);
    history.features.extend([pos, adj_a, adj_b, middle]);

    let lanes = [lane_with_position_reference(15)];
    let named = super::super::named_lanes(&lanes);
    // Tie at adjacent_sources (16, 16) falls through to sole bounded sketch (11).
    let found = super::super::hole_profile_from_position_source(
        &history.features[0],
        &history,
        &named,
        &super::super::is_hole_profile_construction,
        false,
    );
    assert_eq!(
        found.map(|(f, rank)| (f.source_value(), rank)),
        Some((Some(11), 2))
    );
    // Adding a second bounded sketch (12) falls through to adjacent_ordinals (9).
    let mut middle2 = reordered_sketch(&template, 12, 50, Some("<MOD-DIAM>7.0"));
    middle2.id = "middle-12".into();
    middle2.source_id = FeatureSource::from_value(12);
    let mut ord_adj = reordered_sketch(&template, 9, 9, Some("<MOD-DIAM>8.0"));
    ord_adj.id = "ord-adj-9".into();
    ord_adj.source_id = FeatureSource::from_value(9);
    history.features.extend([middle2, ord_adj]);
    let found = super::super::hole_profile_from_position_source(
        &history.features[0],
        &history,
        &named,
        &super::super::is_hole_profile_construction,
        false,
    );
    assert_eq!(
        found.map(|(f, rank)| (f.source_value(), rank)),
        Some((Some(9), 1))
    );
    // Adding a second ordinal-adjacent sketch (ordinal 11) leaves all three tied -> None.
    let mut ord_adj2 = reordered_sketch(&template, 20, 11, Some("<MOD-DIAM>9.0"));
    ord_adj2.id = "ord-adj-11".into();
    ord_adj2.source_id = FeatureSource::from_value(20);
    history.features.push(ord_adj2);
    assert!(super::super::hole_profile_from_position_source(
        &history.features[0],
        &history,
        &named,
        &super::super::is_hole_profile_construction,
        false,
    )
    .is_none());
}
