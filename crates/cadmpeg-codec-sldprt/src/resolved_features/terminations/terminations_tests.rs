//! Tests for the `terminations` module.

mod body_path_boundary;
mod vertex_positions;

use super::super::selections::compact_surface_selections;
use super::super::selections::COMPACT_EDGE_VECTOR_MARKER;
use super::{enrich_history_combine_selections, enrich_history_extrusion_terminations};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName};
use crate::test_support::end_spec::dimensioned_end_spec;
use crate::test_support::history::bare_feature;
use crate::test_support::history::history;
use crate::test_support::records::feature_lane;
use crate::test_support::records::input_name;
use std::collections::BTreeMap;

/// Writes at `marker` a compact edge vector whose one entry has the token
/// `token`, a signature of `fill` bytes and the identifier `local_id`.
fn put_edge_vector(payload: &mut [u8], marker: usize, token: u8, fill: u8, local_id: u32) {
    payload[marker..marker + 16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
    payload[marker + 18..marker + 22].copy_from_slice(&[token, 0x80, 0, 0]);
    payload[marker + 22..marker + 34].fill(fill);
    payload[marker + 34..marker + 38].copy_from_slice(&local_id.to_le_bytes());
}

#[test]
fn extrusion_termination_stops_before_the_following_profile_object() {
    let identity_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut payload = vec![0; 520];
    let anchor = 100;
    payload[anchor..anchor + 2].copy_from_slice(&[0x20, 0x86]);
    payload[anchor + 4..anchor + 8].copy_from_slice(&1u32.to_le_bytes());
    payload[anchor + 12..anchor + 16].copy_from_slice(&1u32.to_le_bytes());
    payload[anchor + 18..anchor + 22].copy_from_slice(&4u32.to_le_bytes());
    payload[anchor + 30..anchor + 33].copy_from_slice(&[1, 1, 0]);
    let face_ref = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
    let child = anchor + 33;
    payload[child..child + face_ref.len()].copy_from_slice(face_ref);
    let body = child + face_ref.len();
    payload[body..body + 11].copy_from_slice(&[0x31, 0x80, 0x2f, 0x80, 2, 0, 0, 0, 0x40, 0, 0]);
    for (marker, signature) in [(220usize, 1u8), (400, 2)] {
        payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
        put_edge_vector(&mut payload, marker, 0x32, signature, 7);
    }
    let feature = |id: &str, source_id: &str, kind: &str, input_class: &str| Feature {
        xml_tag: if kind == "Sketch" {
            "Sketch"
        } else {
            "Feature"
        }
        .into(),
        source_id: Some(FeatureSource::try_from(source_id).expect("test feature source id")),
        ordinal: source_id.parse().expect("required invariant"),
        kind: kind.into(),
        input_class: Some(input_class.into()),
        ..bare_feature(id)
    };
    let mut histories = vec![history(vec![
        feature("extrusion", "10", "Boss-Extrude", "moICE_c"),
        feature("profile", "11", "Sketch", "moProfileFeature_c"),
    ])];
    let lane = FeatureInputLane {
        names: vec![
            FeatureInputName {
                object_id: ObjectId::from_value(10),
                ..input_name("extrusion-name", "lane#7", 10, "extrusion")
            },
            FeatureInputName {
                ordinal: 1,
                object_id: ObjectId::from_value(11),
                ..input_name("profile-name", "lane#7", 300, "profile")
            },
        ],
        ..feature_lane("lane#7", payload)
    };

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    enrich_history_extrusion_terminations(
        &ctx,
        &mut histories,
        std::slice::from_ref(&lane),
        &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
    )
    .unwrap();

    assert_eq!(
        histories[0].features[0].properties.get("EndCondition"),
        Some(&"ToFace".to_string())
    );
    assert_eq!(
        histories[0].features[0].properties.get("Face"),
        Some(&"sldprt:feature-input:single-face-ref:7:220".to_string())
    );
    let selections = compact_surface_selections(&identity_ctx, &histories, &lane).unwrap();
    assert_eq!(selections.len(), 1);
    assert_eq!(selections[0].offset, 220);
}

#[test]
fn termination_consensus_uses_stable_reference_identity_across_lanes() {
    let vote = |reference: &str, identity: &str| super::Termination::Face {
        condition: super::FaceCondition::ToFace,
        reference: super::FaceReference::Lane {
            reference: reference.into(),
            canonical: Some("components:1,2,3".into()),
        },
        selection: None,
        walked: None,
        identity: identity.into(),
    };
    let first = vote("lane-0:100", "components:1,2,3");
    let second = vote("lane-1:200", "components:1,2,3");
    let consensus =
        super::consensus_termination_vote(&[Some(first.clone()), Some(second)]).unwrap();
    assert_eq!(consensus.reference(), Some("components:1,2,3"));

    let exact = super::consensus_termination_vote(&[Some(first.clone())]).unwrap();
    assert_eq!(exact.reference(), first.reference());
    assert!(super::consensus_termination_vote(&[
        Some(first),
        Some(vote("lane-1:200", "components:1,2,4")),
    ])
    .is_none());

    let first_depth = super::Termination::Blind {
        depth_m: Some(0.01),
    };
    let second_depth = super::Termination::Blind {
        depth_m: Some(0.02),
    };
    assert!(super::consensus_termination_vote(&[Some(first_depth), Some(second_depth)]).is_none());
}

/// One extrusion record named `extrusion` and one lane that holds `native_payload`.
fn extrusion_lane(native_payload: Vec<u8>) -> (Vec<FeatureHistory>, FeatureInputLane) {
    let histories = vec![history(vec![Feature {
        source_id: FeatureSource::from_value(10),
        ordinal: 10,
        kind: "Boss-Extrude".into(),
        input_class: Some("moICE_c".into()),
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D1"), String::from("5mm")),
            (cadmpeg_core::nonblank_literal!("D2"), String::from("7mm")),
        ]),
        ..bare_feature("extrusion")
    }])];
    let lane = FeatureInputLane {
        names: vec![FeatureInputName {
            object_id: ObjectId::from_value(10),
            ..input_name("extrusion-name", "lane#7", 10, "extrusion")
        }],
        ..feature_lane("lane#7", native_payload)
    };
    (histories, lane)
}

