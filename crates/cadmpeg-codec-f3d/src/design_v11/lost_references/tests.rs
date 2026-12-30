// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use super::settle;
use crate::design::decode::operands::lost_references::LostReferences;
use crate::design_v11::exactness::{Mark, MarkOwner};
use crate::loss::F3dLossCode;
use crate::test_support::lost_reference_records::{marker_payload, status_payload};
use crate::test_support::streams_fixture::design_metastream;
use crate::test_support::zip_fixture::{design_stream_archive, with_scan};
use crate::test_support::{indexed_header, with_decode_context};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::ids::{native_scope, qualify};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::Exactness;

const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const BODY: u32 = 7300;
const FACE: u32 = 7310;
const FOUND: u32 = 7320;
const LIVE: u32 = 7330;

fn lost() -> LostReferences {
    let mut bulk = Vec::new();
    for (selection, marker) in [
        (BODY, Some("BODY_REFERENCE_LOST")),
        (FACE, Some("FACE_REFERENCE_LOST")),
        (FOUND, Some("ENTITY_REFERENCE_LOST_USE_CACHE")),
        (LIVE, None),
    ] {
        indexed_header(&mut bulk, *b"301", selection);
        bulk.extend_from_slice(&[0; 10]);
        let targets = marker.map(|_| selection + 3);
        indexed_header(&mut bulk, *b"304", selection + 2);
        bulk.extend_from_slice(&status_payload(targets.as_slice(), None));
        if let Some(marker) = marker {
            indexed_header(&mut bulk, *b"305", selection + 3);
            bulk.extend_from_slice(&marker_payload(marker));
        }
    }
    indexed_header(&mut bulk, *b"306", LIVE + 5);
    let archive = design_stream_archive(ENTRY, &bulk, &design_metastream(&[]));
    with_scan(&archive, |scan| LostReferences::read(scan).unwrap())
}

fn native_pick(record: u32) -> serde_json::Value {
    cadmpeg_core::json!({
        "target": {"kind": "native", "value": {}},
        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
    })
}

fn found_pick(record: u32) -> serde_json::Value {
    let mut pick = native_pick(record);
    pick["resolved"] = cadmpeg_core::json!([{"kind": "face", "value": "f3d:brep:entity#7"}]);
    pick
}

fn feature(number: u32, stream: &str, picks: &[serde_json::Value]) -> Feature {
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:model:feature#{number}"),
        "native_ref": format!("{stream}:design-parameter-scope#{number}"),
        "definition": {"operation": {"kind": "extrude", "value": {
            "profile": {
                "at": {"kind": "input"},
                "picks": {"kind": "named", "value": picks}
            },
            "output": {"body": {"kind": "solid"}},
            "native_options": {},
            "source_settings": {}
        }}}
    }))
    .unwrap()
}

fn charged(
    lost: &LostReferences,
    history_faces: &BTreeSet<FeatureId>,
    features: &[Feature],
    mut losses: Vec<LossNote>,
) -> Vec<LossNote> {
    let held = losses.len();
    let mut features = features.to_vec();
    with_decode_context(|ctx| {
        let mut marks = Vec::new();
        settle(
            ctx,
            lost,
            history_faces,
            &mut features,
            &mut marks,
            &mut losses,
        )
    })
    .unwrap();
    losses.split_off(held)
}

#[test]
fn each_native_pick_with_a_lost_reference_is_charged_to_its_feature() {
    let stream = native_scope(ENTRY);
    let features = [
        feature(
            1,
            &stream,
            &[native_pick(BODY), native_pick(FACE), native_pick(LIVE)],
        ),
        feature(2, &stream, &[found_pick(FOUND), native_pick(LIVE)]),
        feature(3, &stream, &[native_pick(FOUND)]),
    ];
    let losses = charged(&lost(), &BTreeSet::new(), &features, Vec::new());
    assert!(losses
        .iter()
        .all(|loss| loss.code == F3dLossCode::FeatureSelectionReferenceLost.kind()));
    for (feature, expected) in features.iter().zip([2, 1, 1]) {
        let count = losses
            .iter()
            .filter(|loss| loss.is_about(&feature.id))
            .count();
        assert_eq!(count, expected, "{}", feature.id);
    }
}

#[test]
fn a_member_document_keeps_its_selections_apart_from_the_root_document() {
    let root = native_scope(ENTRY);
    let map = |id: &str| qualify(id, "part").unwrap();
    let mut merged = LostReferences::default();
    merged.merge_mapped(lost(), map);
    let features = [
        feature(1, &root, &[native_pick(BODY)]),
        feature(2, &map(&root), &[native_pick(BODY)]),
    ];
    let losses = charged(&merged, &BTreeSet::new(), &features, Vec::new());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert!(loss.is_about(&features[1].id));
}

#[test]
fn a_lost_profile_member_and_an_asm_face_number_are_not_charged() {
    let stream = native_scope(ENTRY);
    let features = [feature(1, &stream, &[native_pick(FACE)])];
    let id = &features[0].id;
    let member = |record: u32| {
        let text = format!("Feature {id} profile member record {record}: a reason.");
        vec![F3dLossCode::FeatureProfileMemberReferenceLost.note(text)]
    };
    let none = BTreeSet::new();
    assert!(charged(&lost(), &none, &features, member(FACE)).is_empty());
    assert_eq!(charged(&lost(), &none, &features, member(BODY)).len(), 1);
    let history_faces = BTreeSet::from([id.clone()]);
    assert!(charged(&lost(), &history_faces, &features, Vec::new()).is_empty());
}

fn witnessed(mut pick: serde_json::Value) -> serde_json::Value {
    pick["witness"] = cadmpeg_core::json!({"curves": [], "point": {"x": 1.0, "y": 2.0, "z": 3.0}});
    pick
}

#[test]
fn a_selection_that_uses_cached_geometry_names_no_face() {
    let stream = native_scope(ENTRY);
    let kept = [
        witnessed(found_pick(FACE)),
        witnessed(found_pick(LIVE)),
        native_pick(BODY),
    ];
    let mut picks = kept.to_vec();
    picks.push(witnessed(found_pick(FOUND)));
    let mut expected = kept.to_vec();
    expected.push(native_pick(FOUND));
    let mut features = [feature(1, &stream, &picks)];
    let expected = feature(1, &stream, &expected);
    let Some(held) = profile_picks(&features[0])
        .iter()
        .position(|pick| pick["native"] == native_pick(FOUND)["native"])
    else {
        panic!("the profile holds the pick");
    };
    let mark = |member: usize, part: &str| Mark {
        owner: MarkOwner::Feature(features[0].id.clone()),
        field: format!("value.profile.picks.value.{member}.{part}"),
        exactness: Exactness::Inferred,
    };
    let other = (held + 1) % 4;
    let mut marks = vec![mark(held, "witness"), mark(other, "native")];
    let kept_marks = marks[1..].to_vec();
    let mut losses = Vec::new();
    with_decode_context(|ctx| {
        let none = BTreeSet::new();
        settle(ctx, &lost(), &none, &mut features, &mut marks, &mut losses)
    })
    .unwrap();
    assert_eq!(features[0], expected);
    assert_eq!(marks, kept_marks);
    assert_eq!(losses.len(), 2);
}

fn profile_picks(feature: &Feature) -> Vec<serde_json::Value> {
    let value = json::to_value(&feature.definition).unwrap();
    value["operation"]["value"]["profile"]["picks"]["value"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn an_edge_and_a_face_of_the_stored_history_stay_named() {
    let stream = native_scope(ENTRY);
    let mut edge = found_pick(FOUND);
    edge["resolved"] = cadmpeg_core::json!([{"kind": "edge", "value": "f3d:brep:entity#8"}]);
    let named = [
        feature(1, &stream, &[edge]),
        feature(2, &stream, &[found_pick(FOUND)]),
    ];
    let mut features = named.clone();
    let history_faces = BTreeSet::from([named[1].id.clone()]);
    let mut losses = Vec::new();
    with_decode_context(|ctx| {
        settle(
            ctx,
            &lost(),
            &history_faces,
            &mut features,
            &mut Vec::new(),
            &mut losses,
        )
    })
    .unwrap();
    assert_eq!(features, named);
    assert!(losses.is_empty());
}