#[test]
fn two_direction_blind_end_spec_sets_the_second_termination() {
    let anchor = 100;
    let payload = |directions: u8, second: u8| {
        let mut payload = dimensioned_end_spec(anchor, &[(4, directions), (22, second)]);
        payload.resize(anchor + 200, 0);
        payload
    };
    let resolve = |native_payload: Vec<u8>| {
        let (mut histories, lane) = extrusion_lane(native_payload);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &lane.native_payload,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        enrich_history_extrusion_terminations(
            &ctx,
            &mut histories,
            std::slice::from_ref(&lane),
            &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
        )
        .unwrap();
        assert_eq!(histories[0].features[0].parameters["D1"], "5mm");
        let properties = &histories[0].features[0].properties;
        (
            properties.get("EndCondition").cloned(),
            properties.get("EndCondition2").cloned(),
        )
    };
    let condition =
        |first: &str, second: Option<&str>| (Some(first.to_owned()), second.map(str::to_owned));

    assert_eq!(resolve(payload(0, 0)), condition("Blind", Some("Blind")));
    assert_eq!(
        resolve(payload(0, 1)),
        condition("Blind", Some("ThroughAll"))
    );
    assert_eq!(
        resolve(payload(0, 4)),
        condition("Blind", Some("Unresolved"))
    );
    for code in [0, 1, 2, 4, 6, 9, 255] {
        assert_eq!(resolve(payload(1, code)), condition("Blind", None));
    }
}

/// The lane `id` of a configuration whose combine names the body `target`, then `middle`, then
/// `tool`, from the byte `start` on.
fn combine_lane(id: &str, start: usize, bodies: [u32; 3]) -> FeatureInputLane {
    let mut payload = vec![0; start + 320];
    for (index, local_id) in bodies.into_iter().enumerate() {
        let marker = start + 100 * index;
        payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 3, 0, 0]);
        payload[marker..marker + 16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
        payload[marker + 18..marker + 20].copy_from_slice(&0x8032u16.to_le_bytes());
        payload[marker + 22..marker + 34].copy_from_slice(&[1; 12]);
        payload[marker + 34..marker + 38].copy_from_slice(&local_id.to_le_bytes());
    }
    FeatureInputLane {
        names: vec![FeatureInputName {
            object_id: ObjectId::from_value(119),
            ..input_name("combine-name", id, 0, "Combine")
        }],
        ..feature_lane(id, payload)
    }
}

/// The object of a combine stands at another place in the lane of each configuration.
#[test]
fn a_combine_takes_the_bodies_that_its_lanes_agree_on() {
    let histories = [history(vec![Feature {
        name: "Combine".into(),
        source_id: FeatureSource::from_value(119),
        kind: "Combine".into(),
        input_class: Some("moCombineBodies_c".into()),
        ..bare_feature("combine")
    }])];
    let read = |bodies| {
        let lanes = [
            combine_lane("lane#35", 100, [1, 2, 3]),
            combine_lane("lane#36", 140, bodies),
        ];
        super::combine_selections(&histories, &lanes)
            .0
            .remove("combine")
    };
    assert_eq!(
        read([1, 2, 3]),
        Some(super::CombineSelection {
            target: "sldprt:feature-input:body-path:35:100".into(),
            tools: "sldprt:feature-input:body-path:35:300".into(),
        })
    );
    assert_eq!(read([1, 2, 4]), None);
}

#[test]
fn enrich_combine_uses_outermost_body_paths() {
    let mut payload = vec![0; 420];
    for (marker, local_id) in [(100usize, 1u32), (200, 2), (300, 3)] {
        payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 3, 0, 0]);
        payload[marker..marker + 16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
        payload[marker + 16..marker + 18].copy_from_slice(&[0, 0]);
        payload[marker + 18..marker + 20].copy_from_slice(&0x8032u16.to_le_bytes());
        payload[marker + 22..marker + 34].copy_from_slice(&[1; 12]);
        payload[marker + 34..marker + 38].copy_from_slice(&local_id.to_le_bytes());
    }
    let mut histories = vec![history(vec![Feature {
        name: "Combine".into(),
        source_id: FeatureSource::from_value(119),
        kind: "Combine".into(),
        input_class: Some("moCombineBodies_c".into()),
        ..bare_feature("combine")
    }])];
    let lanes = [FeatureInputLane {
        names: vec![FeatureInputName {
            object_id: ObjectId::from_value(119),
            ..input_name("combine-name", "lane#35", 0, "Combine")
        }],
        ..feature_lane("lane#35", payload)
    }];

    enrich_history_combine_selections(&mut histories, &lanes).unwrap();

    let properties = &histories[0].features[0].properties;
    assert_eq!(
        properties.get("Target"),
        Some(&"sldprt:feature-input:body-path:35:100".to_string())
    );
    assert_eq!(
        properties.get("Tools"),
        Some(&"sldprt:feature-input:body-path:35:300".to_string())
    );
}

mod combine_projection;
mod depth_dimension_travel;
mod route_limits;
mod surface_sweep_projection;
mod sweep_operands;
mod walked_ends;
